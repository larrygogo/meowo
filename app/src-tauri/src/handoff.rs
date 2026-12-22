//! 把会话复制到另一个 provider：导出当前会话的结构化历史成交接文件，在同一工作目录
//! 用目标 agent 起一个**独立的**新会话，由前端把「请读交接文件」发进去。
//!
//! 原会话不结束、不标记接替，也不串接续链（用户要求：转移不如直接复制）——两边各自
//! 继续，想回原引擎直接回原会话即可。早先「切换引擎」留下的接续链数据照常回看。

use std::collections::HashMap;

use meowo_protocol::ipc::{LineageEntryDto, SwitchStartedDto};

/// 交接文件的注入语里引用的文件名。固定名 + 时间戳目录：路径可预测性无所谓
/// （内容只是用户自己的会话记录），同秒多次切换靠目录里的 session id 区分。
const HANDOFF_FILE: &str = "handoff.md";

fn source_installation(
    source: &dyn meowo_agent::AgentPlugin,
    profile: Option<&str>,
) -> Result<Option<meowo_agent::Installation>, String> {
    // 只通过环境变量切换 API 的 Agent 共享会话库，没有独立的账号目录。
    if source.profile().is_none() {
        return Ok(None);
    }
    if profile.is_some_and(|id| crate::profile::slug(id) != id) {
        return Err("找不到会话所属账号目录，无法读取会话记录".into());
    }
    crate::account::installation_for_profile(source.id(), profile)
        .map(Some)
        .ok_or_else(|| "找不到会话所属账号目录，无法读取会话记录".into())
}

fn handoff_items(
    source: &dyn meowo_agent::AgentPlugin,
    profile: Option<&str>,
    cwd: Option<&str>,
    session_id: &str,
    journal: Option<&[meowo_protocol::journal::JournalItem]>,
) -> Result<Vec<meowo_agent::ChatItem>, String> {
    if let Some(items) = journal {
        return Ok(crate::journal::to_chat_items(items));
    }
    let spec = source
        .telemetry()
        .and_then(|telemetry| telemetry.transcript())
        .filter(|spec| spec.supports_chat())
        .ok_or("该 Agent 不提供结构化会话记录，无法携带上下文切换")?;
    let path = match source_installation(source, profile)? {
        Some(inst) => spec.resolve_transcript_for_installation(&inst, cwd, session_id),
        None => spec.resolve_transcript_path(None, cwd, session_id),
    }
    .ok_or("未找到会话记录文件")?;
    Ok(meowo_agent::read_chat_delta(spec, &path, 0, None).items)
}

#[tauri::command]
pub(crate) async fn copy_session_to_provider(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    session_id: i64,
    target_provider: String,
    options: Option<HashMap<String, String>>,
    source: Option<crate::model_sources::ModelSource>,
) -> Result<SwitchStartedDto, String> {
    let broker = state.ptys.clone();
    let db = state.db_path.clone();
    // 文件 IO + DB + PTY spawn，全程不碰主线程消息泵（命令线程纪律）。
    tauri::async_runtime::spawn_blocking(move || {
        let store = crate::open_store(&db)?;
        let header = store
            .session_header(session_id)
            .map_err(|e| e.to_string())?;
        let target_source = source;
        let source = meowo_agent::by_id(&header.provider).ok_or("未知来源 agent")?;
        let target = meowo_agent::resolve(Some(&target_provider)).ok_or("未知目标 agent")?;
        if !target.is_installed() {
            return Err(format!("{} 未安装", target.display_name()));
        }
        let cwd = header
            .cwd
            .clone()
            .ok_or("会话缺少工作目录，无法在原目录复制")?;
        let dir = crate::terminal::validate_new_session_cwd(&cwd)?;
        let mut selections = options.unwrap_or_default();
        crate::model_sources::clear_pin(&mut selections);
        let active_profile = match target_source {
            Some(source) => crate::model_sources::select(target, source, &mut selections, std::path::Path::new(&dir))?,
            None => crate::profile::active_id(target.id().as_str()),
        };
        crate::agent_launch::check_command(target)?;

        // == 导出 ==
        let journal = crate::chat::uses_journal_history(&header.provider, session_id)
            .then(|| crate::journal::snapshot(session_id))
            .transpose()?;
        let items = handoff_items(
            source,
            header.profile.as_deref(),
            header.cwd.as_deref(),
            &header.cc_session_id,
            journal.as_ref().map(|batch| batch.items.as_slice()),
        )?;
        if items.is_empty() {
            return Err("会话记录为空，没有可交接的上下文".into());
        }
        let context = store
            .session_context(&header.cc_session_id)
            .unwrap_or_default();
        let meta = meowo_agent::HandoffMeta {
            from_provider_name: source.display_name(),
            to_provider_name: target.display_name(),
            cwd: Some(dir.as_str()),
            model: context.model.as_deref(),
            title: header.title.as_deref(),
        };
        let body = meowo_agent::render_history(&items, &meta);
        let handoff_dir = meowo_agent::fsutil::handoff_root()
            .join(format!("{}-{}", crate::now_ms(), session_id));
        std::fs::create_dir_all(&handoff_dir).map_err(|e| format!("创建交接目录失败: {e}"))?;
        let handoff_path = handoff_dir.join(HANDOFF_FILE);
        std::fs::write(&handoff_path, &body).map_err(|e| format!("写入交接文件失败: {e}"))?;

        // == 起新会话（与 new_session 同构）。刻意**不继承**旧 launch_args：不同 agent
        // 的 option id 会撞名，旧选择对新 provider 无意义甚至有害。==
        let mut argv = crate::agent_launch::session_argv(target);
        // 用户在设置里自己写了权限参数时以用户为准，不再追加档位参数（同新建终端会话）。
        argv.extend(crate::session_settings::terminal_args_for_selections(
            target,
            &selections,
            &crate::profile::env_of(target.id(), active_profile.as_deref()),
            Some(std::path::Path::new(&dir)),
            false,
        ));
        let argv = crate::model_sources::launch_argv(target, active_profile.as_deref(), &selections, argv)?;
        let env = crate::terminal::launch_env_for_exact_profile(target, active_profile.as_deref());
        // 本次痛点：目标 kimi 停在「是否信任此目录」屏，对话页答不了、hook 不来、新会话不落库，
        // 看板上表现为「复制后新会话没出现」。起进程前替用户预写信任记录
        // （用户亲手选定目录与目标 agent，语义上已表达这份信任；codex 的 trusted_hash 是同一先例）。
        crate::terminal::prepare_launch_profile(&target_provider, active_profile.as_deref(), &dir);
        let temp_id = broker
            .start_pending(
                app.clone(),
                &argv,
                Some(&dir),
                &env,
                100,
                30,
                target.id().as_str(),
                &selections,
                // 不串接续链：复制出来的是独立会话，原会话照常可用。
                None,
            )
            // 原会话没动过，失败只需说清楚；交接文件留在盘上，路径随报错给出，可手动喂给新 agent。
            .map_err(|e| format!("启动新会话失败: {e}。交接文件已保留: {}", handoff_path.display()))?;
        crate::watch::emit_board_changed(&app, "copy_to_provider");
        Ok(SwitchStartedDto {
            temp_id,
            handoff_path: handoff_path.to_string_lossy().into_owned(),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 接续链回看（冷路径：侧栏链徽标的弹层用）。按时间升序返回链上各段。
#[tauri::command]
pub(crate) async fn get_session_lineage(
    state: tauri::State<'_, crate::AppState>,
    session_id: i64,
) -> Result<Vec<LineageEntryDto>, String> {
    let db = state.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let store = crate::open_store(&db)?;
        let chain = store
            .session_lineage_chain(session_id)
            .map_err(|e| e.to_string())?;
        Ok(chain
            .into_iter()
            .map(|entry| LineageEntryDto {
                id: entry.id,
                provider: entry.provider,
                started_at: entry.started_at,
                ended_at: entry.ended_at,
                model: entry.model,
            })
            .collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use meowo_protocol::journal::{JournalBody, JournalItem, JournalRole};

    #[test]
    fn api_with_shared_history_needs_no_profile_directory() {
        let agent = meowo_agent::by_id("antigravity").unwrap();
        assert!(source_installation(agent, Some("api")).unwrap().is_none());
        let agent = meowo_agent::by_id("claude").unwrap();
        assert!(source_installation(agent, Some("../other")).is_err());
    }

    #[test]
    fn same_session_id_reads_the_selected_accounts_messages() {
        let root = tempfile::tempdir().unwrap();
        for (provider, relative, line) in [
            ("claude", "projects/project/shared.jsonl", r#"{"type":"user","uuid":"u","message":{"role":"user","content":"MARKER"}}"#),
            ("kimi", "sessions/project/shared/agents/main/wire.jsonl", r#"{"type":"turn.prompt","input":"MARKER"}"#),
            ("codex", "sessions/2026/10/30/rollout-1-shared.jsonl", r#"{"type":"event_msg","payload":{"type":"user_message","message":"MARKER"}}"#),
        ] {
            let source = meowo_agent::by_id(provider).unwrap();
            let spec = source.telemetry().unwrap().transcript().unwrap();
            let accounts = ["original", "other"].map(|marker| {
                let dir = root.path().join(provider).join(marker);
                let inst = source.installation_for_profile(&dir).unwrap();
                let path = inst.data_dir.join(relative);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, format!("{}\n", line.replace("MARKER", marker))).unwrap();
                (marker, inst)
            });
            for (marker, inst) in accounts {
                let path = spec.resolve_transcript_for_installation(&inst, None, "shared").unwrap();
                let items = meowo_agent::read_chat_delta(spec, &path, 0, None).items;
                assert!(items.iter().any(|item| matches!(item,
                    meowo_agent::ChatItem::UserText { text, .. } if text == marker
                )), "{provider}: {items:?}");
            }
        }
    }

    #[test]
    fn chat_handoff_can_read_a_journal_without_a_cli_file() {
        let message = JournalItem {
            id: "u".into(),
            ord: 1,
            seq: 1,
            turn_id: None,
            created_at: 1,
            updated_at: 1,
            body: JournalBody::Message {
                role: JournalRole::User,
                text: "来自对话日志".into(),
                state: None,
            },
        };
        for provider in ["grok", "qwen-code"] {
            let source = meowo_agent::by_id(provider).unwrap();
            assert!(crate::chat::writes_journal(provider));
            let journal = std::slice::from_ref(&message);
            let items = handoff_items(source, None, None, "no-file", Some(journal)).unwrap();
            assert!(matches!(&items[..], [meowo_agent::ChatItem::UserText { text, .. }] if text == "来自对话日志"));
        }
    }
}
