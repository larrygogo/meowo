//! 桌面委派。身份由宿主从调用通道取得，操作输入不允许夹带发送者或接收者。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub enum DelegationState {
    Reserved,
    Running,
    Idle,
    Waiting,
    Submitted,
    Failed,
    Pausing,
    Paused,
    Stopping,
    Stopped,
    Accepted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub enum DelegationKind {
    Request,
    Progress,
    Idle,
    Question,
    Answer,
    Result,
    Failure,
    Revise,
    Pause,
    Resume,
    Stop,
    Accept,
    // 主会话核对交付后结束任务，不能记作用户验收。
    Complete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub enum DelegationDelivery {
    Pending,
    Claimed,
    Acked,
    Stale,
    Recorded,
}

/// 侧栏归属判定。普通会话和委派子会话共用 sessions 表，不能靠是否存在标题或进程
/// 猜测归属，否则旧数据、重启和搜索会把子会话重新混进普通列表。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub enum DelegationSessionKind {
    Independent,
    DelegatedChild,
    OrphanChild,
}

/// 会话层级索引的单行结果。它只描述归属，不携带任务正文或交接事件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DelegationSessionLink {
    #[cfg_attr(test, ts(type = "number"))]
    pub session_id: i64,
    pub kind: DelegationSessionKind,
    #[cfg_attr(test, ts(type = "number | null"))]
    pub parent_id: Option<i64>,
    pub dispatch_id: Option<String>,
    pub task_id: Option<String>,
    pub state: Option<DelegationState>,
    /// 仅孤立子会话提供原因，便于界面保留可理解的历史入口。
    pub orphan_reason: Option<String>,
}

/// 仅供宿主对账。未收到确切回执时，不能擅自重发。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryOutcome {
    Delivered,
    NotDelivered,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DelegationAction {
    pub id: String,
    pub dispatch_id: String,
    pub version: u32,
    pub kind: DelegationKind,
    pub body: String,
    pub evidence: Option<String>,
    /// 用户随答复/补充附带的文件或图片路径（仅桌面/手动提交携带）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(as = "Option<Vec<String>>", optional))]
    pub attachments: Vec<String>,
}

/// 仅限用户从执行者输入框手动调整模型、思考档或权限档；不向协调或执行者工具暴露。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DelegationSettingsUpdate {
    pub dispatch_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub model: Option<String>,
    /// `Some("")` 表示恢复该模型默认档，`None` 表示不变。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub permission_mode: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct DelegationEvent {
    pub id: String,
    pub dispatch_id: String,
    pub version: u32,
    pub kind: DelegationKind,
    pub body: String,
    pub evidence: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(as = "Option<Vec<String>>", optional))]
    pub attachments: Vec<String>,
    #[cfg_attr(test, ts(type = "number"))]
    pub created_at: i64,
    pub delivery: DelegationDelivery,
    pub claim_id: Option<String>,
    #[cfg_attr(test, ts(type = "number | null"))]
    pub target_id: Option<i64>,
    #[cfg_attr(test, ts(type = "number"))]
    pub sender_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct Delegation {
    pub run_id: String,
    pub task_id: String,
    /// 主会话内从 1 起的编号，按派发先后排，重派和重启都不变。
    pub number: u32,
    #[cfg_attr(test, ts(type = "number"))]
    pub parent_id: i64,
    #[cfg_attr(test, ts(type = "number | null"))]
    pub child_id: Option<i64>,
    pub child_native_id: Option<String>,
    pub dispatch_id: String,
    pub version: u32,
    pub generation: u32,
    pub goal: String,
    pub cwd: String,
    pub profile_id: Option<String>,
    pub provider: String,
    // 旧版任务没有实测模型。只能显示历史，不能用本次的默认值补齐。
    pub model: Option<String>,
    pub workspace_write: bool,
    /// 用户手动切换后记住的权限档（不含计划模式）；为空表示沿用派发时的默认档。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub permission_mode: Option<String>,
    /// 用户手动切换后记住的思考档；为空表示模型默认。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub effort: Option<String>,
    pub state: DelegationState,
    pub can_reassign: bool,
    // 仅供界面展示当前送达阻塞。账号恢复后重新计算，不把暂时的原因写成永久失败。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub delivery_blocked: Option<String>,
    pub events: Vec<DelegationEvent>,
}

impl Delegation {
    /// 旧版投递可能已被合并，但它承载的限制仍有效。快照已按任务内的事件序号跨代排序。
    pub fn instructions(&self) -> impl Iterator<Item = &DelegationEvent> {
        self.events.iter().filter(|e| {
            matches!(e.kind, DelegationKind::Answer | DelegationKind::Revise)
                || (e.kind == DelegationKind::Resume && !e.body.is_empty())
        })
    }
}
