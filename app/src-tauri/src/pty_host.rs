//! [`crate::pty::PtyHost`] 的宿主实现：每个方法原样转发到原来 pty 直接调用的那个宿主函数。
//! 为什么要有这层见 `pty/host.rs`（终端解耦第 2a 步）。

use crate::pty::{LaunchPlan, McpSession, PtyHost, RemoteLaunch, SessionGuard};
use portable_pty::CommandBuilder;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub(crate) struct AppPtyHost;

fn mcp_env(session: Option<McpSession<'_>>) -> Option<crate::browser_agent::McpSessionEnv<'_>> {
    session.map(|s| crate::browser_agent::McpSessionEnv {
        endpoint: s.endpoint,
        token: s.token,
        protocol: s.protocol,
    })
}

impl LaunchPlan for crate::lead_native::opencode_http::LaunchPlan {
    fn args(&self) -> &[String] {
        &self.args
    }
    fn env(&self) -> &[(String, String)] {
        &self.env
    }
    fn launched(self: Box<Self>, child_pid: Option<u32>) {
        crate::lead_native::opencode_http::LaunchPlan::launched(*self, child_pid);
    }
}

impl RemoteLaunch for crate::lead_native::codex_app_server::Launch {
    fn bind_tui(self: Box<Self>, tui_pid: Option<u32>) {
        crate::lead_native::codex_app_server::bind_tui(*self, tui_pid);
    }
    fn abort(self: Box<Self>) {
        crate::lead_native::codex_app_server::abort(*self);
    }
}

impl SessionGuard for crate::acp::agy_gateway::Gateway {}

impl PtyHost for AppPtyHost {
    fn launch_plan(&self, provider: &str, argv: &[String], env: &[(String, String)]) -> Option<Box<dyn LaunchPlan>> {
        crate::lead_native::opencode_http::launch_plan(provider, argv, env).map(|p| Box::new(p) as Box<dyn LaunchPlan>)
    }
    fn hook_env(&self) -> Vec<(String, String)> {
        crate::hook_server::pty_env()
    }
    fn mcp_launch_args(&self, provider: &str, session: Option<McpSession<'_>>) -> Vec<String> {
        crate::browser_agent::launch_args(provider, mcp_env(session))
    }
    fn mcp_launch_env(&self, provider: &str, env: &[(String, String)]) -> Vec<(String, String)> {
        crate::browser_agent::launch_env(provider, env)
    }
    fn lead_dir_grant(
        &self,
        provider: &str,
        env: &[(String, String)],
        cwd: Option<&str>,
        extra_env: &mut Vec<(String, String)>,
    ) -> Vec<String> {
        crate::lead_runtime::dir_grant(provider, env, cwd, extra_env)
    }
    fn lead_launch_args(&self, provider: &str, env: &[(String, String)], session: Option<McpSession<'_>>) -> Vec<String> {
        crate::lead_runtime::launch_args(provider, env, mcp_env(session))
    }
    fn memory_launch_args(&self, provider: &str, env: &[(String, String)], cwd: Option<&str>, argv: &[String]) -> Vec<String> {
        crate::memory_scope::launch_args(provider, env, cwd, argv)
    }
    fn attach_gateway(
        &self,
        provider: &str,
        env: &[(String, String)],
        command: &mut CommandBuilder,
    ) -> Result<Option<Box<dyn SessionGuard>>, String> {
        crate::acp::agy_gateway::attach_pty(provider, env, command)
            .map(|gw| gw.map(|g| Box::new(g) as Box<dyn SessionGuard>))
            .map_err(|e| e.to_string())
    }
    fn prepare_remote_launch(
        &self,
        session_id: i64,
        provider: &str,
        env: &[(String, String)],
        command: &mut CommandBuilder,
    ) -> Option<Box<dyn RemoteLaunch>> {
        crate::lead_native::codex_app_server::prepare_launch(session_id, provider, env, command)
            .map(|l| Box::new(l) as Box<dyn RemoteLaunch>)
    }
    fn serves_tui(&self, server_pid: u32, tui_pid: u32) -> bool {
        crate::lead_native::codex_app_server::serves_tui(server_pid, tui_pid)
    }
    fn lingering_server_pids(&self) -> std::collections::HashSet<u32> {
        crate::lead_native::codex_app_server::lingering_server_pids()
    }

    fn close_session_panels(&self, app: &tauri::AppHandle, session_id: i64) {
        crate::browser_agent::close_session_panels(app, session_id);
    }
    fn notify_unexpected_exit(&self, app: &tauri::AppHandle, session_id: i64, code: u32) {
        crate::exit_report::notify_unexpected_exit(app, session_id, code);
    }
    fn cancel_resume(&self, token: &str) {
        meowo_reporter::resume::cancel(token);
    }
    fn board_changed(&self, app: &tauri::AppHandle, reason: &'static str) {
        crate::watch::emit_board_changed(app, reason);
    }
    fn move_prompt_queue(&self, db: &Path, from: i64, to: i64) {
        // 原函数只在非测试构建存在；pty 的调用点同样带 cfg(not(test))，测试里不会走到这里。
        #[cfg(not(test))]
        crate::prompt_queue::move_prompt_queue(db, from, to);
        #[cfg(test)]
        let _ = (db, from, to);
    }
    fn reassign_panels(&self, from: i64, to: i64) {
        crate::device_context::rebind_input(from, to);
        crate::browser_agent::reassign_panels(from, to);
    }
    fn migrate_queued_settings(&self, from: i64, to: i64) {
        crate::session_settings::migrate_queued(from, to);
    }
    fn apply_launch_server_settings(
        &self,
        db: PathBuf,
        session_id: i64,
        native: String,
        provider: String,
        selections: HashMap<String, String>,
    ) {
        crate::session_settings::apply_launch_server_settings(db, session_id, native, provider, selections);
    }
    fn chat_hosted(&self, session_id: i64) -> bool {
        crate::acp::is_active(session_id)
    }
    fn is_chat_request(&self, request_id: &str) -> bool {
        request_id.starts_with(crate::acp::REQUEST_PREFIX)
    }

    fn chat_window_in_view(&self, app: &tauri::AppHandle) -> bool {
        crate::window::chat_window_in_view(app)
    }
    fn open_chat_window_quiet(&self, app: tauri::AppHandle, session_id: i64) {
        crate::window::open_chat_window_quiet(app, session_id);
    }
    fn terminal_is_light(&self, app: &tauri::AppHandle) -> bool {
        !crate::window::theme_is_dark(app, &crate::settings::load_settings().theme)
    }

    fn prepare_shell_command(&self, command: &mut CommandBuilder, shell: &str) {
        crate::shell_claude::prepare(command, shell);
    }
    fn pwsh_available(&self) -> bool {
        // 原函数只在 Windows 存在；shell_terminal 的调用点同样只在 Windows 分支。
        #[cfg(target_os = "windows")]
        {
            crate::terminal::pwsh_available()
        }
        #[cfg(not(target_os = "windows"))]
        {
            false
        }
    }

    // 分派顺序与原 pty.rs handle_browser 一致：前 7 个是对话工具，不受「允许 agent 操作面板浏览器」
    // 开关约束，也不碰面板；其余都是浏览器操作。
    fn handle_tool(
        &self,
        app: &dyn Fn() -> Option<tauri::AppHandle>,
        session_id: i64,
        tool: &str,
        args: &Value,
    ) -> Result<Value, String> {
        if tool == "memory_forget" {
            crate::shared_memory::maintenance::request_forget(session_id,args)
        } else if tool == "memory_search" {
            crate::shared_memory::agent_search(session_id,args)
        } else if tool == "memory_feedback" {
            crate::shared_memory::feedback(session_id,args)
        } else if tool == "memory_update" && (args["supersedes"].as_i64().is_none() || args["version"].as_i64().is_none()) {
            Err("memory/stale".into())
        } else if matches!(tool, "memory_save" | "memory_update") {
            crate::shared_memory::agent_save(session_id, args)
        } else if tool == "memory_review" {
            crate::shared_memory::submit_review(session_id, args)
        } else if tool == "session_context" {
            let app = app().ok_or("Meowo 还没准备好")?;
            let mut text = crate::device_context::hint(&app, session_id);
            if let Some(cwd) = crate::open_store(&crate::db_path()).ok().and_then(|store| store.session_cwd(session_id).ok().flatten()) {
                text.push_str(&crate::workspace::shared_rules::direct(&crate::workspace::root(), std::path::Path::new(&cwd)));
                text.push_str(&crate::shared_memory::review_prompt(session_id));
                let query = crate::shared_memory::query_text(args);
                text.push_str(&crate::shared_memory::recall(std::path::Path::new(&cwd), &query, session_id, args.get("project").and_then(Value::as_str)));
            }
            Ok(serde_json::json!({ "text": text }))
        } else if matches!(
            tool,
            "send_image"
                | "compare_images"
                | "offer_choices"
                | "send_file"
                | "ask_form"
                | "show_html"
                | "show_copyable"
                | "notify_user"
        ) {
            let outcome = match tool {
                "send_image" => crate::chat_images::send_image(args),
                "compare_images" => crate::chat_images::compare_images(args),
                "offer_choices" => crate::chat_choices::offer_choices(args),
                "send_file" => crate::chat_files::send_file(args),
                "ask_form" => crate::chat_forms::ask_form(args),
                "show_html" => crate::chat_views::show_html(args),
                "show_copyable" => crate::chat_copy::show_copyable(args),
                "notify_user" => match app() {
                    Some(app) => crate::chat_files::notify_user(&app, session_id, args),
                    None => Err("Meowo 还没准备好，提醒没发出去".to_string()),
                },
                _ => unreachable!(),
            };
            if let Ok(ref value) = outcome {
                crate::mcp_receipts::record(session_id, tool, args, value);
            }
            outcome
        } else {
            let mut result = crate::browser_agent::handle(session_id, tool, args)?;
            if !crate::device_context::needs_hint(tool) {
                return Ok(result);
            }
            if let (Some(app), Some(text)) = (app(), result.get_mut("text")) {
                if let Some(body) = text.as_str() {
                    *text = format!("{}\n{body}", crate::device_context::hint(&app, session_id)).into();
                }
            }
            Ok(result)
        }
    }
}
