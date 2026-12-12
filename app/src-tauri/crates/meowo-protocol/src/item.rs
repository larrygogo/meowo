//! 工作区「事项」（主线）的跨边界 DTO。
//! 供宿主 Tauri 命令、远程桥和前端共用；经 ts-rs 导出到 `app/src/generated/contracts/`。

use serde::{Deserialize, Serialize};

/// 事项附件（图片/文件/链接）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ItemAttachmentDto {
    /// "image" | "file" | "url"
    pub kind: String,
    pub path: String,
    pub name: String,
}

/// 事项关联的一条会话（主会话或子会话）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ItemSessionLinkDto {
    #[cfg_attr(test, ts(type = "number"))]
    pub item_id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    pub session_id: i64,
    /// "main" | "child"
    pub role: String,
    pub summary: String,
    #[cfg_attr(test, ts(type = "number"))]
    pub created_at: i64,
}

/// AI 同步维护的进展台账条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ItemLedgerEntryDto {
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    pub item_id: i64,
    pub external_id: Option<String>,
    pub text: String,
    pub note: String,
    /// "open" | "active" | "done" | "dropped"
    pub status: String,
    #[cfg_attr(test, ts(type = "number"))]
    pub order_idx: i64,
    #[cfg_attr(test, ts(type = "number"))]
    pub created_at: i64,
    #[cfg_attr(test, ts(type = "number"))]
    pub updated_at: i64,
}

/// 前端提交/同步进展台账时的单条输入。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ItemLedgerInputDto {
    #[serde(default)]
    pub external_id: Option<String>,
    pub text: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub status: String,
}

/// 事项完整 DTO（含附件、关联会话列表、进展台账）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ItemDto {
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    pub workspace_cwd: String,
    pub title: String,
    pub note: String,
    pub plan: String,
    pub conclusion: String,
    pub attachments: Vec<ItemAttachmentDto>,
    pub source_label: String,
    #[cfg_attr(test, ts(type = "number | null"))]
    pub source_session_id: Option<i64>,
    pub done: bool,
    #[cfg_attr(test, ts(type = "number | null"))]
    pub done_at: Option<i64>,
    #[cfg_attr(test, ts(type = "number"))]
    pub created_at: i64,
    #[cfg_attr(test, ts(type = "number"))]
    pub updated_at: i64,
    pub sessions: Vec<ItemSessionLinkDto>,
    pub ledger: Vec<ItemLedgerEntryDto>,
}

/// 拆出独立事项的返回：更新后的父事项 + 新创建的未开始事项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ItemSplitResultDto {
    pub parent: ItemDto,
    pub created: ItemDto,
}
