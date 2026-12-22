use super::{agents_md, path_key, render_agents_md, Manifest};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    global: String,
    projects: BTreeMap<PathBuf, String>,
}

/// 统一按 path_key 判定路径是否在工作区根下：Windows 上 Path::starts_with 区分盘符大小写
/// 与正反斜杠，直接比较会把中枢目录误判为独立目录并经 session_context 重复注入规则。
pub fn is_inside_root(root: &Path, cwd: &Path) -> bool {
    let root_key = path_key(root);
    let cwd_key = path_key(cwd);
    cwd_key == root_key || cwd_key.starts_with(&format!("{root_key}/"))
}

/// 查找匹配某项目路径的规则：先精确查，未命中再按 path_key 兼容 Windows 大小写/分隔符/尾斜杠差异。
fn project_rule<'a>(rules: &'a Rules, project: &Path) -> Option<&'a str> {
    if let Some(rule) = rules.projects.get(project) {
        return Some(rule.as_str());
    }
    let want = path_key(project);
    rules
        .projects
        .iter()
        .find(|(path, _)| path_key(path) == want)
        .map(|(_, rule)| rule.as_str())
}

pub fn load(root: &Path) -> Result<Rules, String> {
    match std::fs::read(root.with_file_name("rules.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| "rules/invalid".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Rules::default()),
        Err(_) => Err("rules/read".into()),
    }
}

pub fn save(root: &Path, previous: &Rules, next: &Rules) -> Result<(), String> {
    let lock_path = root.with_file_name("rules.lock");
    // 冷启动尚无数据目录时先建父目录，避免首次保存规则就因打不开锁文件失败。
    if let Some(parent) = lock_path.parent() {
        std::fs::create_dir_all(parent).map_err(|_| "rules/write")?;
    }
    let lock = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .map_err(|_| "rules/write")?;
    lock.try_lock().map_err(|_| "rules/conflict")?;
    if load(root)? != *previous {
        return Err("rules/conflict".into());
    }
    let data = serde_json::to_string_pretty(next).map_err(|_| "rules/write")?;
    crate::fsutil::write_atomic(&root.with_file_name("rules.json"), &data)
        .map_err(|_| "rules/write".into())
}

/// FNV-1a 尾注校验：只校验 Meowo 追加的规则正文，方便识别用户是否在 AGENTS.md 里做了手动修改。
fn checksum(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf29ce484222325_u64, |value, byte| {
        (value ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    });
    format!("<!-- meowo-rules:{hash:016x} -->\n")
}

fn managed_suffix(text: &str) -> bool {
    text.is_empty()
        || text
            .rsplit_once("<!-- meowo-rules:")
            .is_some_and(|(body, _)| text.ends_with(&checksum(body)))
}

fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// 磁盘上的 AGENTS.md 是否是 Meowo 托管生成的（含旧版无 runtime_context 的格式）；
/// 兼容 Windows CRLF 归一化，避免编辑器只改换行就被永久判成手动修改。
pub(super) fn managed_suffix_of(existing: &str, manifest: &Manifest) -> Option<String> {
    let normalized = normalize_newlines(existing);
    if let Some(suffix) = normalized.strip_prefix(&agents_md(manifest)) {
        if managed_suffix(suffix) {
            return Some(suffix.to_owned());
        }
    }
    if normalized == render_agents_md(manifest, false) {
        return Some(String::new());
    }
    None
}

/// 判断中枢目录的说明文件是否被用户手动改动过（供 workspace_update 保护现场用）。
/// rules.json 损坏或旧工作区缺失 GEMINI.md 不算手动改动，避免把工作区改名/增删目录锁死。
pub(super) fn is_manually_edited(hub: &Path, manifest: &Manifest) -> bool {
    if let Ok(existing) = std::fs::read_to_string(hub.join("AGENTS.md")) {
        if managed_suffix_of(&existing, manifest).is_none() {
            return true;
        }
    }
    ["CLAUDE.md", "GEMINI.md"].iter().any(|file| {
        std::fs::read_to_string(hub.join(file))
            .ok()
            .is_some_and(|text| normalize_newlines(&text) != "@AGENTS.md\n")
    })
}

pub(super) fn refresh(root: &Path, hub: &Path, manifest: &Manifest, dirs: &[PathBuf]) {
    let instructions = hub.join("AGENTS.md");
    let Ok(existing) = std::fs::read_to_string(&instructions) else {
        return;
    };
    if managed_suffix_of(&existing, manifest).is_none() {
        return;
    }
    if let Some(rendered) = render(root, manifest, dirs)
        .filter(|text| *text != normalize_newlines(&existing))
    {
        let _ = crate::fsutil::write_atomic(&instructions, &rendered);
    }
}

pub fn direct(root: &Path, cwd: &Path) -> String {
    if is_inside_root(root, cwd) || !cwd.is_absolute() {
        return String::new();
    }
    load(root)
        .map(|rules| body(&rules, Some(cwd)))
        .unwrap_or_default()
}

pub fn status(root: &Path, hub: &Path) -> &'static str {
    let Some(manifest) = meowo_protocol::workspace::read_manifest(root, hub) else {
        return "unknown";
    };
    let Ok(existing) = std::fs::read_to_string(hub.join("AGENTS.md")) else {
        return "unknown";
    };
    let dirs: Vec<_> = manifest
        .dirs
        .iter()
        .map(PathBuf::from)
        .filter(|path| path.is_dir() && super::dir_rule(path, root).is_ok())
        .collect();
    let Some(expected) = render(root, &manifest, &dirs) else {
        return "unknown";
    };
    let normalized = normalize_newlines(&existing);
    if expected == normalized {
        "current"
    } else if managed_suffix_of(&normalized, &manifest).is_some() {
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
    if let Some(rule) = project
        .and_then(|path| project_rule(rules, path))
        .filter(|text| !text.trim().is_empty())
    {
        body.push_str(&format!(
            "\n## Project rules (override global defaults)\n{}\n",
            rule.trim()
        ));
    }
    body
}

pub(super) fn render(root: &Path, manifest: &Manifest, dirs: &[PathBuf]) -> Option<String> {
    let mut next = agents_md(manifest);
    // 多目录工作区尚未确定目标项目，只提供全局规则，避免把某个项目的规则泄露到其他项目。
    let project = match dirs {
        [project] if manifest.dirs.len() == 1 => Some(project.as_path()),
        _ => None,
    };
    let body = body(&load(root).ok()?, project);
    if !body.is_empty() {
        next.push_str(&body);
        next.push_str(&checksum(&body));
    }
    Some(next)
}
