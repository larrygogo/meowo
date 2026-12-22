//! 终端集成：定位并聚焦会话所在的终端标签页（Windows UIA+Win32 / macOS AppleScript），
//! 以及在指定目录拉起 resume / 新建会话的终端进程。从 lib.rs 抽出。
//!
//! 本文件是模块根，留主流程（resume 计划、新建/恢复/分叉会话命令）；其余按职责分在子模块：
//! focus（聚焦终端与会话视图）、account（跨账号与启动环境）、spawn（在外部终端拉起进程）、
//! chat（对话窗命令）、restart（重启、接管与恢复启动）。

use crate::proc::*;
use crate::session_command::is_safe_id;
use crate::settings::load_settings;
use crate::watch::emit_board_changed;
#[cfg(target_os = "windows")]
use crate::wezterm;
use crate::{db_path, now_ms, open_store};
#[cfg(target_os = "windows")]
use std::collections::HashSet;
use std::path::PathBuf;

mod focus;
mod account;
mod spawn;
mod chat;
mod restart;
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) mod source;

pub(crate) use focus::*;
pub(crate) use account::*;
pub(crate) use spawn::*;
pub(crate) use chat::*;
pub(crate) use restart::*;

#[cfg(all(test, any(target_os = "windows", target_os = "macos")))]
mod resume_cwd_flag_tests {
    use super::insert_resume_cwd_flag;

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    /// codex 的 `-C <目录>` 插在 resume 子命令之前，末尾的「子命令 + id」不动；claude 不加。
    #[test]
    fn codex_gets_cwd_before_resume_and_claude_is_untouched() {
        let codex = meowo_agent::resolve(Some("codex")).unwrap();
        let mut resume = argv(&["codex", "-m", "gpt", "resume", "ID"]);
        insert_resume_cwd_flag(&mut resume, codex, "C:/w/billing");
        assert_eq!(resume, argv(&["codex", "-m", "gpt", "-C", "C:/w/billing", "resume", "ID"]));

        let claude = meowo_agent::resolve(Some("claude")).unwrap();
        let mut resume = argv(&["claude", "--resume", "ID"]);
        insert_resume_cwd_flag(&mut resume, claude, "C:/w/billing");
        assert_eq!(resume, argv(&["claude", "--resume", "ID"]));
    }
}

/// 单 pid 判活（廉价版，resume 前奏专用）：Windows 走 Toolhelp 快照（1-3ms，避免 sysinfo 全进程
/// OpenProcess 刷新的 30-120ms 拖慢「点下即显示已连接」），Unix 走一次 ps。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn pid_alive_agent_quick(pid: i64) -> bool {
    if pid <= 0 {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        snapshot_processes()
            .get(&(pid as u32))
            .map(|(_, name)| meowo_agent::is_agent_process(name))
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "windows"))]
    {
        pid_is_agent_ps(pid)
    }
}

/// resume 的跨平台前奏（须在后台线程调用）：乐观复活 → 兜底刷新。
/// 返回真的复活了才是 Some(sid)——供 spawn 失败回滚,绝不回滚未被本次复活的真连接会话。
///
/// 乐观复活:resume 是看板主动发起的,已知恢复哪个会话——先复活并清旧 pid,卡片即刻显示已连接,
/// 不必等 hook(尤其 codex 的 session_start hook 要到首个 turn 才触发)。旧 pid 死活经
/// pid_alive_agent_quick 校验后以 dead_pid 传入,由 store 层 `pid=?` 守卫原子闭合 TOCTOU
/// (见 revive_for_resume)。emit 兜底刷新,不依赖 db watcher 存活。
///
/// **不做**恢复计划解析：两个调用方都在调用前自己算过一遍并丢弃这里的结果，而
/// resolve_resume_plan 在 DB cwd 失真时要 read_dir 整个 projects 目录再逐行读 JSONL
/// （50-500ms），白算一遍很贵。计划由调用方负责传给 broker。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn prepare_resume(app: &tauri::AppHandle, session_id: &str) -> Option<i64> {
    let revived = (|| {
        let store = open_store(&db_path()).ok()?;
        let sid = store.find_session_id_pub(session_id).ok().flatten()?;
        let dead_pid = store
            .session_pid(sid)
            .ok()
            .flatten()
            .filter(|&p| p > 0 && !pid_alive_agent_quick(p));
        match store.revive_for_resume(sid, now_ms(), dead_pid) {
            Ok(true) => Some(sid),
            _ => None,
        }
    })();
    emit_board_changed(app, "resume");
    revived
}

/// 只读解析恢复计划；不得改状态。restart 路径必须先确认计划有效，再结束原进程。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn resolve_resume_plan(
    session_id: &str,
    cwd: Option<&str>,
    provider: &str,
) -> (Option<String>, Vec<String>) {
    let agent = meowo_agent::resolve(Some(provider));
    // resume 必须在会话原项目目录下运行才找得到会话。DB 的 cwd 可能为空或失真（旧会话 / 压缩漏
    // SessionStart / 目录被移动）。能从 transcript 读出权威 cwd 的 agent（claude）据此纠正；
    // 其余原样采信 DB——此前这里无条件走 claude 的解析路径，非 claude 会话靠「在 ~/.claude/projects
    // 里找不到就回退 DB cwd」的巧合才拿到正确结果。
    let resolved = match agent
        .and_then(|a| a.telemetry())
        .and_then(|t| t.transcript())
    {
        Some(spec) => spec.resolve_cwd(cwd, session_id),
        None => meowo_agent::default_resolve_cwd(cwd),
    };
    // 恢复命令按 provider 取（claude --resume / kimi -r …）；可执行名+参数均来自受信 agent 定义。
    // 未知 agent、或该 agent 未声明 resume 子命令 → 空 argv：调用方的 spawn 会失败并回滚复活，
    // 好过拿 claude 的参数去拉起别的 CLI。
    let mut resume = agent
        .and_then(|a| crate::agent_launch::resume_argv(a, session_id))
        .unwrap_or_default();
    if let (Some(agent), Some(dir)) = (agent, resolved.as_deref()) {
        insert_resume_cwd_flag(&mut resume, agent, dir);
    }
    (resolved, resume)
}

/// 声明了 `resume_elsewhere.cwd_flag` 的家（codex `-C`）每次恢复都显式带上工作目录，插在 resume
/// 子命令之前（不动末尾的「子命令 + id」，swap_unsent_resume 等按末尾改写）。
///
/// Why 每次都带而不只在「在原项目里继续」时带：codex 拿当前目录比会话**最近记录**的目录，不同就弹
/// 选择（0.173.0 实测）。续接后用户没发话就退出，记录里仍是已删的旧目录，下次普通恢复照样会弹；
/// 目录相同时带上它没有任何效果。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn insert_resume_cwd_flag(resume: &mut Vec<String>, agent: &dyn meowo_agent::AgentPlugin, dir: &str) {
    let Some(flag) = agent.resume_elsewhere().and_then(|spec| spec.cwd_flag) else {
        return;
    };
    let tail = agent.resume_args().len() + 1;
    if resume.len() < tail {
        return;
    }
    let at = resume.len() - tail;
    resume.splice(at..at, [flag.to_string(), dir.to_string()]);
}

/// 这家 Agent 能不能在别的目录（原项目主目录）用原会话 id 续接：插件声明了 `resume_elsewhere`，
/// 且有恢复参数。对话页据此决定给「在原项目里继续」还是只给「在原项目新开会话」。
pub(crate) fn can_resume_elsewhere(provider: &str) -> bool {
    meowo_agent::resolve(Some(provider))
        .is_some_and(|agent| agent.resume_elsewhere().is_some() && !agent.resume_args().is_empty())
}

/// 在终端里恢复了，这条会话从此是终端会话：去掉对话标记，之后「恢复」不再回到对话。
/// 只在真正恢复这条会话时调；分叉（另起一条新会话）不动原会话的形态。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn drop_chat_marker(sid: i64) {
    let Ok(store) = open_store(&db_path()) else {
        return;
    };
    let mut selections: std::collections::HashMap<String, String> = store
        .session_launch_args(sid)
        .ok()
        .flatten()
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    if selections.remove(CHAT_SESSION_MARKER).is_some() {
        if let Ok(json) = serde_json::to_string(&selections) {
            let _ = store.set_session_launch_args(sid, &json);
        }
    }
}

/// 把会话的启动选项拼回恢复 argv：读存的选择 map（sessions.launch_args，claim 时落库），
/// 合并本次接管的覆盖（用户在恢复时改权限模式），按插件声明表现场翻译成 flag。
/// 覆盖非空时把合并结果写回——本次选择成为会话新的持久形态，之后的恢复自动沿用；
/// 这也覆盖「当年不是以跳过权限新建、恢复时想切过去」的场景（存量会话同样适用）。
///
/// 权限模式等选项是**启动参数**而非会话状态——不回放的话，每次 resume/接管重启的
/// 进程都会重置成 CLI 默认（实拍反馈「每次接管权限模式都会变」）。
/// 插入点在 launch 前缀之后、resume 子命令之前，与首次启动的参数次序一致。
/// 读库/解析失败一律静默跳过：回放是增强，不能因此拦掉恢复本身。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn splice_stored_launch_args(
    resume: &mut Vec<String>,
    provider: &str,
    sid: i64,
    target_profile: Option<&str>,
    overrides: Option<&std::collections::HashMap<String, String>>,
) -> Option<String> {
    let agent = meowo_agent::resolve(Some(provider))?;
    let store = open_store(&db_path()).ok()?;
    let mut selections: std::collections::HashMap<String, String> = store
        .session_launch_args(sid)
        .ok()
        .flatten()
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    if let Some(over) = overrides.filter(|o| !o.is_empty()) {
        for (option, choice) in over {
            selections.insert(option.clone(), choice.clone());
        }
        if let Ok(json) = serde_json::to_string(&selections) {
            let _ = store.set_session_launch_args(sid, &json);
        }
    }
    let explicit_model = overrides.is_some_and(|o| o.contains_key("model"));
    let stale_model = if explicit_model {
        None
    } else {
        store.session_header(sid).ok().and_then(|header| {
            prepare_resume_model(
                agent,
                header.profile.as_deref(),
                target_profile,
                header.cwd.as_deref().map(std::path::Path::new),
                &mut selections,
            )
        })
    };
    // 用运行时观测校正存档的模型档：用户在**终端里**手动 /model 切换不经 GUI，存档
    // 不知道——不校正的话，恢复回放的旧档会把那次切换覆盖掉（实拍：1M 档回落 200K）。
    // 观测源是 statusline 上报的 session_context（display_name + 精确窗口大小），只做
    // 保守推断，认不出就保持存档——见 [`corrected_model_choice`]。本次接管带显式覆盖
    // 时用户刚亲手选过，观测不再插手。
    if !explicit_model {
        if let Some(stored) = selections.get("model").cloned() {
            let observed = store
                .session_header(sid)
                .ok()
                .and_then(|h| store.session_context(&h.cc_session_id).ok());
            if let Some(ctx) = observed {
                if let Some(next) =
                    corrected_model_choice(&stored, ctx.model.as_deref(), ctx.window_size)
                {
                    if next != stored {
                        selections.insert("model".into(), next);
                        if let Ok(json) = serde_json::to_string(&selections) {
                            let _ = store.set_session_launch_args(sid, &json);
                        }
                    }
                }
            }
        }
    }
    // 没存过启动选项的会话（外部接入、从没选过）也要带压缩时机：它只看 Meowo 设置，不看存档。
    let args = if selections.is_empty() {
        crate::session_settings::compaction_args(agent)
    } else {
        stored_args(agent, &store, sid, &selections, target_profile)
    };
    // resume argv = launch 前缀 + resume 子命令 + 会话 id（registry::resume_argv 的构造）。
    let sub_len = agent.resume_args().len();
    let insert_at = resume.len().saturating_sub(sub_len + 1);
    for (offset, arg) in args.into_iter().enumerate() {
        resume.insert(insert_at + offset, arg);
    }
    stale_model
}

/// 存档里的启动选项翻成参数（含压缩时机）。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn stored_args(
    agent: &'static dyn meowo_agent::AgentPlugin,
    store: &meowo_store::Store,
    sid: i64,
    selections: &std::collections::HashMap<String, String>,
    target_profile: Option<&str>,
) -> Vec<String> {
    // 未知 option/choice 由声明表兜底（忽略/落默认），模型只认清单里的 id，用户输入进不了 argv。
    // 模型参数只在「带参重启」机制的 agent 上回放（resolve_session_args 的 resuming）。
    // 按本次恢复**实际生效的目标账号**解析 env（而非旧的 store.session_profile），
    // 切号恢复时才能按新账号的模型清单/配置回放启动参数。
    let env = crate::profile::env_of(agent.id(), target_profile);
    // 接回也带会话的项目目录：Codex 的项目层 `.codex/config.toml` 要据此看（做空第五轮 P4）。
    let cwd = store.session_cwd(sid).ok().flatten();
    crate::session_settings::terminal_args_for_selections(
        agent,
        selections,
        &env,
        cwd.as_deref().map(std::path::Path::new),
        crate::model_sources::read_pin(selections).ok().flatten().is_none(),
    )
}

/// 由运行时观测（statusline 的模型显示名 + 精确上下文窗口）推断存档模型档应改成哪档。
/// 返回 None = 证据不足，保持存档不动。规则刻意保守：
/// - 存档 `opusplan` 不动（执行期在 Opus/Sonnet 间切换是它的正常形态，观测必然「不符」）；
/// - 家族(fable/opus/sonnet/haiku)从 display_name 小写包含判断，认不出则沿用存档家族；
/// - 窗口 ≥500K 视为 1M 档，加 `[1m]` 后缀（haiku 无 1M 变体，恒裸）；窗口缺失则沿用
///   存档的后缀——绝不在证据缺位时改写用户的选择。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn corrected_model_choice(
    stored: &str,
    display_name: Option<&str>,
    window_size: Option<i64>,
) -> Option<String> {
    if stored == "opusplan" || stored == "default" {
        return None;
    }
    let family_of = |s: &str| {
        let lower = s.to_lowercase();
        ["fable", "opus", "sonnet", "haiku"]
            .into_iter()
            .find(|f| lower.contains(f))
    };
    let stored_family = family_of(stored)?;
    let family = display_name.and_then(family_of).unwrap_or(stored_family);
    let one_m = match window_size {
        Some(w) => w >= 500_000,
        None => stored.ends_with("[1m]"),
    };
    Some(if one_m && family != "haiku" {
        format!("{family}[1m]")
    } else {
        family.to_string()
    })
}

/// resume 的终端 spawn 失败时回滚乐观复活（收尾回 ended）：GUI 构建下 stderr 不可见，
/// 至少让卡片立即回落「已断开」，而不是假显示「已连接」直到 120s 宽限过期。
/// 只对 prepare_resume 返回 Some(确实复活过)的会话调用——未被本次复活的真连接会话不得误收尾。
///
/// 走 pid CAS 版（end_session_if_unclaimed,`pid IS NULL` 守卫）而非裸 end_session：
/// 复活与回滚之间新进程的 hook 可能已认领 pid（会话真活了）,对称于 revive_for_resume 的
/// `pid=?` 守卫,绝不误杀刚认领的活会话——裸时间戳守卫挡不住按到达时刻盖章的 hook。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn rollback_failed_resume(sid: i64) {
    if let Ok(store) = open_store(&db_path()) {
        let _ = store.end_session_if_unclaimed(sid, now_ms());
    }
}

/// 校验并归一「新建会话」的工作目录：非空、真实存在的目录。返回 trim 后的路径。
/// 剥掉**成对**的首尾引号。资源管理器的「复制为路径」给的就是 `"C:\repo\app"`,用户
/// 粘到哪儿都可能带着它进来(新建面板、远程桥、中途附加目录)。前端 paths.ts 的
/// unquotePath 只挡住了新建面板那一条路,后端这里是所有入口的共同关口(7T-4 根治)。
/// 只剥成对的:单边引号在 Unix 上是合法文件名字符,剥掉会造出一个不存在的路径。
fn strip_paired_quotes(dir: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(inner) = dir
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return inner.trim();
        }
    }
    dir
}

pub(crate) fn validate_new_session_cwd(cwd: &str) -> Result<String, String> {
    let d = strip_paired_quotes(cwd.trim());
    if d.is_empty() {
        return Err("请选择工作目录".into());
    }
    if !std::path::Path::new(d).is_dir() {
        return Err("目录不存在".into());
    }
    Ok(d.to_string())
}

/// 新建一个全新会话：由 Meowo PTY 裸启动指定 provider 的 CLI（无 session_id），并按
/// `session_open_in` 把用户带到对话窗口或 attach 后的外部终端。
/// 会话入库仍靠 CLI hook；SessionStart 后 reporter 用一次性 token 将临时 PTY 绑定到真实 session id。
/// `terminal` 仅为旧前端兼容参数：托管模式下用哪个外部终端由设置里的 `resume_terminal` 决定。
#[tauri::command]
// 参数形状即前端 invoke 的调用契约(与 get_live_sessions_page 同一豁免理由):
// cwd/options 都是正交的启动维度,合并成 struct 破坏旧前端兼容。
#[allow(clippy::too_many_arguments)]
pub(crate) async fn new_session(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    cwd: String,
    provider: String,
    terminal: Option<String>,
    options: Option<std::collections::HashMap<String, String>>,
    source: Option<crate::model_sources::ModelSource>,
) -> Result<i64, String> {
    // 参数为兼容旧前端保留；托管模式不再由这里预选外部终端，视图与终端类型分别由
    // session_open_in / resume_terminal 决定。
    let _ = terminal;
    let reveal_broker = state.ptys.clone();
    let window_app = app.clone();
    let temp_id = new_session_inner(app, state.ptys.clone(), cwd, provider, options, source).await?;
    // 用临时负 id 就能 attach：claim 只改注册表的键，subscriber 挂在 ManagedPty 上，
    // 认领前后都指着同一个 PTY，不会断流。
    tauri::async_runtime::spawn_blocking(move || {
        reveal_session(&window_app, &reveal_broker, temp_id)
    })
    .await
    .map_err(|e| e.to_string())??;
    // 临时 id 交回前端：对话窗里的新建会话页要凭它把第一句话记到这条会话上，认领成真 id
    // 后再发进去（对照 Kimi：在新建会话页输入第一句话即开聊）。
    Ok(temp_id)
}

/// `new_session` 的启动段：校验 cwd、翻译启动选项、由托管 PTY 裸启动 CLI，返回临时
/// 负 id。**不 reveal**——远程桥（remote.rs）也走这里：手机新建会话时不许在宿主机
/// 弹对话窗/开外部终端，桌面命令在外层自行补 reveal_session。
pub(crate) async fn new_session_inner(
    app: tauri::AppHandle,
    broker: crate::pty::PtyBroker,
    cwd: String,
    provider: String,
    options: Option<std::collections::HashMap<String, String>>,
    source: Option<crate::model_sources::ModelSource>,
) -> Result<i64, String> {
    let dir = validate_new_session_cwd(&cwd)?;
    let agent = meowo_agent::resolve(Some(&provider)).ok_or("未知 agent")?;
    // 启动选项：前端只回传 choice id，此处按插件声明表翻译成 flag——未知 id 被忽略/落默认，
    // 用户输入永远进不了 argv。放在 relay 增补**之前**：中转声明的 `--model` 必须最后压轴
    // （中转端点只认它配置的那个模型，用户选的别名对它无意义，claude 以最后一个 --model 为准）。
    // 选择 map 单独留一份：随临时 PTY 暂存、claim 认领时写进 sessions.launch_args，
    // resume/接管重启进程时经声明表翻译回放（权限模式等是启动参数，不回放每次重启都
    // 重置成 CLI 默认）。存选择而非 flag：接管时改权限只需按选项维度合并。
    let mut selections = options.unwrap_or_default();
    // 新建时临时选的界面（对话 / 终端）和启动选项一起传来，键就是对话会话标记。取出来不留在选择里：
    // 终端会话的启动选择不该带着它，对话会话的标记下面另写。
    let launch_surface = selections.remove(CHAT_SESSION_MARKER);
    // 只有桌面命令的独立参数能选择账号，远程传来的启动选项不能伪造会话标记。
    crate::model_sources::clear_pin(&mut selections);
    let relay_profile = selections.remove("relay_profile");
    tauri::async_runtime::spawn_blocking(move || {
        let scoped = source.is_some();
        let active_profile = match source {
            Some(source) => crate::model_sources::select(
                agent, source, &mut selections, std::path::Path::new(&dir),
            )?,
            None => crate::profile::active_id(agent.id().as_str()),
        };
        if let Some(profile) = relay_profile.as_ref() {
            if scoped || active_profile.as_ref() != Some(profile)
                || !selections.get("model").is_some_and(|model| crate::profile::active_api_models(agent.id()).contains(model))
            {
                return Err("settings/model_unknown".into());
            }
            if let Some(model) = selections.get_mut("model") {
                *model = agent.profile_model_id(model);
            }
        } else if !scoped && crate::profile::pinned_model(agent.id()).is_some() {
            // 旧草稿里的模型不能盖掉账号钉死的模型。
            selections.remove("model");
        }
        // 官方系统账号的 id 为空，不能再从全局活跃账号补一次。
        let env = if scoped {
            launch_env_for_exact_profile(agent, active_profile.as_deref())
        } else {
            launch_env_for_profile(Some(&provider), active_profile.as_deref())
        };
        // 动态的两类（清单里的模型 `-m`、opencode 自定义 agent）要现读清单校验，放 blocking 池里。
        let profile_env = crate::profile::env_of(agent.id(), active_profile.as_deref());
        // 选了模型却进不了参数（清单里没有）要报错，不能静默按默认模型启动（做空 H3）。
        if !scoped && relay_profile.is_none() {
            crate::session_settings::check_model_selection(
                agent,
                &selections,
                &profile_env,
                Some(std::path::Path::new(&dir)),
            )?;
        }
        // 设置里填的自定义命令找不到：报错，不悄悄换回默认程序。
        crate::agent_launch::check_command(agent)?;
        // 用户把这家切到了对话界面：拉起这家的结构化协议进程（ACP / Claude stream-json / Codex
        // app-server），不起终端，直接返回真实会话 id（正数）。权限档按启动选择里的权限栏换算；模型等其余
        // 启动选项 ACP 下暂不回放，Claude、Codex 去掉宿主占用的参数后照用。
        // CLI 版本低于对话界面的最低版本时照旧开终端（设置页那一行也会写「仅终端」）。
        let chat = crate::acp::session::chat_ui_selected(agent.id().as_str(), launch_surface.as_deref())
            && meowo_agent::acp::chat_version_ok(
                agent.chat_protocol().and_then(|p| p.min_version()),
                crate::acp::chat_cli_version(agent).as_deref(),
            );
        // 用户填的启动参数里的权限、工具名单、系统提示参数：对话会话剥掉，终端会话以用户的为准。
        let mut argv = if chat {
            crate::agent_launch::chat_session_argv(agent, &selections)
        } else {
            crate::agent_launch::session_argv(agent)
        };
        let launch_args = if chat {
            crate::session_settings::args_for_selections
        } else {
            crate::session_settings::terminal_args_for_selections
        };
        argv.extend(launch_args(
            agent,
            &selections,
            &profile_env,
            Some(std::path::Path::new(&dir)),
            false,
        ));
        let argv = crate::model_sources::launch_argv(agent, active_profile.as_deref(), &selections, argv)?;
        // 预信任工作目录（与上面的 env 同一个账号），否则 kimi 会停在信任屏、hook 不来、会话不落库。
        prepare_launch_profile(&provider, active_profile.as_deref(), &dir);
        if chat {
            let sid = crate::acp::start(app, broker, &provider, &argv, &dir, &env, &selections)?;
            // 选择 map 照终端会话的做法落进 sessions.launch_args：「在终端继续」时
            // splice_stored_launch_args 回放，权限档、模型不会因为转终端变回 CLI 默认。
            // 另记一个对话会话标记：会话结束后「恢复」按这条会话自己的形态走，不看这家现在的设置。
            // 失败不致命。
            let mut stored = selections.clone();
            stored.insert(CHAT_SESSION_MARKER.into(), "chat".into());
            if let (Ok(store), Ok(json)) = (open_store(&db_path()), serde_json::to_string(&stored)) {
                let _ = store.set_session_launch_args(sid, &json);
            }
            return Ok(sid);
        }
        broker.start_pending(
            app,
            &argv,
            Some(&dir),
            &env,
            100,
            30,
            &provider,
            &selections,
            None,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 恢复一个已断开的会话：由 Meowo 持有 PTY，并打开同步对话窗口。外部终端若需要，
/// 再通过 attach 连接到同一 PTY；这样从卡片恢复的会话也能在 GUI 中直接发送消息与审批。
/// 返回 true = 本次真的起了新进程；false = 判重命中（会话已在托管 PTY 里运行，
/// 只聚焦了已有视图，没有再起一份）——前端据此给出「已在运行」而非「已恢复」的反馈。
///
/// 恢复命令由 `provider` 决定（claude: `claude --resume <id>` / kimi: `kimi -r <id>`，见 agent::resume_args）。
/// 安全：`session_id` 经 is_safe_id 校验（仅 `[A-Za-z0-9_-]`，无空格/元字符）；可执行名与参数来自受信的
/// agent::resume_args（非用户输入）；wt 分支各 argv 独立传入，powershell/cmd 命令串只由这些受信片段拼成，从源头杜绝注入。
#[tauri::command]
pub(crate) async fn resume_session(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    cwd: Option<String>,
    session_id: String,
    provider: String,
) -> Result<bool, String> {
    if !is_safe_id(&session_id) {
        return Err("无效 session_id".into());
    }
    ensure_session_profile_available(&provider, &session_id)?;
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        let broker = state.ptys.clone();
        let db = state.db_path.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let store = open_store(&db)?;
            let sid = store
                .find_session_id_pub(&session_id)
                .map_err(|e| e.to_string())?
                .ok_or("会话不存在")?;
            if session_agent_alive(&store, sid)? {
                return Err("会话仍在外部终端运行，请先在终端页选择接管".into());
            }
            // 外部终端偏好：进程直接落在用户的终端里，Meowo 不建 PTY、
            // 不接镜像管道——否则 Meowo 一退出 PTY 随之消失，agent 连带被杀，外部窗口
            // 只剩断流残帧。跟踪照旧走 hook，想回托管随时可从终端页接管。
            if prefers_external_terminal(&load_settings()) {
                return start_external_resume(&app, sid, cwd, session_id, provider).map(|_| true);
            }
            start_managed_resume(app, broker, sid, cwd, session_id, provider)
        })
        .await
        .map_err(|e| e.to_string())?
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (app, cwd, provider);
        Err("当前平台不支持".into())
    }
}

/// 分叉会话（对照 Kimi 会话菜单的「分叉会话」）：用 CLI 原生分叉在原目录起一个**独立的**新会话，
/// 带着到此为止的完整上下文；原会话不动、不收尾、不标记接替（与切换引擎的 handoff 相反）。
/// 返回新会话的临时 id，前端据此切过去；真 id 在新进程首个 hook 时认领。
///
/// argv 与恢复同源：先按恢复计划拼（启动选项、附加目录回放都在其中），再把末尾的「恢复子命令
/// + id」换成分叉尾巴——权限模式等启动参数随分叉沿用。新会话按新建口径过一遍中转增补。
#[tauri::command]
pub(crate) async fn fork_session(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    session_id: i64,
    cols: u16,
    rows: u16,
) -> Result<i64, String> {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        let broker = state.ptys.clone();
        let db = state.db_path.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let store = open_store(&db)?;
            let session = store.get_session(session_id).map_err(|e| e.to_string())?;
            let provider = store
                .session_provider(session_id)
                .map_err(|e| e.to_string())?;
            let cwd = store.session_cwd(session_id).map_err(|e| e.to_string())?;
            let plugin = meowo_agent::resolve(Some(&provider)).ok_or("未知 agent")?;
            let mode = plugin.fork_mode().ok_or("该 Agent 不支持分叉会话")?;
            if !plugin.is_installed() {
                return Err(format!(
                    "{} 未安装或已被卸载，无法分叉会话。请到 设置 → Agent 重新安装",
                    plugin.display_name()
                ));
            }
            crate::agent_launch::check_command(plugin)?;
            ensure_session_profile_available(&provider, &session.cc_session_id)?;
            let (resolved, mut argv) =
                resolve_resume_plan(&session.cc_session_id, cwd.as_deref(), &provider);
            if argv.is_empty() {
                return Err("该 Agent 不支持恢复会话，无法分叉".into());
            }
            let dir =
                validate_new_session_cwd(&resolved.ok_or("会话缺少工作目录，无法在原目录分叉")?)?;
            // 跨账号的 agent 先把资料迁到活跃账号（与恢复同一纪律），回放启动选项、分叉命令与新进程都按它的 env 跑。
            let target_profile =
                prepare_session_for_active_profile(&provider, &session.cc_session_id)?;
            prepare_launch_profile(&provider, target_profile.as_deref(), &dir);
            splice_stored_launch_args(
                &mut argv,
                &provider,
                session_id,
                target_profile.as_deref(),
                None,
            );
            argv.truncate(argv.len().saturating_sub(plugin.resume_args().len() + 1));
            let mut argv = crate::model_sources::launch_argv(
                plugin, target_profile.as_deref(), &crate::session_settings::stored_selections_of(session_id), argv,
            )?;
            let env = launch_env_for_resume_target(&provider, target_profile.as_deref());
            match mode {
                meowo_agent::ForkMode::Args { before, after } => {
                    argv.extend(before.iter().map(|s| s.to_string()));
                    argv.push(session.cc_session_id.clone());
                    argv.extend(after.iter().map(|s| s.to_string()));
                }
                meowo_agent::ForkMode::Command {
                    args,
                    cwd_flag,
                    new_id_pattern,
                } => {
                    // 分叉命令是 CLI 子命令，不带用户给会话填的环境变量（decisions D2）。
                    let fork_env = base_launch_env(plugin, target_profile.as_deref());
                    let fork = || {
                        run_fork_command(
                            &plugin.launch_argv(),
                            args,
                            cwd_flag,
                            new_id_pattern,
                            &dir,
                            &session.cc_session_id,
                            &fork_env,
                        )
                    };
                    // 对话会话的「在终端中继续」：对话进程开着时，有的 CLI 不许另一个实例分叉它
                    // （Kimi：「in use by another instance」）。只在这种报错时停掉对话进程再分叉一次；
                    // 原对话内容不变，下次发消息时自动重新打开。
                    let new_id = match fork() {
                        Ok(id) => id,
                        Err(e)
                            if fork_blocked_by_live_session(&e)
                                && crate::acp::is_active(session_id) =>
                        {
                            let _ = crate::acp::stop(session_id);
                            fork()?
                        }
                        Err(e) => return Err(e),
                    };
                    argv.extend(plugin.resume_args().iter().map(|s| s.to_string()));
                    argv.push(new_id);
                }
            }
            // 选择随临时会话暂存，claim 时落到新会话行上——之后它自己的恢复也照此回放。
            // 分叉出来的是终端会话：不带原会话的对话标记，否则它结束后「恢复」会走对话通道。
            let mut selections: std::collections::HashMap<String, String> = store
                .session_launch_args(session_id)
                .ok()
                .flatten()
                .and_then(|json| serde_json::from_str(&json).ok())
                .unwrap_or_default();
            selections.remove(CHAT_SESSION_MARKER);
            let temp_id = broker.start_pending(
                app.clone(),
                &argv,
                Some(&dir),
                &env,
                cols,
                rows,
                plugin.id().as_str(),
                &selections,
                None,
            )?;
            emit_board_changed(&app, "fork");
            Ok(temp_id)
        })
        .await
        .map_err(|e| e.to_string())?
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (app, state, session_id, cols, rows);
        Err("当前平台不支持".into())
    }
}

/// 跑非交互的分叉命令（kimi `fork -y --cwd <目录> <id>`），从输出取新会话 id。不开控制台窗口；
/// 30s 不返回就杀掉报错——它正常不到 1 秒，卡住多半是弹了交互提示。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn run_fork_command(
    launch: &[String],
    args: &[&str],
    cwd_flag: Option<&str>,
    new_id_pattern: &str,
    dir: &str,
    session_id: &str,
    env: &[(String, String)],
) -> Result<String, String> {
    use std::io::Read as _;
    let (exe, rest) = launch.split_first().ok_or("缺少可执行")?;
    let mut command = std::process::Command::new(exe);
    crate::clean_env::strip_inherited_agent_env_cmd(&mut command, true);
    command.args(rest).args(args);
    if let Some(flag) = cwd_flag {
        command.args([flag, dir]);
    }
    command
        .arg(session_id)
        .current_dir(dir)
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("分叉命令启动失败: {e}"))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        if child.try_wait().map_err(|e| e.to_string())?.is_some() {
            break;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("分叉命令 30 秒未返回，已中断".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let mut output = String::new();
    if let Some(mut out) = child.stdout.take() {
        let _ = out.read_to_string(&mut output);
    }
    if let Some(mut err) = child.stderr.take() {
        let _ = err.read_to_string(&mut output);
    }
    let pattern = regex::Regex::new(new_id_pattern).map_err(|e| e.to_string())?;
    pattern
        .captures(&output)
        .and_then(|caps| caps.get(1))
        .map(|m| m.as_str().to_string())
        .ok_or_else(|| {
            let line = output
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("无输出");
            format!("分叉失败：{line}")
        })
}

/// 观测校正的推断规则：升 1M / 降 200K / 换家族都要对，证据不足与 opusplan 恒不动。
#[cfg(test)]
#[cfg(any(target_os = "windows", target_os = "macos"))]
mod corrected_model_choice_tests {
    use super::corrected_model_choice;

    #[test]
    fn upgrades_to_1m_when_observed_window_is_large() {
        assert_eq!(
            corrected_model_choice("fable", Some("Fable 5"), Some(1_000_000)).as_deref(),
            Some("fable[1m]")
        );
    }

    #[test]
    fn downgrades_when_observed_window_is_standard() {
        assert_eq!(
            corrected_model_choice("fable[1m]", Some("Fable 5"), Some(200_000)).as_deref(),
            Some("fable")
        );
    }

    #[test]
    fn switches_family_from_display_name() {
        assert_eq!(
            corrected_model_choice("opus", Some("Sonnet 5"), Some(1_000_000)).as_deref(),
            Some("sonnet[1m]")
        );
    }

    #[test]
    fn keeps_stored_suffix_without_window_evidence() {
        assert_eq!(
            corrected_model_choice("fable[1m]", Some("Fable 5"), None).as_deref(),
            Some("fable[1m]")
        );
        assert_eq!(
            corrected_model_choice("fable", None, None).as_deref(),
            Some("fable")
        );
    }

    #[test]
    fn haiku_never_gets_a_1m_variant() {
        assert_eq!(
            corrected_model_choice("haiku", Some("Haiku 4.5"), Some(1_000_000)).as_deref(),
            Some("haiku")
        );
    }

    #[test]
    fn opusplan_and_unknown_choices_are_left_alone() {
        assert_eq!(
            corrected_model_choice("opusplan", Some("Opus 5"), Some(1_000_000)),
            None
        );
        assert_eq!(
            corrected_model_choice("default", Some("Opus 5"), Some(1_000_000)),
            None
        );
        assert_eq!(
            corrected_model_choice("custom-x", Some("Opus 5"), Some(1_000_000)),
            None
        );
    }
}

/// 真机探针：Kimi 切模型、切模式（.lead/20261114-tui-model-switch）。挂在这里才能调到拼恢复 argv 的私有函数。
#[cfg(test)]
#[path = "tms_probe_restart.rs"]
mod tms_probe_restart;
