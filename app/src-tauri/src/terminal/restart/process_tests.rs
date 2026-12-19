//! Windows 独立进程探针。真实 AppHandle、ConPTY 和 PowerShell，测试进程代替 agy 和 wt。
//! 只记录隔离账号的标识、模型和参数。子进程使用空的用户目录，不打开窗口。
use super::*;
use crate::profile::test_api as api;
use std::{fs, path::Path, process::Command, time::Duration};
use tauri::Manager;

const CHILD: &str = "MEOWO_RESUME_MATRIX_CHILD";
const PROVIDER: &str = "antigravity";
const SESSION: &str = "a06342a5-b25d-46c6-a810-2eda93ea1ed3";

// wt 仅转发 Meowo 构造的编码命令，去掉交互窗口的 -NoExit。agy 记录实际收到的参数。
const RECEIVER: &str = r#"
use std::{env, fs, os::windows::process::CommandExt, process::Command, time::Duration};
fn main() {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let exe = env::current_exe().unwrap();
    let root = exe.parent().unwrap();
    if exe.ends_with("wt.exe") {
        let cwd = args.windows(2).find(|a| a[0] == "-d").unwrap();
        let i = args.iter().position(|a| a == "-EncodedCommand").unwrap();
        assert_eq!(args[i-1], "-NoExit");
        let mut shell = Command::new("powershell");
        shell.args(["-NoProfile", "-NonInteractive"])
            .args(&args[i..]).current_dir(&cwd[1]).env("MATRIX_EXTERNAL", "1")
            .env("AGY_LLM_GATEWAY_MODELS", "stale-model")
            .env("AGY_LLM_GATEWAY_URL", "https://stale.invalid")
            .env("AGY_LLM_GATEWAY_API_KEY", "test-stale")
            .creation_flags(0x08000000);
        if root.join("interrupt-shell").exists() {
            let mut child = shell.spawn().unwrap();
            for _ in 0..500 {
                if root.join("agent-started").exists() {
                    child.kill().unwrap();
                    child.wait().unwrap();
                    fs::write(root.join("shell-stopped"), "").unwrap();
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("missing agent-started");
        }
        let status = shell.output().unwrap().status;
        assert!(status.success());
        fs::write(root.join("external-done"), "").unwrap();
        return;
    }
    if !args.iter().any(|arg| arg == "--conversation") { return; }
    assert_ne!(env::var("AGY_LLM_GATEWAY_API_KEY").as_deref(), Ok("test-stale"));
    if root.join("exit-early").exists() {
        if root.join("delayed").exists() {
            fs::write(root.join("agent-started"), "").unwrap();
            eprintln!("resume failed");
            std::thread::sleep(Duration::from_millis(350));
        }
        fs::write(root.join("exit-observed"), "").unwrap();
        std::process::exit(23);
    }
    let mut data = vec![env::var("MEOWO_PROFILE").unwrap_or_default(),
                        env::var("AGY_LLM_GATEWAY_MODELS").unwrap_or_default(),
                        env::var("AGY_LLM_GATEWAY_URL").unwrap_or_default()];
    data.extend(args);
    fs::write(root.join("pending"), data.join("\n")).unwrap();
    fs::rename(root.join("pending"), root.join("received")).unwrap();
    println!("ready");
    if env::var_os("MATRIX_EXTERNAL").is_none() { std::thread::sleep(Duration::from_secs(30)); }
}
"#;

fn run_isolated() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("extended-receiver"), "").unwrap();
    let receiver = root.join("receiver.rs");
    fs::write(&receiver, RECEIVER).unwrap();
    let exe = root.join("agy.exe");
    assert!(Command::new("rustc")
        .arg(&receiver)
        .arg("-o")
        .arg(&exe)
        .status()
        .unwrap()
        .success());
    fs::copy(&exe, root.join("wt.exe")).unwrap();
    let system = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
    let paths = [
        root.to_owned(),
        system.join("WindowsPowerShell/v1.0"),
        system,
    ];
    let mut child = Command::new(std::env::current_exe().unwrap());
    child
        .current_dir(root)
        .args([
            "--exact",
            "terminal::restart::process_tests::windows_resume_process_matrix",
            "--ignored",
            "--nocapture",
        ])
        .env(CHILD, root)
        .env("MEOWO_DB", root.join("board.db"))
        .env("PATH", std::env::join_paths(paths).unwrap())
        .env_remove("MATRIX_EXTERNAL");
    for name in [
        "HOME",
        "USERPROFILE",
        "LOCALAPPDATA",
        "APPDATA",
        "TMP",
        "TEMP",
    ] {
        child.env(name, root);
    }
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("AGY_") || key == "MEOWO_PROFILE" {
            child.env_remove(key);
        }
    }
    child
        .env("AGY_LLM_GATEWAY_MODELS", "stale-model")
        .env("AGY_LLM_GATEWAY_URL", "https://stale.invalid")
        .env("AGY_LLM_GATEWAY_API_KEY", "test-stale");
    assert!(child.status().unwrap().success() && root.join("verified").is_file());
}

fn read_marker(root: &Path, name: &str) -> String {
    let path = root.join(name);
    for _ in 0..150 {
        if let Ok(data) = fs::read_to_string(&path) {
            fs::remove_file(path).unwrap();
            return data;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("missing marker {name}");
}

#[test]
#[ignore = "Windows 真实 AppHandle 和进程探针，单独运行"]
fn windows_resume_process_matrix() {
    let Some(root) = std::env::var_os(CHILD).map(std::path::PathBuf::from) else {
        return run_isolated();
    };
    assert_eq!(crate::db_path(), root.join("board.db"));
    let app = tauri::Builder::default()
        .any_thread()
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    app.manage(crate::AppState {
        db_path: crate::db_path(),
        tx_cache: Default::default(),
        chat_mtimes: Default::default(),
        process_snapshots: Default::default(),
        session_runtimes: Default::default(),
        confirms: Default::default(),
        update: Default::default(),
        downloaded_update: Default::default(),
        update_downloading: Default::default(),
        update_download_cancel: tokio::sync::watch::channel(false).0,
        update_cancel_superseded: Default::default(),
        update_rollback: Default::default(),
        update_slot_rollback: Default::default(),
        update_progress: Default::default(),
        ptys: Default::default(),
        bg_ptys: Default::default(),
    });
    let handle = app.handle();
    let broker = &app.state::<crate::AppState>().ptys;
    let make =
        |name, url, model| api::create(PROVIDER, name, url, model, "bearer", "test-key").unwrap();
    let a = make("A", "https://a.example.invalid/v1", "model-a");
    let b = make("B", "https://b.example.invalid/v1", "model-b");
    let cwd = root.to_str().unwrap();
    let sid = crate::acp::session::create_row(
        PROVIDER,
        cwd,
        SESSION,
        1,
        &api::launch_env(PROVIDER, Some(&a)),
    )
    .unwrap();
    let store = crate::open_store(&crate::db_path()).unwrap();
    api::set_active(PROVIDER, &b).unwrap();
    crate::settings::update_settings(|settings| {
        settings.session_open_in = "terminal".into();
        settings.resume_terminal = "wt".into();
        settings
            .agent_launch
            .entry(PROVIDER.into())
            .or_default()
            .command = root.join("agy.exe").to_string_lossy().into_owned();
        Ok(())
    })
    .unwrap();
    let reset = || {
        store.set_session_profile(sid, Some(&a)).unwrap();
        store
            .set_session_launch_args(sid, r#"{"approval":"accept-edits","model":"model-a"}"#)
            .unwrap();
    };
    let managed_start = |overrides| {
        start_managed_resume_sized(
            handle.clone(),
            broker.clone(),
            sid,
            Some(cwd.into()),
            SESSION.into(),
            PROVIDER.into(),
            crate::pty::TerminalSize::new(100, 30),
            overrides,
        )
    };
    for target in [Some(b.as_str()), None] {
        if target.is_none() {
            crate::settings::update_settings(|settings| {
                settings.active_profile.remove(PROVIDER);
                Ok(())
            })
            .unwrap();
        }
        let capture = || {
            let received = read_marker(&root, "received");
            let fields = received.lines().collect::<Vec<_>>();
            if let Some(profile) = target {
                assert_eq!(fields[0], profile);
                assert_eq!(fields[1], "model-b");
                assert!(fields[2].starts_with("https://b.example.invalid"));
            } else {
                assert_eq!(fields[..3], ["", "", ""]);
            }
            assert!(fields.windows(2).any(|p| p == ["--conversation", SESSION]));
            assert!(fields.windows(2).any(|p| p == ["--mode", "accept-edits"]));
            assert!(!fields.contains(&"model-a"));
            assert_eq!(store.session_profile(sid).unwrap().as_deref(), target);
            received
        };
        reset();
        assert!(managed_start(None).unwrap());
        let managed = capture();
        eprintln!("managed resume verified");
        reset();
        assert!(
            restart_session_checked(handle, broker, &store, sid, PROVIDER, None, None).unwrap()
        );
        assert_eq!(capture(), managed);
        broker.stop(sid).unwrap();
        assert!(wait_pty_released(broker, sid));
        eprintln!("managed restart verified");
        reset();
        assert!(
            tauri::async_runtime::block_on(crate::terminal::resume_session(
                handle.clone(),
                app.state(),
                Some(cwd.into()),
                SESSION.into(),
                PROVIDER.into(),
            ))
            .unwrap()
        );
        assert_eq!(capture(), managed);
        read_marker(&root, "external-done");
        eprintln!(
            "external resume via Windows PowerShell verified (relay = {})",
            target.is_some()
        );
    }
    reset();
    let before = store.session_launch_args(sid).unwrap();
    fs::write(root.join("exit-early"), "").unwrap();
    let error = managed_start(Some([("approval".into(), "auto".into())].into())).unwrap_err();
    assert!(root.join("exit-observed").exists());
    assert!(error.contains("23"), "{error}");
    assert_eq!(store.session_launch_args(sid).unwrap(), before);
    assert_eq!(
        store.session_profile(sid).unwrap().as_deref(),
        Some(a.as_str())
    );
    eprintln!("managed exit 23 rolled back account and options");
    fs::remove_file(root.join("exit-observed")).unwrap();
    assert!(start_external_resume(
        handle,
        sid,
        Some(cwd.into()),
        SESSION.into(),
        PROVIDER.into()
    )
    .is_err());
    read_marker(&root, "exit-observed");
    read_marker(&root, "external-done");
    assert_eq!(store.session_launch_args(sid).unwrap(), before);
    assert_eq!(
        store.session_profile(sid).unwrap().as_deref(),
        Some(a.as_str())
    );
    eprintln!("external exit 23 kept account and options");
    // 第四轮复审的接收器主动中止自己创建的 PowerShell。外部自带的接收器没有这套信号。
    if root.join("extended-receiver").is_file() {
        fs::write(root.join("delayed"), "").unwrap();
        fs::write(root.join("interrupt-shell"), "").unwrap();
        let external = start_external_resume(
            handle,
            sid,
            Some(cwd.into()),
            SESSION.into(),
            PROVIDER.into(),
        );
        read_marker(&root, "shell-stopped");
        let kept = store.session_launch_args(sid).unwrap() == before
            && store.session_profile(sid).unwrap().as_deref() == Some(a.as_str());
        fs::remove_file(root.join("exit-early")).unwrap();
        assert!(managed_start(None).unwrap());
        read_marker(&root, "received");
        fs::write(root.join("exit-early"), "").unwrap();
        reset();
        store
            .set_session_launch_args(sid, r#"{"approval":"accept-edits"}"#)
            .unwrap();
        let old = store.session_launch_args(sid).unwrap();
        let restart = restart_session_checked(handle, broker, &store, sid, PROVIDER, None, None);
        eprintln!("shell interrupted {external:?}, kept {kept}, delayed restart {restart:?}");
        assert!(external.is_err() && kept);
        assert!(restart.is_err());
        assert_eq!(
            store.session_profile(sid).unwrap().as_deref(),
            Some(a.as_str())
        );
        assert_eq!(store.session_launch_args(sid).unwrap(), old);
    }
    fs::write(root.join("verified"), "").unwrap();
}
