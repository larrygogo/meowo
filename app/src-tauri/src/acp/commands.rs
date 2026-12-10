//! 对话界面会话里 Agent 自己报的命令目录。
//!
//! 三种协议各报各的，这里统一成 [`ChatCommandDto`] 存在宿主内存里，经
//! `ChatHistoryDto::acp_commands` 随对话页轮询推给前端：
//! - Claude（stream-json）：`initialize` 控制请求的回复带 `commands`（名字、说明、参数提示），握手时就到；
//!   之后 `system` 帧（`init`、`commands_changed`）带 `slash_commands` 与 `skills` 名字，用来区分命令和技能。
//! - ACP：`session/update` 的 `available_commands_update`。
//! - Codex（app-server）：没有命令目录，只有 `skills/list` 报的技能；前面补上宿主执行的 `clear`、`compact`。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use meowo_protocol::ipc::ChatCommandDto;
use serde_json::Value;

/// 目录条数上限：插件可能各带几百个技能，列表与每次轮询都要序列化它。
const MAX_COMMANDS: usize = 1024;
const MAX_NAME: usize = 200;
const MAX_DESCRIPTION: usize = 200;
const MAX_HINT: usize = 100;

fn catalogs() -> &'static Mutex<HashMap<i64, Vec<ChatCommandDto>>> {
    static CATALOGS: OnceLock<Mutex<HashMap<i64, Vec<ChatCommandDto>>>> = OnceLock::new();
    CATALOGS.get_or_init(Default::default)
}

/// 这个会话当前的目录；还没报过为 None。
pub(crate) fn get(session_id: i64) -> Option<Vec<ChatCommandDto>> {
    catalogs().lock().ok()?.get(&session_id).cloned()
}

pub(crate) fn set(session_id: i64, commands: Vec<ChatCommandDto>) {
    if let Ok(mut all) = catalogs().lock() {
        all.insert(session_id, commands);
    }
}

/// 会话进程起来或结束时清掉旧目录，免得新进程报之前显示上一个进程的。
pub(crate) fn forget(session_id: i64) {
    if let Ok(mut all) = catalogs().lock() {
        all.remove(&session_id);
    }
}

fn name_of(value: &Value) -> Option<String> {
    let name = value.as_str()?.trim().trim_start_matches('/');
    (!name.is_empty() && name.chars().count() <= MAX_NAME && !name.chars().any(char::is_whitespace))
        .then(|| name.to_string())
}

fn text_of(value: &Value, max: usize) -> Option<String> {
    let text = value.as_str()?.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return None;
    }
    Some(if text.chars().count() > max {
        let mut cut: String = text.chars().take(max - 1).collect();
        cut.push('…');
        cut
    } else {
        text
    })
}

fn row(name: String, kind: &str, token: &str, description: Option<String>, hint: Option<String>) -> ChatCommandDto {
    ChatCommandDto {
        name,
        kind: kind.to_string(),
        token: token.to_string(),
        description,
        argument_hint: hint,
    }
}

fn push_unique(out: &mut Vec<ChatCommandDto>, entry: ChatCommandDto) {
    if out.len() < MAX_COMMANDS && !out.iter().any(|c| c.name == entry.name && c.token == entry.token) {
        out.push(entry);
    }
}

/// Claude 握手回复里的 `commands`：`[{name, description, argumentHint}]`。分不清命令还是技能，先都记成命令，
/// 等 `system` 帧的 `skills` 名单再改。
pub(crate) fn claude_initialize(response: &Value) -> Option<Vec<ChatCommandDto>> {
    let list = response.get("commands")?.as_array()?;
    let mut out = Vec::new();
    for entry in list {
        let Some(name) = name_of(&entry["name"]) else { continue };
        push_unique(
            &mut out,
            row(
                name,
                "command",
                "/",
                text_of(&entry["description"], MAX_DESCRIPTION),
                text_of(&entry["argumentHint"], MAX_HINT),
            ),
        );
    }
    Some(out)
}

/// Claude 的 `system` 帧（`init`、`commands_changed`）。带名字数组时以它为准：保留握手回复里的说明，
/// `skills` 里有的标成技能；只带描述符数组（`commands`）时整份换掉。不是目录帧返回 None。
pub(crate) fn claude_system(message: &Value, known: Option<&[ChatCommandDto]>) -> Option<Vec<ChatCommandDto>> {
    let subtype = message["subtype"].as_str()?;
    if subtype != "init" && subtype != "commands_changed" {
        return None;
    }
    let Some(names) = message["slash_commands"].as_array() else {
        return message.get("commands").and_then(|_| claude_initialize(message));
    };
    let skills: Vec<String> = message["skills"]
        .as_array()
        .map(|s| s.iter().filter_map(name_of).collect())
        .unwrap_or_default();
    let described = |name: &str| known.and_then(|k| k.iter().find(|c| c.name == name));
    let mut out = Vec::new();
    for name in names.iter().filter_map(name_of) {
        let prior = described(&name);
        let kind = if skills.contains(&name) { "skill" } else { "command" };
        push_unique(
            &mut out,
            row(
                name.clone(),
                kind,
                "/",
                prior.and_then(|c| c.description.clone()),
                prior.and_then(|c| c.argument_hint.clone()),
            ),
        );
    }
    Some(out)
}

/// ACP `available_commands_update` 的 `availableCommands`：`[{name, description, input: {hint}}]`。
/// `withheld` 里的命令（插件声明对话里不给用的）不列出。
pub(crate) fn acp_available(update: &Value, withheld: &[&str]) -> Option<Vec<ChatCommandDto>> {
    let list = update.get("availableCommands")?.as_array()?;
    let mut out = Vec::new();
    for entry in list {
        let Some(name) = name_of(&entry["name"]) else { continue };
        if withheld.iter().any(|w| w.eq_ignore_ascii_case(&name)) {
            continue;
        }
        push_unique(
            &mut out,
            row(
                name,
                "command",
                "/",
                text_of(&entry["description"], MAX_DESCRIPTION),
                text_of(&entry["input"]["hint"], MAX_HINT),
            ),
        );
    }
    Some(out)
}

/// Codex `skills/list` 的回复：`{data: [{cwd, skills: [{name, path, description, enabled, interface}]}]}`。
/// 取与会话目录相同的那一项（只有一项时直接用）。目录前面补宿主执行的 `clear`、`compact`：
/// app-server 没有斜杠命令，目录里只有技能。
pub(crate) fn codex_skills(response: &Value, cwd: &str) -> Vec<ChatCommandDto> {
    let mut out = vec![
        row("clear".into(), "command", "/", None, None),
        row("compact".into(), "command", "/", None, None),
    ];
    let data = response["data"].as_array().cloned().unwrap_or_default();
    let same = |a: &str| normalize(a) == normalize(cwd);
    let entry = data
        .iter()
        .find(|d| d["cwd"].as_str().is_some_and(same))
        .or_else(|| (data.len() == 1).then(|| &data[0]));
    let skills = entry.and_then(|e| e["skills"].as_array()).cloned().unwrap_or_default();
    for skill in skills {
        if skill["enabled"] == Value::Bool(false) {
            continue;
        }
        let Some(name) = name_of(&skill["name"]) else { continue };
        let description = text_of(&skill["interface"]["shortDescription"], MAX_DESCRIPTION)
            .or_else(|| text_of(&skill["shortDescription"], MAX_DESCRIPTION))
            .or_else(|| text_of(&skill["description"], MAX_DESCRIPTION));
        push_unique(&mut out, row(name, "skill", "$", description, None));
    }
    out
}

/// Codex 技能的文件路径（`turn/start` 带上 `{type:"skill", name, path}` 才算调用技能）。
pub(crate) fn codex_skill_paths(response: &Value) -> HashMap<String, String> {
    let mut paths = HashMap::new();
    for entry in response["data"].as_array().into_iter().flatten() {
        for skill in entry["skills"].as_array().into_iter().flatten() {
            if let (Some(name), Some(path)) = (name_of(&skill["name"]), skill["path"].as_str()) {
                paths.entry(name).or_insert_with(|| path.to_string());
            }
        }
    }
    paths
}

/// 消息里用 `$名字` 点到的技能（按出现顺序、去重），只认目录里有的。
pub(crate) fn mentioned_skills<'a>(text: &str, known: &'a HashMap<String, String>) -> Vec<(&'a str, &'a str)> {
    let mut out: Vec<(&str, &str)> = Vec::new();
    for word in text.split(|c: char| c.is_whitespace()) {
        let Some(name) = word.strip_prefix('$') else { continue };
        let name = name.trim_end_matches([',', '.', '，', '。', ';', ':', '!', '?']);
        if let Some((k, v)) = known.get_key_value(name) {
            if !out.iter().any(|(n, _)| *n == k.as_str()) {
                out.push((k.as_str(), v.as_str()));
            }
        }
    }
    out
}

/// KAP `GET /api/v1/sessions/{id}/skills` 的回复：`{skills: [{name, description?, path?, scopes?}]}`。
/// 前面补宿主路由的 `clear`、`compact`、`undo`；仅限 `tui` 作用域的技能不列进对话页。
pub(crate) fn kap_skills(response: &Value) -> Vec<ChatCommandDto> {
    let mut out = vec![
        row("clear".into(), "command", "/", None, None),
        row("compact".into(), "command", "/", None, None),
        row("undo".into(), "command", "/", None, None),
    ];
    for skill in response["skills"].as_array().into_iter().flatten() {
        let tui_only = skill["scopes"]
            .as_array()
            .is_some_and(|s| !s.is_empty() && s.iter().all(|v| v.as_str() == Some("tui")));
        if tui_only {
            continue;
        }
        let Some(name) = name_of(&skill["name"]) else { continue };
        let description = text_of(&skill["description"], MAX_DESCRIPTION);
        push_unique(&mut out, row(name, "skill", "/", description, None));
    }
    out
}

/// KAP 技能名 → 文件路径（`POST /sessions/{id}/skills/{name}:activate` 或 prompt.skills 查表用）。
pub(crate) fn kap_skill_paths(response: &Value) -> HashMap<String, String> {
    let mut paths = HashMap::new();
    for skill in response["skills"].as_array().into_iter().flatten() {
        if let Some(name) = name_of(&skill["name"]) {
            let path = skill["path"].as_str().unwrap_or("").to_string();
            paths.entry(name).or_insert(path);
        }
    }
    paths
}

fn normalize(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn claude_initialize_reads_described_commands() {
        let got = claude_initialize(&json!({"commands": [
            {"name": "compact", "description": "Clear  history\nbut keep a summary", "argumentHint": "<instructions>"},
            {"name": "bad name"},
            {"name": "review", "description": ""},
        ]}))
        .unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].name, "compact");
        assert_eq!(got[0].description.as_deref(), Some("Clear history but keep a summary"));
        assert_eq!(got[0].argument_hint.as_deref(), Some("<instructions>"));
        assert_eq!(got[1].description, None);
    }

    #[test]
    fn claude_system_marks_skills_and_keeps_descriptions() {
        let known = claude_initialize(&json!({"commands": [{"name": "compact", "description": "Compact"}]})).unwrap();
        let got = claude_system(
            &json!({"type": "system", "subtype": "init", "slash_commands": ["compact", "docs"], "skills": ["docs"]}),
            Some(&known),
        )
        .unwrap();
        assert_eq!(got[0].kind, "command");
        assert_eq!(got[0].description.as_deref(), Some("Compact"));
        assert_eq!(got[1].kind, "skill");
        assert!(claude_system(&json!({"type": "system", "subtype": "status"}), None).is_none());
    }

    #[test]
    fn acp_update_skips_withheld_commands() {
        let got = acp_available(
            &json!({"sessionUpdate": "available_commands_update", "availableCommands": [
                {"name": "logout", "description": "Sign out"},
                {"name": "compact", "description": "Compact", "input": {"hint": "[focus]"}},
            ]}),
            &["logout"],
        )
        .unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].argument_hint.as_deref(), Some("[focus]"));
    }

    #[test]
    fn codex_skills_pick_the_session_folder_and_lead_with_host_commands() {
        let response = json!({"data": [
            {"cwd": "D:/other", "skills": [{"name": "x", "path": "/x"}]},
            {"cwd": "C:\\Work\\repo\\", "skills": [
                {"name": "pdf", "path": "/s/pdf/SKILL.md", "interface": {"shortDescription": "Read PDFs"}},
                {"name": "off", "path": "/s/off", "enabled": false},
            ]},
        ]});
        let got = codex_skills(&response, "c:/work/repo");
        let names: Vec<_> = got.iter().map(|c| (c.name.as_str(), c.token.as_str())).collect();
        assert_eq!(names, [("clear", "/"), ("compact", "/"), ("pdf", "$")]);
        assert_eq!(got[2].description.as_deref(), Some("Read PDFs"));
        let paths = codex_skill_paths(&response);
        assert_eq!(
            mentioned_skills("use $pdf, then $pdf and $nope", &paths),
            [("pdf", "/s/pdf/SKILL.md")]
        );
    }
}
