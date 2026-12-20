//! 「在原项目里继续」：目录已删的会话（多是被清理掉的 worktree）搬到原项目主目录，用原会话 id 续接。
//!
//! 这里只做搬家：校验 → 按插件声明复制会话记录（只复制） → 会话 cwd 改成原项目、放回进行中。
//! 续接本身交回现有入口：终端会话由前端照常拉起托管终端（`start_managed_terminal`，恢复计划会按插件
//! 声明带上新目录），对话会话发第一句话时照常重新打开（`reopen_chat_session` 用库里的新 cwd）。
//! 两条路都读库里的 cwd，搬完以后与目录从没删过的会话走同一套逻辑，不另起一条续接路径。
//!
//! 哪些家能这样续、要做什么，见 `meowo_agent::relocate` 的实测表。

/// 搬家的库操作（命令外壳只管线程、判活与刷新，便于单测）。成功返回原项目目录（正斜杠）。
///
/// 错误一律是 `relocate/<代码>`，前端经 errors.ts 映射成双语文案。
pub(crate) fn relocate_to_origin(store: &meowo_store::Store, sid: i64, now_ms: i64) -> Result<String, String> {
    crate::delegation::coordinator::reject(store, sid)?;
    crate::delegation::reject_replacement(store, sid)?;
    let header = store.session_header(sid).map_err(|e| e.to_string())?;
    let cwd = header.cwd.as_deref().ok_or("relocate/not_missing")?;
    // 目录还在（或别处已经搬过）就不该走这里：照常恢复即可，不改它的目录。
    if !crate::session_query::cwd_is_missing(Some(cwd)) {
        return Err("relocate/not_missing".into());
    }
    let recorded = store.session_origin_root(sid).ok().flatten();
    let origin = crate::wtnew::origin::origin_for_missing(recorded.as_deref(), cwd).ok_or("relocate/origin_missing")?;
    let agent = meowo_agent::resolve(Some(&header.provider)).ok_or("relocate/unsupported")?;
    let spec = agent.resume_elsewhere().ok_or("relocate/unsupported")?;
    if agent.resume_args().is_empty() {
        return Err("relocate/unsupported".into());
    }
    // 先复制再改库：复制失败时会话保持原样（仍是目录已删、只读），用户还能选「新开会话」。
    if let Some(copy) = spec.copy_record {
        copy(&header.cc_session_id, &origin).map_err(|error| {
            eprintln!("会话 {sid} 的记录复制到 {origin} 失败: {error}");
            if error.starts_with("relocate/") { error } else { "relocate/copy_failed".to_string() }
        })?;
    }
    store.set_session_cwd(sid, &origin, now_ms).map_err(|e| e.to_string())?;
    // 已完成的放回进行中：它接下来就要接着聊。apply_archived 的「目录已删不能放回」守卫此刻已不成立。
    if header.archived {
        crate::session_command::apply_archived(store, sid, false, now_ms)?;
    }
    Ok(origin)
}

/// 前端「在原项目里继续」。只搬家，返回原项目目录；续接由前端接着走现有的恢复入口（见模块头）。
#[tauri::command]
pub(crate) async fn continue_in_origin(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    session_id: i64,
) -> Result<String, String> {
    let db = state.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let store = crate::open_store(&db)?;
        // 进程还连着的会话不搬：它就在原目录里跑，目录「没了」只是看起来（与侧栏 cwd_missing 同口径）。
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        if crate::terminal::session_agent_alive(&store, session_id)? {
            return Err("relocate/still_running".into());
        }
        let origin = relocate_to_origin(&store, session_id, crate::now_ms())?;
        crate::watch::emit_board_changed(&app, "continue-in-origin");
        Ok(origin)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::relocate_to_origin;

    struct Fixture {
        base: std::path::PathBuf,
        origin: std::path::PathBuf,
        gone: std::path::PathBuf,
    }

    impl Fixture {
        fn new(tag: &str) -> Self {
            let base = std::env::temp_dir().join(format!("meowo-origin-continue-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            let origin = base.join("billing");
            // 主检出：`.git` 是目录（origin_for_missing 只认它）。
            std::fs::create_dir_all(origin.join(".git")).unwrap();
            let gone = base.join("billing-fix");
            Self { base, origin, gone }
        }

        fn session(&self, store: &meowo_store::Store, provider: &str, archived: bool) -> i64 {
            let project = store.upsert_project_by_root("/p", "p", 1).unwrap();
            let (sid, _) = store.start_session(project, &format!("{provider}-id"), 1).unwrap();
            store.set_session_provider(sid, provider).unwrap();
            store.set_session_cwd(sid, &self.gone.to_string_lossy(), 2).unwrap();
            store.set_session_origin_root(sid, &self.origin.to_string_lossy()).unwrap();
            if archived {
                store.set_session_archived(sid, true, 3).unwrap();
            }
            sid
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    fn norm(path: &std::path::Path) -> String {
        path.to_string_lossy().replace('\\', "/")
    }

    #[test]
    fn moves_cwd_to_origin_and_reopens_done_session() {
        let fx = Fixture::new("move");
        let store = meowo_store::Store::open_in_memory().unwrap();
        // codex 不用复制记录（rollout 全局存），只改库。
        let sid = fx.session(&store, "codex", true);
        let origin = relocate_to_origin(&store, sid, 10).expect("原项目在、codex 可续");
        assert_eq!(origin, norm(&fx.origin));
        let header = store.session_header(sid).unwrap();
        assert_eq!(header.cwd.as_deref(), Some(origin.as_str()), "库里的 cwd 换成原项目，列表不再标目录已删除");
        assert!(!crate::session_query::cwd_is_missing(header.cwd.as_deref()));
        assert!(!header.archived, "放回进行中");
    }

    #[test]
    fn unsupported_agent_is_refused_without_touching_the_row() {
        let fx = Fixture::new("unsupported");
        let store = meowo_store::Store::open_in_memory().unwrap();
        // kimi 实测续不上（工作目录固定取会话记的旧目录）。
        let sid = fx.session(&store, "kimi", true);
        assert_eq!(relocate_to_origin(&store, sid, 10), Err("relocate/unsupported".into()));
        let header = store.session_header(sid).unwrap();
        assert_eq!(header.cwd.as_deref(), Some(fx.gone.to_string_lossy().as_ref()), "拒绝时目录照旧是已删的那个");
        assert!(header.archived);
    }

    #[test]
    fn origin_gone_too_keeps_read_only() {
        let fx = Fixture::new("origin-gone");
        let store = meowo_store::Store::open_in_memory().unwrap();
        let sid = fx.session(&store, "codex", false);
        std::fs::remove_dir_all(&fx.origin).unwrap();
        assert_eq!(relocate_to_origin(&store, sid, 10), Err("relocate/origin_missing".into()));
        assert!(crate::session_query::cwd_is_missing(store.session_header(sid).unwrap().cwd.as_deref()));
    }

    #[test]
    fn directory_still_there_is_not_relocated() {
        let fx = Fixture::new("present");
        let store = meowo_store::Store::open_in_memory().unwrap();
        let sid = fx.session(&store, "codex", false);
        std::fs::create_dir_all(&fx.gone).unwrap();
        assert_eq!(relocate_to_origin(&store, sid, 10), Err("relocate/not_missing".into()));
    }
}
