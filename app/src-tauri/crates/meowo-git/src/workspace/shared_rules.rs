use super::{agents_md, render_agents_md, Manifest};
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

// 本机旧版工作区的会话说明缺少记忆指引，仍需逐字核对其余模板和规则校验值。
fn managed_file(existing: &str, manifest: &Manifest) -> bool {
    use meowo_protocol::runtime_context::{PREVIOUS_SESSION, SESSION};
    const LEGACY_SESSION: &str = "首次回复、恢复会话或切换设备后，调用 session_context 查询当前对话或终端模式和设备状态。终端模式下用纯文本说明结果和下一步，直接列出选项让用户回复，避免依赖对话卡片。以下卡片建议适用于对话模式。";
    let current = agents_md(manifest);
    existing.strip_prefix(&current).is_some_and(managed_suffix)
        || existing == render_agents_md(manifest, false)
        || existing.strip_prefix(&current.replacen(SESSION, PREVIOUS_SESSION, 1)).is_some_and(managed_suffix)
        || existing.strip_prefix(&current.replacen(SESSION, LEGACY_SESSION, 1)).is_some_and(managed_suffix)
}

pub(super) fn refresh(root: &Path, hub: &Path, manifest: &Manifest, dirs: &[PathBuf]) {
    let instructions = hub.join("AGENTS.md");
    let Ok(existing) = std::fs::read_to_string(&instructions) else { return };
    if !managed_file(&existing, manifest) {
        return;
    }
    if let Some(rendered) = render(root, manifest, dirs).filter(|text| text != &existing) {
        let _ = crate::fsutil::write_atomic(&instructions, &rendered);
    }
}

pub fn direct(root: &Path, cwd: &Path) -> String {
    if cwd.starts_with(root) || !cwd.is_absolute() {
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
    if expected == existing {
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
    let project_rule = project.and_then(|path| rules.projects.get(path));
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
    let body = body(&load(root).ok()?, project);
    if !body.is_empty() {
        next.push_str(&body);
        next.push_str(&checksum(&body));
    }
    Some(next)
}
