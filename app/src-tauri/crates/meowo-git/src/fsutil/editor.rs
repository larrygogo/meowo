//! 预览只取文件开头。编辑时先按原始字节建立稀疏索引，窗口只持有当前段和已修改的段。
//! 不分配与文件等大的缓冲区，未改动部分直接复制原字节，包括混合换行和旧编码。

use super::entry::{existing, io_error};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use meowo_protocol::ipc::{WorkspaceTextIndexDto, WorkspaceTextPageDto};
use ring::digest::{self, Context, SHA256};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

// 每次 IPC 只传一段。优先在后半段的换行符处断开，超长单行退到完整字符边界。
pub(super) const PAGE_BYTES: usize = 512 * 1024;
const PAGE_LINES: usize = 8192;

pub(super) fn checksum(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(digest::digest(&SHA256, bytes))
}

pub(super) fn encode(text: &str, gbk: bool) -> Result<Cow<'_, [u8]>, String> {
    if !gbk {
        return Ok(Cow::Borrowed(text.as_bytes()));
    }
    let (encoded, _, lossy) = encoding_rs::GBK.encode(text);
    if lossy {
        return Err("files/encoding".into());
    }
    Ok(encoded)
}

pub(super) fn decode(bytes: &[u8], gbk: bool) -> Result<Cow<'_, str>, String> {
    if !gbk {
        return std::str::from_utf8(bytes)
            .map(Cow::Borrowed)
            .map_err(|_| "files/encoding".into());
    }
    let text = encoding_rs::GBK
        .decode_without_bom_handling_and_without_replacement(bytes)
        .ok_or("files/encoding")?;
    if encode(&text, true)? != bytes {
        return Err("files/encoding".into());
    }
    Ok(text)
}

pub(super) fn prepare_edit(before: &[u8], text: &str, first: bool) -> Result<String, String> {
    if text.as_bytes().contains(&0) {
        return Err("files/not_editable".into());
    }
    let mut edited = text.replace("\r\n", "\n");
    if before.contains(&b'\n')
        && memchr::memchr_iter(b'\n', before).all(|i| i != 0 && before[i - 1] == b'\r')
    {
        edited = edited.replace('\n', "\r\n");
    }
    if first && before.starts_with(b"\xef\xbb\xbf") && !edited.starts_with('\u{feff}') {
        edited.insert(0, '\u{feff}');
    }
    Ok(edited)
}

fn file_digest(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(io_error)?;
    let mut buffer = vec![0; 128 * 1024];
    let mut hash = Context::new(&SHA256);
    loop {
        let n = file.read(&mut buffer).map_err(io_error)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(URL_SAFE_NO_PAD.encode(hash.finish()))
}

pub(super) fn atomic_save<T>(
    cwd: &str,
    rel: &str,
    write: impl FnOnce(&Path, &mut File) -> Result<(String, T), String>,
) -> Result<T, String> {
    let path = existing(cwd, rel)?;
    let metadata = path.metadata().map_err(io_error)?;
    if !metadata.is_file() || metadata.permissions().readonly() {
        return Err("files/protected".into());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().ok_or("files/protected")?)
        .map_err(io_error)?;
    let (revision, value) = write(&path, tmp.as_file_mut())?;
    tmp.as_file()
        .set_permissions(metadata.permissions())
        .map_err(io_error)?;
    tmp.as_file().sync_all().map_err(io_error)?;

    // 临时文件生成期间可能有其他窗口或外部工具改动，替换前对整份原文复核。
    static SAVING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = SAVING.lock().map_err(|_| "files/write_failed")?;
    if existing(cwd, rel)? != path || file_digest(&path)? != revision {
        return Err("files/changed".into());
    }
    tmp.persist(&path).map_err(|e| io_error(e.error))?;
    crate::git::invalidate_caches();
    Ok(value)
}

fn segment_len(bytes: &[u8], last: bool, gbk: bool) -> Result<usize, String> {
    if memchr::memchr(0, bytes).is_some() {
        return Err("files/not_editable".into());
    }
    let mut end = bytes.len();
    if !last {
        if let Some(i) = memchr::memrchr(b'\n', &bytes[PAGE_BYTES / 2..]) {
            end = PAGE_BYTES / 2 + i + 1;
        } else {
            if bytes.last() == Some(&b'\r') {
                end -= 1;
            }
            // UTF-8 最长四字节，GBK 双字节。落在半个字符时留给下一段。
            if gbk {
                if decode(&bytes[..end], true).is_ok() {
                    return Ok(end);
                }
                end -= 1;
            } else if let Err(err) = std::str::from_utf8(&bytes[..end]) {
                if err.error_len().is_some() {
                    return Err("files/encoding".into());
                }
                end = err.valid_up_to();
            }
        }
    }
    decode(&bytes[..end], gbk)?;
    Ok(end)
}

// Edge 中短行密集时，文本框布局开销随行数上升。用批量计数寻找合适的分界，
// 不逐行分配字符串，也不为每一行单独调用回调。
fn visit_sections(
    start: u64,
    bytes: &[u8],
    visit: &mut impl FnMut(u64, &[u8]) -> Result<(), String>,
) -> Result<(), String> {
    if bytes.len() <= PAGE_LINES
        || memchr::memchr_iter(b'\n', bytes).count() + usize::from(!bytes.ends_with(b"\n"))
            <= PAGE_LINES
    {
        return visit(start, bytes);
    }
    let mid = bytes.len() / 2;
    let split = memchr::memrchr(b'\n', &bytes[..mid])
        .or_else(|| memchr::memchr(b'\n', &bytes[mid..]).map(|pos| mid + pos))
        .ok_or("files/encoding")?
        + 1;
    visit_sections(start, &bytes[..split], visit)?;
    visit_sections(start + split as u64, &bytes[split..], visit)
}

fn scan(
    path: &Path,
    gbk: bool,
    mut visit: impl FnMut(u64, &[u8]) -> Result<(), String>,
) -> Result<String, String> {
    let mut file = File::open(path).map_err(io_error)?;
    let meta = file.metadata().map_err(io_error)?;
    if !meta.is_file() {
        return Err("files/not_editable".into());
    }
    let mut buffer = vec![0; PAGE_BYTES];
    let mut hash = Context::new(&SHA256);
    let mut start = 0;
    let mut kept = 0;
    loop {
        let len = (meta.len() - start).min(PAGE_BYTES as u64) as usize;
        file.read_exact(&mut buffer[kept..len])
            .map_err(|_| "files/changed")?;
        let last = start + len as u64 == meta.len();
        let n = segment_len(&buffer[..len], last, gbk)?;
        let bytes = &buffer[..n];
        hash.update(bytes);
        visit_sections(start, bytes, &mut visit)?;
        if last {
            break;
        }
        buffer.copy_within(n..len, 0);
        kept = len - n;
        start += n as u64;
    }
    let now = path.metadata().map_err(io_error)?;
    if now.len() != meta.len() || now.modified().ok() != meta.modified().ok() {
        return Err("files/changed".into());
    }
    Ok(URL_SAFE_NO_PAD.encode(hash.finish()))
}

pub(super) fn open(cwd: &str, rel: &str) -> Result<WorkspaceTextIndexDto, String> {
    let path = existing(cwd, rel)?;
    let index = |gbk| {
        let mut pages = Vec::new();
        let mut text = String::new();
        let revision = scan(&path, gbk, |start, bytes| {
            if start == 0 {
                text.push_str(&decode(bytes, gbk)?);
            }
            pages.push(WorkspaceTextPageDto {
                start,
                bytes: bytes.len() as u32,
                digest: checksum(bytes),
            });
            Ok(())
        })?;
        Ok(WorkspaceTextIndexDto {
            revision,
            gbk,
            text,
            pages,
        })
    };
    match index(false) {
        Err(e) if e == "files/encoding" => index(true),
        result => result,
    }
}

pub(super) fn read_page(
    cwd: &str,
    rel: &str,
    page: &WorkspaceTextPageDto,
    gbk: bool,
) -> Result<String, String> {
    let path = existing(cwd, rel)?;
    if page.bytes as usize > PAGE_BYTES || !path.is_file() {
        return Err("files/not_editable".into());
    }
    let mut file = File::open(path).map_err(io_error)?;
    file.seek(SeekFrom::Start(page.start)).map_err(io_error)?;
    let mut bytes = vec![0; page.bytes as usize];
    file.read_exact(&mut bytes).map_err(|_| "files/changed")?;
    if checksum(&bytes) != page.digest {
        return Err("files/changed".into());
    }
    if bytes.contains(&0) {
        return Err("files/not_editable".into());
    }
    Ok(decode(&bytes, gbk)?.into_owned())
}

pub(super) fn save_pages(
    cwd: &str,
    rel: &str,
    revision: &str,
    gbk: bool,
    changes: Vec<(u32, String)>,
) -> Result<(), String> {
    let count = changes.len();
    let mut changes: BTreeMap<_, _> = changes.into_iter().collect();
    if count == 0 || count != changes.len() {
        return Err("files/changed".into());
    }
    atomic_save(cwd, rel, |path, output| {
        let mut i = 0;
        // 保存时在后端重新计算边界，前端只提供段号，不能指定待覆盖的字节区间。
        let current = scan(path, gbk, |_, bytes| {
            if let Some(text) = changes.remove(&i) {
                let edited = prepare_edit(bytes, &text, i == 0)?;
                output.write_all(&encode(&edited, gbk)?).map_err(io_error)?;
            } else {
                output.write_all(bytes).map_err(io_error)?;
            }
            i += 1;
            Ok(())
        })?;
        if current != revision || !changes.is_empty() {
            return Err("files/changed".into());
        }
        Ok((current, ()))
    })
}

pub async fn open_workspace_text(
    cwd: String,
    rel: String,
) -> Result<WorkspaceTextIndexDto, String> {
    tauri::async_runtime::spawn_blocking(move || open(&cwd, &rel))
        .await
        .map_err(|e| e.to_string())?
}

pub async fn read_workspace_page(
    cwd: String,
    rel: String,
    page: WorkspaceTextPageDto,
    gbk: bool,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || read_page(&cwd, &rel, &page, gbk))
        .await
        .map_err(|e| e.to_string())?
}

pub async fn save_workspace_pages(
    cwd: String,
    rel: String,
    revision: String,
    gbk: bool,
    changes: Vec<(u32, String)>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || save_pages(&cwd, &rel, &revision, gbk, changes))
        .await
        .map_err(|e| e.to_string())?
}
