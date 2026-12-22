use super::resolve_terminal_path;
use std::path::Path;

/// 仅桌面。默认应用接受了文件就返回 None，否则给文件页返回展开过 ~、..、MSYS 盘符的原路径。
/// 右键预览、定位和跳行只解析路径，不调用外部应用。
pub async fn open_chat_file(cwd: String, path: String, try_default: bool) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        open_chat_file_blocking(&cwd, &path, try_default, open_document)
    })
    .await
    .map_err(|e| e.to_string())?
}

pub(super) fn open_chat_file_blocking(
    cwd: &str, path: &str, try_default: bool, open: impl FnOnce(&Path) -> bool,
) -> Result<Option<String>, String> {
    let file = resolve_terminal_path(cwd, path)?;
    if try_default && is_document(&file) {
        // 链接文字来自 Agent。即使链接名是图片，也不能把它指向的程序或快捷方式交给系统运行。
        if let Ok(real) = dunce::canonicalize(&file) {
            if is_document(&real) && regular_file(&real) && open(&real) {
                return Ok(None);
            }
        }
    }
    Ok(Some(file.to_string_lossy().into_owned()))
}

fn regular_file(path: &Path) -> bool {
    let Ok(meta) = path.symlink_metadata() else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 != 0 {
            return false;
        }
    }
    meta.is_file()
}

fn is_document(path: &Path) -> bool {
    // 只自动打开本机文档和媒体。代码由文件页显示，避免 .ts 被当成视频、.js 被当成脚本。
    #[cfg(windows)]
    if !matches!(path.components().next(), Some(std::path::Component::Prefix(p))
        if matches!(p.kind(), std::path::Prefix::Disk(_)))
        || path.file_name().is_some_and(|name| name.to_string_lossy().contains(':'))
    {
        return false;
    }
    let Some(ext) = path.extension().and_then(|s| s.to_str()) else { return false };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "avif" | "heic" | "tif" | "tiff"
        | "pdf" | "txt" | "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp"
        | "mp3" | "wav" | "flac" | "ogg" | "m4a" | "mp4" | "mov" | "webm" | "mkv" | "avi"
        | "zip" | "7z" | "rar"
    )
}

#[cfg(windows)]
fn open_document(path: &Path) -> bool {
    crate::openwith::try_default(path)
}

#[cfg(not(windows))]
fn open_document(path: &Path) -> bool {
    let launcher = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    std::process::Command::new(launcher).arg(path).status().is_ok_and(|s| s.success())
}
