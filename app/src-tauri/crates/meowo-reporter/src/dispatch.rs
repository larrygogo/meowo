use crate::hook::HookEvent;
use meowo_store::{PendingReview, SessionStatus, Store, StoreError};

use std::path::Path;

/// 只有这个原生会话的发话由结构化宿主记。它启动的其它会话仍按各自的 hook 落库。
pub const PROMPT_OWNER: &str = "MEOWO_HOST_PROMPT_SESSION";

/// 把一个 hook 事件落到库。未知/缺字段一律降级为「无操作」，绝不报错冒泡。
///
/// `provider` 是**原始字符串**（可能是本版本尚不认识的 id）：SessionStart 时原样写进
/// `sessions.provider`（未知值也保留，绝不冒名成默认 agent）；需要能力（stop 正文、context、
/// transcript 标题、tab token）时才对已注册插件 `by_id` 查询，查不到就整段降级为无操作。
pub fn dispatch(
    store: &Store,
    ev: &HookEvent,
    now_ms: i64,
    provider: &str,
) -> Result<(), StoreError> {
    // 对话里换引擎后，旧引擎迟到的上报：那条对话已经归新引擎管，不改它的状态，更不能另建一张卡片。
    if !ev.session_id.is_empty() && store.is_retired_native(&ev.session_id)? {
        return Ok(());
    }
    // 事件名先由该 agent 译成规范名。现役五家都原样透传（antigravity 的事件名在负载改写时已译好；
    // 这一步最初为已移除的 gemini 插件的 `BeforeAgent` / `AfterAgent` 引入）；未注册的 provider 同样透传，其未知事件
    // 照旧落到末尾的 `_ => {}`。翻译表归插件所有——这里刻意不出现任何 agent 的名字。
    let event = meowo_agent::by_id(provider).map_or(ev.hook_event_name.as_str(), |p| {
        p.canonical_event(&ev.hook_event_name)
    });
    // 子代理里的事件只管「要人处理」的那几样（审批、提问、计划，以及改文件前的检查点），不碰主会话的
    // 运行状态、活动名与待办：子代理的 PostToolUse 带着主会话的 session_id，照常落库会把已结束的主回合
    // 翻回 running、把子代理跑的命令写进运行条（实拍 2026-11-18：主回合空闲、只剩后台子代理，对话页
    // 却「工作中…(6m 25s)」，运行条是子代理的命令）。子代理在跑由 transcript 的后台任务计数表达。
    if ev.from_subagent() {
        match event {
            "PostToolUse" => {
                if let Some(sid) = lookup_session(store, ev)? {
                    let settled_kind = match ev.tool_name.as_deref() {
                        Some("AskUserQuestion") => PendingReview::Question,
                        Some("ExitPlanMode") => PendingReview::Plan,
                        _ => PendingReview::Approval,
                    };
                    store.clear_pending_review_kind(sid, settled_kind, now_ms)?;
                }
                return Ok(());
            }
            "PreToolUse" | "PermissionRequest" | "PermissionResult" | "Notification" => {}
            _ => return Ok(()),
        }
    }
    match event {
        "SessionStart" => {
            let Some(cwd) = ev.cwd.as_deref() else {
                return Ok(());
            };
            if ev.session_id.is_empty() {
                return Ok(());
            }
            // compact 的 SessionStart 不可信任 cwd（回合中途，shell 已 cd 漂移）；
            // 其余来源（startup/resume/clear，含无 source 字段的 agent）是新进程拉起，可覆写。
            let overwrite_cwd = ev.source.as_deref() != Some("compact");
            let sid = create_session(store, ev, cwd, provider, now_ms, overwrite_cwd)?;
            // resume 一个已结束会话时，SessionStart 也要复活它（置 running、清 ended_at），否则卡片停在
            // 断开态直到用户发首条消息才重连。
            store.revive_if_ended(sid, now_ms)?;
            // 终端里 `/clear` 开出来的新段：记下来，对话页和上一段之间写「已清空上下文」，
            // 不写「完整上下文已交接」（换代时这个标记留在新段上，见 Store::supersede_session）。
            if ev.source.as_deref() == Some("clear") {
                store.mark_context_cleared(sid)?;
            }
            if ev.source.as_deref() == Some("compact") {
                // 压缩收尾。claude 交互模式手动 /compact 的上游 bug
                // （github.com/anthropics/claude-code/issues/78760）：只发 PreCompact、
                // 不发 PostCompact，也不一定有这条 SessionStart——但 auto-compact 的
                // SessionStart(source=compact) 是实拍确认会发的（见上方 overwrite_cwd
                // 判定的出处注释）。在此补做 PostCompact 的收尾：清掉「正在压缩」哨兵、
                // 回到 waiting，否则压缩结束后状态永远挂着。
                // 已知取舍：auto-compact 发生在回合中途，置 Waiting 后到下一个活动事件
                // （距 last_event 超 5s 迟到窗会自动把 waiting 翻回 running，见
                // store 的 ACTIVITY_TOUCH_SQL）之间会短暂显示等待——比起手动压缩后
                // 永远卡 running，是可接受的代价。
                store.clear_current_activity(sid, now_ms)?;
                store.set_session_status(sid, SessionStatus::Waiting, now_ms)?;
            }
            apply_title(store, ev, sid, now_ms, provider)?;
            write_tab_token(store, sid, ev, provider);
        }
        "UserPromptSubmit" => {
            if let Some(sid) = lookup_or_create(store, ev, provider, now_ms)? {
                let checkpoint_cwd = ev.cwd.clone().or(store.session_cwd(sid)?);
                if let Some(cwd) = checkpoint_cwd {
                    crate::checkpoint::start_turn(store, sid, store.session_turns(sid)? + 1, Path::new(&cwd), now_ms);
                }
                store.clear_pending_review(sid, now_ms)?;
                // 新回合开始:上一回合的活动名已是过时信息,清掉(方法内不 touch,下面的
                // on_user_prompt / touch_session 才是本事件的状态翻转)。
                store.clear_current_activity(sid, now_ms)?;
                // 同理:现有待办属于上一个任务,新任务的清单还没写出来——标成「上一任务」
                // 残留(stale),而不是删行(读不到 ≠ 已清空,旧任务的完成记录要留得下来)。
                store.mark_todos_stale(sid)?;
                // 宿主有真实的发话来源。CLI 将用户输入和自动投递都回报成 UserPromptSubmit。
                let host_owned = std::env::var(PROMPT_OWNER).as_deref() == Ok(ev.session_id.as_str());
                if let Some(prompt) = ev.prompt_text().filter(|_| !host_owned) {
                    // on_user_prompt 内部会 touch；避免文本消息对 sessions 做两次相同 UPDATE。
                    store.on_user_prompt(sid, &prompt, now_ms)?;
                    store.set_last_user_text(sid, &prompt, now_ms)?;
                } else {
                    // 纯图片内容块同样代表用户开启了新回合，也必须从 waiting 转回 running
                    // ——走开回合版,不吃活动类 touch 的迟到窗。
                    store.touch_session_turn_open(sid, now_ms)?;
                }
                // 给已注册（含压缩漏掉 SessionStart）的会话补抓 PID；每用户回合一次，开销可忽略。
                record_owner_pid(store, sid, provider, now_ms)?;
                apply_title(store, ev, sid, now_ms, provider)?;
                write_tab_token(store, sid, ev, provider);
            }
        }
        "PostToolUse" => {
            if let Some(sid) = lookup_or_create(store, ev, provider, now_ms)? {
                // 定向清除：PostToolUse 只证明**这个工具**跑完了,只注销它对应的那类等待
                // （AskUserQuestion→question、ExitPlanMode→plan、其余→approval）。整清版
                // 曾把同回合稍后事件刚挂上的别类等待一并抹掉（straggler 交错,通知全哑）。
                let settled_kind = match ev.tool_name.as_deref() {
                    Some("AskUserQuestion") => PendingReview::Question,
                    Some("ExitPlanMode") => PendingReview::Plan,
                    _ => PendingReview::Approval,
                };
                store.clear_pending_review_kind(sid, settled_kind, now_ms)?;
                // 待办工具名由插件声明：kimi 叫 `TodoList`，claude 旧版叫 `TodoWrite`。
                // 此前这里写死 `"TodoWrite"`，两家现版本都对不上，待办表一直是空的。
                let todo_tool = ev.tool_name.as_deref().is_some_and(|name| {
                    meowo_agent::by_id(provider)
                        .is_some_and(|plugin| plugin.todo_snapshot_tools().contains(&name))
                });
                // claude 现版本的增量任务工具（TaskCreate/TaskUpdate）：逐条累积而非覆盖写。
                let todo_delta_tool = ev.tool_name.as_deref().is_some_and(|name| {
                    meowo_agent::by_id(provider)
                        .is_some_and(|plugin| plugin.todo_delta_tools().contains(&name))
                });
                match ev.tool_name.as_deref() {
                    _ if todo_tool => {
                        // todos 键缺失不是「清空清单」：旧版 claude 有同名的读操作调用，
                        // 根本不带 todos 参数——若把空列表交给 sync_todos，整份待办表会被
                        // DELETE 掉。键缺失只按普通活动 touch；显式 todos: [] 才是 agent
                        // 明确清空（合法语义，照清）。
                        match ev.todo_items() {
                            Some(items) => store.sync_todos(sid, &items, now_ms)?,
                            None => store.touch_session(sid, now_ms)?,
                        }
                    }
                    _ if todo_delta_tool => {
                        // 解析不出（既无 taskId 也无 subject）降级为 touch——任务工具是元操作，
                        // 不该像普通工具那样把名字写进 current_activity。Create 抠不到结果编号
                        // 时不再丢行：hook 侧已改用 pending- 占位编号落行（见 hook.rs）。
                        match ev.todo_delta() {
                            Some(delta) => store.apply_todo_delta(sid, &delta, now_ms)?,
                            None => store.touch_session(sid, now_ms)?,
                        }
                    }
                    Some("Bash" | "PowerShell") => {
                        if let Some(cmd) = ev.bash_command() {
                            store.set_current_activity(sid, &format!("› {cmd}"), now_ms)?;
                        }
                    }
                    _ => {
                        // 非 Bash 工具也写活动:此前只有 Bash 写 current_activity,Edit/Read
                        // 等长跑期间前端一直显示上一条早已完成的 Bash 命令,像卡死在某步。
                        // 只写工具名又看不出在做什么(实拍:Grep 跑十几秒,状态条只有一个词),
                        // 故带上 activity_detail 抠出的细节(搜索词/文件路径等)。
                        // set_current_activity 内部自带 touch_session,与原兜底分支等价。
                        match ev
                            .tool_name
                            .as_deref()
                            .filter(|name| !name.trim().is_empty())
                        {
                            Some(name) => {
                                let activity = match ev.activity_detail() {
                                    Some(detail) => format!("{name}: {detail}"),
                                    None => name.to_string(),
                                };
                                store.set_current_activity(sid, &activity, now_ms)?
                            }
                            None => store.touch_session(sid, now_ms)?,
                        }
                    }
                }
                if let Some(c) = read_context(provider, ev) {
                    // model:usage 通道顺带读到就写(kimi),None 时 COALESCE 保留旧值——
                    // 不带的话 kimi 的模型要等第一次 Stop 才落库,新会话第一回合一直是空的。
                    store.set_session_context(
                        &ev.session_id,
                        Some(c.used_pct),
                        Some(c.window),
                        c.model.as_deref(),
                        now_ms,
                    )?;
                }
            }
        }
        "Stop" => {
            if let Some(sid) = lookup_or_create(store, ev, provider, now_ms)? {
                store.clear_pending_review(sid, now_ms)?;
                // 最近 AI 正文 + 模型由 agent 决定来源：claude 用 Stop hook 携带的正文（模型走 statusline）；
                // kimi 的 Stop hook 不带，读会话 wire.jsonl 一次出正文 + 模型。
                let out = telemetry(provider)
                    .map(|t| t.stop_outputs(&ev.agent_ctx()))
                    .unwrap_or_default();
                // 正文、回合计数、状态同一事务写，先正文与计数、最后状态（任务 20261114-tui-model-switch
                // 第七轮 R4）：别处一看到 waiting，这一轮的正文和计数就已落库。模型紧随其后写（下面），
                // 切模型的钉子只看回合计数，不看模型，不受这一点先后影响。
                crate::checkpoint::finish_turn(store, sid, store.session_turns(sid)? + 1, now_ms);
                store.finish_turn(sid, out.last_ai.as_deref(), now_ms)?;
                // 回合结束，活动名随之作废（同 StopFailure/Interrupt）：留着的话，下一次有人把会话
                // 判成在跑（后台子代理、迟到事件），运行条就会顶着这一轮最后那条早已跑完的命令。
                store.clear_current_activity(sid, now_ms)?;
                // stop_outputs 的模型(config.update 通道,/model 切换即时反映)比 usage 通道
                // (最后一条 usage.record,切换后仍是旧回合的模型)更新。写过它之后,下面的
                // read_context 就不许再带 model——否则后写的旧值把刚切换的模型顶回去。
                let stop_model_written = out.model.is_some();
                if let Some(model) = out.model {
                    store.set_session_context(&ev.session_id, None, None, Some(&model), now_ms)?;
                }
                // 思考程度（kimi 读会话日志）：只在读到时写，读不到不清——claude 的档位由
                // statusline 维护，这里的 None 只代表「此 agent 不从 Stop 报档位」。
                if let Some(effort) = out.effort.as_deref() {
                    store.set_session_effort(&ev.session_id, Some(effort))?;
                }
                apply_title(store, ev, sid, now_ms, provider)?;
                write_tab_token(store, sid, ev, provider);
                if let Some(c) = read_context(provider, ev) {
                    // model:usage 通道顺带读到就写(kimi),None 时 COALESCE 保留旧值——
                    // 不带的话 kimi 的模型要等第一次 Stop 才落库,新会话第一回合一直是空的。
                    store.set_session_context(
                        &ev.session_id,
                        Some(c.used_pct),
                        Some(c.window),
                        c.model.as_deref().filter(|_| !stop_model_written),
                        now_ms,
                    )?;
                }
            }
        }
        "StopFailure" | "Interrupt" => {
            // Claude/Kimi 官方 hooks 文档：失败或手动中断替代 Stop。只收尾已有会话，且不把错误串当 AI 正文。
            if let Some(sid) = lookup_session(store, ev)? {
                crate::checkpoint::finish_turn(store, sid, store.session_turns(sid)? + 1, now_ms);
                store.clear_pending_review(sid, now_ms)?;
                store.clear_current_activity(sid, now_ms)?;
                store.finish_turn(sid, None, now_ms)?;
            }
        }
        "PermissionResult" => {
            // 审批拒绝后未必会有 PostToolUse；Kimi/OpenCode 的解除事件必须自行摘掉等待标记。
            if let Some(sid) = lookup_session(store, ev)? {
                let kind = match ev.tool_name.as_deref() {
                    Some("ExitPlanMode") => PendingReview::Plan,
                    Some("AskUserQuestion") => PendingReview::Question,
                    _ => PendingReview::Approval,
                };
                store.clear_pending_review_kind(sid, kind, now_ms)?;
                store.touch_session(sid, now_ms)?;
            }
        }
        "Notification" if ev.notification_type.as_deref() == Some("ToolPermission") => {
            if let Some(sid) = lookup_session(store, ev)? {
                store.revive_if_ended_running(sid, now_ms)?;
                store.set_pending_review(sid, PendingReview::Approval, now_ms)?;
            }
        }
        "SessionEnd" => {
            if let Some(sid) = lookup_session(store, ev)? {
                store.clear_pending_review(sid, now_ms)?;
                store.end_session(sid, now_ms)?;
            }
        }
        "PreCompact" => {
            // 「正在压缩」指示只能靠 hook：各家 CLI 的 transcript 在压缩进行期间零新增
            // 字节、结束后才整批补写（实拍），读 transcript 永远只能在事后补分隔条。
            // 活动名写成哨兵串 `__meowo_compacting__`（与前端约定的契约），DB 落原值，
            // 前端映射成 i18n 文案。
            // PreCompact 是「确定要开始干活」的信号、不是 Stop 的迟到尾巴，故直接置
            // Running，不走活动类 touch 的 5s 迟到窗（那窗只约束 waiting 的自动翻回，
            // 压缩发起时会话多半正停在 waiting）。自愈语义与其它活动事件一致：压缩发起
            // 可能没带 prompt（如 /compact 裸命令），lookup_or_create 懒创建需要 cwd，
            // 没有就降级无操作。
            if let Some(sid) = lookup_or_create(store, ev, provider, now_ms)? {
                store.set_session_status(sid, SessionStatus::Running, now_ms)?;
                store.set_current_activity(sid, "__meowo_compacting__", now_ms)?;
            }
        }
        "PostCompact" => {
            // 压缩正常结束的收尾：清哨兵、回 waiting。走 lookup_session 不懒创建——
            // 压缩只能发生在已有会话上，查不到行说明建会话事件全丢，硬建只会造孤儿卡。
            if let Some(sid) = lookup_session(store, ev)? {
                store.clear_current_activity(sid, now_ms)?;
                store.set_session_status(sid, SessionStatus::Waiting, now_ms)?;
            }
        }
        // agent 的标题定下来了（opencode 的插件在 session.updated 时报；它起标题常比回合结束晚几秒，
        // 只靠 Stop 会漏）。只同步标题，不碰状态；查不到会话不建。
        "SessionTitle" => {
            if let Some(sid) = lookup_session(store, ev)? {
                apply_title(store, ev, sid, now_ms, provider)?;
            }
        }
        "PermissionRequest" => {
            if let Some(sid) = lookup_session(store, ev)? {
                // 误 reap 自愈:审批请求同样是「进程活着」的证据。revive 自带语义判据
                // （reaper 留的 pid 墨迹 / 超出迟到窗）,正常 SessionEnd 后的迟到尾巴不会
                // 被它复活——那种尾巴随后被 set_pending_review 的 status<>'ended' 守卫
                // 丢弃,不会把 pending 写在尸体上（卡片消失、通知全哑、永不清除）。
                store.revive_if_ended_running(sid, now_ms)?;
                let kind = match ev.tool_name.as_deref() {
                    Some("ExitPlanMode") => PendingReview::Plan,
                    Some("AskUserQuestion") => PendingReview::Question,
                    _ => PendingReview::Approval,
                };
                store.set_pending_review(sid, kind, now_ms)?;
            }
        }
        "PreToolUse" => {
            if let Some(sid) = lookup_session(store, ev)? {
                if let Some(cwd) = ev.cwd.as_deref() {
                    crate::checkpoint::before_tool(store, sid, store.session_turns(sid)? + 1, Path::new(cwd), ev.tool_input.as_ref(), now_ms);
                }
                let kind = match ev.tool_name.as_deref() {
                    Some("AskUserQuestion") => Some(PendingReview::Question),
                    Some("ExitPlanMode") => Some(PendingReview::Plan),
                    _ => None, // 安装侧已用 matcher 限定;这里再兜一层防御
                };
                if let Some(kind) = kind {
                    store.revive_if_ended_running(sid, now_ms)?; // 同 PermissionRequest
                    store.set_pending_review(sid, kind, now_ms)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// 在 App 进程里代 hook 子进程处理事件时（HTTP 管道，见 [`crate::hook_http`]），只有子进程本地
/// 才拿得到的三样东西：账号（`MEOWO_PROFILE` 环境变量）、会话本体 pid（沿父链找）、要写的标签
/// 标题（只能写子进程自己的控制台）。前两样随请求带来，第三样收集起来随回包带回。
///
/// 用线程局部而不是层层加参数：处理函数在加锁的阻塞线程上逐个执行，设好、跑完 dispatch、取回，
/// 本地路径（未设置）的行为与原来逐字节相同。
#[derive(Debug, Default)]
pub struct RemoteCtx {
    pub profile: Option<String>,
    pub owner_pid: Option<u32>,
    pub tab_title: Option<String>,
}

thread_local! {
    static REMOTE: std::cell::RefCell<Option<RemoteCtx>> = const { std::cell::RefCell::new(None) };
}

/// 用 hook 子进程带来的上下文处理一个事件，返回处理结果与要写的标签标题。
pub fn dispatch_remote(
    store: &Store,
    ev: &HookEvent,
    now_ms: i64,
    provider: &str,
    profile: Option<String>,
    owner_pid: Option<u32>,
) -> (Result<(), StoreError>, Option<String>) {
    REMOTE.with(|r| {
        *r.borrow_mut() = Some(RemoteCtx {
            profile,
            owner_pid,
            tab_title: None,
        })
    });
    let result = dispatch(store, ev, now_ms, provider);
    let ctx = REMOTE.with(|r| r.borrow_mut().take()).unwrap_or_default();
    (result, ctx.tab_title)
}

fn record_owner_pid(store: &Store, sid: i64, provider: &str, now_ms: i64) -> Result<(), StoreError> {
    match REMOTE.with(|r| r.borrow().as_ref().map(|c| c.owner_pid)) {
        Some(pid) => crate::proc::record_pid(store, sid, pid, now_ms),
        None => crate::proc::record_owner_pid(store, sid, provider, now_ms),
    }
}

/// 本次 hook 所属的账号（profile）。由 meowo-app 拉起 agent 时注入，reporter 作为 hook 子进程继承。
///
/// 缺席 = 默认账号（用户自己在终端里跑的 agent，或压根没建过 profile）——那正是我们想记的 NULL。
fn profile_from_env() -> Option<String> {
    if let Some(remote) = REMOTE.with(|r| r.borrow().as_ref().map(|c| c.profile.clone())) {
        return remote;
    }
    std::env::var("MEOWO_PROFILE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// 该 agent 的遥测能力（未注册 / 无此能力 → None，调用方整段跳过）。
fn telemetry(provider: &str) -> Option<&'static dyn meowo_agent::TelemetryCap> {
    meowo_agent::by_id(provider)?.telemetry()
}

/// 从会话日志读上下文占用。claude 无此能力（走 statusline），返回 None。
fn read_context(provider: &str, ev: &HookEvent) -> Option<meowo_agent::ContextUsage> {
    telemetry(provider)?.read_context(&ev.agent_ctx())
}

fn apply_title(
    store: &Store,
    ev: &HookEvent,
    sid: i64,
    now_ms: i64,
    provider: &str,
) -> Result<(), StoreError> {
    // 是否由 transcript 解析标题由 agent 决定。没解析到时保留首条 prompt 起的临时标题。
    let Some(agent) = telemetry(provider) else {
        return Ok(());
    };
    if !agent.resolves_transcript_title() {
        return Ok(());
    }
    // 提供解析器的 transcript 规格（claude=ClaudeTranscript；无则不解析）。
    let Some(spec) = agent.transcript() else {
        return Ok(());
    };
    // cwd 优先用事件携带的，否则回退到 SessionStart 时存进库的 cwd。
    let cwd_owned: Option<String> = match ev.cwd.clone() {
        Some(c) => Some(c),
        None => store.session_cwd(sid).ok().flatten(),
    };
    if let Some(title) = spec.resolve_title(
        ev.transcript_path.as_deref(),
        cwd_owned.as_deref(),
        &ev.session_id,
    ) {
        // agent 自己起的标题不覆盖用户在 Meowo 里改的名字（tasks.title_locked）。
        if agent.transcript_title_generated() {
            store.adopt_agent_title(sid, &title, now_ms)?;
        } else {
            store.set_session_title(sid, &title, now_ms)?;
        }
    }
    Ok(())
}

/// 仅当该 provider 需由 meowo-reporter 补 token 时，把 `<cwd 末段目录名> ·<sid8>` 写进本标签的 WT
/// 标题——sid8=session_id 末 8 位、全局唯一，meowo-app 据此精确切到该标签（解决同窗口同目录两会话标签
/// 同名分不清）。meowo-reporter 是 hook 子进程、继承本会话的 ConPTY，写 CONOUT$ 只影响自己这个标签。
/// 非 Windows / 非 WT(CONOUT$ 打不开) 静默 no-op。
fn write_tab_token(store: &Store, sid: i64, ev: &HookEvent, provider: &str) {
    if !meowo_agent::by_id(provider).is_some_and(|p| p.writes_tab_token()) {
        return;
    }
    let sid8 = crate::tabtitle::short_sid(&ev.session_id);
    if sid8.is_empty() {
        return;
    }
    // 可见前缀优先用任务标题(贴合卡片，如 "hi")，无/占位则回退 cwd 末段目录名。
    let base = store
        .session_title(sid)
        .ok()
        .flatten()
        .filter(|t| t != "(未命名会话)")
        .or_else(|| {
            ev.cwd
                .as_deref()
                .map(|c| c.trim_end_matches(['/', '\\']))
                .and_then(|c| Path::new(c).file_name().and_then(|s| s.to_str()))
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "session".to_string());
    let title = format!("{base} ·{sid8}");
    // 在 App 里处理时写不了 agent 的控制台：记下来随回包带回，由 hook 子进程在本地写。
    let stashed = REMOTE.with(|r| {
        r.borrow_mut().as_mut().map(|c| c.tab_title = Some(title.clone())).is_some()
    });
    if !stashed {
        crate::tabtitle::set_tab_title(&title);
    }
}

/// 建会话（项目 upsert + 会话 + provider + cwd + 抓 PID），返回 sid。SessionStart 与懒创建共用。
///
/// `overwrite_cwd`：事件 cwd 是否可信到能覆写已有记录。hook 的 cwd 跟随 Bash 持久 shell
/// 的 cd 漂移（实拍：auto-compact 的 SessionStart 带着 `cd` 到过的子目录，把会话工作区
/// 从仓库根覆写成 `app\src-tauri`），故只有「新进程拉起」（startup/resume/clear——cwd 即
/// 启动目录，且手动 resume 纠正搬家后陈旧 cwd 的自愈靠这次覆写）才传 true；compact 传
/// false，退化为只填 NULL 的 backfill。
fn create_session(
    store: &Store,
    ev: &HookEvent,
    cwd: &str,
    provider: &str,
    now_ms: i64,
    overwrite_cwd: bool,
) -> Result<i64, StoreError> {
    let (root, name) = project_root_and_name(cwd);
    let pid = store.upsert_project_by_root(&root, &name, now_ms)?;
    let (sid, _) = store.start_session(pid, &ev.session_id, now_ms)?;
    // DB 把 NULL/缺省的 provider 列视作默认 agent，故默认 agent 不必写库；其余（含本版本尚不
    // 认识的未知 id）一律原样写入——绝不因「查不到插件」就把它落成 NULL/默认。
    if provider != meowo_agent::DEFAULT_ID.as_str() {
        store.set_session_provider(sid, provider)?;
    }
    // 多账号：这个会话跑在哪个账号上。meowo 拉起 agent 时注入 `MEOWO_PROFILE`，而 reporter 是
    // agent 的 hook 子进程，于是继承得到它。用户自己在终端敲 agent（不经 meowo）时没有这个变量
    // → 记成默认账号，正确。恢复会话时据此回到同一个账号。
    // best-effort：profile 写失败绝不能中断建会话。曾因迁移漏 bump 版本、老库缺 profile 列，
    // 这里一个 `?` 让 profile 会话的 SessionStart 半途而废——排在后面的 cwd/pid 全没写上，
    // 会话从此识别不到工作区、还会在 120s 无事件后被误收尾成掉线。
    // HTTP 不可用时 reporter 在本地写库，也不能绕过 App 的恢复确认。
    if let Some(p) = profile_from_env().filter(|_| crate::resume::token_for(&ev.session_id).is_none()) {
        if let Err(e) = store.set_session_profile(sid, Some(&p)) {
            eprintln!("meowo-reporter: 记录会话 profile 失败（继续建会话）: {e}");
        }
    }
    if overwrite_cwd {
        store.set_session_cwd(sid, cwd, now_ms)?;
    } else {
        store.backfill_session_cwd(sid, cwd)?;
    }
    record_owner_pid(store, sid, provider, now_ms)?;
    Ok(sid)
}

fn lookup_session(store: &Store, ev: &HookEvent) -> Result<Option<i64>, StoreError> {
    if ev.session_id.is_empty() {
        return Ok(None);
    }
    store.find_session_id_pub(&ev.session_id)
}

/// 查会话；查不到且事件带 cwd 时就地懒创建——让「hooks 中途装上 / SessionStart 漏掉（压缩等）」
/// 的会话在下一条带 cwd 的活动事件（UserPromptSubmit/PostToolUse/Stop）上也能补建上板，不必重开。
fn lookup_or_create(
    store: &Store,
    ev: &HookEvent,
    provider: &str,
    now_ms: i64,
) -> Result<Option<i64>, StoreError> {
    if ev.session_id.is_empty() {
        return Ok(None);
    }
    if let Some(sid) = store.find_session_id_pub(&ev.session_id)? {
        // 会话曾被误清成 ended（如 kimi 的 pid 一度不被 app 认作存活而被 reap），但仍有活动事件到来
        // → 统一自愈复活（清 ended_at、置 running），不再只在 UserPromptSubmit 一条路径上修。
        // 走 running 版:活动事件本身就是在干活的证明;SessionStart 的复活(拉起≠在跑)另走 waiting 版。
        store.revive_if_ended_running(sid, now_ms)?;
        // cwd 只有建会话时写一次；SessionStart 落库中断过的半态会话（cwd 恒 NULL、识别不到
        // 工作区）靠后续任一带 cwd 的事件在此自愈。已有值不覆盖。
        if let Some(cwd) = ev.cwd.as_deref() {
            store.backfill_session_cwd(sid, cwd)?;
        }
        return Ok(Some(sid));
    }
    match ev.cwd.as_deref() {
        // 懒创建的行不存在旧值，覆写与否等价；传 true 保持「新行必写 cwd」。
        Some(cwd) => Ok(Some(create_session(
            store, ev, cwd, provider, now_ms, true,
        )?)),
        None => Ok(None),
    }
}

/// cwd 的 git 根（向上找 .git）作为项目 root；无 git 则用 cwd 本身。
/// name 优先取 git remote origin 的 owner/repo，否则用末段目录名。
/// 虚拟工作区（cwd 是工作区根下的中枢目录）以中枢目录为 root、工作区名字为 name。
pub(crate) fn project_root_and_name(cwd: &str) -> (String, String) {
    let ws_root = crate::db_path().and_then(|p| p.parent().map(|d| d.join(meowo_protocol::workspace::ROOT_DIR)));
    if let Some(owned) = ws_root.and_then(|root| meowo_protocol::workspace::owner(&root, cwd)) {
        return owned;
    }
    let root = find_git_root(cwd).unwrap_or_else(|| cwd.to_string());
    let name = owner_repo_from_git(&root).unwrap_or_else(|| {
        Path::new(&root)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&root)
            .to_string()
    });
    (root, name)
}

fn find_git_root(start: &str) -> Option<String> {
    let mut dir = Path::new(start);
    loop {
        if dir.join(".git").exists() {
            return Some(dir.to_string_lossy().to_string());
        }
        dir = dir.parent()?;
    }
}

/// 从 URL 提取 owner/repo：去掉结尾 .git，把 ':' 当 '/'，按 '/' 切分去空，取最后两段。
/// 支持 https://github.com/o/r.git 与 git@github.com:o/r.git。
fn owner_repo_from_url(url: &str) -> Option<String> {
    let normalized = url.trim().trim_end_matches(".git").replace(':', "/");
    let parts: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() >= 2 {
        let n = parts.len();
        Some(format!("{}/{}", parts[n - 2], parts[n - 1]))
    } else {
        None
    }
}

/// `<root>/.git` 对应的 config 文件。`.git` 是目录 → 就在里面；是文件（linked worktree、子模块）→
/// 读 `gitdir:`（可能是相对路径），gitdir 里有 `commondir` 时 config 在公共目录（worktree，
/// commondir 通常是相对的 `../..`），没有就在 gitdir 里（子模块）。
fn git_config_path(root: &Path) -> Option<std::path::PathBuf> {
    let dot_git = root.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git.join("config"));
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    let gitdir = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("gitdir:"))?
        .trim();
    let gitdir = root.join(gitdir); // join 遇到绝对路径会整体替换
    match std::fs::read_to_string(gitdir.join("commondir")) {
        Ok(common) => Some(gitdir.join(common.trim()).join("config")),
        Err(_) => Some(gitdir.join("config")),
    }
}

/// 读仓库 config，取 [remote "origin"] 的 url，解析 owner/repo。
/// 包 5：worktree 会话的通知标题曾因 `.git` 是文件读不到 config，只剩目录名。
fn owner_repo_from_git(root: &str) -> Option<String> {
    let cfg = git_config_path(Path::new(root))?;
    let content = std::fs::read_to_string(cfg).ok()?;
    let mut in_origin = false;
    for line in content.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_origin = l == r#"[remote "origin"]"#;
            continue;
        }
        if in_origin {
            if let Some(rest) = l.strip_prefix("url") {
                if let Some(eq) = rest.find('=') {
                    let url = rest[eq + 1..].trim();
                    return owner_repo_from_url(url);
                }
            }
        }
    }
    None
}

/// 供测试调用的公开包装。
#[doc(hidden)]
pub fn project_root_and_name_pub(cwd: &str) -> (String, String) {
    project_root_and_name(cwd)
}

/// 供测试调用的公开包装。
#[doc(hidden)]
pub fn owner_repo_from_url_pub(url: &str) -> Option<String> {
    owner_repo_from_url(url)
}
