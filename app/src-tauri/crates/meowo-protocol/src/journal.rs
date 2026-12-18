//! 对话日志（journal）：对话模式会话的内容由宿主写进 Meowo 自己的日志库，界面订阅推送，
//! 不再读 CLI 的会话文件。条目种类取自 Orca 的 AgentJournalItemBody（MIT）。
//!
//! 每条条目有稳定的 `id`（同一个 id 再写就是更新）、首次写入时定下的 `ord`（显示顺序），
//! 和每次改动都递增的 `seq`（游标）。推送的是改动过条目的完整当前状态，不是增量：
//! 同一批重复收到，结果一样。

use serde::{Deserialize, Serialize};

use crate::ipc::{PatchFile, ToolDetail, ToolKind};

/// 子任务在会话记录里的位置。两种找法二选一：
/// - `threads` 非空：每个子任务是一条独立的子会话，按这些 id 读（如 Codex 的子线程）；
/// - 否则按 `call_id` 在主会话记录里认这次委派（日志条目 id 和会话记录里的调用 id 不同的 agent 才填，
///   没填就用条目 id 本身）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct SubagentLocator {
    #[serde(rename = "callId", default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional, rename = "callId"))]
    pub call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(type = "Array<string>", optional))]
    pub threads: Vec<String>,
}

impl SubagentLocator {
    /// 这次委派派出了几个子任务：按子会话数算，没有子会话 id 的算 1 个。
    pub fn count(&self) -> u32 {
        (self.threads.len() as u32).max(1)
    }
}

/// 一条日志条目的内容。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JournalBody {
    /// 用户消息、Agent 回复、思考过程。
    Message {
        role: JournalRole,
        text: String,
        /// 还在流式输出时是 running；读不到（历史导入）按 completed 处理。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        state: Option<JournalItemState>,
    },
    /// 工具调用：跑命令、MCP 工具、网页搜索等。
    ToolCall {
        /// 工具名。Meowo 自己的 MCP 工具用全名（`mcp__meowo__offer_choices`），界面据此认出方案卡等。
        name: String,
        /// 语义类别（跑命令、编辑、网页、子任务……），和终端会话的解析同一套。
        #[serde(rename = "toolKind", default)]
        #[cfg_attr(test, ts(rename = "toolKind"))]
        tool_kind: ToolKind,
        /// 结构化详情（命令原文、补丁、图片……），界面展开时用；认不得的工具为 None。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        detail: Option<ToolDetail>,
        /// 给人看的一行：命令原文、工具名加参数摘要。
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        input: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        output: Option<String>,
        state: JournalToolState,
        #[serde(rename = "exitCode", default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional, type = "number", rename = "exitCode"))]
        exit_code: Option<i64>,
        /// 转到后台跑了：state 是 running 时，output 只是「已在后台启动」的回执（后台命令、后台子代理），
        /// 结局要等后台任务结束的通知再写。界面据此把它画成「在跑」，而不是「回合停了还没结果 = 已中断」
        /// （2026-12-05 手机实拍：后台命令还在跑，工具行写着已中断、停靠栏也没有它）。
        /// 显式记一笔而不是看「running 且有输出」：Codex 的命令在跑时输出也是一段段流进来的。
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        #[cfg_attr(test, ts(type = "boolean", optional))]
        background: bool,
        /// 派子代理的调用：展开子任务时去哪找它的过程。由写日志的适配器按自家协议填，
        /// 宿主和界面只读这里，不认各家的 id 格式和字段名。不是派子代理、或旧日志没记的为 None。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        subagent: Option<SubagentLocator>,
    },
    /// 改文件：一次改动里每个文件一份补丁（带分段和增删行数，和终端会话的改动卡同一结构）。
    Diff {
        #[serde(deserialize_with = "patch_files_compat")]
        files: Vec<PatchFile>,
        state: JournalToolState,
    },
    /// 不属于对话本身的一行：清空上下文的分隔线、压缩、计划文档、失败、提示。
    Status {
        text: String,
        /// 失败行的短标签（「回合出错」「需要重新登录」），由适配器按 provider 的错误分类给出；其余为 None。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        label: Option<String>,
        /// clear | compacting（仅运行条）| compaction（完成分隔线）| plan | error | notice | retry；读不懂的按普通提示显示。
        presentation: String,
    },
    /// 一个回合的起止。
    Turn {
        #[serde(rename = "turnId")]
        #[cfg_attr(test, ts(rename = "turnId"))]
        turn_id: String,
        state: JournalTurnState,
        #[serde(rename = "startedAt", default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional, type = "number", rename = "startedAt"))]
        started_at: Option<i64>,
        #[serde(rename = "completedAt", default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional, type = "number", rename = "completedAt"))]
        completed_at: Option<i64>,
    },
    /// Agent 要人决定的一件事：审批（要不要放行一次工具调用）或提问。卡片由这一条驱动：等待时可作答，
    /// 答过、撤回后留作记录，重开会话不会再弹出（条目种类取自 Orca 的 approval/question 条目，MIT）。
    Request {
        /// 审批表里的 request_id：作答走它（桌面、手机同一个）。
        #[serde(rename = "requestId")]
        #[cfg_attr(test, ts(rename = "requestId"))]
        request_id: String,
        /// 条目种类已占用 `kind`，这里叫 requestKind。
        #[serde(rename = "requestKind")]
        #[cfg_attr(test, ts(rename = "requestKind"))]
        request_kind: JournalRequestKind,
        /// Agent 报的工具名（提问是 AskUserQuestion）。
        #[serde(rename = "toolName")]
        #[cfg_attr(test, ts(rename = "toolName"))]
        tool_name: String,
        /// 给人看的一行：Agent 的说明，没有就是工具名。
        title: String,
        /// 工具参数原文（JSON）：卡片据此显示命令、路径、提问题面。
        input: String,
        /// 问的是什么：`plan` = 批准计划（`plan` 字段是计划正文）；其余为空。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        subject: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        plan: Option<String>,
        state: JournalRequestState,
        /// 结局：`allow`、`allow_always`、`deny`，提问是答案（JSON：问题 → 答案）。等待、撤回时为空。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        answer: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "snake_case")]
pub enum JournalRequestKind {
    Approval,
    Question,
}

/// 请求的状态（三态取自 Orca 的 resolution，MIT）：等待作答、已作答、已撤回（回合被中断、进程退出、超时）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "snake_case")]
pub enum JournalRequestState {
    Pending,
    Resolved,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "snake_case")]
pub enum JournalRole {
    User,
    Assistant,
    Reasoning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "snake_case")]
pub enum JournalItemState {
    Running,
    Completed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "snake_case")]
pub enum JournalToolState {
    Running,
    Completed,
    Failed,
    /// 没跑完就被停下（用户停止、进程退出）。是终态不是失败，界面显示「已中断」。
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "snake_case")]
pub enum JournalTurnState {
    Running,
    Completed,
    Interrupted,
    Failed,
}

/// 日志里的一条。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct JournalItem {
    pub id: String,
    /// 显示顺序，首次写入时定下，之后不变。
    #[cfg_attr(test, ts(type = "number"))]
    pub ord: i64,
    /// 最后一次改动时的游标。
    #[cfg_attr(test, ts(type = "number"))]
    pub seq: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub turn_id: Option<String>,
    #[cfg_attr(test, ts(type = "number"))]
    pub created_at: i64,
    #[cfg_attr(test, ts(type = "number"))]
    pub updated_at: i64,
    pub body: JournalBody,
}

/// 推送给界面的一批：改动过条目的完整当前状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct JournalBatch {
    #[cfg_attr(test, ts(type = "number"))]
    pub session_id: i64,
    /// 这一批之后的游标。界面记下它，断档时用 `chat_journal_since` 补齐。
    #[cfg_attr(test, ts(type = "number"))]
    pub cursor: i64,
    /// 这一批之前的游标。界面手里的游标和它对不上就是漏了一批。
    #[cfg_attr(test, ts(type = "number"))]
    pub from: i64,
    pub items: Vec<JournalItem>,
    /// 本页条目所属的回合行（`kind == "turn"`）里，因长回合超过一页而落在分页窗口之前的那些，
    /// 以及仍在运行中的回合行。单独放而不塞进 `items`，免得拉低分页下沿 `floor`（向上翻页会跳过中间条目）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(as = "Option<Vec<JournalItem>>", optional))]
    pub turns: Vec<JournalItem>,
    /// true：界面丢掉手里的全部条目，以这一批为准（快照、清空）。
    #[serde(default)]
    pub reset: bool,
    /// 分页取的（首开的尾部一页、往上翻的前一页）：这一页前面还有更早的条目。推送的批次恒为 false。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(test, ts(as = "Option<bool>", optional))]
    pub has_more: bool,
}

/// 日志库是对话内容的唯一来源，条目结构只做加字段的兼容改动；改形状必须在这里兼容旧形状
/// （或加版本号迁移），否则用户的旧对话会缺条目。
///
/// 旧形状（第一版）：`{path, kind, patch?}`，`patch` 是统一 diff 文本。读成没有分段的
/// [`PatchFile`]，增删行数从文本里数。
fn patch_files_compat<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Vec<PatchFile>, D::Error> {
    use serde::Deserialize;
    let raw = Vec::<serde_json::Value>::deserialize(de)?;
    raw.into_iter()
        .map(|v| {
            if v.get("op").is_some() {
                return serde_json::from_value::<PatchFile>(v).map_err(serde::de::Error::custom);
            }
            let text = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
            let patch = text("patch");
            let count = |sign: char, skip: &str| patch.lines().filter(|l| l.starts_with(sign) && !l.starts_with(skip)).count() as u32;
            Ok(PatchFile {
                path: text("path"),
                op: Some(text("kind")).filter(|k| !k.is_empty()).unwrap_or_else(|| "update".into()),
                move_to: None,
                hunks: Vec::new(),
                added: count('+', "+++"),
                removed: count('-', "---"),
                truncated: false,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn old_diff_shape_still_reads() {
        let old = r#"{"kind":"diff","state":"completed","files":[{"path":"a.txt","kind":"update","patch":"--- a\n+++ b\n@@ -1 +1 @@\n-x\n+y\n+z"}]}"#;
        let body: JournalBody = serde_json::from_str(old).unwrap();
        let JournalBody::Diff { files, .. } = body else { panic!() };
        assert_eq!((files[0].path.as_str(), files[0].op.as_str(), files[0].added, files[0].removed), ("a.txt", "update", 2, 1));
    }

    use super::*;

    #[test]
    fn body_round_trips_with_kind_tag() {
        let body = JournalBody::ToolCall {
            name: "shell".into(),
            tool_kind: ToolKind::Run,
            detail: None,
            title: "ls".into(),
            input: None,
            output: Some("a\n".into()),
            state: JournalToolState::Completed,
            exit_code: Some(0),
            background: false,
            subagent: None,
        };
        let json = serde_json::to_value(&body).unwrap();
        assert_eq!(json["kind"], "tool_call");
        assert_eq!(json["exitCode"], 0);
        assert_eq!(json["toolKind"], "run");
        assert_eq!(serde_json::from_value::<JournalBody>(json).unwrap(), body);
    }

    #[test]
    fn message_without_state_reads_back() {
        let body: JournalBody =
            serde_json::from_str(r#"{"kind":"message","role":"assistant","text":"hi"}"#).unwrap();
        assert_eq!(
            body,
            JournalBody::Message { role: JournalRole::Assistant, text: "hi".into(), state: None }
        );
    }
}
