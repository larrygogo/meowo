//! CLI 2.1.353 默认放行 Read，不能用一次通用审批限制它只读某个工作区。
//! Windows 下逐层打开目录并保留禁止重命名的句柄，最终文件也按句柄查重解析点和硬链接。

use super::worker::LOCKED;
use serde_json::{json, Value};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const LIMIT: u64 = 1024 * 1024;
const INVALID: &str = "delegation/invalid";

fn safe(name: &str) -> bool {
    let base = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !name.is_empty()
        && !name.ends_with([' ', '.'])
        && !name.contains([':', '/', '\\', '<', '>', '"', '|', '?', '*', '~'])
        && !name.contains(char::is_control)
        && !matches!(
            base.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !["COM", "LPT"].iter().any(|prefix| {
            base.strip_prefix(prefix).is_some_and(|n| {
                n.len() == 1 && n.starts_with(|c: char| c.is_ascii_digit())
                    || matches!(n, "¹" | "²" | "³")
            })
        })
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            ".git" | ".claude" | ".meowo" | ".mcp.json" | ".codex" | ".agents"
        )
}

#[cfg(windows)]
fn open(path: &Path, directory: bool) -> std::io::Result<File> {
    use std::os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        FILE_SHARE_WRITE,
    };
    let handle = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let meta = handle.metadata()?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || (if directory {
            !meta.is_dir()
        } else {
            !meta.is_file()
        })
    {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    if !directory {
        // 文件本身的另一条硬链接可能在授权之外，通过句柄检查避免查完路径再重新打开。
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { GetFileInformationByHandle(handle.as_raw_handle(), &mut info) } == 0
            || info.nNumberOfLinks != 1
        {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(handle)
}

#[cfg(not(windows))]
fn open(path: &Path, directory: bool) -> std::io::Result<File> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::symlink_metadata(path)?;
    if !(if directory {
        meta.is_dir()
    } else {
        meta.is_file() && meta.nlink() == 1
    }) {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    File::open(path)
}

struct Directory {
    path: PathBuf,
    _handles: Vec<File>,
}

impl Directory {
    fn resolve(root: &Path, dirs: &[&str]) -> Result<Self, String> {
        let mut path = root.to_owned();
        let mut handles = vec![open(root, true).map_err(|_| LOCKED)?];
        if fs::canonicalize(root).map_err(|_| LOCKED)? != root {
            return Err(LOCKED.into());
        }
        for dir in dirs {
            path.push(dir);
            handles.push(open(&path, true).map_err(|_| LOCKED)?);
        }
        Ok(Self {
            path,
            _handles: handles,
        })
    }

    fn list(&self, limit: usize) -> Result<Value, String> {
        let mut names = Vec::new();
        let mut entries = fs::read_dir(&self.path).map_err(|_| LOCKED)?;
        for entry in entries.by_ref().take(limit) {
            let item = entry.map_err(|_| LOCKED)?;
            let Some(name) = item
                .file_name()
                .to_str()
                .map(String::from)
                .filter(|s| safe(s))
            else {
                continue;
            };
            let ty = item.file_type().map_err(|_| LOCKED)?;
            if ty.is_file() || ty.is_dir() {
                names.push(json!({"name":name,"directory":ty.is_dir()}));
            }
        }
        // 过滤掉的路径也占扫描上限，不能误报已列出全部内容。
        Ok(json!({"truncated":entries.next().is_some(),"entries":names}))
    }
}

pub(super) fn access(
    root: &Path,
    write: bool,
    name: &str,
    args: &Value,
    verify: impl Fn() -> bool,
) -> Result<Value, String> {
    let fields = args.as_object().ok_or(INVALID)?;
    if fields.len() != 1 + usize::from(name == "write") || (!write && name == "write") {
        return Err(LOCKED.into());
    }
    let path = fields.get("path").and_then(Value::as_str).ok_or(INVALID)?;
    let mut parts = Vec::new();
    for part in path.split(['/', '\\']) {
        if part == "." {
            continue;
        }
        if !safe(part) || parts.len() >= 128 {
            return Err(LOCKED.into());
        }
        parts.push(part);
    }
    if name == "list" {
        return Directory::resolve(root, &parts)?.list(512);
    }
    let file = parts.pop().ok_or(INVALID)?;
    let dir = Directory::resolve(root, &parts)?;
    let target = dir.path.join(file);
    match name {
        "read" => {
            let file = open(&target, false).map_err(|_| LOCKED)?;
            let mut content = String::new();
            file.take(LIMIT + 1)
                .read_to_string(&mut content)
                .map_err(|_| INVALID)?;
            if content.len() as u64 > LIMIT {
                return Err(INVALID.into());
            }
            Ok(json!({"content":content}))
        }
        "write" => {
            let content = args["content"]
                .as_str()
                .filter(|s| s.len() as u64 <= LIMIT)
                .ok_or(INVALID)?;
            // 替换目录项，不打开既有路径写入。校验后若目标被换成链接也不会跟随它改到外面。
            let exists = match open(&target, false) {
                Ok(_) => true,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                Err(_) => return Err(LOCKED.into()),
            };
            let mut temp = tempfile::NamedTempFile::new_in(&dir.path).map_err(|_| LOCKED)?;
            temp.write_all(content.as_bytes()).map_err(|_| LOCKED)?;
            if !verify() {
                return Err(LOCKED.into());
            }
            if exists {
                temp.persist(&target).map_err(|_| LOCKED)?;
            } else {
                temp.persist_noclobber(&target).map_err(|_| LOCKED)?;
            }
            Ok(json!({"path":path,"bytes":content.len()}))
        }
        _ => Err(INVALID.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_tools_are_relative_and_recheck_before_publishing() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().canonicalize().unwrap();
        let entry = json!({"path":"note.txt","content":"hello"});
        assert!(access(&path, false, "write", &entry, || true).is_err());
        assert!(access(&path, true, "write", &entry, || false).is_err());
        assert!(!path.join("note.txt").exists());
        assert!(access(&path, true, "write", &entry, || true).is_ok());
        let list = access(&path, false, "list", &json!({"path":"."}), || true).unwrap();
        assert_eq!(list["entries"][0]["name"], "note.txt");
        let args = json!({"path":"./note.txt"});
        assert_eq!(
            access(&path, false, "read", &args, || true).unwrap()["content"],
            "hello"
        );
        assert!(access(
            &path,
            true,
            "write",
            &json!({"path":"note.txt","content":"new"}),
            || true
        )
        .is_ok());
        assert_eq!(fs::read_to_string(path.join("note.txt")).unwrap(), "new");
        for attack in [
            "../note.txt",
            "nested/../note.txt",
            "x:ads",
            "C:\\x",
            "/file",
            "\\\\server\\share",
            "NUL",
            "com1.txt",
            ".git/config",
            "x./note.txt",
            ".claude/settings.json",
        ] {
            assert!(
                access(
                    &path,
                    true,
                    "write",
                    &json!({"path":attack,"content":"bad"}),
                    || true
                )
                .is_err(),
                "{attack}"
            );
        }
    }

    #[test]
    fn limited_listing_counts_filtered_entries() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        for name in [".git", ".claude"] {
            fs::create_dir(root.join(name)).unwrap();
        }
        let dir = Directory::resolve(&root, &[]).unwrap();
        let short = dir.list(1).unwrap();
        assert_eq!(short["entries"], json!([]));
        assert_eq!(short["truncated"], true);
        assert_eq!(dir.list(2).unwrap()["truncated"], false);
    }

    #[test]
    fn workspace_tools_refuse_external_links() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap().join("workspace");
        fs::create_dir(&root).unwrap();
        let outside = temp.path().join("secret");
        fs::write(&outside, "untouched").unwrap();
        fs::hard_link(&outside, root.join("linked")).unwrap();
        let reject = |file: &str| {
            assert!(access(&root, false, "read", &json!({"path":file}), || true).is_err());
            assert!(access(
                &root,
                true,
                "write",
                &json!({"path":file,"content":"bad"}),
                || true
            )
            .is_err());
        };
        reject("linked");
        #[cfg(unix)]
        let link = std::os::unix::fs::symlink(temp.path(), root.join("out"));
        #[cfg(windows)]
        let link = std::os::windows::fs::symlink_dir(temp.path(), root.join("out"));
        if link.is_ok() {
            reject("out/secret");
        }
        assert_eq!(fs::read_to_string(&outside).unwrap(), "untouched");
    }
}
