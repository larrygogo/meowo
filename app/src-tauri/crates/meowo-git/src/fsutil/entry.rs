//! 仅桌面文件树开放写操作。操作目标必须是工作区内的实际条目，不通过链接修改目标。

use std::fs;
use std::path::{Path, PathBuf};

pub async fn workspace_entry(
    cwd: String,
    action: String,
    rel: String,
    name: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        apply(&cwd, &action, &rel, &name, crate::git::trash_to_recycle_bin)?;
        crate::git::invalidate_caches();
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn check_name(name: &str) -> Result<(), String> {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || (stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.as_bytes()[3].is_ascii_digit());
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.eq_ignore_ascii_case(".git")
        || name
            .chars()
            .any(|c| c.is_control() || r#"\/:*?"<>|"#.contains(c))
        || device
    {
        return Err("files/invalid_name".into());
    }
    Ok(())
}

pub(super) fn existing(cwd: &str, rel: &str) -> Result<PathBuf, String> {
    let root = super::resolve_inside(cwd, "")?;
    let mut path = root.clone();
    if !rel.is_empty() {
        for component in rel.split('/') {
            check_name(component)?;
            path.push(component);
            let meta = fs::symlink_metadata(&path).map_err(io_error)?;
            if meta.file_type().is_symlink() || (!meta.is_dir() && !meta.is_file()) {
                return Err("files/protected".into());
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                // 联接和其他重解析点也不能作为写入路径的一部分。
                if meta.file_attributes() & 0x400 != 0 {
                    return Err("files/protected".into());
                }
            }
        }
    }
    let real = fs::canonicalize(&path).map_err(io_error)?;
    if !real.starts_with(&root)
        || real
            .strip_prefix(&root)
            .unwrap_or(&real)
            .components()
            .any(|p| p.as_os_str().eq_ignore_ascii_case(".git"))
    {
        return Err("files/protected".into());
    }
    Ok(dunce::simplified(&real).to_owned())
}

pub(super) fn io_error(error: std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::AlreadyExists => "files/exists".into(),
        std::io::ErrorKind::NotFound => "files/missing".into(),
        _ => format!("files/write_failed: {error}"),
    }
}

// 先检查存在再普通 rename 仍可能覆盖并发新建的文件，使用系统的排他移动。
#[cfg(windows)]
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let (src, dest) = (wide(from), wide(to));
    // 两个以 NUL 结尾的 UTF-16 缓冲区均覆盖整个同步调用。
    if unsafe { windows_sys::Win32::Storage::FileSystem::MoveFileW(src.as_ptr(), dest.as_ptr()) }
        == 0
    {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use rustix::fs::{renameat_with, RenameFlags, CWD};
    renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE).map_err(Into::into)
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn rename_new(_: &Path, _: &Path) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

pub(super) fn apply(
    cwd: &str,
    action: &str,
    rel: &str,
    name: &str,
    recycle: impl FnOnce(&[PathBuf]) -> Result<(), String>,
) -> Result<(), String> {
    let current = existing(cwd, rel)?;
    if action != "trash" {
        check_name(name)?;
    }
    match action {
        "file" => fs::File::create_new(current.join(name))
            .map(drop)
            .map_err(io_error),
        "folder" => fs::create_dir(current.join(name)).map_err(io_error),
        "rename" | "trash" if !rel.is_empty() => {
            if current.is_dir() && current.join(".git").try_exists().unwrap_or(true) {
                return Err("files/protected".into());
            }
            if action == "trash" {
                recycle(&[current])
            } else {
                rename_new(&current, &current.with_file_name(name)).map_err(io_error)
            }
        }
        _ => Err("files/protected".into()),
    }
}

pub async fn save_workspace_text(
    cwd: String,
    rel: String,
    original: String,
    text: String,
) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let saved = save(&cwd, &rel, &original, &text)?;
        // 小文件粘贴大段内容后只重取预览，不再向窗口回传一遍全文。
        Ok((saved.len() <= super::MAX_FILE_BYTES).then_some(saved))
    })
    .await
    .map_err(|e| e.to_string())?
}

pub(super) fn save(cwd: &str, rel: &str, original: &str, text: &str) -> Result<String, String> {
    use super::editor;
    use std::io::Write;
    editor::atomic_save(cwd, rel, |path, output| {
        // 原文是完整的小文件。若外部替换为巨型文件，只读足够判定冲突的字节。
        let mut before = Vec::new();
        let limit = original
            .len()
            .saturating_mul(2)
            .max(super::BINARY_SNIFF_BYTES);
        match super::read_text_prefix(path, limit, false, &mut before).map_err(io_error)? {
            None => return Err("files/not_editable".into()),
            Some(true) => return Err("files/changed".into()),
            Some(false) if before.contains(&0) => return Err("files/not_editable".into()),
            _ => {}
        }
        let gbk = std::str::from_utf8(&before).is_err();
        if editor::decode(&before, gbk)? != original {
            return Err("files/changed".into());
        }
        let edited = editor::prepare_edit(&before, text, true)?;
        output
            .write_all(&editor::encode(&edited, gbk)?)
            .map_err(io_error)?;
        Ok((editor::checksum(&before), edited))
    })
}
