use super::chat_relaunch;
use crate::profile::test_api as api;

// 和 api_profile 集成测试一样，账号设置和会话库都走进程级 MEOWO_DB。
// 只在独立子进程里切换，不能让并行测试读到临时账号，也不用启动 CLI。
#[test]
fn chat_relaunch_profile_matches_resume_after_switch() {
    const CHILD: &str = "MEOWO_TEST_CHAT_RELAUNCH";
    if std::env::var_os(CHILD).is_none() {
        let root = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "terminal::chat::profile_tests::chat_relaunch_profile_matches_resume_after_switch",
                "--nocapture",
            ])
            .env(CHILD, root.path())
            .env("MEOWO_DB", root.path().join("board.db"))
            .env("KIMI_CODE_HOME", root.path().join("kimi"))
            .status()
            .unwrap();
        assert!(status.success() && root.path().join("verified").is_file());
        return;
    }
    let root = std::path::PathBuf::from(std::env::var_os(CHILD).unwrap());
    assert_eq!(crate::db_path(), root.join("board.db"));
    let cwd = root.to_str().unwrap();
    let provider = "antigravity";
    let a = api::create(
        provider,
        "A",
        "https://a.example.invalid/v1",
        "model-a",
        "bearer",
        "fake-a",
    )
    .unwrap();
    let b = api::create(
        provider,
        "B",
        "https://b.example.invalid/v1",
        "model-b",
        "bearer",
        "fake-b",
    )
    .unwrap();
    let old = crate::acp::session::create_row(
        provider,
        cwd,
        "old-a",
        1,
        &api::launch_env(provider, Some(&a)),
    )
    .unwrap();
    let default = crate::acp::session::create_row(provider, cwd, "old-default", 1, &[]).unwrap();
    let store = crate::open_store(&crate::db_path()).unwrap();
    let check = |case: &str, sid, native: &str, target: Option<&str>| {
        let expected = api::launch_env(provider, target);
        let gateway = |env: Vec<(String, String)>| {
            env.into_iter()
                .filter(|(k, _)| k == "MEOWO_PROFILE" || k.starts_with("AGY_LLM_GATEWAY_"))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let expected = gateway(expected);
        assert_eq!(expected.is_empty(), target.is_none());
        assert_eq!(gateway(api::resume_env(native).unwrap()), expected);
        for command in ["/clear", "/fork"] {
            let plan = chat_relaunch(sid, command).unwrap();
            assert_eq!(gateway(plan.env), expected, "{native} {command}");
        }
        eprintln!("{case} verified resume, clear and fork plan");
    };
    crate::settings::update_settings(|s| {
        s.active_profile.remove(provider);
        Ok(())
    })
    .unwrap();
    check("A_to_default", old, "old-a", None);
    api::set_active(provider, &a).unwrap();
    check("default_to_A", default, "old-default", Some(&a));
    check("A_to_A", old, "old-a", Some(&a));
    api::set_active(provider, &b).unwrap();
    check("A_to_B", old, "old-a", Some(&b));

    let args = r#"{"meowo.ui":"chat","model":"model-a","permission":"ask"}"#;
    store.set_session_launch_args(old, args).unwrap();
    for command in ["/clear", "/fork"] {
        let plan = chat_relaunch(old, command).unwrap();
        assert!(!plan.selections.contains_key("model"));
        assert!(!plan.stored.contains_key("model"));
        assert!(!plan.argv.iter().any(|arg| arg.contains("model-a")));
        assert_eq!(plan.stored["meowo.ui"], "chat");
        assert_eq!(plan.selections["permission"], "ask");
    }
    assert_eq!(
        store.session_profile(old).unwrap().as_deref(),
        Some(a.as_str())
    );
    assert_eq!(
        store.session_launch_args(old).unwrap().as_deref(),
        Some(args)
    );

    // 用实际启动环境建新段，接续后不能把旧模型抄回来，也不能改写上一段。
    let replaced = crate::acp::session::create_row(
        provider,
        cwd,
        "before-clear",
        1,
        &api::launch_env(provider, Some(&a)),
    )
    .unwrap();
    store.set_session_launch_args(replaced, args).unwrap();
    let plan = chat_relaunch(replaced, "/clear").unwrap();
    let next = crate::acp::session::create_row(provider, cwd, "after-clear", 1, &plan.env).unwrap();
    plan.finish_clear(replaced, next).unwrap();
    let saved: serde_json::Value =
        serde_json::from_str(&store.session_launch_args(next).unwrap().unwrap()).unwrap();
    assert!(saved.get("model").is_none());
    assert_eq!(saved["meowo.ui"], "chat");
    assert_eq!(saved["permission"], "ask");
    assert_eq!(saved[super::CHAT_CLEARED_MARKER], "1");
    assert_eq!(
        store.session_header(next).unwrap().predecessor_id,
        Some(replaced)
    );
    assert_eq!(
        store.session_profile(next).unwrap().as_deref(),
        Some(b.as_str())
    );
    assert_eq!(
        store.session_profile(replaced).unwrap().as_deref(),
        Some(a.as_str())
    );
    assert_eq!(
        store.session_launch_args(replaced).unwrap().as_deref(),
        Some(args)
    );
    let fork = chat_relaunch(next, "/fork").unwrap();
    assert!(!fork.stored.contains_key(super::CHAT_CLEARED_MARKER));

    api::remove(provider, &a).unwrap();
    check("removed_A_to_B", old, "old-a", Some(&b));
    api::remove(provider, &b).unwrap();

    // 禁止跨账号恢复的插件不能用默认登录替代已删除的账号。
    let locked = crate::acp::session::create_row("opencode", cwd, "locked", 1, &[]).unwrap();
    store.set_session_profile(locked, Some("gone")).unwrap();
    for command in ["/clear", "/fork"] {
        assert!(chat_relaunch(locked, command)
            .err()
            .unwrap()
            .contains("已被删除"));
    }

    // 独立历史找不到副本时，分叉不能退到已删除的账号；清空不用旧历史，仍可新开。
    let lost = crate::acp::session::create_row("kimi", cwd, "missing-transcript", 1, &[]).unwrap();
    store.set_session_profile(lost, Some("gone")).unwrap();
    let fresh = chat_relaunch(lost, "/clear").unwrap();
    assert!(!fresh.env.iter().any(|(key, _)| key == "MEOWO_PROFILE"));
    assert!(chat_relaunch(lost, "/fork")
        .err()
        .is_some_and(|e| e.contains("已被删除")));

    // 旧中转的配置已删除，也要校验官方清单。用不存在的程序模拟清单不可用。
    let agent = meowo_agent::by_id(provider).unwrap();
    let missing = root.join("missing-cli").to_string_lossy().into_owned();
    meowo_agent::command_override::set_all([(provider.to_owned(), missing.clone())].into());
    assert_eq!(agent.launch_argv(), [missing]);
    let mut selections = serde_json::from_str(args).unwrap();
    let dropped = super::prepare_resume_model(agent, Some(&a), None, Some(&root), &mut selections);
    assert_eq!(dropped.as_deref(), Some("model-a"));
    std::fs::write(root.join("verified"), "ok").unwrap();
}
