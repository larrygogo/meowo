//! Claude Code 自己的模型清单：`claude -p --input-format stream-json` 收到 `list_models` 控制请求，
//! 不调模型、不花额度，原样回 `/model` 选择器里的那份（2.1.333 实测 14 项，与 CLI 菜单逐条一致）。
//!
//! 清单跟着账号走（订阅档能用哪些型号由服务端定），写死在插件里的别名必然过时，所以先问 CLI；
//! 老版本 CLI 不认这个请求时回 error，解析出空表，调用方退回 catalog.rs 读可执行文件的结果。
//!
//! 回包形状（2.1.333）：`{"type":"control_response","response":{"subtype":"success",
//! "response":{"models":[{"value":"default","displayName":"Default (recommended)",
//! "description":"Opus 5.5 · Best for everyday, complex tasks"},{"value":"opus","displayName":"Opus 5.5",…},
//! {"value":"claude-opus-4-8","displayName":"Opus 4.8",…}]}}}`。`disabled` 的占位行（要求升级 CLI 的）不列。

/// 追加在启动 argv 后的参数。stream-json 输出必须带 `--verbose`；不加载 MCP、关掉全部 hook——
/// 否则这次探测会被 Meowo 自己的 SessionStart hook 当成一个新会话记进看板。
pub(super) const ARGS: &[&str] = &[
    "-p",
    "--input-format",
    "stream-json",
    "--output-format",
    "stream-json",
    "--verbose",
    "--strict-mcp-config",
    "--settings",
    r#"{"disableAllHooks":true}"#,
];

pub(super) const REQUEST: &str =
    "{\"type\":\"control_request\",\"request_id\":\"meowo-models\",\"request\":{\"subtype\":\"list_models\"}}\n";

/// 解析回包。`default` 行不单列（Meowo 的「默认」档就是不传 --model），它说明里的型号名
/// （`Opus 5.5 · …` 的前半）用来标出默认会跑哪一个。
pub(super) fn parse(output: &str) -> Vec<crate::ModelCatalogEntry> {
    let Some(models) = output.lines().find_map(|line| {
        let value: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
        if value.get("type")?.as_str()? != "control_response" {
            return None;
        }
        value
            .pointer("/response/response/models")?
            .as_array()
            .cloned()
    }) else {
        return Vec::new();
    };
    let mut default_label = None;
    let mut entries: Vec<crate::ModelCatalogEntry> = Vec::new();
    for model in &models {
        if model.get("disabled").and_then(serde_json::Value::as_bool) == Some(true) {
            continue;
        }
        let Some(id) = model
            .get("value")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
        else {
            continue;
        };
        if id.is_empty() {
            continue;
        }
        if id == "default" {
            default_label = model
                .get("description")
                .and_then(serde_json::Value::as_str)
                .and_then(|text| text.split('\u{b7}').next())
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty());
            continue;
        }
        if entries.iter().any(|entry| entry.id == id) {
            continue;
        }
        let label = model
            .get("displayName")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .unwrap_or(id);
        let mut entry = crate::ModelCatalogEntry::new(id, label);
        // 历史对话没有实时握手。2026-12-19 本机 list_models 与握手一样会给每个型号单独的档位。
        if model["supportsEffort"] != false {
            entry.efforts = model["supportedEffortLevels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(serde_json::Value::as_str)
                .filter(|level| !level.is_empty())
                .take(16)
                .map(str::to_owned)
                .collect();
        }
        entries.push(entry);
    }
    if let Some(name) = default_label {
        if let Some(entry) = entries.iter_mut().find(|entry| entry.label == name) {
            entry.is_default = true;
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2.1.333 真机回包节选（本机实测，顺序与 CLI 的 /model 菜单一致）。
    const REPLY: &str = r#"{"type":"control_response","response":{"subtype":"success","request_id":"meowo-models","response":{"models":[{"value":"default","displayName":"Default (recommended)","description":"Opus 5.5 · Best for everyday, complex tasks"},{"value":"opus","displayName":"Opus 5.5","description":"For complex work and everyday tasks"},{"value":"fable","displayName":"Fable 5.2"},{"value":"claude-fable-5-1","displayName":"Fable 5.1"},{"value":"claude-haiku-4-5-20251001","displayName":"Haiku 4.5"},{"value":"claude-opus-4-8","displayName":"Opus 4.8"},{"value":"cc-update-required-1","displayName":"Update Claude Code","disabled":true}]}}}"#;

    #[test]
    fn lists_models_in_cli_order_without_default_and_disabled_rows() {
        let entries = parse(&format!("{{\"type\":\"system\"}}\n{REPLY}\n"));
        let pairs: Vec<_> = entries
            .iter()
            .map(|e| (e.id.as_str(), e.label.as_str()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("opus", "Opus 5.5"),
                ("fable", "Fable 5.2"),
                ("claude-fable-5-1", "Fable 5.1"),
                ("claude-haiku-4-5-20251001", "Haiku 4.5"),
                ("claude-opus-4-8", "Opus 4.8"),
            ]
        );
        // 默认行说明里的「Opus 5.5」标在 opus 上，其余不标。
        let defaults: Vec<_> = entries
            .iter()
            .filter(|e| e.is_default)
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(defaults, vec!["opus"]);
    }

    /// 老版本 CLI 不认 list_models：回 error、没有 models，解析成空表让调用方兜底。
    #[test]
    fn old_cli_error_reply_is_empty() {
        let reply = r#"{"type":"control_response","response":{"subtype":"error","error":"Unknown subtype"}}"#;
        assert!(parse(reply).is_empty());
        assert!(parse("not json\n").is_empty());
    }

    #[test]
    fn retains_only_supported_effort_levels_for_each_model() {
        let reply = serde_json::json!({"type":"control_response","response":{"response":{"models":[
            {"value":"opus","supportsEffort":true,"supportedEffortLevels":["low","medium","high","xhigh","max"]},
            {"value":"custom","supportsEffort":false,"supportedEffortLevels":["low","high"]},
            {"value":"other"}
        ]}}});
        let entries = parse(&reply.to_string());
        assert_eq!(entries[0].efforts, ["low", "medium", "high", "xhigh", "max"]);
        assert!(entries[1].efforts.is_empty());
        assert!(entries[2].efforts.is_empty());
    }

    #[test]
    fn request_is_one_json_line() {
        let value: serde_json::Value = serde_json::from_str(REQUEST.trim_end()).unwrap();
        assert_eq!(value["request"]["subtype"], "list_models");
        assert!(REQUEST.ends_with('\n'));
    }
}
