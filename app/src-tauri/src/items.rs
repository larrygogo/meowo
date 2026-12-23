//! 工作区「事项」（主线）的 Tauri 命令与 MCP 工具处理。
//!
//! 职责划分：
//! - Tauri 命令（供桌面与手机远程桥共用）：增删改查、标记完成/重开、绑定会话、台账状态更新、
//!   拆成独立事项、合并两条事项、持久化保存事项截图。
//! - MCP 工具（`add_item` / `update_item` / `finish_item`）：由 Agent 经 broker 调用。
//!   来源 `source_label` 一律由宿主按 `session_id` 自动填写，Agent 无法伪造；`update_item` /
//!   `finish_item` 只允许操作当前会话关联的事项（越权直接拒绝）。

use std::path::Path;

use base64::Engine as _;
use meowo_agent::images::{self, ImageKind};
use meowo_protocol::item::{
    ItemAttachmentDto, ItemDto, ItemLedgerEntryDto, ItemSessionLinkDto, ItemSplitResultDto,
};
use meowo_store::{
    ItemAttachment, ItemLedgerEntry, ItemLedgerInput, ItemPatch, ItemRecord, ItemSessionLink,
    NewItemInput, Store,
};
use serde_json::{json, Value};
use tauri::Manager;

use crate::watch::emit_board_changed;
use crate::{db_path, now_ms, open_store};

/// 对话回执末尾给前端识别的标记（`ItemEventLine.tsx` 按此解析并渲染简洁确认行）。
pub(crate) const ITEM_MARKER: &str = "[Item: ";

const TITLE_MAX_CHARS: usize = 160;
const NOTE_MAX_CHARS: usize = 20_000;
const PLAN_MAX_CHARS: usize = 8_000;
const CONCLUSION_MAX_CHARS: usize = 8_000;
const MAX_LEDGER_ENTRIES: usize = 100;
const MAX_ATTACHMENTS: usize = 12;

pub(crate) fn to_dto(record: ItemRecord) -> ItemDto {
    ItemDto {
        id: record.id,
        workspace_cwd: record.workspace_cwd,
        title: record.title,
        note: record.note,
        plan: record.plan,
        conclusion: record.conclusion,
        attachments: record
            .attachments
            .into_iter()
            .map(|a| ItemAttachmentDto {
                kind: a.kind,
                path: a.path,
                name: a.name,
            })
            .collect(),
        source_label: record.source_label,
        source_session_id: record.source_session_id,
        done: record.done,
        done_at: record.done_at,
        created_at: record.created_at,
        updated_at: record.updated_at,
        sessions: record
            .sessions
            .into_iter()
            .map(|s: ItemSessionLink| ItemSessionLinkDto {
                item_id: s.item_id,
                session_id: s.session_id,
                role: s.role,
                summary: s.summary,
                created_at: s.created_at,
            })
            .collect(),
        ledger: record
            .ledger
            .into_iter()
            .map(|e: ItemLedgerEntry| ItemLedgerEntryDto {
                id: e.id,
                item_id: e.item_id,
                external_id: e.external_id,
                text: e.text,
                note: e.note,
                status: e.status,
                order_idx: e.order_idx,
                created_at: e.created_at,
                updated_at: e.updated_at,
            })
            .collect(),
    }
}

/// 把附件里的本地图片落盘到 Meowo 持久图片目录（`~/.meowo/images/sent`），避免新建页粘贴进 `$TEMP/meowo-paste`
/// 的草稿图被系统清理后变裂图；非图片文件与已经在持久目录里的图保持原路径。
fn persist_draft_attachments(list: Vec<ItemAttachmentDto>) -> Vec<ItemAttachment> {
    let root = images::images_root();
    list.into_iter()
        .take(MAX_ATTACHMENTS)
        .filter(|a| !a.path.trim().is_empty())
        .map(|a| {
            let raw_path = a.path.trim().to_string();
            let raw_name = a.name.trim().to_string();
            let kind = if a.kind.trim().is_empty() {
                "file".to_string()
            } else {
                a.kind.trim().to_string()
            };
            let persisted_path = if kind == "image" {
                root.as_ref()
                    .and_then(|r| {
                        let src = Path::new(&raw_path);
                        if src.starts_with(r) {
                            return None;
                        }
                        images::store_file_in(r, ImageKind::Sent, src).ok()
                    })
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or(raw_path)
            } else {
                raw_path
            };
            let name = if raw_name.is_empty() {
                Path::new(&persisted_path)
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                raw_name
            };
            ItemAttachment {
                kind,
                path: persisted_path,
                name,
            }
        })
        .collect()
}

fn clamp_chars(s: &str, max: usize) -> String {
    s.trim().chars().take(max).collect()
}

fn store_err(e: impl std::fmt::Display) -> String {
    format!("item/store_failed: {e}")
}

fn notify(app: &tauri::AppHandle) {
    emit_board_changed(app, "items");
}

// ── Tauri 命令（桌面与手机远程页共用） ──

#[tauri::command]
pub(crate) async fn item_list(
    workspace_cwd: Option<String>,
    include_done: Option<bool>,
) -> Result<Vec<ItemDto>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let store = open_store(&db_path())?;
        let rows = store
            .list_items(workspace_cwd.as_deref(), include_done.unwrap_or(true))
            .map_err(store_err)?;
        Ok(rows.into_iter().map(to_dto).collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn item_get(id: i64) -> Result<Option<ItemDto>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let store = open_store(&db_path())?;
        Ok(store.get_item(id).map_err(store_err)?.map(to_dto))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn item_create(
    app: tauri::AppHandle,
    workspace_cwd: String,
    title: String,
    note: Option<String>,
    attachments: Option<Vec<ItemAttachmentDto>>,
) -> Result<ItemDto, String> {
    let ws = workspace_cwd.trim().to_string();
    if ws.is_empty() {
        return Err("item/workspace_required".to_string());
    }
    let clean_title = clamp_chars(&title, TITLE_MAX_CHARS);
    if clean_title.is_empty() {
        return Err("item/title_empty".to_string());
    }
    let clean_note = clamp_chars(note.as_deref().unwrap_or(""), NOTE_MAX_CHARS);
    let raw_atts = attachments.unwrap_or_default();
    let created = tauri::async_runtime::spawn_blocking(move || {
        let atts = persist_draft_attachments(raw_atts);
        let store = open_store(&db_path())?;
        let rec = store
            .create_item(
                NewItemInput {
                    workspace_cwd: ws,
                    title: clean_title,
                    note: clean_note,
                    attachments: atts,
                    source_label: String::new(),
                    source_session_id: None,
                },
                now_ms(),
            )
            .map_err(store_err)?;
        Ok::<ItemDto, String>(to_dto(rec))
    })
    .await
    .map_err(|e| e.to_string())??;
    notify(&app);
    Ok(created)
}

#[tauri::command]
pub(crate) async fn item_update(
    app: tauri::AppHandle,
    id: i64,
    title: Option<String>,
    note: Option<String>,
    plan: Option<String>,
    conclusion: Option<String>,
    attachments: Option<Vec<ItemAttachmentDto>>,
) -> Result<ItemDto, String> {
    let title = match title {
        Some(t) => {
            let clean = clamp_chars(&t, TITLE_MAX_CHARS);
            if clean.is_empty() {
                return Err("item/title_empty".to_string());
            }
            Some(clean)
        }
        None => None,
    };
    let raw_atts = attachments;
    let updated = tauri::async_runtime::spawn_blocking(move || {
        let patch = ItemPatch {
            title,
            note: note.map(|s| clamp_chars(&s, NOTE_MAX_CHARS)),
            plan: plan.map(|s| clamp_chars(&s, PLAN_MAX_CHARS)),
            conclusion: conclusion.map(|s| clamp_chars(&s, CONCLUSION_MAX_CHARS)),
            attachments: raw_atts.map(persist_draft_attachments),
        };
        let store = open_store(&db_path())?;
        store
            .update_item(id, patch, now_ms())
            .map_err(store_err)?
            .map(to_dto)
            .ok_or_else(|| "item/not_found".to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    notify(&app);
    Ok(updated)
}

#[tauri::command]
pub(crate) async fn item_set_done(
    app: tauri::AppHandle,
    id: i64,
    done: bool,
    conclusion: Option<String>,
) -> Result<ItemDto, String> {
    let clean_conclusion = conclusion.map(|s| clamp_chars(&s, CONCLUSION_MAX_CHARS));
    let updated = tauri::async_runtime::spawn_blocking(move || {
        let store = open_store(&db_path())?;
        store
            .set_item_done(id, done, clean_conclusion.as_deref(), now_ms())
            .map_err(store_err)?
            .map(to_dto)
            .ok_or_else(|| "item/not_found".to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    notify(&app);
    Ok(updated)
}

#[tauri::command]
pub(crate) async fn item_delete(app: tauri::AppHandle, id: i64) -> Result<(), String> {
    let deleted = tauri::async_runtime::spawn_blocking(move || {
        let store = open_store(&db_path())?;
        store.delete_item(id).map_err(store_err)
    })
    .await
    .map_err(|e| e.to_string())??;
    if !deleted {
        return Err("item/not_found".to_string());
    }
    notify(&app);
    Ok(())
}

#[tauri::command]
pub(crate) async fn item_link_session(
    app: tauri::AppHandle,
    item_id: i64,
    session_id: i64,
    role: Option<String>,
    summary: Option<String>,
) -> Result<ItemDto, String> {
    let ptys = app.state::<crate::AppState>().ptys.clone();
    let updated = tauri::async_runtime::spawn_blocking(move || {
        let store = open_store(&db_path())?;
        store
            .link_item_session(
                item_id,
                || ptys.binding(session_id).unwrap_or(session_id),
                role.as_deref(),
                summary.as_deref(),
                now_ms(),
            )
            .map_err(store_err)?
            .map(to_dto)
            .ok_or_else(|| "item/not_found".to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    notify(&app);
    Ok(updated)
}

#[tauri::command]
pub(crate) async fn item_set_ledger_status(
    app: tauri::AppHandle,
    item_id: i64,
    entry_id: i64,
    status: String,
    note: Option<String>,
) -> Result<ItemDto, String> {
    let updated = tauri::async_runtime::spawn_blocking(move || {
        let store = open_store(&db_path())?;
        store
            .set_ledger_entry_status(item_id, entry_id, &status, note.as_deref(), now_ms())
            .map_err(store_err)?
            .map(to_dto)
            .ok_or_else(|| "item/not_found".to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    notify(&app);
    Ok(updated)
}

#[tauri::command]
pub(crate) async fn item_split_ledger(
    app: tauri::AppHandle,
    item_id: i64,
    entry_id: i64,
) -> Result<ItemSplitResultDto, String> {
    let res = tauri::async_runtime::spawn_blocking(move || {
        let store = open_store(&db_path())?;
        let Some((parent, created)) = store
            .split_ledger_entry(item_id, entry_id, "已拆成独立事项", "拆自 ", now_ms())
            .map_err(store_err)?
        else {
            return Err("item/not_found".to_string());
        };
        Ok(ItemSplitResultDto {
            parent: to_dto(parent),
            created: to_dto(created),
        })
    })
    .await
    .map_err(|e| e.to_string())??;
    notify(&app);
    Ok(res)
}

#[tauri::command]
pub(crate) async fn item_merge(
    app: tauri::AppHandle,
    target_id: i64,
    source_id: i64,
) -> Result<ItemDto, String> {
    if target_id == source_id {
        return Err("item/merge_same".to_string());
    }
    let merged = tauri::async_runtime::spawn_blocking(move || {
        let store = open_store(&db_path())?;
        let Some(source) = store.get_item(source_id).map_err(store_err)? else {
            return Err("item/not_found".to_string());
        };
        let label = format!("已合并 {}", source.title);
        store
            .merge_items(target_id, source_id, &label, now_ms())
            .map_err(store_err)?
            .map(to_dto)
            .ok_or_else(|| "item/not_found".to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    notify(&app);
    Ok(merged)
}

/// 把用户粘贴/上传的事项截图落到 Meowo 持久图片目录（`~/.meowo/images/sent`），重启不丢。
#[tauri::command]
pub(crate) async fn item_save_image(name: String, base64: String) -> Result<ItemAttachmentDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(base64.trim())
            .map_err(|_| "item/invalid_image".to_string())?;
        let root = images::images_root().ok_or_else(|| "item/invalid_image".to_string())?;
        let saved = images::store_bytes_in(&root, ImageKind::Sent, &bytes)
            .map_err(|e| format!("item/invalid_image: {}", e.message))?;
        let clean_name = Path::new(name.trim())
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                saved
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "image.png".to_string())
            });
        Ok(ItemAttachmentDto {
            kind: "image".to_string(),
            path: saved.to_string_lossy().into_owned(),
            name: clean_name,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 临时负 id 认领成正式会话 id 时把事项关联一并迁过去（与 prompt_queue / panel 同路）。
pub(crate) fn remap_session_link(db: &Path, from: i64, to: i64) {
    if from == to {
        return;
    }
    if let Ok(store) = open_store(db) {
        let _ = store.remap_item_session(from, to);
    }
}

// ── MCP 工具分派（Agent 侧调用） ──

pub(crate) fn handle_mcp_tool(
    app: &dyn Fn() -> Option<tauri::AppHandle>,
    session_id: i64,
    tool: &str,
    args: &Value,
) -> Result<Value, String> {
    let db = db_path();
    let store = open_store(&db)?;
    let out = match tool {
        "add_item" => mcp_add_item(&store, session_id, args)?,
        "update_item" => mcp_update_item(&store, session_id, args)?,
        "finish_item" => mcp_finish_item(&store, session_id, args)?,
        _ => return Err(format!("未知的事项工具：{tool}")),
    };
    if let Some(handle) = app() {
        notify(&handle);
    }
    Ok(json!({ "text": out }))
}

fn provider_display_name(provider: &str) -> String {
    meowo_agent::resolve(Some(provider))
        .map(|p| p.display_name().to_string())
        .unwrap_or_else(|| provider.to_string())
}

/// 根据调用方 session_id 推导工作区与自动来源文案（Agent 无法伪造来源）。
fn caller_context(store: &Store, session_id: i64) -> Result<(String, String), String> {
    let header = store
        .session_header(session_id)
        .map_err(|_| "找不到当前会话，无法写入事项".to_string())?;
    let cwd = header
        .cwd
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "当前会话没有工作目录，无法确定所属工作区".to_string())?
        .to_string();
    let provider_name = provider_display_name(&header.provider);
    let session_title = header
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "(未命名会话)")
        .map(|s| s.chars().take(40).collect::<String>());
    let source = match session_title {
        Some(t) => format!("{provider_name} · {t}"),
        None => provider_name,
    };
    Ok((cwd, source))
}

/// 若 Agent 传了 workspace（名称或路径），尝试匹配已登记的虚拟工作区或当前工作区目录；
/// 找不到时拒绝写入任意外部目录，确保只落到已知工作区。
fn resolve_target_workspace(caller_cwd: &str, requested: Option<&str>) -> Result<String, String> {
    let Some(req) = requested.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(caller_cwd.to_string());
    };
    let lower = req.to_lowercase();
    // 1. 优先按名称或路径匹配已登记的虚拟工作区。
    let workspaces = meowo_git::workspace::list_in(&meowo_git::workspace::root());
    for ws in &workspaces {
        if ws.name.to_lowercase() == lower
            || normalize_key(&ws.hub) == normalize_key(req)
            || ws.dirs.iter().any(|d| normalize_key(&d.path) == normalize_key(req))
        {
            return Ok(ws.hub.clone());
        }
    }
    // 2. 匹配当前会话目录本身或其目录名。
    let caller_name = Path::new(caller_cwd)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_lowercase();
    if normalize_key(caller_cwd) == normalize_key(req) || caller_name == lower {
        return Ok(caller_cwd.to_string());
    }
    // 3. 匹配最近用过的工作目录（防止跨区写错到不存在的路径）。
    if let Ok(store) = open_store(&db_path()) {
        if let Ok(recent) = store.recent_cwds(64) {
            for dir in recent {
                let dname = Path::new(&dir)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                if normalize_key(&dir) == normalize_key(req) || dname == lower {
                    return Ok(dir);
                }
            }
        }
    }
    Err(format!("找不到名为「{req}」的工作区，请留空记到当前工作区，或传已存在的工作区名"))
}

fn normalize_key(p: &str) -> String {
    let s = p.trim().replace('\\', "/");
    let s = s.trim_end_matches('/');
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s.to_string()
    }
}

fn persist_mcp_images(args: &Value) -> Result<Vec<ItemAttachment>, String> {
    let Some(arr) = args.get("images").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let root = images::images_root().ok_or_else(|| "无法定位 Meowo 图片目录".to_string())?;
    let mut out = Vec::new();
    for val in arr.iter().take(MAX_ATTACHMENTS) {
        let Some(raw) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        if !images::is_local_absolute(raw) {
            return Err(format!("图片路径必须是本机绝对路径：{raw}"));
        }
        let saved = images::store_file_in(&root, ImageKind::Sent, Path::new(raw))
            .map_err(|e| format!("保存图片失败：{raw}（{}）", e.message))?;
        let name = Path::new(raw)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("image.png")
            .to_string();
        out.push(ItemAttachment {
            kind: "image".to_string(),
            path: saved.to_string_lossy().into_owned(),
            name,
        });
    }
    Ok(out)
}

fn mcp_add_item(store: &Store, session_id: i64, args: &Value) -> Result<String, String> {
    let title = args
        .get("title")
        .and_then(Value::as_str)
        .map(|s| clamp_chars(s, TITLE_MAX_CHARS))
        .unwrap_or_default();
    if title.is_empty() {
        return Err("缺少 title：请用一句话写清要记下的事项".to_string());
    }
    let note = args
        .get("note")
        .and_then(Value::as_str)
        .map(|s| clamp_chars(s, NOTE_MAX_CHARS))
        .unwrap_or_default();
    let (caller_cwd, source_label) = caller_context(store, session_id)?;
    let target_ws = resolve_target_workspace(
        &caller_cwd,
        args.get("workspace").and_then(Value::as_str),
    )?;
    let attachments = persist_mcp_images(args)?;
    let item = store
        .create_item(
            NewItemInput {
                workspace_cwd: target_ws.clone(),
                title: title.clone(),
                note,
                attachments,
                source_label: source_label.clone(),
                source_session_id: Some(session_id),
            },
            now_ms(),
        )
        .map_err(|e| format!("记下事项失败：{e}"))?;

    let ws_label = workspace_display_name(&target_ws);
    let marker = json!({
        "action": "add",
        "id": item.id,
        "title": item.title,
        "workspace": ws_label,
        "source": source_label,
    });
    Ok(format!(
        "已记下事项「{}」（编号 #{}，工作区：{}，来源：{}）。\n{ITEM_MARKER}{marker}]",
        item.title, item.id, ws_label, source_label
    ))
}

fn resolve_linked_item(store: &Store, session_id: i64, requested_id: Option<i64>) -> Result<ItemRecord, String> {
    let linked = store
        .find_item_by_session(session_id)
        .map_err(|e| format!("查询事项失败：{e}"))?;
    match (linked, requested_id) {
        (Some(item), None) => Ok(item),
        (Some(item), Some(req)) if item.id == req => Ok(item),
        (Some(item), Some(req)) => Err(format!(
            "当前会话关联的是事项 #{}（「{}」），不能修改其他事项 #{}",
            item.id, item.title, req
        )),
        (None, _) => Err("当前会话尚未关联任何事项；如果要新记一件事，请使用 add_item".to_string()),
    }
}

fn mcp_update_item(store: &Store, session_id: i64, args: &Value) -> Result<String, String> {
    let requested_id = args.get("item_id").and_then(Value::as_i64);
    let current = resolve_linked_item(store, session_id, requested_id)?;
    let now = now_ms();

    let patch = ItemPatch {
        title: None,
        note: args
            .get("note")
            .and_then(Value::as_str)
            .map(|s| clamp_chars(s, NOTE_MAX_CHARS)),
        plan: args
            .get("plan")
            .and_then(Value::as_str)
            .map(|s| clamp_chars(s, PLAN_MAX_CHARS)),
        conclusion: args
            .get("conclusion")
            .and_then(Value::as_str)
            .map(|s| clamp_chars(s, CONCLUSION_MAX_CHARS)),
        attachments: None,
    };
    let mut updated = store
        .update_item(current.id, patch, now)
        .map_err(|e| format!("更新事项失败：{e}"))?
        .ok_or_else(|| "事项不存在".to_string())?;

    if let Some(arr) = args.get("ledger").and_then(Value::as_array) {
        let mut entries = Vec::with_capacity(arr.len().min(MAX_LEDGER_ENTRIES));
        for raw in arr.iter().take(MAX_LEDGER_ENTRIES) {
            let Some(text) = raw.get("text").and_then(Value::as_str).map(str::trim) else {
                continue;
            };
            if text.is_empty() {
                continue;
            }
            entries.push(ItemLedgerInput {
                external_id: raw.get("id").and_then(Value::as_str).map(str::to_string),
                text: clamp_chars(text, 240),
                note: raw
                    .get("note")
                    .and_then(Value::as_str)
                    .map(|s| clamp_chars(s, 500))
                    .unwrap_or_default(),
                status: raw
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("open")
                    .to_string(),
            });
        }
        updated = store
            .sync_item_ledger(updated.id, &entries, now)
            .map_err(|e| format!("同步进展台账失败：{e}"))?
            .ok_or_else(|| "事项不存在".to_string())?;
    }

    let marker = json!({
        "action": "update",
        "id": updated.id,
        "title": updated.title,
        "ledgerCount": updated.ledger.len(),
    });
    Ok(format!(
        "已同步事项「{}」（#{}）的进展。\n{ITEM_MARKER}{marker}]",
        updated.title, updated.id
    ))
}

fn mcp_finish_item(store: &Store, session_id: i64, args: &Value) -> Result<String, String> {
    let requested_id = args.get("item_id").and_then(Value::as_i64);
    let current = resolve_linked_item(store, session_id, requested_id)?;
    let conclusion = args
        .get("conclusion")
        .and_then(Value::as_str)
        .map(|s| clamp_chars(s, CONCLUSION_MAX_CHARS));
    let finished = store
        .set_item_done(current.id, true, conclusion.as_deref(), now_ms())
        .map_err(|e| format!("结束事项失败：{e}"))?
        .ok_or_else(|| "事项不存在".to_string())?;
    let marker = json!({
        "action": "finish",
        "id": finished.id,
        "title": finished.title,
        "conclusion": finished.conclusion,
    });
    Ok(format!(
        "已将事项「{}」（#{}）标记为完成并收起。\n{ITEM_MARKER}{marker}]",
        finished.title, finished.id
    ))
}

fn workspace_display_name(cwd: &str) -> String {
    if let Some((_, name)) = meowo_git::workspace::owner(cwd) {
        return name;
    }
    Path::new(cwd)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(cwd)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_add_update_finish_enforces_source_and_ownership() {
        let store = Store::open_in_memory().unwrap();
        let pid = store.upsert_project_by_root("C:/work/meowo", "meowo", 100).unwrap();
        let (sid1, _) = store.start_session(pid, "cc-1", 100).unwrap();
        let (sid2, _) = store.start_session(pid, "cc-2", 100).unwrap();
        store.set_session_cwd(sid1, "C:/work/meowo", 100).unwrap();
        store.set_session_cwd(sid2, "C:/work/meowo", 100).unwrap();
        store.set_session_title(sid1, "排查滑动跳动", 110).unwrap();

        // 1. add_item 自动记录来源，不接受伪造。
        let add_out = mcp_add_item(
            &store,
            sid1,
            &json!({ "title": "修复手机页回弹", "note": "content-visibility 缺锚定" }),
        )
        .unwrap();
        assert!(add_out.contains(ITEM_MARKER));
        let listed = store.list_items(None, true).unwrap();
        assert_eq!(listed.len(), 1);
        assert!(listed[0].source_label.contains("排查滑动跳动"));
        assert_eq!(listed[0].source_session_id, Some(sid1));

        // 2. 未关联的会话不能 update_item。
        assert!(mcp_update_item(&store, sid2, &json!({ "plan": "越权写入" })).is_err());

        // 3. 关联后可 update_item（含方案、结论、进展台账）并 finish_item。
        store
            .link_item_session(listed[0].id, || sid2, Some("main"), None, 120)
            .unwrap();
        let upd_out = mcp_update_item(
            &store,
            sid2,
            &json!({
                "plan": "补齐 contain-intrinsic-size",
                "conclusion": "根因已定位",
                "ledger": [
                    { "text": "定位根因", "status": "done" },
                    { "text": "修复样式", "status": "active" }
                ]
            }),
        )
        .unwrap();
        assert!(upd_out.contains("\"action\":\"update\""));
        let after = store.get_item(listed[0].id).unwrap().unwrap();
        assert_eq!(after.plan, "补齐 contain-intrinsic-size");
        assert_eq!(after.conclusion, "根因已定位");
        assert_eq!(after.ledger.len(), 2);

        let fin_out = mcp_finish_item(&store, sid2, &json!({ "conclusion": "已修复" })).unwrap();
        assert!(fin_out.contains("\"action\":\"finish\""));
        let done_item = store.get_item(listed[0].id).unwrap().unwrap();
        assert!(done_item.done);
        assert_eq!(done_item.conclusion, "已修复");
    }
}
