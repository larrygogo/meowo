//! 给模型用的只读文件访问，只看得到一个项目和它的 worktree。
//!
//! 不先解析路径再打开：两步之间路径能被换掉，解析一个指向网络共享的链接还会先向对方主机登录。
//! 这里从根目录的句柄开始，一级一级相对上一级打开，遇到链接（符号链接、junction、挂载点）就停。
//! 打开的始终是根目录下面的东西，与路径怎么写、中途被怎么替换无关。

use super::preview_text;
use std::fs::File;
use std::io::Read;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Component, Path, Prefix};
use std::time::{Duration, Instant};
use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    NtCreateFile, FILE_OPEN, FILE_OPEN_NO_RECALL, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
};
use windows_sys::Win32::Foundation::UNICODE_STRING;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

const OUTSIDE: &str = "路径不存在，或不在当前项目和它的 worktree 里";
const FAILED: &str = "无法读取";
/// 一次最多从文件里读这么多，再长的只看前面这部分。
const FILE_BYTES: u64 = 1024 * 1024;
const LIST_ENTRIES: usize = 2_000;
const SEARCH_BYTES: u64 = 512 * 1024;
const SEARCH_ENTRIES: usize = 20_000;
const SEARCH_TIME: Duration = Duration::from_secs(5);
const SEARCH_HITS: usize = 200;
const HITS_PER_FILE: usize = 5;
const PREVIEW: usize = 200;
/// 内容还在云端，一读就会触发下载。
const REMOTE_CONTENT: u32 = FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;

/// ntdef.h 里的值，名字不分大小写。
const OBJ_CASE_INSENSITIVE: u32 = 0x40;

type Names = Vec<String>;

/// 相对路径拆成一级一级的名字。冒号会打开备用数据流，`..` 会离开当前目录，都不接受。
fn names(path: &str) -> Option<Names> {
    let mut out = Names::new();
    for name in path.split(['/', '\\']).filter(|name| !name.is_empty() && *name != ".") {
        if name == ".." || name.contains([':', '\0']) {
            return None;
        }
        out.push(name.into());
    }
    Some(out)
}

/// 本机盘符开头的完整路径：盘符和后面的名字。网络路径、`\\?\`、设备路径和映射的网络盘都不认。
fn local(path: &str) -> Option<(String, Names)> {
    let path = path.trim().replace('/', "\\");
    let mut parts = Path::new(&path).components();
    let Some(Component::Prefix(prefix)) = parts.next() else { return None };
    let Prefix::Disk(letter) = prefix.kind() else { return None };
    if parts.next() != Some(Component::RootDir) {
        return None;
    }
    let drive = format!("{}:\\", char::from(letter).to_ascii_uppercase());
    let wide: Vec<u16> = drive.encode_utf16().chain([0]).collect();
    // SAFETY: wide 以 0 结尾，调用期间有效。
    let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
    // DRIVE_FIXED、DRIVE_REMOVABLE、DRIVE_RAMDISK。
    if !matches!(kind, 2 | 3 | 6) {
        return None;
    }
    Some((drive, names(&path[3..])?))
}

/// 用户选定的目录，按平常的方式打开。只给宿主自己知道的路径用。
fn trusted(path: &str) -> Result<File, String> {
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .map_err(|_| "目录不存在".into())
}

fn child(parent: &File, name: &str, access: u32) -> Option<File> {
    let wide: Vec<u16> = name.encode_utf16().collect();
    let bytes = u16::try_from(wide.len() * 2).ok()?;
    let object = UNICODE_STRING { Length: bytes, MaximumLength: bytes, Buffer: wide.as_ptr().cast_mut() };
    let attributes = OBJECT_ATTRIBUTES {
        Length: std::mem::size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.as_raw_handle(),
        ObjectName: &object,
        Attributes: OBJ_CASE_INSENSITIVE,
        SecurityDescriptor: std::ptr::null(),
        SecurityQualityOfService: std::ptr::null(),
    };
    let mut handle = std::ptr::null_mut();
    // SAFETY: 全零是 IO_STATUS_BLOCK 的合法初值。
    let mut status: IO_STATUS_BLOCK = unsafe { std::mem::zeroed() };
    // SAFETY: 各指针都指向本函数内仍然有效的数据，成功后句柄只交给 File 一份。
    let file = unsafe {
        let code = NtCreateFile(
            &mut handle, access | FILE_READ_ATTRIBUTES | SYNCHRONIZE, &attributes, &mut status, std::ptr::null(), 0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, FILE_OPEN,
            FILE_OPEN_REPARSE_POINT | FILE_OPEN_NO_RECALL | FILE_SYNCHRONOUS_IO_NONALERT, std::ptr::null(), 0,
        );
        if code < 0 {
            return None;
        }
        File::from_raw_handle(handle)
    };
    // 链接打开的是它自己而不是目标，认出来就放弃。
    (file.metadata().ok()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0).then_some(file)
}

/// 从 root 往下逐级打开。空路径就是 root 本身。
fn open(root: &File, path: &[String]) -> Option<File> {
    let Some((last, above)) = path.split_last() else { return root.try_clone().ok() };
    let mut dir: Option<File> = None;
    for name in above {
        dir = Some(child(dir.as_ref().unwrap_or(root), name, 0)?);
    }
    child(dir.as_ref().unwrap_or(root), last, FILE_GENERIC_READ & !SYNCHRONIZE)
}

fn open_local(path: &str) -> Option<File> {
    let (drive, path) = local(path)?;
    open(&trusted(&drive).ok()?, &path)
}

/// 同一个文件或目录，不看名字怎么写。
fn same(a: &File, b: &File) -> bool {
    let id = |file: &File| {
        // SAFETY: 句柄有效，info 是可写的本地变量。
        unsafe {
            let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
            (GetFileInformationByHandle(file.as_raw_handle(), &mut info) != 0)
                .then_some((info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow))
        }
    };
    id(a).is_some_and(|found| id(b) == Some(found))
}

/// git 写在小文件里的路径。相对路径从 base 算起，新版 git 会这样写。
fn pointer(file: File, prefix: &str, base: &str) -> Option<String> {
    let mut text = String::new();
    file.take(4096).read_to_string(&mut text).ok()?;
    let target = text.trim().strip_prefix(prefix)?.trim().replace('/', "\\");
    if target.is_empty() || target.starts_with('\\') {
        return None;
    }
    if target.contains(':') {
        return Some(target);
    }
    let mut full: Vec<&str> = base.trim_end_matches('\\').split('\\').collect();
    for name in target.split('\\') {
        match name {
            "" | "." => {}
            // 盘符要留着。
            ".." if full.len() > 1 => drop(full.pop()),
            ".." => return None,
            name => full.push(name),
        }
    }
    Some(full.join("\\"))
}

/// `tree` 是 worktree 时返回它所属仓库的公共目录。两头都要认：worktree 里的 `.git` 指向仓库的登记，
/// 登记里的 `gitdir` 又指回这个 worktree。只改仓库里的登记，没法把别的目录说成 worktree。
fn common_dir(tree: &str) -> Option<String> {
    let root = open_local(tree)?;
    let mark = child(&root, ".git", FILE_GENERIC_READ & !SYNCHRONIZE)?;
    if !mark.metadata().ok()?.is_file() {
        return None;
    }
    let admin = pointer(mark, "gitdir:", tree)?;
    let (above, _) = admin.trim_end_matches('\\').rsplit_once('\\')?;
    let (common, kind) = above.rsplit_once('\\')?;
    if !kind.eq_ignore_ascii_case("worktrees") {
        return None;
    }
    let back = pointer(open(&open_local(&admin)?, &["gitdir".into()])?, "", &admin)?;
    let (back, name) = back.rsplit_once('\\')?;
    (name.eq_ignore_ascii_case(".git") && same(&open_local(back)?, &root)).then(|| common.into())
}

/// 当前目录所在仓库的公共目录。
fn own_common(cwd: &str) -> Option<File> {
    for dir in Path::new(cwd).ancestors() {
        let dir = dir.to_str()?;
        if dir.is_empty() {
            return None;
        }
        let Some(mark) = child(&trusted(dir).ok()?, ".git", FILE_GENERIC_READ & !SYNCHRONIZE) else { continue };
        if mark.metadata().ok()?.is_dir() {
            return Some(mark);
        }
        return open_local(&common_dir(&dir.replace('/', "\\"))?);
    }
    None
}

/// path 落在 cwd 里时，返回后面的部分。只比较写法，真正的边界由逐级打开保证。
fn below(cwd: &str, path: &Names) -> Option<Names> {
    let (_, root) = local(cwd)?;
    let inside = path.len() >= root.len() && root.iter().zip(path).all(|(a, b)| a.to_lowercase() == b.to_lowercase());
    inside.then(|| path[root.len()..].to_vec())
}

/// 找到要看的文件或目录，返回它所在的根和根下面的名字。
fn locate(cwd: &str, path: &str) -> Option<(File, Names)> {
    let path = path.trim();
    if !path.starts_with(['/', '\\']) && !path.contains(':') {
        return Some((trusted(cwd).ok()?, names(path)?));
    }
    let (drive, full) = local(path)?;
    let same_drive = local(cwd).is_some_and(|(own, _)| own == drive);
    if let Some(rest) = same_drive.then(|| below(cwd, &full)).flatten() {
        return Some((trusted(cwd).ok()?, rest));
    }
    // 由外往里找到第一个被双方承认、仓库又属于当前项目的 worktree。
    for depth in 1..=full.len() {
        let tree = format!("{drive}{}", full[..depth].join("\\"));
        let Some(common) = common_dir(&tree) else { continue };
        let Some(repo) = open_local(&common) else { continue };
        let mine = own_common(cwd).is_some_and(|own| same(&own, &repo))
            // 当前目录下面的子仓库。
            || local(&common).and_then(|(_, names)| below(cwd, &names)).and_then(|rest| open(&trusted(cwd).ok()?, &rest))
                .is_some_and(|inner| same(&inner, &repo));
        if mine {
            return Some((open_local(&tree)?, full[depth..].to_vec()));
        }
    }
    None
}

struct Entry {
    name: String,
    attributes: u32,
}

impl Entry {
    fn is_dir(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY != 0
    }
    fn is_link(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
}

/// 从句柄列目录，最多 limit 项。第二个返回值表示还有没列出的。
fn entries(dir: &File, limit: usize) -> Result<(Vec<Entry>, bool), String> {
    let mut out = Vec::new();
    // u64 保证结构体要求的对齐。
    let mut buffer = vec![0u64; 8 * 1024];
    let size = buffer.len() * 8;
    loop {
        // SAFETY: 缓冲区可写，长度如实传入。
        let more = unsafe {
            GetFileInformationByHandleEx(dir.as_raw_handle(), FileFullDirectoryInfo, buffer.as_mut_ptr().cast(), size as u32)
        };
        if more == 0 {
            // ERROR_NO_MORE_FILES。
            return match std::io::Error::last_os_error().raw_os_error() {
                Some(18) => Ok((out, false)),
                _ => Err(FAILED.into()),
            };
        }
        let mut at = 0usize;
        loop {
            // SAFETY: 系统保证每条记录完整落在缓冲区里，NextEntryOffset 指向下一条。
            let (next, attributes, name) = unsafe {
                let row = buffer.as_ptr().cast::<u8>().add(at).cast::<FILE_FULL_DIR_INFO>();
                let text = std::slice::from_raw_parts(
                    std::ptr::addr_of!((*row).FileName).cast::<u16>(), (*row).FileNameLength as usize / 2,
                );
                ((*row).NextEntryOffset as usize, (*row).FileAttributes, String::from_utf16_lossy(text))
            };
            if name != "." && name != ".." {
                if out.len() == limit {
                    return Ok((out, true));
                }
                out.push(Entry { name, attributes });
            }
            if next == 0 {
                break;
            }
            at += next;
        }
    }
}

/// 读出文本。返回 None 表示二进制，第二个值表示后面还有。
fn text(file: File, limit: u64) -> Result<Option<(String, bool)>, String> {
    let info = file.metadata().map_err(|_| FAILED)?;
    if !info.is_file() {
        return Err("这不是文件".into());
    }
    if info.file_attributes() & REMOTE_CONTENT != 0 {
        return Err("文件内容还在云端，没有下载到本机".into());
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).map_err(|_| FAILED)?;
    let cut = bytes.len() as u64 > limit;
    if cut {
        bytes.truncate(limit as usize);
        // 截在最后一个完整的行，免得半个字符被当成二进制。
        if let Some(end) = bytes.iter().rposition(|b| *b == b'\n') {
            bytes.truncate(end + 1);
        }
    }
    Ok(preview_text(&bytes).map(|text| (text.into_owned(), cut)))
}

pub fn read(cwd: &str, path: &str) -> Result<(String, bool), String> {
    let (root, rest) = locate(cwd, path).ok_or(OUTSIDE)?;
    text(open(&root, &rest).ok_or(OUTSIDE)?, FILE_BYTES)?.ok_or_else(|| "这是二进制文件，无法查看".into())
}

/// 目录名后面带 `/`，链接后面带 `@`（不能从这里进去）。
pub fn list(cwd: &str, path: &str) -> Result<(Vec<String>, bool), String> {
    let (root, rest) = locate(cwd, path).ok_or(OUTSIDE)?;
    let dir = open(&root, &rest).ok_or(OUTSIDE)?;
    if !dir.metadata().is_ok_and(|info| info.is_dir()) {
        return Err("这不是目录".into());
    }
    let (rows, cut) = entries(&dir, LIST_ENTRIES)?;
    let mut rows: Vec<_> = rows
        .into_iter()
        .map(|row| {
            let mark = if row.is_link() { "@" } else if row.is_dir() { "/" } else { "" };
            row.name + mark
        })
        .collect();
    rows.sort();
    Ok((rows, cut))
}

#[derive(Default)]
pub struct Found {
    /// 名字命中的文件和目录。
    pub names: Vec<String>,
    /// 内容命中：路径、行号、那一行。
    pub lines: Vec<(String, usize, String)>,
    pub truncated: bool,
}

pub fn search(cwd: &str, path: &str, query: &str) -> Result<Found, String> {
    search_until(cwd, path, query, Instant::now() + SEARCH_TIME)
}

fn search_until(cwd: &str, path: &str, query: &str, deadline: Instant) -> Result<Found, String> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Err("请填写要搜索的内容".into());
    }
    let (root, base) = locate(cwd, path).ok_or(OUTSIDE)?;
    if !open(&root, &base).ok_or(OUTSIDE)?.metadata().is_ok_and(|info| info.is_dir()) {
        return Err("这不是目录".into());
    }
    let mut found = Found::default();
    let mut left = SEARCH_ENTRIES;
    let mut dirs = vec![Names::new()];
    while let Some(at) = dirs.pop() {
        let Some(dir) = open(&root, &[&base[..], &at[..]].concat()) else { continue };
        let Ok((mut rows, cut)) = entries(&dir, left) else { continue };
        left -= rows.len();
        found.truncated |= cut;
        rows.sort_by(|a, b| a.name.cmp(&b.name));
        for row in rows {
            if Instant::now() >= deadline || found.names.len() + found.lines.len() >= SEARCH_HITS {
                found.truncated = true;
                return Ok(found);
            }
            let mut full = at.clone();
            full.push(row.name.clone());
            let shown = full.join("/");
            if row.name.to_lowercase().contains(&needle) {
                found.names.push(shown.clone());
            }
            if row.is_link() {
                continue;
            }
            if row.is_dir() {
                if !super::search::SEARCH_SKIP_DIRS.contains(&row.name.as_str()) {
                    dirs.push(full);
                }
                continue;
            }
            let Some(file) = child(&dir, &row.name, FILE_GENERIC_READ & !SYNCHRONIZE) else { continue };
            // 太大的只按名字找。
            if file.metadata().map_or(true, |info| info.len() > SEARCH_BYTES) {
                continue;
            }
            let Ok(Some((body, _))) = text(file, SEARCH_BYTES) else { continue };
            let hits = body.lines().enumerate().filter(|(_, line)| line.to_lowercase().contains(&needle));
            for (i, line) in hits.take(HITS_PER_FILE) {
                found.lines.push((shown.clone(), i + 1, line.trim().chars().take(PREVIEW).collect()));
            }
        }
        if cut {
            break;
        }
    }
    Ok(found)
}

#[cfg(test)]
#[path = "confined_tests.rs"]
mod tests;
