//! 工作区「事项」（主线）的持久化层（v39）：items / item_sessions / item_ledger。
//! 单独成模块，不把 store.rs 写得更长；事务与错误处理沿用 Store 的既有约定。

use crate::error::StoreError;
use crate::store::{ImmediateTx, Store};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

/// 事项附带的图片/文件/链接记录（序列化进 items.attachments_json）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemAttachment {
    /// "image" | "file" | "url"
    pub kind: String,
    pub path: String,
    pub name: String,
}

/// 事项关联的一条会话记录（主会话或派出的子会话）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemSessionLink {
    pub item_id: i64,
    pub session_id: i64,
    /// "main" | "child"
    pub role: String,
    pub summary: String,
    pub created_at: i64,
}

/// AI 自动维护的一条进展台账（无手工待办复选框语义）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemLedgerEntry {
    pub id: i64,
    pub item_id: i64,
    pub external_id: Option<String>,
    pub text: String,
    pub note: String,
    /// "open" | "active" | "done" | "dropped"
    pub status: String,
    pub order_idx: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 写入进展台账时的输入条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemLedgerInput {
    pub external_id: Option<String>,
    pub text: String,
    #[serde(default)]
    pub note: String,
    #[serde(default = "default_ledger_status")]
    pub status: String,
}

fn default_ledger_status() -> String {
    "open".to_string()
}

/// 事项完整记录（含附件、关联会话列表、进展台账）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRecord {
    pub id: i64,
    pub workspace_cwd: String,
    pub title: String,
    pub note: String,
    pub plan: String,
    pub conclusion: String,
    pub attachments: Vec<ItemAttachment>,
    pub source_label: String,
    pub source_session_id: Option<i64>,
    pub done: bool,
    pub done_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub sessions: Vec<ItemSessionLink>,
    pub ledger: Vec<ItemLedgerEntry>,
}

/// 新建事项的入参。
#[derive(Debug, Clone)]
pub struct NewItemInput {
    pub workspace_cwd: String,
    pub title: String,
    pub note: String,
    pub attachments: Vec<ItemAttachment>,
    pub source_label: String,
    pub source_session_id: Option<i64>,
}

/// 更新事项时的增量补丁（None 字段不改）。
#[derive(Debug, Clone, Default)]
pub struct ItemPatch {
    pub title: Option<String>,
    pub note: Option<String>,
    pub plan: Option<String>,
    pub conclusion: Option<String>,
    pub attachments: Option<Vec<ItemAttachment>>,
}

/// 归一化台账状态：兼容常见别名，非法值回退 open。
pub fn normalize_ledger_status(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "active" | "in_progress" | "doing" | "running" | "working" => "active",
        "done" | "completed" | "complete" | "finished" => "done",
        "dropped" | "canceled" | "cancelled" | "skipped" | "wont_do" => "dropped",
        _ => "open",
    }
}

/// 归一化会话在事项里的角色。
pub fn normalize_session_role(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "child" | "worker" | "sub" => "child",
        _ => "main",
    }
}

fn parse_attachments(json: &str) -> Vec<ItemAttachment> {
    serde_json::from_str(json).unwrap_or_default()
}

fn encode_attachments(list: &[ItemAttachment]) -> String {
    serde_json::to_string(list).unwrap_or_else(|_| "[]".to_string())
}

/// 路径比较键：Windows 大小写不敏感、统一正斜杠并去尾斜杠。
fn cwd_key(path: &str) -> String {
    let trimmed = path.trim().replace('\\', "/");
    let stripped = trimmed.trim_end_matches('/');
    if cfg!(windows) {
        stripped.to_lowercase()
    } else {
        stripped.to_string()
    }
}

impl Store {
    /// 创建一条新事项，返回完整记录。
    pub fn create_item(&self, input: NewItemInput, now_ms: i64) -> Result<ItemRecord, StoreError> {
        let attachments_json = encode_attachments(&input.attachments);
        self.conn.execute(
            "INSERT INTO items
                (workspace_cwd, title, note, plan, conclusion, attachments_json,
                 source_label, source_session_id, done, done_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, '', '', ?4, ?5, ?6, 0, NULL, ?7, ?7)",
            params![
                input.workspace_cwd.trim(),
                input.title.trim(),
                input.note.trim(),
                attachments_json,
                input.source_label.trim(),
                input.source_session_id,
                now_ms,
            ],
        )?;
        let id = self.conn.last_insert_rowid();
        self.get_item(id)?
            .ok_or_else(|| StoreError::Sqlite(rusqlite::Error::QueryReturnedNoRows))
    }

    /// 按 id 读取单条事项（含关联会话与进展台账）。
    pub fn get_item(&self, id: i64) -> Result<Option<ItemRecord>, StoreError> {
        let base = self
            .conn
            .query_row(
                "SELECT id, workspace_cwd, title, note, plan, conclusion, attachments_json,
                        source_label, source_session_id, done, done_at, created_at, updated_at
                 FROM items WHERE id = ?1",
                [id],
                |r| {
                    let attach_raw: String = r.get(6)?;
                    Ok(ItemRecord {
                        id: r.get(0)?,
                        workspace_cwd: r.get(1)?,
                        title: r.get(2)?,
                        note: r.get(3)?,
                        plan: r.get(4)?,
                        conclusion: r.get(5)?,
                        attachments: parse_attachments(&attach_raw),
                        source_label: r.get(7)?,
                        source_session_id: r.get(8)?,
                        done: r.get::<_, i64>(9)? != 0,
                        done_at: r.get(10)?,
                        created_at: r.get(11)?,
                        updated_at: r.get(12)?,
                        sessions: Vec::new(),
                        ledger: Vec::new(),
                    })
                },
            )
            .optional()?;
        let Some(mut item) = base else {
            return Ok(None);
        };
        item.sessions = self.list_item_sessions(item.id)?;
        item.ledger = self.list_item_ledger(item.id)?;
        Ok(Some(item))
    }

    /// 列出事项：可选按工作区过滤、是否包含已完成。未完成在前、按最近更新倒序。
    pub fn list_items(
        &self,
        workspace_cwd: Option<&str>,
        include_done: bool,
    ) -> Result<Vec<ItemRecord>, StoreError> {
        let sql = if include_done {
            "SELECT id, workspace_cwd, title, note, plan, conclusion, attachments_json,
                    source_label, source_session_id, done, done_at, created_at, updated_at
             FROM items
             ORDER BY done ASC, updated_at DESC, id DESC"
        } else {
            "SELECT id, workspace_cwd, title, note, plan, conclusion, attachments_json,
                    source_label, source_session_id, done, done_at, created_at, updated_at
             FROM items
             WHERE done = 0
             ORDER BY updated_at DESC, id DESC"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt
            .query_map([], |r| {
                let attach_raw: String = r.get(6)?;
                Ok(ItemRecord {
                    id: r.get(0)?,
                    workspace_cwd: r.get(1)?,
                    title: r.get(2)?,
                    note: r.get(3)?,
                    plan: r.get(4)?,
                    conclusion: r.get(5)?,
                    attachments: parse_attachments(&attach_raw),
                    source_label: r.get(7)?,
                    source_session_id: r.get(8)?,
                    done: r.get::<_, i64>(9)? != 0,
                    done_at: r.get(10)?,
                    created_at: r.get(11)?,
                    updated_at: r.get(12)?,
                    sessions: Vec::new(),
                    ledger: Vec::new(),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let target_key = workspace_cwd
            .map(cwd_key)
            .filter(|s| !s.is_empty());
        let mut out = Vec::with_capacity(rows.len());
        for mut item in rows {
            if let Some(ref key) = target_key {
                if cwd_key(&item.workspace_cwd) != *key {
                    continue;
                }
            }
            item.sessions = self.list_item_sessions(item.id)?;
            item.ledger = self.list_item_ledger(item.id)?;
            out.push(item);
        }
        Ok(out)
    }

    /// 查某条会话归属的事项（一个会话最多归属一条事项）。
    pub fn find_item_by_session(&self, session_id: i64) -> Result<Option<ItemRecord>, StoreError> {
        let item_id: Option<i64> = self
            .conn
            .query_row(
                "SELECT item_id FROM item_sessions WHERE session_id = ?1",
                [session_id],
                |r| r.get(0),
            )
            .optional()?;
        match item_id {
            Some(id) => self.get_item(id),
            None => Ok(None),
        }
    }

    /// 增量更新事项字段（标题/备注/方案/结论/附件）。
    pub fn update_item(
        &self,
        id: i64,
        patch: ItemPatch,
        now_ms: i64,
    ) -> Result<Option<ItemRecord>, StoreError> {
        let Some(existing) = self.get_item(id)? else {
            return Ok(None);
        };
        let title = patch.title.unwrap_or(existing.title);
        let note = patch.note.unwrap_or(existing.note);
        let plan = patch.plan.unwrap_or(existing.plan);
        let conclusion = patch.conclusion.unwrap_or(existing.conclusion);
        let attachments = patch.attachments.unwrap_or(existing.attachments);
        let attach_json = encode_attachments(&attachments);
        self.conn.execute(
            "UPDATE items
             SET title = ?1, note = ?2, plan = ?3, conclusion = ?4,
                 attachments_json = ?5, updated_at = ?6
             WHERE id = ?7",
            params![
                title.trim(),
                note.trim(),
                plan.trim(),
                conclusion.trim(),
                attach_json,
                now_ms,
                id,
            ],
        )?;
        self.get_item(id)
    }

    /// 标记事项完成或重新打开。
    pub fn set_item_done(
        &self,
        id: i64,
        done: bool,
        conclusion: Option<&str>,
        now_ms: i64,
    ) -> Result<Option<ItemRecord>, StoreError> {
        let Some(existing) = self.get_item(id)? else {
            return Ok(None);
        };
        let next_conclusion = conclusion
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or(existing.conclusion);
        let done_at = if done { Some(now_ms) } else { None };
        self.conn.execute(
            "UPDATE items
             SET done = ?1, done_at = ?2, conclusion = ?3, updated_at = ?4
             WHERE id = ?5",
            params![
                if done { 1 } else { 0 },
                done_at,
                next_conclusion,
                now_ms,
                id,
            ],
        )?;
        self.get_item(id)
    }

    /// 永久删除一条事项（级联删除 item_sessions 和 item_ledger；不删会话本体）。
    pub fn delete_item(&self, id: i64) -> Result<bool, StoreError> {
        let changed = self
            .conn
            .execute("DELETE FROM items WHERE id = ?1", [id])?;
        Ok(changed > 0)
    }

    /// 把一个会话绑定到事项下。若事项尚无会话且未显式指定 child，默认成为 main；已有会话时默认成为 child。
    /// 若该会话曾挂在别的事项下，原子改挂到当前事项（一个会话只归属一条事项）。
    pub fn link_item_session(
        &self,
        item_id: i64,
        resolve_session_id: impl FnOnce() -> i64,
        role: Option<&str>,
        summary: Option<&str>,
        now_ms: i64,
    ) -> Result<Option<ItemRecord>, StoreError> {
        let tx = ImmediateTx::begin(&self.conn)?;
        // 和认领迁移串行。若迁移已结束，读取正式 id；若认领稍后发生，迁移会看到本次插入。
        let session_id = resolve_session_id();
        let exists: Option<i64> = tx
            .conn
            .query_row("SELECT id FROM items WHERE id = ?1", [item_id], |r| {
                r.get(0)
            })
            .optional()?;
        if exists.is_none() {
            return Ok(None);
        }
        let existing_count: i64 = tx.conn.query_row(
            "SELECT count(*) FROM item_sessions WHERE item_id = ?1 AND session_id != ?2",
            params![item_id, session_id],
            |r| r.get(0),
        )?;
        let final_role = match role {
            Some(r) => normalize_session_role(r),
            None if existing_count == 0 => "main",
            None => "child",
        };
        let final_summary = summary.map(str::trim).unwrap_or("");
        // 先删掉该会话可能存在的旧归属，再插入/更新到目标事项。
        tx.conn.execute(
            "DELETE FROM item_sessions WHERE session_id = ?1 AND item_id != ?2",
            params![session_id, item_id],
        )?;
        tx.conn.execute(
            "INSERT INTO item_sessions (item_id, session_id, role, summary, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(item_id, session_id) DO UPDATE
               SET role = excluded.role,
                   summary = CASE WHEN excluded.summary != '' THEN excluded.summary ELSE item_sessions.summary END",
            params![item_id, session_id, final_role, final_summary, now_ms],
        )?;
        tx.conn.execute(
            "UPDATE items SET updated_at = ?1 WHERE id = ?2",
            params![now_ms, item_id],
        )?;
        tx.commit()?;
        self.get_item(item_id)
    }

    /// 临时负 id 认领为正式正 id 时同步迁移事项关联。
    pub fn remap_item_session(&self, from_session_id: i64, to_session_id: i64) -> Result<(), StoreError> {
        if from_session_id == to_session_id {
            return Ok(());
        }
        let tx = ImmediateTx::begin(&self.conn)?;
        let old: Option<(i64, String, String, i64)> = tx
            .conn
            .query_row(
                "SELECT item_id, role, summary, created_at FROM item_sessions WHERE session_id = ?1",
                [from_session_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        if let Some((item_id, role, summary, created_at)) = old {
            tx.conn.execute(
                "DELETE FROM item_sessions WHERE session_id = ?1",
                [from_session_id],
            )?;
            tx.conn.execute(
                "INSERT INTO item_sessions (item_id, session_id, role, summary, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(item_id, session_id) DO NOTHING",
                params![item_id, to_session_id, role, summary, created_at],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// 整体替换/同步一条事项的进展台账（供 AI 调用 update_item 时写回最新台账）。
    pub fn sync_item_ledger(
        &self,
        item_id: i64,
        entries: &[ItemLedgerInput],
        now_ms: i64,
    ) -> Result<Option<ItemRecord>, StoreError> {
        let tx = ImmediateTx::begin(&self.conn)?;
        let exists: Option<i64> = tx
            .conn
            .query_row("SELECT id FROM items WHERE id = ?1", [item_id], |r| {
                r.get(0)
            })
            .optional()?;
        if exists.is_none() {
            return Ok(None);
        }
        tx.conn
            .execute("DELETE FROM item_ledger WHERE item_id = ?1", [item_id])?;
        for (idx, entry) in entries.iter().enumerate() {
            let text = entry.text.trim();
            if text.is_empty() {
                continue;
            }
            let status = normalize_ledger_status(&entry.status);
            tx.conn.execute(
                "INSERT INTO item_ledger
                    (item_id, external_id, text, note, status, order_idx, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                params![
                    item_id,
                    entry.external_id.as_deref().map(str::trim).filter(|s| !s.is_empty()),
                    text,
                    entry.note.trim(),
                    status,
                    idx as i64,
                    now_ms,
                ],
            )?;
        }
        tx.conn.execute(
            "UPDATE items SET updated_at = ?1 WHERE id = ?2",
            params![now_ms, item_id],
        )?;
        tx.commit()?;
        self.get_item(item_id)
    }

    /// 更新单条进展台账的状态与备注（如用户点击「不做了」或补充意见）。
    pub fn set_ledger_entry_status(
        &self,
        item_id: i64,
        entry_id: i64,
        status: &str,
        note: Option<&str>,
        now_ms: i64,
    ) -> Result<Option<ItemRecord>, StoreError> {
        let norm = normalize_ledger_status(status);
        let changed = if let Some(n) = note {
            self.conn.execute(
                "UPDATE item_ledger SET status = ?1, note = ?2, updated_at = ?3
                 WHERE id = ?4 AND item_id = ?5",
                params![norm, n.trim(), now_ms, entry_id, item_id],
            )?
        } else {
            self.conn.execute(
                "UPDATE item_ledger SET status = ?1, updated_at = ?2
                 WHERE id = ?3 AND item_id = ?4",
                params![norm, now_ms, entry_id, item_id],
            )?
        };
        if changed == 0 {
            return Ok(None);
        }
        self.conn.execute(
            "UPDATE items SET updated_at = ?1 WHERE id = ?2",
            params![now_ms, item_id],
        )?;
        self.get_item(item_id)
    }

    /// 把进展台账里的一条拆成同工作区下新的未开始事项；原台账条标为 done 并注明已拆出。
    /// 返回 `(更新后的原事项, 新拆出的事项)`。
    pub fn split_ledger_entry(
        &self,
        item_id: i64,
        entry_id: i64,
        split_note: &str,
        source_prefix: &str,
        now_ms: i64,
    ) -> Result<Option<(ItemRecord, ItemRecord)>, StoreError> {
        let tx = ImmediateTx::begin(&self.conn)?;
        let parent: Option<(String, String)> = tx
            .conn
            .query_row(
                "SELECT workspace_cwd, title FROM items WHERE id = ?1",
                [item_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((workspace_cwd, parent_title)) = parent else {
            return Ok(None);
        };
        let entry: Option<(String, String)> = tx
            .conn
            .query_row(
                "SELECT text, note FROM item_ledger WHERE id = ?1 AND item_id = ?2",
                params![entry_id, item_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((entry_text, entry_note)) = entry else {
            return Ok(None);
        };
        let source_label = format!("{source_prefix}{parent_title}");
        tx.conn.execute(
            "INSERT INTO items
                (workspace_cwd, title, note, plan, conclusion, attachments_json,
                 source_label, source_session_id, done, done_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, '', '', '[]', ?4, NULL, 0, NULL, ?5, ?5)",
            params![
                workspace_cwd,
                entry_text.trim(),
                entry_note.trim(),
                source_label,
                now_ms,
            ],
        )?;
        let created_id = tx.conn.last_insert_rowid();
        tx.conn.execute(
            "UPDATE item_ledger SET status = 'done', note = ?1, updated_at = ?2
             WHERE id = ?3 AND item_id = ?4",
            params![split_note, now_ms, entry_id, item_id],
        )?;
        tx.conn.execute(
            "UPDATE items SET updated_at = ?1 WHERE id = ?2",
            params![now_ms, item_id],
        )?;
        tx.commit()?;
        let Some(updated_parent) = self.get_item(item_id)? else {
            return Ok(None);
        };
        let Some(created) = self.get_item(created_id)? else {
            return Ok(None);
        };
        Ok(Some((updated_parent, created)))
    }

    /// 合并两条事项：把 `source_id` 的会话（转为 child）、台账、附件和备注合并进 `target_id`，
    /// 并删除 `source_id`。
    pub fn merge_items(
        &self,
        target_id: i64,
        source_id: i64,
        merge_source_label: &str,
        now_ms: i64,
    ) -> Result<Option<ItemRecord>, StoreError> {
        if target_id == source_id {
            return self.get_item(target_id);
        }
        let tx = ImmediateTx::begin(&self.conn)?;
        let Some(target) = self.get_item(target_id)? else {
            return Ok(None);
        };
        let Some(source) = self.get_item(source_id)? else {
            return Ok(None);
        };

        if cwd_key(&target.workspace_cwd) != cwd_key(&source.workspace_cwd) {
            return Ok(None);
        }
        // 删除源事项前一并转移计划，避免只保留备注和结论。
        let merged_plan = join_blocks(&target.plan, &source.plan, &source.title);
        let merged_note = join_blocks(&target.note, &source.note, &source.title);
        let merged_conclusion = join_blocks(&target.conclusion, &source.conclusion, &source.title);
        let mut merged_attachments = target.attachments.clone();
        for att in &source.attachments {
            if !merged_attachments.iter().any(|x| x.path == att.path) {
                merged_attachments.push(att.clone());
            }
        }
        let next_source = if target.source_label.is_empty() {
            merge_source_label.to_string()
        } else {
            format!("{} · {merge_source_label}", target.source_label)
        };
        tx.conn.execute(
            "UPDATE items
             SET note = ?1, conclusion = ?2, attachments_json = ?3, source_label = ?4, updated_at = ?5, plan = ?7
             WHERE id = ?6",
            params![
                merged_note,
                merged_conclusion,
                encode_attachments(&merged_attachments),
                next_source,
                now_ms,
                target_id,
                merged_plan,
            ],
        )?;

        // 2. 把 source 的会话全部移到 target 下作为 child（若 target 原本没有任何会话，第一条保持 main）。
        let target_has_main = target.sessions.iter().any(|s| s.role == "main");
        for (idx, link) in source.sessions.iter().enumerate() {
            let role = if !target_has_main && idx == 0 {
                "main"
            } else {
                "child"
            };
            let summary = if link.summary.is_empty() {
                source.title.clone()
            } else {
                link.summary.clone()
            };
            tx.conn.execute(
                "DELETE FROM item_sessions WHERE session_id = ?1",
                [link.session_id],
            )?;
            tx.conn.execute(
                "INSERT INTO item_sessions (item_id, session_id, role, summary, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(item_id, session_id) DO NOTHING",
                params![target_id, link.session_id, role, summary, link.created_at],
            )?;
        }

        // 3. 把 source 的进展台账追加到 target 末尾。
        let start_order = target
            .ledger
            .iter()
            .map(|e| e.order_idx)
            .max()
            .map(|m| m + 1)
            .unwrap_or(0);
        for (idx, entry) in source.ledger.iter().enumerate() {
            let next_order = start_order + i64::try_from(idx).unwrap_or(0);
            tx.conn.execute(
                "INSERT INTO item_ledger
                    (item_id, external_id, text, note, status, order_idx, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    target_id,
                    entry.external_id,
                    entry.text,
                    entry.note,
                    entry.status,
                    next_order,
                    entry.created_at,
                    now_ms,
                ],
            )?;
        }

        // 4. 删除 source 行。
        tx.conn
            .execute("DELETE FROM items WHERE id = ?1", [source_id])?;
        tx.commit()?;
        self.get_item(target_id)
    }

    fn list_item_sessions(&self, item_id: i64) -> Result<Vec<ItemSessionLink>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT item_id, session_id, role, summary, created_at
             FROM item_sessions
             WHERE item_id = ?1
             ORDER BY CASE WHEN role = 'main' THEN 0 ELSE 1 END, created_at ASC, session_id ASC",
        )?;
        let rows = stmt
            .query_map([item_id], |r| {
                Ok(ItemSessionLink {
                    item_id: r.get(0)?,
                    session_id: r.get(1)?,
                    role: r.get(2)?,
                    summary: r.get(3)?,
                    created_at: r.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    fn list_item_ledger(&self, item_id: i64) -> Result<Vec<ItemLedgerEntry>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, item_id, external_id, text, note, status, order_idx, created_at, updated_at
             FROM item_ledger
             WHERE item_id = ?1
             ORDER BY order_idx ASC, id ASC",
        )?;
        let rows = stmt
            .query_map([item_id], |r| {
                Ok(ItemLedgerEntry {
                    id: r.get(0)?,
                    item_id: r.get(1)?,
                    external_id: r.get(2)?,
                    text: r.get(3)?,
                    note: r.get(4)?,
                    status: r.get(5)?,
                    order_idx: r.get(6)?,
                    created_at: r.get(7)?,
                    updated_at: r.get(8)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

fn join_blocks(target: &str, source: &str, source_title: &str) -> String {
    let t = target.trim();
    let s = source.trim();
    if s.is_empty() {
        return t.to_string();
    }
    if t.is_empty() {
        return s.to_string();
    }
    format!("{t}\n\n[{source_title}]\n{s}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_crud_sessions_ledger_split_and_merge() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.user_version().unwrap(), Store::CURRENT_USER_VERSION);

        let workspace = if cfg!(windows) { "C:/work/meowo" } else { "/work/meowo" };
        let a = store
            .create_item(
                NewItemInput {
                    workspace_cwd: workspace.into(),
                    title: "修复手机页滑动跳动".into(),
                    note: "快速滑动时会回弹".into(),
                    attachments: vec![ItemAttachment {
                        kind: "image".into(),
                        path: "C:/meowo/images/sent/a.png".into(),
                        name: "a.png".into(),
                    }],
                    source_label: "Claude Code · XBot".into(),
                    source_session_id: Some(7),
                },
                1000,
            )
            .unwrap();
        assert_eq!(a.title, "修复手机页滑动跳动");
        assert_eq!(a.attachments.len(), 1);
        assert!(!a.done);

        // 绑定首个会话默认成为 main，第二个默认成为 child。
        let a = store
            .link_item_session(a.id, || 10, None, Some("首轮排查"), 1100)
            .unwrap()
            .unwrap();
        assert_eq!(a.sessions.len(), 1);
        assert_eq!(a.sessions[0].role, "main");

        let a = store
            .link_item_session(a.id, || 11, None, Some("Codex 修复"), 1200)
            .unwrap()
            .unwrap();
        assert_eq!(a.sessions.len(), 2);
        assert_eq!(a.sessions[1].role, "child");
        assert_eq!(store.find_item_by_session(11).unwrap().unwrap().id, a.id);

        // 临时负 id 认领重映射。
        store.link_item_session(a.id, || -5, Some("child"), None, 1250).unwrap();
        store.remap_item_session(-5, 12).unwrap();
        assert!(store.find_item_by_session(-5).unwrap().is_none());
        assert_eq!(store.find_item_by_session(12).unwrap().unwrap().id, a.id);

        // 另一个终端先完成认领，等事项写入时负 id 已失效。查绑定前必须先取得写事务，
        // 否则迁移可能在查完临时 id 和插入关联之间跑完，再也等不到第二次迁移。
        store.remap_item_session(-6, 13).unwrap();
        store
            .link_item_session(
                a.id,
                || {
                    assert!(!store.conn.is_autocommit());
                    13
                },
                Some("child"),
                None,
                1260,
            )
            .unwrap();
        assert_eq!(store.find_item_by_session(13).unwrap().unwrap().id, a.id);

        // 台账同步 + 状态切换 + 拆成独立事项。
        let a = store
            .sync_item_ledger(
                a.id,
                &[
                    ItemLedgerInput {
                        external_id: Some("1".into()),
                        text: "定位滚动跳动根因".into(),
                        note: "已确认".into(),
                        status: "completed".into(),
                    },
                    ItemLedgerInput {
                        external_id: Some("2".into()),
                        text: "顺手优化侧栏动画".into(),
                        note: "非核心".into(),
                        status: "open".into(),
                    },
                ],
                1300,
            )
            .unwrap()
            .unwrap();
        assert_eq!(a.ledger.len(), 2);
        assert_eq!(a.ledger[0].status, "done");

        let (parent_after, split_child) = store
            .split_ledger_entry(a.id, a.ledger[1].id, "已拆成独立事项", "拆自 ", 1400)
            .unwrap()
            .unwrap();
        assert_eq!(parent_after.ledger[1].status, "done");
        assert_eq!(split_child.title, "顺手优化侧栏动画");
        assert_eq!(split_child.source_label, "拆自 修复手机页滑动跳动");

        store.update_item(split_child.id, ItemPatch {
            plan: Some("保留原计划".into()), ..Default::default()
        }, 1450).unwrap();
        // 合并回主事项。
        let merged = store
            .merge_items(a.id, split_child.id, "已合并 顺手优化侧栏动画", 1500)
            .unwrap()
            .unwrap();
        assert!(store.get_item(split_child.id).unwrap().is_none());
        assert!(merged.source_label.contains("已合并"));
        assert!(merged.plan.contains("保留原计划"));

        // 标记完成与过滤。
        let finished = store
            .set_item_done(merged.id, true, Some("已修复并验证"), 1600)
            .unwrap()
            .unwrap();
        assert!(finished.done);
        assert_eq!(finished.conclusion, "已修复并验证");
        // 工作区键只有 Windows 折叠大小写。其他平台仍应匹配末尾带斜杠的同名目录。
        let query = if cfg!(windows) { "c:\\work\\meowo\\" } else { "/work/meowo/" };
        assert!(store.list_items(Some(query), false).unwrap().is_empty());
        assert_eq!(store.list_items(Some(query), true).unwrap().len(), 1);
        let other_case = workspace.replace("meowo", "Meowo");
        let matches = store.list_items(Some(&other_case), true).unwrap();
        assert_eq!(matches.len(), usize::from(cfg!(windows)));
    }
}
