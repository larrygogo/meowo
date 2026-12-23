// 只替换测试副本的装配，不替换会话、委派或消息处理器。
pub fn run() {
    use windows_sys::Win32::System::{JobObjects::*, Threading::GetCurrentProcess};
    let root = PathBuf::from(std::env::var_os("P1_HOME").expect("probe launcher required"));
    let path = db_path();
    let wv = root.join("webview");
    assert!(cfg!(debug_assertions) && root.is_absolute());
    assert_eq!(meowo_agent::home_dir().as_ref(), Some(&root));
    assert_eq!(path, root.join(".meowo/board.db"));
    assert_eq!(std::env::current_dir().unwrap(), root.join("repo"));
    assert_eq!(std::env::var("WEBVIEW2_USER_DATA_FOLDER").unwrap(), wv.to_string_lossy());
    assert!(root.join("probe-only").is_file());
    for key in ["ANTHROPIC_BASE_URL", "OPENAI_BASE_URL", "P1_SITE"] {
        let address: url::Url = std::env::var(key).unwrap().parse().unwrap();
        assert_eq!(address.host_str(), Some("127.0.0.1"));
        assert_eq!(address.scheme(), "http");
    }
    // 进程启动 CLI/WebView2 前先纳入独立 Job。驱动异常退出，stdin 断开也要收尽子进程。
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        assert!(!job.is_null());
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        assert_ne!(SetInformationJobObject(job, JobObjectExtendedLimitInformation,
            &info as *const _ as *const _, std::mem::size_of_val(&info) as u32), 0);
        assert_ne!(AssignProcessToJobObject(job, GetCurrentProcess()), 0);
    }
    harden_dll_search_path();
    pty::set_host(&pty_host::AppPtyHost);
    let ptys = pty::PtyBroker::new().unwrap();
    let approval_ptys = ptys.clone();
    let tx_cache = Arc::new(Mutex::new(meowo_agent::TranscriptCache::new()));
    open_store(&path).unwrap();
    let mut context = tauri::generate_context!();
    context.config_mut().identifier = format!("io.meowo.leadprobe.p{}", std::process::id());
    context.config_mut().build.dev_url = Some(std::env::var("P1_SITE").unwrap().parse().unwrap());
    context.config_mut().app.windows.clear();
    tauri::Builder::default()
        // APP_STATE
        // HANDLERS
        .setup(move |app| {
            approval_ptys.set_app_handle(app.handle().clone());
            app.manage(shell_terminal::ShellTerminals::default());
            app.manage(browser_pane::BrowserPanes::default());
            app.manage(remote::RemoteRuntime::default());
            app.manage(remote_update::RemoteUpdate::default());
            spawn_board_notifier(app.handle().clone());
            spawn_db_watcher(app.handle().clone(), path.clone());
            spawn_transcript_watcher(app.handle().clone(), path.clone());
            prompt_queue::recover_prompt_deliveries(app.handle());
            let handle = app.handle().clone();
            let cwd = root.join("repo");
            let query = percent_encoding::utf8_percent_encode(
                cwd.to_str().unwrap(), percent_encoding::NON_ALPHANUMERIC);
            let entry = format!("index.html?newSession=1&cwd={query}&provider=claude");
            tauri::WebviewWindowBuilder::new(app, "chat", tauri::WebviewUrl::App(entry.into()))
                .data_directory(wv).visible(false).skip_taskbar(true).focused(false)
                .inner_size(1280.0, 860.0).decorations(false).build()?;
            // 测试进程的私有管道直连自己的 WebView2，无调试端口，也不能找到其他页面。
            let view = app.get_webview("chat").unwrap();
            std::thread::spawn(move || {
                use std::io::BufRead;
                use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
                use windows::core::HSTRING;
                for row in std::io::stdin().lock().lines().map_while(Result::ok) {
                    let Ok((id, method, params)) = serde_json::from_str::<(u32,String,serde_json::Value)>(&row)
                        else { break };
                    if !matches!(method.as_str(), "Runtime.evaluate" | "Page.captureScreenshot"
                        | "Input.dispatchMouseEvent" | "Input.insertText" | "Input.dispatchKeyEvent") { break; }
                    if view.with_webview(move |platform| unsafe {
                        let controller = platform.controller();
                        let _ = controller.SetIsVisible(true);
                        let core = controller.CoreWebView2().unwrap();
                        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
                            move |result, data| {
                                let error = result.err().map(|e| e.to_string());
                                println!("P1{}", serde_json::json!([id,error,data]));
                                Ok(())
                            },
                        ));
                        let name = HSTRING::from(method.as_str());
                        let body = HSTRING::from(params.to_string());
                        core.CallDevToolsProtocolMethod(&name, &body, &handler).unwrap();
                    }).is_err() { break; }
                }
                handle.exit(0);
            });
            Ok(())
        })
        .build(context).unwrap()
        .run(|app, event| if matches!(event, tauri::RunEvent::Exit) {
            crate::acp::retire_all();
            app.state::<AppState>().ptys.shutdown();
        });
}

// 只读故障注入，供并发冲突和登记中断场景传递同一请求号。不会放入正式构建。
#[tauri::command]
async fn probe_reserved_dispatch(
    app: tauri::AppHandle,
    session_id: i64,
    request_id: String,
    goal: String,
    retry_of: Option<String>,
) -> Result<meowo_protocol::delegation::Delegation, String> {
    tauri::async_runtime::spawn_blocking(move || {
        delegation::dispatch_from(&app, session_id, &request_id, &goal, retry_of.as_deref(), false, false)
    })
    .await
    .map_err(|_| "delegation/failed".to_owned())?
}
