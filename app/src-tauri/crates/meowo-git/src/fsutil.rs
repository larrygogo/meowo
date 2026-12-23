//! 跨模块共享的文件系统小工具 + 「文件」页签的目录浏览/文件读取命令。
//!
//! write_atomic 实现在 `meowo_agent::fsutil`——插件层写凭据、setup 写配置、account 写用量缓存
//! 都用同一份原子写，避免各自漂移的 tmp+rename 拷贝；这里只做重导出，供 app 内既有调用点保持原路径。
//!
//! list_dir_entries / read_file_text 是会话 cwd 下的只读浏览：rel 路径一律 canonicalize 后
//! 校验仍在 cwd 前缀内（挡 `..` 与符号链接逃逸）。读盘可能被杀软拖慢，统一走 spawn_blocking，
//! 不进主线程（同类教训见 terminal/focus.rs open_project_dir 的注释）。
pub use meowo_agent::fsutil::write_atomic;

use meowo_protocol::ipc::{
    DirEntryDto, FileOpenerDto, FileTextDto, ImagePreviewDto,
};
use std::path::{Path, PathBuf};

/// 只限制文件树预览。编辑器独立分页，不能用截断的预览覆盖原文。
const MAX_FILE_BYTES: usize = 200 * 1024;
/// 二进制嗅探窗口（与 git.rs 一致）：前 8KB 出现 NUL 即按二进制处理。
const BINARY_SNIFF_BYTES: usize = 8 * 1024;

/// 把 cwd + rel 解析成一个保证位于 cwd 内的绝对路径。
/// canonicalize 要求目标存在——浏览/读取场景本来也只操作存在的路径。
/// pub：git.rs 的未跟踪文件读取同样要挡 `..`/绝对路径逃逸，共用这一份校验。
pub fn resolve_inside(cwd: &str, rel: &str) -> Result<PathBuf, String> {
    let dir = cwd.trim();
    if dir.is_empty() || !Path::new(dir).is_dir() {
        return Err("目录不存在".into());
    }
    let root = std::fs::canonicalize(dir).map_err(|e| format!("无法定位目录：{e}"))?;
    let full = std::fs::canonicalize(root.join(rel)).map_err(|_| "路径不存在".to_string())?;
    if !full.starts_with(&root) {
        return Err("路径超出工作目录".into());
    }
    Ok(full)
}

/// resolve_inside 的字面版：不跟随联接/符号链接，只按路径分量判断仍在 cwd 内
/// （`..` 逐级回退，越过 cwd 即拒；绝对路径须以 cwd 开头），目标须存在。
/// 只给「在文件管理器里定位」用，见 reveal_path_blocking 的说明。
fn resolve_inside_lexically(cwd: &str, rel: &str) -> Option<PathBuf> {
    use std::path::Component;
    let root = Path::new(cwd.trim());
    let mut out = PathBuf::new();
    for comp in root.join(rel).components() {
        match comp {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    let root_norm: PathBuf = root
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();
    (out.starts_with(&root_norm) && std::fs::symlink_metadata(&out).is_ok()).then_some(out)
}

// 解码实现下沉到 meowo-protocol（meowo-pty 的退出尾巴也用），这里再导出，调用方不变。
pub use meowo_protocol::text::decode_text_bytes;

/// 列出 cwd 下 rel 目录的直接子条目（`.`/`..`/`.git` 除外），目录在前、同组按名称排序。
pub async fn list_dir_entries(cwd: String, rel: String) -> Result<Vec<DirEntryDto>, String> {
    tauri::async_runtime::spawn_blocking(move || list_dir_entries_blocking(&cwd, &rel))
        .await
        .map_err(|e| e.to_string())?
}

fn list_dir_entries_blocking(cwd: &str, rel: &str) -> Result<Vec<DirEntryDto>, String> {
    let dir = resolve_inside(cwd, rel)?;
    if !dir.is_dir() {
        return Err("不是目录".into());
    }
    let base = rel.trim_matches('/');
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(&dir).map_err(|e| format!("无法读取目录：{e}"))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        // .git 永远跳过：里面是仓库内部结构，对「浏览项目文件」没有信息量还极深。
        if name == ".git" {
            continue;
        }
        let is_dir = entry.file_type().map_err(|e| e.to_string())?.is_dir();
        let rel_path = if base.is_empty() { name.clone() } else { format!("{base}/{name}") };
        entries.push(DirEntryDto { name, rel_path, is_dir });
    }
    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name)));
    Ok(entries)
}

/// 读取 cwd 下 rel 文件的文本内容（封顶 MAX_FILE_BYTES；二进制只回标记不回文本）。
pub async fn read_file_text(cwd: String, rel: String) -> Result<FileTextDto, String> {
    tauri::async_runtime::spawn_blocking(move || read_file_text_blocking(&cwd, &rel))
        .await
        .map_err(|e| e.to_string())?
}

/// 文件页、内容搜索、未跟踪文件的行数和 diff 要用相同的二进制判据。
/// None 表示二进制或按调用方要求跳过的大文件，Some 表示文本是否被截断。
/// 先读前 8 KB，避免给每张图读满 200 KB。元数据检查后文件仍可能增长，读取时也要限长。
pub(crate) fn read_text_prefix(
    path: &Path, limit: usize, skip_large: bool, bytes: &mut Vec<u8>,
) -> std::io::Result<Option<bool>> {
    use std::io::Read;
    bytes.clear();
    let meta = path.metadata()?;
    if !meta.is_file() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "不是文件"));
    }
    if skip_large && meta.len() > limit as u64 {
        return Ok(None);
    }
    let mut file = std::fs::File::open(path)?;
    let sniff = BINARY_SNIFF_BYTES.min(limit);
    (&mut file).take(sniff as u64).read_to_end(bytes)?;
    if bytes.contains(&0) { return Ok(None); }
    if bytes.len() == sniff {
        file.take((limit + 1 - sniff) as u64).read_to_end(bytes)?;
    }
    let truncated = bytes.len() > limit;
    bytes.truncate(limit);
    Ok(Some(truncated))
}

/// 手机直接读文件，桌面先预检。两边都要排除没有 NUL 的二进制、PDF 源码和无法解码的数据。
/// 常见的 UTF-8 文本在预检时只借用缓冲区。
fn preview_text(bytes: &[u8]) -> Option<std::borrow::Cow<'_, str>> {
    if bytes.starts_with(b"%PDF-") || bytes.iter().any(|b| matches!(b, 0..=7 | 14..=26 | 28..=31 | 127)) {
        return None;
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Some(text.into());
    }
    let text = decode_text_bytes(bytes);
    (!text.contains('\u{fffd}')).then(|| text.into())
}

fn read_file_text_blocking(cwd: &str, rel: &str) -> Result<FileTextDto, String> {
    let path = resolve_inside(cwd, rel)?;
    let mut bytes = Vec::new();
    let truncated = read_text_prefix(&path, MAX_FILE_BYTES, false, &mut bytes)
        .map_err(|e| format!("无法读取文件：{e}"))?;
    let text = truncated.and_then(|_| preview_text(&bytes));
    Ok(FileTextDto {
        rel_path: rel.to_string(),
        truncated: text.is_some() && truncated.unwrap_or(false),
        binary: text.is_none(),
        text: text.unwrap_or_default().into_owned(),
    })
}

/// 图片预览上限：base64 后随 IPC 进 WebView，8MB 原图 ≈ 11MB 字符串，再大就该用外部应用看了。
const IMAGE_PREVIEW_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// 只在桌面用户点对话链接时检查。复用文件页的目录边界、读取上限和图片格式，不把文件内容传给对话页。
pub async fn can_preview_file(cwd: String, rel: String) -> bool {
    tauri::async_runtime::spawn_blocking(move || can_preview_file_blocking(&cwd, &rel))
        .await
        .unwrap_or(false)
}

fn can_preview_file_blocking(cwd: &str, rel: &str) -> bool {
    let Ok(path) = resolve_inside(cwd, rel) else { return false };
    let mut bytes = Vec::new();
    if let Some(mime) = image_mime(rel) {
        use std::io::Read;
        // 文件页按扩展名选择图片解码方式，文件头不匹配或图片过大时直接定位原文件。
        let Ok(meta) = path.metadata() else { return false };
        if !meta.is_file() || meta.len() > IMAGE_PREVIEW_MAX_BYTES {
            return false;
        }
        let Ok(file) = std::fs::File::open(&path) else { return false };
        if file.take(BINARY_SNIFF_BYTES as u64).read_to_end(&mut bytes).is_err() {
            return false;
        }
        return if mime == "image/svg+xml" {
            meowo_agent::images::sniff_image(&bytes) == Some("svg")
        } else {
            image::guess_format(&bytes).is_ok_and(|format| format.to_mime_type() == mime)
        };
    }

    matches!(read_text_prefix(&path, MAX_FILE_BYTES, false, &mut bytes), Ok(Some(_)))
        && preview_text(&bytes).is_some()
}

/// 「文件」页签的图片预览：按扩展名识别格式，读盘转 data URL（CSP 已放行 img-src data:；
/// 不走 asset 协议——其 scope 只覆盖图片缓存目录，项目文件不该为预览开全盘白名单）。
pub async fn read_image_preview(cwd: String, rel: String) -> Result<ImagePreviewDto, String> {
    tauri::async_runtime::spawn_blocking(move || read_image_preview_blocking(&cwd, &rel))
        .await
        .map_err(|e| e.to_string())?
}

fn read_image_preview_blocking(cwd: &str, rel: &str) -> Result<ImagePreviewDto, String> {
    use base64::Engine as _;
    let path = resolve_inside(cwd, rel)?;
    if !path.is_file() {
        return Err("不是文件".into());
    }
    let mime = image_mime(rel).ok_or_else(|| "不是支持的图片格式".to_string())?;
    let size = path.metadata().map_err(|e| e.to_string())?.len();
    if size > IMAGE_PREVIEW_MAX_BYTES {
        return Ok(ImagePreviewDto { data_url: None, too_large: true });
    }
    use std::io::Read;
    let mut bytes = Vec::with_capacity(size as usize);
    std::fs::File::open(&path)
        .and_then(|file| file.take(IMAGE_PREVIEW_MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("无法读取文件：{e}"))?;
    if bytes.len() as u64 > IMAGE_PREVIEW_MAX_BYTES {
        return Ok(ImagePreviewDto { data_url: None, too_large: true });
    }
    // SVG 不把原文交给页面：浏览器渲染会加载 CSS 里的 data: 位图（做空第四轮），改给后端栅格化的 PNG
    // （meowo_agent::images::render_svg，不加载任何位图与外部资源）。
    let (mime, bytes) = if mime == "image/svg+xml" {
        let png = meowo_agent::images::render_svg(&bytes).map_err(|e| e.message)?;
        ("image/png", png)
    } else {
        (mime, bytes)
    };
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    Ok(ImagePreviewDto { data_url: Some(format!("data:{mime};base64,{encoded}")), too_large: false })
}

/// 扩展名 → 预览 MIME。SVG 预览前先栅格化成 PNG（见 read_image_preview_blocking）。
fn image_mime(rel: &str) -> Option<&'static str> {
    let name = rel.rsplit('/').next()?;
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        _ => return None,
    })
}

#[cfg(test)]
mod editor_tests;
mod chat_link;
pub use chat_link::open_chat_file;
#[cfg(test)]
use chat_link::open_chat_file_blocking;
mod entry;
mod editor;
pub use editor::{open_workspace_text, read_workspace_page, save_workspace_pages};
pub use entry::{save_workspace_text, workspace_entry};
#[cfg(windows)]
pub mod confined;
mod search;
pub use search::{file_mention_candidates, search_project_files};
#[cfg(test)]
use search::{build_preview, file_mention_candidates_blocking, search_project_files_blocking,
             MENTION_MAX, SEARCH_MAX_HITS, SEARCH_MAX_HITS_PER_FILE};

/// 已知编辑器探测表（非 Windows 用）：id → 菜单展示名。Windows 走 openwith.rs 的
/// 系统「打开方式」枚举（带图标），不用这份硬编码表；「系统默认应用」不在此表，
/// 前端恒有该项（open_path_with 的 opener="default"）。
#[cfg(not(target_os = "windows"))]
const EDITOR_DEFS: [(&str, &str); 2] = [("vscode", "Visual Studio Code"), ("cursor", "Cursor")];

/// 列出能打开 cwd 下 rel 文件的应用（文件面板「打开」按钮/菜单用）。
/// Windows：系统关联的推荐清单（含图标）；其余平台：探测表命中的编辑器。目录返回空。
pub async fn list_file_openers(
    cwd: String,
    rel: String,
) -> Result<Vec<FileOpenerDto>, String> {
    // 注册表枚举/图标提取/存在性探测都是 IO（杀软/网络盘可拖慢），照纪律离开主线程。
    tauri::async_runtime::spawn_blocking(move || list_file_openers_blocking(&cwd, &rel))
        .await
        .map_err(|e| e.to_string())?
}

fn list_file_openers_blocking(cwd: &str, rel: &str) -> Result<Vec<FileOpenerDto>, String> {
    let target = resolve_inside(cwd, rel)?;
    if target.is_dir() {
        return Ok(Vec::new());
    }
    #[cfg(target_os = "windows")]
    {
        Ok(crate::openwith::list_for_path(&target))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = &target;
        Ok(EDITOR_DEFS
            .iter()
            .filter(|(id, _)| editor_launcher(id).is_some())
            .map(|(id, name)| FileOpenerDto {
                id: (*id).to_string(),
                name: (*name).to_string(),
                icon: None,
            })
            .collect())
    }
}

/// 定位编辑器的启动载体（非 Windows）：macOS 是 /Applications 下的 .app
/// （用 `open -a` 启动），其余平台查 PATH。返回 None = 未安装。
#[cfg(target_os = "macos")]
fn editor_launcher(id: &str) -> Option<PathBuf> {
    let app = match id {
        "vscode" => "/Applications/Visual Studio Code.app",
        "cursor" => "/Applications/Cursor.app",
        _ => return None,
    };
    let path = PathBuf::from(app);
    path.is_dir().then_some(path)
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn editor_launcher(id: &str) -> Option<PathBuf> {
    let exe = match id {
        "vscode" => "code",
        "cursor" => "cursor",
        _ => return None,
    };
    let path_var = std::env::var_os("PATH")?;
    std::env::split_paths(&path_var).map(|dir| dir.join(exe)).find(|p| p.is_file())
}

/// canonicalize 在 Windows 返回 `\\?\` 扩展前缀路径，explorer/Shell 解析器与多数
/// 应用不认——转成常规展示形态（openwith.rs 的 SHCreateItemFromParsingName 也用）。
#[cfg(target_os = "windows")]
pub fn display_path(path: &Path) -> String {
    let s = path.to_string_lossy().into_owned();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s
    }
}

/// fire-and-forget 拉起外部命令并立即返回：只报告「是否拉起成功」，不关心退出码。
/// spawn 失败照常报错；拉起成功后 Child 不能随手 drop——Unix 上不 wait 的子进程退出后
/// 会成 <defunct> 僵尸，挂在常驻托盘的本进程名下越攒越多（教训见 settings.rs
/// spawn_browser 的注释）。故把 wait 挪到后台线程：等待不再挡调用线程，阻塞无害。
/// Windows 无僵尸问题，但统一走一条路径，免得每个调用点各写一份分平台分支。
// 生产调用点全在 macOS/Linux 分支里（Windows 的 explorer 无僵尸问题，维持原样）——
// Windows 构建下只有测试用到它。
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub fn spawn_detached(command: &mut std::process::Command) -> Result<(), String> {
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// 用指定方式打开 cwd 内的文件/目录：opener 为 "default"（系统默认关联/文件管理器）
/// 或 EDITOR_DEFS 里的编辑器 id。路径经 resolve_inside 校验；不经 shell、目标作为
/// 独立 argv 传入，无注入面。spawn 后不等退出（打开动作 fire-and-forget，同 open_project_dir）。
pub async fn open_path_with(cwd: String, rel: String, opener: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || open_path_with_blocking(&cwd, &rel, &opener))
        .await
        .map_err(|e| e.to_string())?
}

/// 用系统默认关联打开目标（explorer / open / xdg-open）。open_path_with 的 "default"
/// 分支与 install.rs 的「打开安装日志」共用。spawn 后不等退出（fire-and-forget）。
pub fn open_with_default_app(target: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        // explorer 对正斜杠路径会打开默认目录而非目标（同 open_project_dir 的教训）。
        std::process::Command::new("explorer")
            .arg(display_path(target))
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        spawn_detached(std::process::Command::new("open").arg(target))?;
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        // Linux 同属 Unix：xdg-open 也要 wait 回收，见 spawn_detached。
        spawn_detached(std::process::Command::new("xdg-open").arg(target))?;
    }
    Ok(())
}

fn open_path_with_blocking(cwd: &str, rel: &str, opener: &str) -> Result<(), String> {
    let target = resolve_inside(cwd, rel)?;
    if opener == "default" {
        return open_with_default_app(&target);
    }
    // Windows：opener 是系统「打开方式」处理器的标识，交回 openwith 在系统清单里
    // 挑选并 Invoke（UWP 等非 exe 形态也能正确拉起）；其余平台仍走编辑器探测表。
    #[cfg(target_os = "windows")]
    {
        crate::openwith::invoke(&target, opener)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let launcher = editor_launcher(opener).ok_or_else(|| "未检测到该编辑器".to_string())?;
        #[cfg(target_os = "macos")]
        {
            spawn_detached(
                std::process::Command::new("open")
                    .arg("-a")
                    .arg(&launcher)
                    .arg(&target),
            )?;
        }
        #[cfg(not(target_os = "macos"))]
        {
            spawn_detached(std::process::Command::new(&launcher).arg(&target))?;
        }
        Ok(())
    }
}

/// 把文本存成文件（对话窗「导出会话」：前端用系统保存框选好路径，内容是导出的 Markdown）。
/// 只认 .md / .txt：路径来自保存框，但这仍是一个「往任意路径写字」的口子，扩展名收窄后
/// 写不成可执行文件或配置文件。宿主执行类，远程禁用（remote.rs 的禁止清单）。
pub async fn export_text_file(path: String, text: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || export_text_blocking(&path, &text))
        .await
        .map_err(|e| e.to_string())?
}

fn export_text_blocking(path: &str, text: &str) -> Result<(), String> {
    let target = Path::new(path.trim());
    let allowed = target
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("txt"));
    if !allowed {
        return Err("export/bad_extension".into());
    }
    std::fs::write(target, text).map_err(|e| format!("export/write_failed：{e}"))
}

/// 在系统文件管理器里定位（选中）cwd 内的文件/目录。
pub async fn reveal_path_in_file_manager(cwd: String, rel: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || reveal_path_blocking(&cwd, &rel))
        .await
        .map_err(|e| e.to_string())?
}

/// 在系统文件管理器里定位终端里 Ctrl+点击、或对话里点击的路径。与上面那个不同，不限制在 cwd 内：路径是
/// 用户自己终端里打印出来的（编译产物、日志、别的项目），实拍点安装包路径报「路径超出工作
/// 目录」（2026-11-06）。只让文件管理器选中它，不打开也不运行，所以放开包含校验；仍要求
/// 路径存在。相对路径按会话 cwd 解析。手机端不桥接（remote.rs 的禁用名单）。
pub async fn reveal_terminal_path(cwd: String, path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let target = resolve_terminal_path(&cwd, &path)?;
        reveal_target(&target)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 对话正文里提到的路径哪些真的存在（一次问一批）：只有存在的才画成可点的链接，不存在的留作普通代码，
/// 免得点了才在句子中间冒出「路径不存在」（2026-12-04 用户实拍：`work-log/performance/2026-11.md` 相对的不是
/// 会话目录）。解析与 reveal_terminal_path 同一套；只答存在与否，不返回解析后的路径。手机端不桥接。
pub async fn terminal_paths_exist(cwd: String, paths: Vec<String>) -> Vec<bool> {
    tauri::async_runtime::spawn_blocking(move || {
        paths
            .iter()
            .take(256)
            .map(|path| resolve_terminal_path(&cwd, path).is_ok())
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// 终端里点到的路径：绝对路径照用，相对路径接在 cwd 后面；`..`/`.` 按字面折叠，不跟随链接
/// （与 reveal_path_blocking 的字面判断同理：选中的是链接本身）。目标不存在就报「路径不存在」。
fn resolve_terminal_path(cwd: &str, path: &str) -> Result<PathBuf, String> {
    use std::path::Component;
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    let expanded = expand_terminal_path(path.trim(), home.as_deref());
    let raw = expanded.as_path();
    let joined = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        let dir = cwd.trim();
        if dir.is_empty() {
            return Err("目录不存在".into());
        }
        Path::new(dir).join(raw)
    };
    let mut out = PathBuf::new();
    for comp in joined.components() {
        match comp {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    if std::fs::symlink_metadata(&out).is_err() {
        return Err("路径不存在".into());
    }
    Ok(out)
}

/// 终端里打印的路径有两种写法 Path 不认，原样拼到 cwd 后面必然「路径不存在」：
/// - `~`、`~/…`、`~\…`：前端 scanLineForFilePaths 把它当锚定路径收进命中（claude 常打印
///   `~/.claude/settings.json`），不展开就成了 `<cwd>/~/.claude/…`；
/// - Windows 上 Git Bash / MSYS 风格的 `/c/Users/…`：没有盘符不算绝对路径，join 后变成
///   `C:\c\Users\…`。单字母首段按盘符改写成 `C:\Users\…`。
///
/// `~user` 不展开（Windows 上没有对应语义），照旧按相对路径走。
fn expand_terminal_path(path: &str, home: Option<&Path>) -> PathBuf {
    if let Some(home) = home {
        if path == "~" {
            return home.to_path_buf();
        }
        if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
            return home.join(rest);
        }
    }
    #[cfg(windows)]
    {
        let bytes = path.as_bytes();
        if bytes.len() >= 2
            && bytes[0] == b'/'
            && bytes[1].is_ascii_alphabetic()
            && (bytes.len() == 2 || bytes[2] == b'/')
        {
            let drive = (bytes[1] as char).to_ascii_uppercase();
            let rest = path.get(3..).unwrap_or("").replace('/', "\\");
            return PathBuf::from(format!("{drive}:\\{rest}"));
        }
    }
    PathBuf::from(path)
}

fn reveal_path_blocking(cwd: &str, rel: &str) -> Result<(), String> {
    let target = match resolve_inside(cwd, rel) {
        Ok(target) => target,
        // 目录里的联接/符号链接指向外部时，按真实路径判就是越界。实拍：lark 的技能装在
        // ~/.agents/skills，~/.claude/skills 下只放目录联接，设置「扩展」页点「在文件夹中
        // 显示」全报「路径超出工作目录」。定位只是让文件管理器选中一项，选中的是目录里
        // 那个联接本身，不跟随过去，也就不暴露外部内容；所以退一步按字面路径判包含。
        // 读文件/列目录（list_dir_entries / read_file_text）仍走严格校验，不受影响。
        Err(e) if e == "路径超出工作目录" => resolve_inside_lexically(cwd, rel).ok_or(e)?,
        Err(e) => return Err(e),
    };
    reveal_target(&target)
}

pub fn reveal_target(target: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        // `/select,路径` 是单个 argv：explorer 语法如此，含空格也无需引号
        // （CreateProcess 的 argv 不会被二次拆分）。
        std::process::Command::new("explorer")
            .arg(format!("/select,{}", display_path(target)))
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        spawn_detached(std::process::Command::new("open").arg("-R").arg(target))?;
        Ok(())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        // Linux 文件管理器无统一「选中」协议：退而求其次打开父目录。
        let parent = target.parent().unwrap_or(target);
        spawn_detached(std::process::Command::new("xdg-open").arg(parent))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// 做空第四轮：页面不再直接显示任何 SVG。「文件」页签预览项目里的 .svg 也给栅格化的 PNG
    /// （CSS 里的 data: 位图不加载），不再把 SVG 原文做成 data:image/svg+xml。
    #[test]
    fn svg_preview_is_rasterized_png() {
        let dir = TempDir::new();
        std::fs::write(
            dir.0.join("bg.svg"),
            include_bytes!("../../meowo-agent/tests/fixtures/svg/cssbg.svg"),
        )
        .unwrap();
        let preview = read_image_preview_blocking(&dir.0.to_string_lossy(), "bg.svg").unwrap();
        let url = preview.data_url.unwrap();
        assert!(url.starts_with("data:image/png;base64,"), "{}", &url[..40.min(url.len())]);
        std::fs::write(dir.0.join("broken.svg"), "<svg xmlns='http://www.w3.org/2000/svg'><oops").unwrap();
        assert!(read_image_preview_blocking(&dir.0.to_string_lossy(), "broken.svg").is_err());
    }

    #[test]
    fn 导出只写_md_与_txt() {
        let dir = TempDir::new();
        let md = dir.0.join("对话.md");
        export_text_blocking(&md.to_string_lossy(), "# 标题\n").unwrap();
        assert_eq!(std::fs::read_to_string(&md).unwrap(), "# 标题\n");
        let exe = dir.0.join("evil.exe");
        assert_eq!(
            export_text_blocking(&exe.to_string_lossy(), "x").unwrap_err(),
            "export/bad_extension"
        );
        assert!(!exe.exists());
    }

    /// 每个用例一个独立临时目录，落盘结构后返回路径；Drop 时自动清掉。
    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "meowo-fsutil-test-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &str {
            self.0.to_str().unwrap()
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn spawn_detached_reports_spawn_failure_and_reaps_success() {
        // 不存在的可执行文件：spawn 本身失败必须报错（调用方据此提示用户）。
        assert!(spawn_detached(&mut std::process::Command::new(
            "meowo-definitely-not-a-real-binary-9f8d7c"
        ))
        .is_err());
        // 能拉起的命令立即返回 Ok，退出回收在后台线程完成。
        #[cfg(target_os = "windows")]
        let mut noop = {
            let mut cmd = std::process::Command::new("cmd");
            cmd.args(["/c", "exit 0"]);
            cmd
        };
        #[cfg(not(target_os = "windows"))]
        let mut noop = std::process::Command::new("true");
        assert!(spawn_detached(&mut noop).is_ok());
    }

    #[test]
    fn chat_link_opens_documents_or_returns_the_original_file_for_meowo() {
        let dir = TempDir::new();
        std::fs::create_dir(dir.0.join("repo")).unwrap();
        let repo = dir.0.join("repo");
        let cwd = repo.to_str().unwrap();
        for name in ["截图 1.PNG", "report.pdf", "表格.xlsx", "movie.mp4"] {
            let file = dir.0.join(name);
            std::fs::write(&file, b"test").unwrap();
            let link = format!("../{name}");
            let opened = open_chat_file_blocking(cwd, &link, true, |_| true).unwrap();
            assert_eq!(opened, None, "{name}");
            let failed = open_chat_file_blocking(cwd, &link, true, |_| false).unwrap();
            assert_eq!(failed.as_deref(), file.to_str());
            let explicit = open_chat_file_blocking(cwd, &link, false, |_| panic!()).unwrap();
            assert_eq!(explicit, failed);
        }
        for name in ["setup.exe", "notes.png.cmd", "run.js", "test.ps1", "fake.pdf.lnk", "a.url", "main.ts", "raw"] {
            let file = repo.join(name);
            std::fs::write(&file, b"test").unwrap();
            let local = open_chat_file_blocking(cwd, name, true, |_| panic!("{name}")).unwrap();
            assert_eq!(local.as_deref(), file.to_str());
        }
        std::fs::create_dir(repo.join("folder.jpg")).unwrap();
        assert!(open_chat_file_blocking(cwd, "folder.jpg", true, |_| panic!()).unwrap().is_some());
        assert!(open_chat_file_blocking(cwd, "missing.png", true, |_| panic!()).is_err());
    }

    #[test]
    fn chat_preview_uses_content_for_text_and_unknown_files() {
        let tmp = TempDir::new();
        let check = |name: &str, data: &[u8], expected: bool| {
            std::fs::write(tmp.0.join(name), data).unwrap();
            assert_eq!(can_preview_file_blocking(tmp.path(), name), expected, "{name}");
            // 手机直接读文件，和桌面预检应给出相同结果，不能把压缩流或 PDF 源码传给文本预览。
            let file = read_file_text_blocking(tmp.path(), name).unwrap();
            assert_eq!(!file.binary, expected, "{name}");
            if !expected { assert!(file.text.is_empty()); }
        };
        check("README", "使用说明\n".as_bytes(), true);
        check("config.newformat", b"enabled=true\n", true);
        check("empty", b"", true);
        check("gbk.txt", &[0xd6, 0xd0, 0xce, 0xc4], true);
        check("blob", b"some\0payload", false);
        check("binary.txt", b"\x01\x02\x03\x04\x05", false);
        check("other", b"%PDF-1.6\n1 0 obj\n", false);
        check("report.docx", b"PK\x03\x04\x14\0", false);
        check("recording.mp4", b"\0\0\0\x20ftypisom", false);
        check("photo.png", b"MZ\0\0", false);
        check("renamed.md", b"\xff\xff\xff\xff", false);
        let mut late_binary = vec![b'a'; BINARY_SNIFF_BYTES + 2];
        late_binary.push(0);
        check("late.cs", &late_binary, false);
        assert!(!can_preview_file_blocking(tmp.path(), "."));
        assert!(!can_preview_file_blocking(tmp.path(), "missing"));
        std::fs::create_dir(tmp.0.join("child")).unwrap();
        assert!(!can_preview_file_blocking(tmp.0.join("child").to_str().unwrap(), "../README"));
    }

    #[test]
    fn chat_preview_respects_image_format_and_size() {
        let tmp = TempDir::new();
        let png = tmp.0.join("test.PNG");
        image::RgbaImage::new(1, 1).save(&png).unwrap();
        assert!(can_preview_file_blocking(tmp.path(), "test.PNG"));
        std::fs::copy(&png, tmp.0.join("test.jpg")).unwrap();
        assert!(!can_preview_file_blocking(tmp.path(), "test.jpg"));
        std::fs::File::options().write(true).open(png).unwrap().set_len(IMAGE_PREVIEW_MAX_BYTES + 1).unwrap();
        assert!(!can_preview_file_blocking(tmp.path(), "test.PNG"));
        std::fs::write(tmp.0.join("icon.svg"), br#"<svg xmlns="http://www.w3.org/2000/svg"/>"#).unwrap();
        assert!(can_preview_file_blocking(tmp.path(), "icon.svg"));
        std::fs::write(tmp.0.join("icon.svg"), b"<html>Not found</html>").unwrap();
        assert!(!can_preview_file_blocking(tmp.path(), "icon.svg"));
    }

    #[test]
    fn resolve_inside_rejects_parent_escape() {
        let tmp = TempDir::new();
        std::fs::create_dir_all(Path::new(tmp.path()).join("sub")).unwrap();
        assert!(resolve_inside(tmp.path(), "sub").is_ok());
        assert!(resolve_inside(tmp.path(), "").is_ok());
        assert!(resolve_inside(tmp.path(), "..").is_err());
        assert!(resolve_inside(tmp.path(), "../..").is_err());
        assert!(resolve_inside(tmp.path(), "sub/../..").is_err());
        assert!(resolve_inside(tmp.path(), "不存在").is_err());
    }

    /// `@` 补全候选：浏览与按名搜索都只回路径，内容命中不算；`..` 出不了工作目录。
    #[test]
    fn file_mention_candidates_returns_names_only_and_stays_inside() {
        let tmp = TempDir::new();
        let root = Path::new(tmp.path());
        std::fs::create_dir_all(root.join("src/main")).unwrap();
        std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}").unwrap();
        std::fs::write(root.join("src/lib.rs"), "// main 只在内容里").unwrap();
        std::fs::write(root.join("node_modules/pkg/main.js"), "").unwrap();
        std::fs::write(root.join("my notes.md"), "").unwrap();
        let cwd = root.to_str().unwrap();

        // 浏览：目录在前带 `/`，末段按前缀过滤，含空白的剔除。
        assert_eq!(
            file_mention_candidates_blocking(cwd, "").unwrap(),
            vec!["node_modules/".to_string(), "src/".to_string()]
        );
        assert_eq!(
            file_mention_candidates_blocking(cwd, "src/ma").unwrap(),
            vec!["src/main/".to_string(), "src/main.rs".to_string()]
        );
        // 按名搜索：lib.rs 的内容里有 main，但不算命中；依赖目录不进。
        assert_eq!(
            file_mention_candidates_blocking(cwd, "main").unwrap(),
            vec!["src/main.rs".to_string()]
        );
        // 越界被拦。
        assert!(file_mention_candidates_blocking(cwd, "../").is_err());
    }

    /// 终端里点到的路径：cwd 外的绝对路径也认（实拍：点编译产物路径报越界），相对路径按 cwd
    /// 解析、`..` 可以走出 cwd；不存在的照样报「路径不存在」。
    #[test]
    fn resolve_terminal_path_allows_outside_cwd() {
        let cwd = TempDir::new();
        let other = TempDir::new();
        std::fs::write(other.0.join("setup.exe"), "x").unwrap();
        std::fs::create_dir_all(cwd.0.join("src")).unwrap();
        let cwd_s = cwd.path();
        let abs = other.0.join("setup.exe");
        assert_eq!(resolve_terminal_path(cwd_s, abs.to_str().unwrap()).unwrap(), abs);
        assert_eq!(resolve_terminal_path(cwd_s, "src").unwrap(), cwd.0.join("src"));
        let up = format!("../{}/setup.exe", other.0.file_name().unwrap().to_str().unwrap());
        assert_eq!(resolve_terminal_path(cwd_s, &up).unwrap(), abs);
        assert_eq!(resolve_terminal_path(cwd_s, "不存在.txt").unwrap_err(), "路径不存在");
        assert_eq!(resolve_terminal_path("", "src").unwrap_err(), "目录不存在");
    }

    /// `~` 展开成主目录（前端把 `~/…` 当锚定路径可点，后端不展开就拼成 `<cwd>/~/…`）；
    /// `~user` 不展开。
    #[test]
    fn expand_terminal_path_expands_home() {
        let home = Path::new("/h/me");
        assert_eq!(expand_terminal_path("~", Some(home)), home.to_path_buf());
        assert_eq!(
            expand_terminal_path("~/.claude/settings.json", Some(home)),
            home.join(".claude/settings.json")
        );
        assert_eq!(expand_terminal_path("~\\.claude", Some(home)), home.join(".claude"));
        assert_eq!(expand_terminal_path("~bob/x", Some(home)), PathBuf::from("~bob/x"));
        assert_eq!(expand_terminal_path("~/x", None), PathBuf::from("~/x"));
        assert_eq!(expand_terminal_path("src/a.ts", Some(home)), PathBuf::from("src/a.ts"));
    }

    /// Git Bash 风格 `/c/Users/…` 在 Windows 上按盘符改写，不再被拼成 `C:\c\Users\…`。
    #[cfg(windows)]
    #[test]
    fn expand_terminal_path_converts_msys_drive() {
        assert_eq!(
            expand_terminal_path("/c/Users/me/a.txt", None),
            PathBuf::from("C:\\Users\\me\\a.txt")
        );
        assert_eq!(expand_terminal_path("/d", None), PathBuf::from("D:\\"));
        assert_eq!(expand_terminal_path("/d/", None), PathBuf::from("D:\\"));
        // 多字母首段不是盘符，照旧。
        assert_eq!(expand_terminal_path("/cd/x", None), PathBuf::from("/cd/x"));
        // 端到端：真实存在的目录写成 MSYS 形式，经 resolve 能找到，不被拼到 cwd 下。
        let dir = TempDir::new();
        let p = dir.0.to_str().unwrap().replace('\\', "/");
        let (drive, rest) = p.split_once(':').unwrap();
        let msys = format!("/{}{}", drive.to_ascii_lowercase(), rest);
        let cwd = TempDir::new();
        assert_eq!(resolve_terminal_path(cwd.path(), &msys).unwrap(), dir.0);
    }

    /// 字面包含判断：目录里指向外部的链接本身算在内（定位只选中链接），`..` 越界与不存在仍拒。
    #[test]
    fn resolve_inside_lexically_keeps_links_but_rejects_escape() {
        let tmp = TempDir::new();
        let root = Path::new(tmp.path());
        std::fs::create_dir_all(root.join("skills/own")).unwrap();
        let outside = TempDir::new();
        let link = root.join("skills").join("linked");
        // Windows 建目录符号链接要权限，用联接（与实拍的 lark 技能同形）；其余平台用符号链接。
        #[cfg(windows)]
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(outside.path())
            .output()
            .is_ok_and(|o| o.status.success());
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(outside.path(), &link).is_ok();
        assert!(made, "建链接失败");

        let skills = root.join("skills");
        let skills = skills.to_str().unwrap();
        // 严格校验跟随链接，判越界；字面判断认它在内，返回的是链接本身的路径。
        assert_eq!(
            resolve_inside(skills, "linked").unwrap_err(),
            "路径超出工作目录"
        );
        assert_eq!(
            resolve_inside_lexically(skills, "linked"),
            Some(Path::new(skills).join("linked"))
        );
        assert!(resolve_inside_lexically(skills, "own").is_some());
        assert!(resolve_inside_lexically(skills, "..").is_none());
        assert!(resolve_inside_lexically(skills, "linked/../../..").is_none());
        assert!(resolve_inside_lexically(skills, "不存在").is_none());
        assert!(resolve_inside_lexically(skills, outside.path()).is_none());
    }

    #[test]
    fn editor_growth_can_cross_preview_limit() {
        let tmp = TempDir::new();
        let path = Path::new(tmp.path()).join("grow.txt");
        std::fs::write(&path, "start").unwrap();
        let large = "中".repeat(MAX_FILE_BYTES);
        entry::save(tmp.path(), "grow.txt", "start", &large).unwrap();
        let preview = read_file_text_blocking(tmp.path(), "grow.txt").unwrap();
        assert!(preview.truncated);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), large);
        assert!(entry::save(tmp.path(), "grow.txt", &preview.text, "oops").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), large);
    }

    #[test]
    fn workspace_save_detects_conflicts_and_preserves_encoding() {
        let tmp = TempDir::new();
        let path = Path::new(tmp.path()).join("note.txt");
        let save = |original, text| entry::save(tmp.path(), "note.txt", original, text);
        std::fs::write(&path, "before\r\n").unwrap();
        assert_eq!(save("wrong", "replacement").unwrap_err(), "files/changed");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "before\r\n");
        assert_eq!(save("before\r\n", "after\n").unwrap(), "after\r\n");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "after\r\n");
        std::fs::write(&path, b"\xd6\xd0\xce\xc4").unwrap();
        assert_eq!(save("中文", "中文!").unwrap(), "中文!");
        assert_eq!(std::fs::read(&path).unwrap(), b"\xd6\xd0\xce\xc4!");
        assert!(save("中文!", "中文𝄞").is_err());
        std::fs::write(&path, b"\0x").unwrap();
        assert!(save("", "oops").is_err());
    }

    #[test]
    fn workspace_save_rejects_binary_bytes_past_preview_sniff() {
        let tmp = TempDir::new();
        let path = Path::new(tmp.path()).join("binary-tail.txt");
        let content = "a".repeat(BINARY_SNIFF_BYTES) + "\0";
        std::fs::write(&path, &content).unwrap();
        assert_eq!(entry::save(tmp.path(), "binary-tail.txt", &content, "new").unwrap_err(), "files/not_editable");
        assert_eq!(std::fs::read_to_string(path).unwrap(), content);
    }

    #[test]
    fn workspace_mutation_no_overwrite_or_escape() {
        let tmp = TempDir::new();
        let root = Path::new(tmp.path());
        let apply = |action, rel, name| entry::apply(tmp.path(), action, rel, name, |_| panic!("不能回收"));
        apply("folder", "", "src").unwrap();
        apply("file", "src", "甲.txt").unwrap();
        std::fs::write(root.join("src/甲.txt"), "keep").unwrap();
        assert_eq!(apply("file", "src", "甲.txt").unwrap_err(), "files/exists");
        apply("file", "src", "second").unwrap();
        assert_eq!(apply("rename", "src/second", "甲.txt").unwrap_err(), "files/exists");
        assert_eq!(std::fs::read_to_string(root.join("src/甲.txt")).unwrap(), "keep");
        apply("rename", "src/甲.txt", "丙.txt").unwrap();
        assert!(root.join("src/丙.txt").is_file());
        for name in ["", ".", "..", ".Git", "../outside", "a/b", r"..\outside", "x:stream", "NUL.txt", "x."] {
            assert!(apply("file", "", name).is_err(), "{name}");
        }
        for rel in ["", "../a", ".git", "src/..", "/src", "src//second"] {
            assert!(apply("trash", rel, "").is_err(), "{rel}");
        }
        entry::apply(tmp.path(), "trash", "src/丙.txt", "", |items| {
            assert_eq!(items.len(), 1);
            assert!(items[0].ends_with("src/丙.txt"));
            Ok(())
        }).unwrap();
    }

    #[test]
    fn list_dir_entries_skips_git_and_sorts_dirs_first() {
        let tmp = TempDir::new();
        let root = Path::new(tmp.path());
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("beta")).unwrap();
        std::fs::create_dir_all(root.join("alpha")).unwrap();
        std::fs::write(root.join("zebra.txt"), "z").unwrap();
        std::fs::write(root.join("apple.txt"), "a").unwrap();
        let entries = list_dir_entries_blocking(tmp.path(), "").unwrap();
        let got: Vec<(&str, &str, bool)> = entries
            .iter()
            .map(|e| (e.name.as_str(), e.rel_path.as_str(), e.is_dir))
            .collect();
        assert_eq!(
            got,
            vec![
                ("alpha", "alpha", true),
                ("beta", "beta", true),
                ("apple.txt", "apple.txt", false),
                ("zebra.txt", "zebra.txt", false),
            ]
        );
    }

    #[test]
    fn list_dir_entries_builds_nested_rel_paths() {
        let tmp = TempDir::new();
        let root = Path::new(tmp.path());
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}").unwrap();
        let entries = list_dir_entries_blocking(tmp.path(), "src").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].rel_path, "src/main.rs");
        assert!(!entries[0].is_dir);
    }

    #[test]
    #[ignore]
    fn bench_workspace_search() {
        let tmp = TempDir::new();
        let root = Path::new(tmp.path());
        let text = "let foo = 1234567890; // abcdefghijklmnopqrstuvwxyz\n".repeat(240);
        for i in 0..800 {
            std::fs::write(root.join(format!("f{i:04}.txt")), &text).unwrap();
        }
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let files = search_project_files_blocking(tmp.path(), "f079").unwrap().files;
            let full = t.elapsed();
            let t = std::time::Instant::now();
            let names = file_mention_candidates_blocking(tmp.path(), "f079").unwrap();
            eprintln!("full={full:?} names={:?} results={} names={}", t.elapsed(), files.len(), names.len());
        }
    }

    #[test]
    fn search_path_fragments_and_gbk_match_file_viewer() {
        let tmp = TempDir::new();
        let root = Path::new(tmp.path());
        std::fs::create_dir(root.join("src")).unwrap();
        std::fs::write(root.join("src/info.txt"), b"first\n\xd6\xd0\xce\xc4\n").unwrap();
        let matches = |q| search_project_files_blocking(tmp.path(), q).unwrap().files;
        let hits = matches("中文");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].lines[0].line, 2);
        assert_eq!(hits[0].lines[0].preview, "中文");
        for q in ["src/info", r"SRC\Info"] {
            assert!(matches(q).iter().any(|f| f.name_match && f.rel_path == "src/info.txt"));
        }
    }

    #[test]
    fn search_keeps_name_matches_after_content_limit() {
        let tmp = TempDir::new();
        let root = Path::new(tmp.path());
        for i in 0..60 {
            std::fs::write(root.join(format!("file{i}")), "needle\n".repeat(5)).unwrap();
        }
        std::fs::write(root.join("z-needle.txt"), "needle").unwrap();
        let results = search_project_files_blocking(tmp.path(), "needle").unwrap();
        assert!(results.truncated);
        assert_eq!(results.files[0].rel_path, "z-needle.txt");
        assert!(results.files.len() <= SEARCH_MAX_HITS);
        assert!(results.files.iter().map(|f| f.lines.len()).sum::<usize>() <= SEARCH_MAX_HITS);
    }

    #[test]
    fn mention_hides_git_and_prefers_exact_file_even_after_eight_substrings() {
        let tmp = TempDir::new();
        let root = Path::new(tmp.path());
        std::fs::create_dir(root.join(".git")).unwrap();
        for i in 0..10 {
            std::fs::write(root.join(format!("{i}-main.rs")), "").unwrap();
        }
        std::fs::write(root.join("main.rs"), "").unwrap();
        let hits = file_mention_candidates_blocking(tmp.path(), "main.rs").unwrap();
        assert_eq!(hits.len(), MENTION_MAX);
        assert_eq!(hits[0], "main.rs");
        assert!(!file_mention_candidates_blocking(tmp.path(), "").unwrap().contains(&".git/".to_string()));
    }

    #[test]
    fn search_finds_names_and_content_grouped_by_file() {
        let tmp = TempDir::new();
        let root = Path::new(tmp.path());
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("alpha_dir")).unwrap();
        std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join("src/alpha.rs"), "fn main() {}\nlet alpha = 1;\n").unwrap();
        std::fs::write(root.join("src/other.rs"), "let alpha = 2;\n").unwrap();
        std::fs::write(root.join("node_modules/pkg/alpha.js"), "alpha").unwrap();
        std::fs::write(root.join(".git/alpha"), "alpha").unwrap();
        std::fs::write(root.join("b.bin"), b"\x00alpha").unwrap();
        // 大小写不敏感；.git/node_modules 整棵跳过；二进制内容不参与。
        // 名称+内容双命中合并为一个条目；名称命中排前（目录又在文件前）。
        let result = search_project_files_blocking(tmp.path(), "Alpha").unwrap();
        assert!(!result.truncated);
        let summary: Vec<(&str, bool, bool, usize, u32)> = result
            .files
            .iter()
            .map(|f| {
                (f.rel_path.as_str(), f.is_dir, f.name_match, f.lines.len(), f.total_line_matches)
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                ("alpha_dir", true, true, 0, 0),
                ("src/alpha.rs", false, true, 1, 1),
                ("src/other.rs", false, false, 1, 1),
            ]
        );
        assert_eq!(result.files[1].lines[0].line, 2);
        assert_eq!(result.files[1].lines[0].preview, "let alpha = 1;");
    }

    #[test]
    fn search_rejects_single_ascii_char_but_accepts_single_cjk() {
        let tmp = TempDir::new();
        let root = Path::new(tmp.path());
        std::fs::write(root.join("a.txt"), "你好世界").unwrap();
        assert!(search_project_files_blocking(tmp.path(), "a").unwrap().files.is_empty());
        let cjk = search_project_files_blocking(tmp.path(), "好").unwrap();
        assert_eq!(cjk.files.len(), 1);
        assert_eq!(cjk.files[0].lines[0].line, 1);
    }

    #[test]
    fn search_caps_shown_lines_but_counts_all_matches() {
        let tmp = TempDir::new();
        let root = Path::new(tmp.path());
        std::fs::write(root.join("log.txt"), "match\n".repeat(20)).unwrap();
        let result = search_project_files_blocking(tmp.path(), "match").unwrap();
        assert_eq!(result.files.len(), 1);
        assert_eq!(result.files[0].lines.len(), SEARCH_MAX_HITS_PER_FILE);
        assert_eq!(result.files[0].total_line_matches, 20);
    }

    #[test]
    fn search_preview_window_follows_the_match() {
        // 命中在长行右侧时窗口左移并带 … 前缀，保证预览里含命中词。
        let preview = build_preview(&format!("{}needle tail", "x".repeat(120)), "needle");
        assert!(preview.starts_with('…'));
        assert!(preview.contains("needle"));
        // 行首附近命中不动窗口。
        assert_eq!(build_preview("  let needle = 1;", "needle"), "let needle = 1;");
    }

    #[test]
    fn list_file_openers_empty_for_dirs() {
        let tmp = TempDir::new();
        assert!(list_file_openers_blocking(tmp.path(), "").unwrap().is_empty());
    }

    /// 三级解码口径：严格 UTF-8 → GBK → lossy；截断切半的多字节字符只丢尾巴。
    #[test]
    fn decode_text_bytes_handles_utf8_gbk_and_truncation() {
        assert_eq!(decode_text_bytes("你好".as_bytes()), "你好");
        // GBK 的「中文测试」解出正确中文，而不是整屏替换符。
        let gbk: &[u8] = &[0xD6, 0xD0, 0xCE, 0xC4, 0xB2, 0xE2, 0xCA, 0xD4];
        assert_eq!(decode_text_bytes(gbk), "中文测试");
        // UTF-8 截断在多字节字符中间：丢不完整尾巴，不得整体误判成 GBK。
        let utf8 = "中文".as_bytes();
        assert_eq!(decode_text_bytes(&utf8[..4]), "中");
        // GBK 截断在双字节字符中间：去尾重试，仍解出前面的中文。
        assert_eq!(decode_text_bytes(&gbk[..3]), "中");
        // 两种编码都解不动的字节：lossy 兜底，不 panic。
        assert!(!decode_text_bytes(&[0xFF, 0x81, 0x00]).is_empty());
    }

    #[test]
    fn read_file_text_decodes_gbk_files() {
        let tmp = TempDir::new();
        std::fs::write(
            Path::new(tmp.path()).join("gbk.txt"),
            [0xD6, 0xD0, 0xCE, 0xC4],
        )
        .unwrap();
        let text = read_file_text_blocking(tmp.path(), "gbk.txt").unwrap();
        assert_eq!(text.text, "中文");
        assert!(!text.binary);
    }

    #[test]
    fn read_file_text_reads_text_and_flags_binary() {
        let tmp = TempDir::new();
        let root = Path::new(tmp.path());
        std::fs::write(root.join("a.txt"), "你好，世界").unwrap();
        std::fs::write(root.join("b.bin"), b"\x00\x01\x02").unwrap();
        let text = read_file_text_blocking(tmp.path(), "a.txt").unwrap();
        assert_eq!(text.text, "你好，世界");
        assert!(!text.truncated);
        assert!(!text.binary);
        let bin = read_file_text_blocking(tmp.path(), "b.bin").unwrap();
        assert!(bin.binary);
        assert!(bin.text.is_empty());
        assert!(read_file_text_blocking(tmp.path(), "..").is_err());
    }
}
