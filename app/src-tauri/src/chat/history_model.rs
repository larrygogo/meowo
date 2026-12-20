use super::ChatHistory;

pub(super) fn restore(
    store: &meowo_store::Store,
    history: &mut ChatHistory,
    last_reply_model: Option<String>,
    turn_model: Option<meowo_agent::transcript::TurnModel>,
) {
    // Codex 对话没有持续的状态栏上报，旧会话摘要也没记思考档。用同一轮的两个值，避免串档。
    if let Some(turn) = turn_model.filter(|_| history.chat_session) {
        history.model = Some(turn.model);
        history.effort = turn.effort;
    } else if history.model.is_none() {
        history.model = last_reply_model;
    }
    // 刚切成功还没有新回复时以存档为准（最终做空 P1/P2），新模型不能沿用旧回合的档位。
    let selected = crate::session_settings::pinned_history_model(store, history.session_id, history.model.clone());
    if selected != history.model {
        history.model = selected;
        history.effort = None;
    }
}

#[cfg(test)]
mod tests {
    use crate::chat::*;

    #[test]
    fn codex_history_restores_the_turn_without_overriding_a_new_selection() {
        let dir = std::env::temp_dir().join(format!("meowo-history-{}", crate::remote::generate_token().unwrap()));
        std::fs::create_dir(&dir).unwrap();
        let db = dir.join("board.db");
        let store = crate::open_store(&db).unwrap();
        let project = store.upsert_project_by_root(&dir.to_string_lossy(), "history", 1).unwrap();
        let thread = "codex-history-test";
        let (sid, _) = store.start_session(project, thread, 1).unwrap();
        store.set_session_provider(sid, "codex").unwrap();
        store.set_session_launch_args(sid, r#"{"meowo.ui":"chat","model":"gpt-6.3-astra"}"#).unwrap();
        store.set_session_context(thread, None, None, Some("gpt-6.3-astra"), 1).unwrap();
        let read = || {
            let mut mtimes = ChatMtimes::default();
            mtimes.put_sample(sid, crate::now_ms(), TranscriptSample {
                turn_model: Some(meowo_agent::transcript::TurnModel {
                    model: "gpt-6.3-astra".into(), effort: Some("xhigh".into()),
                }),
                db_title: store.session_header(sid).unwrap().title,
                ..Default::default()
            });
            load_chat_history(
                &db, &Mutex::new(mtimes), &Mutex::default(),
                LiveSignals {
                    alive: Default::default(), pty_live: false, broker_approval: false,
                    runtimes: Default::default(), screen_sight: None,
                },
                sid, ChatRead::default(),
            ).unwrap()
        };
        let history = read();
        assert_eq!(history.model.as_deref(), Some("gpt-6.3-astra"));
        assert_eq!(history.effort.as_deref(), Some("xhigh"));
        store.set_session_launch_args(sid, r#"{"meowo.ui":"chat","model":"next","_pinTurn":"0"}"#).unwrap();
        let switched = read();
        assert_eq!(switched.model.as_deref(), Some("next"));
        assert_eq!(switched.effort, None);
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
