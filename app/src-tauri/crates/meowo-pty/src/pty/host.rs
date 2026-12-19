//! pty 需要宿主提供的能力（终端解耦第 2a 步，2026-12-08）。
//!
//! pty 原先直接调用宿主二十多个模块（Lead 原生续跑、浏览器面板、hook 服务、会话设置、看板通知、
//! 对话窗、对话工具……），没法拆成独立 crate。这里把它们收成一个接口：方法与原调用一一对应、
//! 参数原样透传，pty 侧只换调用入口、不改时机和顺序。接口只用外部 crate 的类型，不引宿主类型，
//! 第 2b 步随 pty 一起搬进了 meowo-pty。宿主实现在宿主的 pty_host.rs。
//!
//! 不在这里的：now_ms / db_path / open_store、屏幕检测、进程表、环境清理这类不依赖宿主状态的
//! 工具函数，2b 随 crate 下沉，不经接口。

use portable_pty::CommandBuilder;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// 托管会话回连 Meowo 的 MCP 通道（与注入的 MEOWO_PTY_ENDPOINT / MEOWO_PTY_TOKEN 是同一份值），
/// 宿主据此拼 agent 的 MCP 启动参数。
#[derive(Clone, Copy)]
pub struct McpSession<'a> {
    pub endpoint: &'a str,
    pub token: &'a str,
    pub protocol: u16,
}

/// 启动时要追加的参数与环境（Lead 原生续跑：OpenCode 开放本机服务端口）。spawn 后回告进程号。
pub trait LaunchPlan: Send {
    fn args(&self) -> &[String];
    fn env(&self) -> &[(String, String)];
    fn launched(self: Box<Self>, child_pid: Option<u32>);
}

/// 改由每会话服务端承载的启动（Lead 原生续跑：Codex 的 app-server + `--remote`）。
/// spawn 成功后绑定 TUI 进程号，失败则撤销。
pub trait RemoteLaunch: Send {
    fn bind_tui(self: Box<Self>, tui_pid: Option<u32>);
    fn abort(self: Box<Self>);
}

/// 随托管 PTY 会话生灭的附加资源守卫（例如本机网关代理），会话收尾或启动失败时 drop。
pub trait SessionGuard: Send + Sync {}

pub trait PtyHost: Send + Sync {
    // ── 启动装配（start_spawned 里按这个顺序调用）──

    /// Lead 原生续跑（OpenCode）的启动计划；不适用时 None。
    fn launch_plan(&self, provider: &str, argv: &[String], env: &[(String, String)]) -> Option<Box<dyn LaunchPlan>>;
    /// hook 事件服务的端口与凭据（服务没起来时为空）。
    fn hook_env(&self) -> Vec<(String, String)>;
    /// 浏览器 / 对话工具 MCP 的启动参数。
    fn mcp_launch_args(&self, provider: &str, session: Option<McpSession<'_>>) -> Vec<String>;
    /// 走环境变量交 MCP 的 agent 要加的环境（与中转的同名变量合并后的值）。
    fn mcp_launch_env(&self, provider: &str, env: &[(String, String)]) -> Vec<(String, String)>;
    /// Lead 目录的放行：返回要追加的参数，环境叠进 `extra_env`。
    fn lead_dir_grant(
        &self,
        provider: &str,
        env: &[(String, String)],
        cwd: Option<&str>,
        extra_env: &mut Vec<(String, String)>,
    ) -> Vec<String>;
    /// Lead 运行时的启动参数。
    fn lead_launch_args(&self, provider: &str, env: &[(String, String)], session: Option<McpSession<'_>>) -> Vec<String>;
    /// 统一记忆：单仓库工作区的会话把自动记忆指到所属仓库的启动参数（宿主 memory_scope）。
    fn memory_launch_args(&self, provider: &str, env: &[(String, String)], cwd: Option<&str>, argv: &[String]) -> Vec<String>;
    /// 为托管终端挂载会话级本机代理（如 Antigravity OpenAI 网关档位还原）；不需要时返回 Ok(None)。
    fn attach_gateway(
        &self,
        provider: &str,
        env: &[(String, String)],
        command: &mut CommandBuilder,
    ) -> Result<Option<Box<dyn SessionGuard>>, String>;
    /// Lead 原生续跑（Codex）：条件满足时改写 command 走每会话服务端；否则 None、原样启动。
    fn prepare_remote_launch(
        &self,
        session_id: i64,
        provider: &str,
        env: &[(String, String)],
        command: &mut CommandBuilder,
    ) -> Option<Box<dyn RemoteLaunch>>;
    /// 认领方进程是不是为这个 TUI 起的服务端（Codex 远程模式下 hook 不在 PTY 进程树里）。
    fn serves_tui(&self, server_pid: u32, tui_pid: u32) -> bool;
    /// TUI 已退出、正待收掉的服务端进程（Codex app-server）：进程表判会话存活时剔除（proc::agent_pids_snapshot）。
    fn lingering_server_pids(&self) -> std::collections::HashSet<u32>;

    // ── 会话生命周期 ──

    /// 会话退出且没被重新托管：收掉它名下的面板终端 / 浏览器。
    fn close_session_panels(&self, app: &tauri::AppHandle, session_id: i64);
    /// 通知用户 CLI 意外退出。
    fn notify_unexpected_exit(&self, app: &tauri::AppHandle, session_id: i64, code: u32);
    /// 结束本次 PTY 尚未完成的恢复确认。
    fn cancel_resume(&self, _token: &str) {}
    /// 看板需要刷新。
    fn board_changed(&self, app: &tauri::AppHandle, reason: &'static str);
    /// 会话换号：排队中的提示词跟过去。pty 的调用点带 cfg(not(any(test, feature = "test-support")))（单测不碰真实提示词队列），
    /// 测试构建里没人调用。
    #[cfg_attr(any(test, feature = "test-support"), allow(dead_code))]
    fn move_prompt_queue(&self, db: &Path, from: i64, to: i64);
    /// 会话换号：面板终端 / 浏览器的归属跟过去。
    fn reassign_panels(&self, from: i64, to: i64);
    /// 首次认领：临时 id 上排队的切模型 / 模式跟到真实 id。
    fn migrate_queued_settings(&self, from: i64, to: i64);
    /// 首次认领后经会话服务补设启动选项（某些平台启动参数不生效）。
    fn apply_launch_server_settings(
        &self,
        db: PathBuf,
        session_id: i64,
        native: String,
        provider: String,
        selections: HashMap<String, String>,
    );
    /// 会话正由对话宿主（ACP）承载：屏幕状态不归 PTY 报。
    fn chat_hosted(&self, session_id: i64) -> bool;
    /// 这条审批来自对话宿主（ACP），回复通道在宿主手里。
    fn is_chat_request(&self, request_id: &str) -> bool;

    // ── 窗口 ──

    /// 对话窗此刻在用户眼前。
    fn chat_window_in_view(&self, app: &tauri::AppHandle) -> bool;
    /// 不抢焦点地打开对话窗到指定会话。
    fn open_chat_window_quiet(&self, app: tauri::AppHandle, session_id: i64);
    /// 宿主当前生效主题是否为浅色（含 system 跟随系统解析结果），用于启动 PTY 时写入 `COLORFGBG`。
    fn terminal_is_light(&self, app: &tauri::AppHandle) -> bool;

    // ── 面板终端（shell_terminal，不经 broker）──

    /// 给面板终端的 shell 挂上手打 `claude` 跟随当前账号的函数，并按 shell 种类补启动参数
    /// （PowerShell 点源包装脚本、bash `--rcfile`、zsh 换 `ZDOTDIR` 加 `-l`；注入失败时退回登录 shell `-l`）。
    /// `shell` 是 shell 程序名（pwsh / powershell / bash / zsh…）。在环境清理之后、设 cwd 之前调用。
    fn prepare_shell_command(&self, command: &mut CommandBuilder, shell: &str);
    /// PowerShell 7（pwsh.exe）是否在 PATH 上：面板终端在 Windows 上据此选 pwsh 还是自带的 5.1。
    /// 宿主的实现带进程内缓存，与一键安装等其他用处共用同一个答案。只在 Windows 上调用。
    fn pwsh_available(&self) -> bool;

    // ── 对话工具 ──

    /// agent 经 attach 通道调用的对话工具（发图、文件、表单、提醒、浏览器……）。
    /// `app` 惰性取：只有需要 AppHandle 的工具才去拿。
    fn handle_tool(
        &self,
        app: &dyn Fn() -> Option<tauri::AppHandle>,
        session_id: i64,
        tool: &str,
        args: &Value,
    ) -> Result<Value, String>;
}

static HOST: OnceLock<&'static dyn PtyHost> = OnceLock::new();

/// 宿主启动时注册（run() 第一步，早于任何线程和 IPC）。重复注册忽略。
pub fn set_host(host: &'static dyn PtyHost) {
    let _ = HOST.set(host);
}

/// 已注册的实现。未注册时怎么办见 pty.rs 的 `host()`。
pub(super) fn registered() -> Option<&'static dyn PtyHost> {
    HOST.get().copied()
}

/// 测试用的空实现：没有 Lead、没有面板和对话窗、不认对话宿主的请求、对话工具一律报错（面板终端的两项
/// 不是空的，见各自说明）。本 crate 的单测和宿主经 test-support 跑的单测都不经 run()，`host()` 在那里回退到它；发行构建里不存在。
#[cfg(any(test, feature = "test-support"))]
pub struct NoopHost;

#[cfg(any(test, feature = "test-support"))]
impl PtyHost for NoopHost {
    fn launch_plan(&self, _: &str, _: &[String], _: &[(String, String)]) -> Option<Box<dyn LaunchPlan>> {
        None
    }
    fn hook_env(&self) -> Vec<(String, String)> {
        Vec::new()
    }
    fn mcp_launch_args(&self, _: &str, _: Option<McpSession<'_>>) -> Vec<String> {
        Vec::new()
    }
    fn mcp_launch_env(&self, _: &str, _: &[(String, String)]) -> Vec<(String, String)> {
        Vec::new()
    }
    fn lead_dir_grant(&self, _: &str, _: &[(String, String)], _: Option<&str>, _: &mut Vec<(String, String)>) -> Vec<String> {
        Vec::new()
    }
    fn lead_launch_args(&self, _: &str, _: &[(String, String)], _: Option<McpSession<'_>>) -> Vec<String> {
        Vec::new()
    }
    fn memory_launch_args(&self, _: &str, _: &[(String, String)], _: Option<&str>, _: &[String]) -> Vec<String> {
        Vec::new()
    }
    fn attach_gateway(
        &self,
        _: &str,
        _: &[(String, String)],
        _: &mut CommandBuilder,
    ) -> Result<Option<Box<dyn SessionGuard>>, String> {
        Ok(None)
    }
    fn prepare_remote_launch(&self, _: i64, _: &str, _: &[(String, String)], _: &mut CommandBuilder) -> Option<Box<dyn RemoteLaunch>> {
        None
    }
    fn serves_tui(&self, _: u32, _: u32) -> bool {
        false
    }
    fn lingering_server_pids(&self) -> std::collections::HashSet<u32> {
        Default::default()
    }
    fn close_session_panels(&self, _: &tauri::AppHandle, _: i64) {}
    fn notify_unexpected_exit(&self, _: &tauri::AppHandle, _: i64, _: u32) {}
    fn board_changed(&self, _: &tauri::AppHandle, _: &'static str) {}
    fn move_prompt_queue(&self, _: &Path, _: i64, _: i64) {}
    fn reassign_panels(&self, _: i64, _: i64) {}
    fn migrate_queued_settings(&self, _: i64, _: i64) {}
    fn apply_launch_server_settings(&self, _: PathBuf, _: i64, _: String, _: String, _: HashMap<String, String>) {}
    fn chat_hosted(&self, _: i64) -> bool {
        false
    }
    fn is_chat_request(&self, _: &str) -> bool {
        false
    }
    fn chat_window_in_view(&self, _: &tauri::AppHandle) -> bool {
        false
    }
    fn open_chat_window_quiet(&self, _: tauri::AppHandle, _: i64) {}
    fn terminal_is_light(&self, _: &tauri::AppHandle) -> bool {
        false
    }
    /// 不注入 claude 函数，只做宿主注入失败时的那条退路：非 PowerShell 一律按登录 shell（`-l`）起。
    /// 这样 shell_terminal 的单测起的 shell 和产品里注入失败时同形，也不在测试里写账号指针和包装脚本。
    fn prepare_shell_command(&self, command: &mut CommandBuilder, shell: &str) {
        if !matches!(shell, "pwsh" | "powershell") {
            command.arg("-l");
        }
    }
    /// 照宿主同样的办法现查 PATH（不缓存）：shell_terminal 的单测要真起 shell，pwsh 在就用 pwsh，
    /// 和搬家前宿主跑这条测试时的选择一致。一律报 false 会让测试改起冷启动更慢的 5.1。
    fn pwsh_available(&self) -> bool {
        std::env::var_os("PATH")
            .is_some_and(|p| std::env::split_paths(&p).any(|dir| dir.join("pwsh.exe").symlink_metadata().is_ok()))
    }
    fn handle_tool(&self, _: &dyn Fn() -> Option<tauri::AppHandle>, _: i64, tool: &str, _: &Value) -> Result<Value, String> {
        Err(format!("测试环境没有宿主工具：{tool}"))
    }
}
