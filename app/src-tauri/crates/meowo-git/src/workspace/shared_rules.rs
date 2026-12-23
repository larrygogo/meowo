use super::{agents_md, Manifest};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    global: String,
    projects: BTreeMap<PathBuf, String>,
}

pub fn load(root: &Path) -> Result<Rules, String> {
    match std::fs::read(root.with_file_name("rules.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| "rules/invalid".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Rules::default()),
        Err(_) => Err("rules/read".into()),
    }
}

pub fn save(root: &Path, previous: &Rules, next: &Rules) -> Result<(), String> {
    // 首次启动时还没有工作区，锁文件的父目录也可能尚未建立。
    if let Some(parent) = root.parent() {
        std::fs::create_dir_all(parent).map_err(|_| "rules/write")?;
    }
    let lock = std::fs::File::options().create(true).truncate(false).write(true)
        .open(root.with_file_name("rules.lock")).map_err(|_| "rules/write")?;
    lock.try_lock().map_err(|_| "rules/conflict")?;
    if load(root)? != *previous {
        return Err("rules/conflict".into());
    }
    let data = serde_json::to_string_pretty(next).map_err(|_| "rules/write")?;
    crate::fsutil::write_atomic(&root.with_file_name("rules.json"), &data).map_err(|_| "rules/write".into())
}

fn checksum(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf29ce484222325_u64, |value, byte| {
        (value ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    });
    format!("<!-- meowo-rules:{hash:016x} -->\n")
}

fn managed_suffix(text: &str) -> bool {
    text.is_empty() || text.rsplit_once("<!-- meowo-rules:").is_some_and(|(body, _)| text.ends_with(&checksum(body)))
}

// 旧版工作区在目录说明前插入过运行时提示。只按生成文件的结构迁移，
// 不再把那段提示作为新工作区内容，也不让它继续承担产品行为约束。
fn managed_file(existing: &str, manifest: &Manifest) -> bool {
    // 先认旧版按原始字节校验的规则，再兼容编辑器统一改写的 CRLF。
    matches_generated(existing, manifest)
        || (existing.contains("\r\n") && matches_generated(&existing.replace("\r\n", "\n"), manifest))
}

fn matches_generated(existing: &str, manifest: &Manifest) -> bool {
    let current = agents_md(manifest);
    if existing.strip_prefix(&current).is_some_and(managed_suffix) || existing == current {
        return true;
    }
    // 旧版在标题后插入运行时提示。仅迁移已知原文，避免把同一位置的用户笔记当成提示删除。
    let Some((header, tail)) = current.split_once("This folder is a Meowo workspace.") else {
        return false;
    };
    let Some((context, rest)) = existing.strip_prefix(header)
        .and_then(|text| text.split_once("This folder is a Meowo workspace."))
    else { return false };
    if !rest.strip_prefix(tail).is_some_and(managed_suffix) {
        return false;
    }
    if context == "你正在喵呜（Meowo）中工作。\n\n" {
        return true;
    }
    // b7d7f3bf、8306fef5、4159fe0d 的 HOST/BROWSER/SESSION/DELIVERY 按旧模板换行拼接，末尾两个 LF。
    let digest = ring::digest::digest(&ring::digest::SHA256, context.as_bytes());
    let known: [&[u8]; 3] = [
        b"\x85\x7e\x20\x7c\x0e\x88\xa5\xc1\xda\x25\x6a\x77\x0e\x5e\xd2\x04\xcf\xc8\x19\xa3\xde\x47\x65\x6a\x8c\x1b\xe7\x69\x9b\x42\xce\x9a",
        b"\xad\x5f\x2d\x48\x92\x0c\x59\xd3\x1f\xdc\x29\xd5\x54\x08\x85\xfe\x64\xb9\xb7\x76\xad\xc4\xdf\x01\x2c\xd0\x31\x2a\xf2\x3f\x3c\xd4",
        b"\xd0\x55\xea\x2f\x0f\xdc\x53\x0d\x64\xbb\x61\xb5\x32\x68\x07\xdf\x3e\x19\x95\x00\x3f\xe4\x1f\x74\x40\xff\x84\xc7\x87\x7f\xa4\x4e",
    ];
    known.contains(&digest.as_ref())
}

pub(super) fn refresh(root: &Path, hub: &Path, manifest: &Manifest, dirs: &[PathBuf]) {
    let instructions = hub.join("AGENTS.md");
    let Ok(existing) = std::fs::read_to_string(&instructions) else { return };
    if !managed_file(&existing, manifest) {
        return;
    }
    if let Some(rendered) = render(root, manifest, dirs).filter(|text| *text != existing.replace("\r\n", "\n")) {
        let _ = crate::fsutil::write_atomic(&instructions, &rendered);
    }
}

pub fn direct(root: &Path, cwd: &Path) -> String {
    if cwd.starts_with(root) || !cwd.is_absolute() {
        return String::new();
    }
    // Windows 盘符大小写或扩展路径前缀不同也可能指向同一个工作区，不能重复注入。
    #[cfg(windows)]
    if Path::new(&super::path_key(cwd)).starts_with(super::path_key(root)) {
        return String::new();
    }
    load(root).map(|rules| body(&rules, Some(cwd))).unwrap_or_default()
}

pub fn status(root: &Path, hub: &Path) -> &'static str {
    let Some(manifest) = meowo_protocol::workspace::read_manifest(root, hub) else { return "unknown" };
    let Ok(existing) = std::fs::read_to_string(hub.join("AGENTS.md")) else { return "unknown" };
    let dirs: Vec<_> = manifest.dirs.iter().map(PathBuf::from)
        .filter(|path| path.is_dir() && super::dir_rule(path, root).is_ok()).collect();
    let Some(expected) = render(root, &manifest, &dirs) else { return "unknown" };
    if expected == existing.replace("\r\n", "\n") {
        "current"
    } else if managed_file(&existing, &manifest) {
        "pending"
    } else {
        "edited"
    }
}

fn body(rules: &Rules, project: Option<&Path>) -> String {
    let mut body = String::new();
    if !rules.global.trim().is_empty() {
        body.push_str(&format!("\n## Global rules\n{}\n", rules.global.trim()));
    }
    let project_rule = project.and_then(|path| {
        let exact = rules.projects.get(path);
        #[cfg(windows)]
        let exact = exact.or_else(|| {
            let key = super::path_key(path);
            rules.projects.iter().find(|(p, _)| super::path_key(p) == key).map(|(_, rule)| rule)
        });
        exact
    });
    if let Some(rule) = project_rule.filter(|text| !text.trim().is_empty()) {
        body.push_str(&format!("\n## Project rules (override global defaults)\n{}\n", rule.trim()));
    }
    body
}

pub(super) fn render(root: &Path, manifest: &Manifest, dirs: &[PathBuf]) -> Option<String> {
    let mut next = agents_md(manifest);
    let project = match dirs {
        [project] if manifest.dirs.len() == 1 => Some(project.as_path()),
        _ => None,
    };
    let body = body(&load(root).ok()?, project).replace("\r\n", "\n");
    if !body.is_empty() {
        next.push_str(&body);
        next.push_str(&checksum(&body));
    }
    Some(next)
}
