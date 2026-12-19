use meowo_reporter::{db_path, dispatch::dispatch, hook::HookEvent, timing};
use meowo_store::Store;
use std::io::Read;
use std::time::{SystemTime, UNIX_EPOCH};

mod attach;
mod mcp;

/// 卸载清理子命令名（nsis-hooks.nsh 按这个名字调，两边有测试对齐）。
const UNINSTALL_CLEANUP: &str = "uninstall-cleanup";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "lead-mcp") {
        meowo_reporter::lead_mcp::run();
        return;
    }
    // 卸载器（nsis-hooks.nsh 的 PREUNINSTALL）调：撤掉 Meowo 写进各家 CLI 配置文件的 MCP 登记与
    // 发图免审批规则（meowo_agent::mcp_config）。只动 Meowo 自己的项；做了什么逐行打到 stdout，
    // 进安装日志。绝不读 stdin。
    if args.first().is_some_and(|arg| arg == UNINSTALL_CLEANUP) {
        for line in meowo_agent::mcp_config::uninstall_cleanup() {
            println!("{line}");
        }
        // 已退役 agent（gemini）的接线：升级后第一次启动就会清，这里兜住「升级后没打开过就卸载」。
        for line in meowo_agent::retired::sweep() {
            println!("{line}");
        }
        // Claude 兼容家族（qwen-code 等）的 hook：这几家的设置文件里只有 Meowo 写的 hook 指着 reporter，
        // 卸载后不摘会让每次 hook 都报「找不到可执行」。
        for line in meowo_agent::family::uninstall_sweep() {
            println!("{line}");
        }
        return;
    }
    // agent 拉起的 MCP 服务器（面板浏览器工具）。长驻读 stdin，必须在 run() 一次性读完
    // stdin 之前分流。
    if args.first().is_some_and(|arg| arg == "mcp") {
        mcp::run(&args[1..]);
        return;
    }
    // Lead 工作流 hook（用户在设置里打开 Lead 后才装）。与下面的主路径分开：只有它会输出
    // 改变 CLI 行为的内容；仍然吞掉一切错误、以 0 退出。
    if args.first().is_some_and(|arg| arg == "lead") {
        if args.get(1).is_some_and(|operation| operation == "root") {
            match meowo_reporter::lead::command::root(&args[2..]) {
                Ok(dir) => println!("{dir}"),
                Err(reason) => {
                    eprintln!("{}", serde_json::json!({"error":reason}));
                    std::process::exit(1);
                }
            }
            return;
        }
        if args.get(1).is_some_and(|operation| matches!(operation.as_str(), "initialize" | "status" | "publish" | "withdraw" | "consume")) {
            match meowo_reporter::lead::command::run(&args[1..]) {
                Ok(value) => println!("{value}"),
                Err(reason) => {
                    eprintln!("{}", serde_json::json!({"error":reason}));
                    std::process::exit(1);
                }
            }
            return;
        }
        // 原生 TUI 的关卡等待器（kimi/antigravity 在后台命令里跑）：身份全在参数里，且绝不读 stdin——
        // 后台命令的 stdin 可能是 TUI 的伪终端，读它会永远等不到 EOF。
        if args.get(1).map(String::as_str) == Some("wait") {
            if let Some(registry) =
                db_path().and_then(|p| p.parent().map(|d| d.join("lead-sessions.json")))
            {
                if let Some(out) = meowo_reporter::lead_waiter::run_from_args(&args, &registry) {
                    if let Some(text) = out.stdout {
                        println!("{text}");
                    }
                    std::process::exit(out.exit);
                }
            }
        }
        // wait 模式（asyncRewake）用退出码 2 + stderr 唤醒模型；其余模式恒为 0。
        let mut raw = String::new();
        let mut code = 0;
        if std::io::stdin().read_to_string(&mut raw).is_ok() {
            if let Some(registry) =
                db_path().and_then(|p| p.parent().map(|d| d.join("lead-sessions.json")))
            {
                let mode = args.get(1).map(String::as_str).unwrap_or("");
                let provider = args
                    .windows(2)
                    .find(|pair| pair[0] == "--provider")
                    .map(|pair| pair[1].as_str());
                let out = match provider {
                    Some(provider) => {
                        meowo_reporter::lead_provider::run(provider, mode, &raw, &registry)
                    }
                    None => meowo_reporter::lead::run(mode, &raw, &registry),
                };
                if let Some(text) = out.stdout {
                    print!("{text}");
                }
                if let Some(text) = out.stderr {
                    eprint!("{text}");
                }
                code = out.exit;
            }
        }
        std::process::exit(code);
    }
    // 团队守卫 hook（用户在设置里打开「团队」后才装）：只管 team- 开头的子代理。吞掉一切错误、以 0 退出。
    if args.first().is_some_and(|arg| arg == "team") {
        let mut raw = String::new();
        if args.get(1).map(String::as_str) == Some("guard") && std::io::stdin().read_to_string(&mut raw).is_ok() {
            let personal = meowo_reporter::team_personal_dir();
            let out = std::panic::catch_unwind(|| {
                meowo_reporter::team_guard::check(
                    &raw,
                    || meowo_reporter::team_guard::Config::load(personal.as_deref()),
                    &meowo_reporter::team_guard::default_temp_dirs(),
                )
            });
            if let Ok(Some(text)) = out {
                print!("{text}");
            }
        }
        std::process::exit(0);
    }
    if args.first().is_some_and(|arg| arg == "attach") {
        if let Err(error) = attach::run(&args) {
            eprintln!("Meowo attach failed: {error}");
            std::process::exit(1);
        }
        return;
    }
    // 任何错误都吞掉并以 0 退出——绝不阻塞 Agent。显式诊断开关只写 stderr，便于定位
    // hook 已执行但没有入库/没有进入 GUI broker 的问题，默认行为仍完全静默。
    if let Err(error) = run() {
        if std::env::var_os("MEOWO_REPORTER_DEBUG").is_some() {
            eprintln!("Meowo reporter diagnostic: {error}");
        }
    }
    std::process::exit(0);
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let started = std::time::Instant::now();
    let mut buf = String::new();
    std::io::stdin().read_to_string(&mut buf)?;

    // statusline 子命令：解析 CC statusline JSON 写入上下文用量，再把 stdin 原样透传到 stdout，
    // 供管道下游（claude-hud）照常渲染。解析/写库失败都不影响透传。
    if std::env::args().nth(1).as_deref() == Some("statusline") {
        // db_path 为 None（解析不到 home）时跳过写库只做透传——绝不能因此卡住状态栏。
        if let Some(store) = db_path().and_then(|p| Store::open(p).ok()) {
            meowo_reporter::statusline::record(&store, &buf, now_ms());
        }
        // 订阅额度（rate_limits）按账号记一份，宿主优先用它，不去轮询官方用量接口（照 Orca）。
        if let Some(path) = db_path().map(|p| p.with_file_name(meowo_agent::plugins::claude::statusline_usage::FILE)) {
            let config_dir = std::env::var("CLAUDE_CONFIG_DIR").ok();
            meowo_agent::plugins::claude::statusline_usage::record(&path, config_dir.as_deref(), &buf, now_ms());
        }
        // 无下游时这行就是状态栏；被包装脚本链下游时其 stdout 会被丢弃，仅写库生效。
        print!("{}", meowo_reporter::statusline::minimal_line(&buf));
        return Ok(());
    }

    // 负载形状与规范不同的 agent 先由插件改写（见 AgentPlugin::normalize_hook_payload）；
    // 不归 Meowo 管的事件直接以 0 退出，什么都不输出。
    // 原始载荷留一份给 Lead 认领（它自己按 Provider 改写）；只有写到 `.lead` 的调用才需要，免得每次都复制。
    let lead_raw = buf.contains(".lead").then(|| buf.clone());
    let buf = match meowo_agent::by_id(&parse_provider()).map(|p| p.normalize_hook_payload(&buf)) {
        Some(meowo_agent::HookPayload::Ignore) => return Ok(()),
        Some(meowo_agent::HookPayload::Rewrite(text)) => text,
        _ => buf,
    };
    let ev = HookEvent::parse(&buf)?;
    // Kimi 读图前拦下它压不下去的大图（见 media_guard）：原图直发会让接口拒收整段对话。
    // 这是主路径里唯一改变 CLI 行为的输出：退出码 2 + stderr，kimi 把原因交给模型、跳过这次调用。
    // 只看文件头，不碰库，远在 5 秒超时之内。
    if ev.hook_event_name == "PreToolUse" && parse_provider() == "kimi" {
        if let Some(reason) = meowo_reporter::media_guard::kimi_read_media_denial(
            ev.tool_name.as_deref(),
            ev.tool_input.as_ref(),
            ev.cwd.as_deref(),
        ) {
            eprint!("{reason}");
            std::process::exit(2);
        }
        return Ok(());
    }
    // 解析不到 home 就没有库可写——连审批桥的 discovery 文件都躺在库旁边，整条链路无从
    // 谈起。直接 no-op 返回：main 最终以 0 退出，绝不阻塞 agent。
    let Some(path) = db_path() else {
        return Ok(());
    };
    // agent 提供方：kimi 的 hook 命令带 `--provider kimi`；Claude 不带 → 默认 claude。
    let provider = parse_provider();
    let canonical_event = meowo_agent::by_id(&provider).map_or(ev.hook_event_name.as_str(), |p| {
        p.canonical_event(&ev.hook_event_name)
    });
    // 对话界面宿主拉起的进程（带 MEOWO_CHAT_HOST）由宿主经协议问权限、出提问卡：hook 这边再拦一次
    // 会多出一张卡，或者抢在宿主前面把提问答掉。只留状态上报。
    let hook_decides = meowo_agent::by_id(&provider).is_some_and(|p| p.permission_hook_decides())
        && std::env::var_os(meowo_agent::acp::CHAT_HOST_ENV).is_none();
    // 会挂起等 GUI 作答的两类事件（审批、提问代答）声明了几分钟的时限，不能按普通事件掐断。
    let waits_for_user = hook_decides
        && (canonical_event == "PermissionRequest"
            || (canonical_event == "PreToolUse"
                && ev.tool_name.as_deref() == Some("AskUserQuestion")));
    if !waits_for_user {
        timing::arm_watchdog(timing::budget(), started, ev.hook_event_name.clone(), provider.clone());
    }
    let result = handle(&ev, &buf, &path, &provider, canonical_event, hook_decides);
    // Lead 没装到这个 agent 时，这是任务唯一的认领来源（见 lead_provider::claim_from_status_hook）。
    if canonical_event == "PostToolUse" {
        if let (Some(raw), Some(dir)) = (lead_raw.as_deref(), path.parent()) {
            meowo_reporter::lead_provider::claim_from_status_hook(&provider, raw, &dir.join("lead-sessions.json"));
        }
    }
    let elapsed = started.elapsed();
    if !waits_for_user && elapsed > timing::SLOW {
        timing::log_slow(&ev.hook_event_name, &provider, elapsed, timing::phase(), false);
    }
    result
}

/// 落库并按需走 GUI 审批桥。从 run 拆出来，是为了在它前后统一计时（见 timing）。
fn handle(
    ev: &HookEvent,
    payload: &str,
    path: &std::path::Path,
    provider: &str,
    canonical_event: &str,
    hook_decides: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    use meowo_reporter::hook_http;
    let provider = provider.to_string();
    // 会话本体 pid 只有这里（hook 子进程沿父链）找得到。建会话（SessionStart）和每个用户回合
    // （UserPromptSubmit）要记它，SessionStart 的认领也要带它；其余事件不花这次进程树遍历。
    // 其余事件偶尔懒建会话时 HTTP 路径不带 pid，下一个用户回合补上。
    let owner_pid = matches!(canonical_event, "SessionStart" | "UserPromptSubmit")
        .then(|| meowo_reporter::proc::owner_pid(&provider))
        .flatten();
    timing::set_phase(timing::Phase::Dispatch);
    // 先交给 App 处理（hook_http.rs）；App 不在才本地落库。
    let request = hook_http::HookRequest {
        provider: provider.clone(),
        payload: payload.to_string(),
        resume_token: meowo_reporter::resume::token_for(&ev.session_id),
        db: path.to_string_lossy().into_owned(),
        profile: std::env::var("MEOWO_PROFILE")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        owner_pid,
    };
    let mut store: Option<Store> = None;
    // Codex 的 hook 可能继承 workspace 沙箱：能读 ~/.meowo/board.db，却不能写。审批桥不能被
    // 这次遥测写入失败短路，否则 PermissionRequest 永远只会落回终端。先记下错误，完成所有
    // 不依赖写库的 broker 工作后再返回；main 最终仍按契约吞错并以 0 退出。
    let (dispatch_error, remote_sid): (Option<String>, Option<Option<i64>>) =
        match hook_http::post(&request, path) {
            hook_http::Outcome::Handled(reply) => {
                if let Some(title) = &reply.tab_title {
                    meowo_reporter::tabtitle::set_tab_title(title);
                }
                (reply.error, Some(reply.session_id))
            }
            // 请求发出却没等到回包：App 可能已经落库，不再重复处理。
            hook_http::Outcome::Lost => (None, None),
            hook_http::Outcome::Unreachable => {
                timing::set_phase(timing::Phase::OpenDb);
                let opened = Store::open(path)?;
                timing::set_phase(timing::Phase::Dispatch);
                let err = dispatch(&opened, ev, now_ms(), &provider).err().map(|e| e.to_string());
                store = Some(opened);
                (err, None)
            }
        };
    timing::set_phase(timing::Phase::Broker);
    // 认领、审批要会话 id：App 回包里有就用，没有再读库。
    let mut session_id = || -> Result<Option<i64>, Box<dyn std::error::Error>> {
        if let Some(sid) = remote_sid {
            return Ok(sid);
        }
        if store.is_none() {
            store = Some(Store::open(path)?);
        }
        Ok(store.as_ref().and_then(|s| s.find_session_id_pub(&ev.session_id).ok().flatten()))
    };
    if canonical_event == "SessionStart" {
        if let Some(session_id) = session_id()? {
            // claim 带上会话本体 pid：broker 靠它区分「/clear 原地换代」与「会话内 Bash
            // 起的嵌套 agent 继承 PTY 环境变量后误认领」（见 app 侧 pty.rs 的换代守卫）。
            attach::notify_claim(session_id, owner_pid);
        }
    }
    // GUI 审批桥只对「PermissionRequest hook 会阻塞等待并采纳决策输出」的 provider 生效
    // （见 AgentPlugin::permission_hook_decides）。kimi 的该事件是 observation-only 且 5s
    // 超时：若也弹 GUI 审批卡，卡片控制不了真实审批，点「允许」还会错误清掉
    // pending_review——真实提示仍留在终端里等人。这类 provider 的待批状态仍由 dispatch
    // 落库（卡片显示「去终端处理」），只是不接管决策。
    if canonical_event == "PermissionRequest" && hook_decides {
        if let Some(session_id) = session_id()? {
            if let Some(decision) = attach::request_approval(
                session_id,
                &provider,
                ev.tool_name.as_deref().unwrap_or("Tool"),
                ev.tool_input.as_ref(),
                &ev.permission_suggestions,
                false,
            ) {
                let (output, _) = approval_outcome(decision);
                if let Some(output) = output {
                    println!("{output}");
                }
                // 会话级清理由 app 在 broker 锁内按其他请求是否仍存在决定。reporter 不知道
                // 并存请求，若在这里清，会把另一请求误判成「已在别处结算」（做空 R1）。

            }
        }
    }
    // AskUserQuestion 代答桥：PreToolUse 是唯一能在表单渲染前拦下提问的闸门
    // （PermissionRequest 层的 allow+updatedInput / deny 都拦不住表单，2.1.234 实测）。
    // broker 挂起等 GUI 作答；答案以 Answer 回来 → 输出 permissionDecision allow +
    // updatedInput.answers（CC 视为交互已满足，工具正常返回答案）。Allow/Pass 都不输出
    // → 工具继续、表单照常出现（Allow 正是旧 broker 自动放行段的回包，跨版本兼容在此
    // 闭合）。ExitPlanMode 的 PreToolUse 不进此分支。
    if canonical_event == "PreToolUse"
        && ev.tool_name.as_deref() == Some("AskUserQuestion")
        && hook_decides
    {
        if let Some(session_id) = session_id()? {
            if let Some(decision) = attach::request_approval(
                session_id,
                &provider,
                "AskUserQuestion",
                ev.tool_input.as_ref(),
                &[],
                true,
            ) {
                let (output, _) = pretooluse_outcome(decision, ev.tool_input.as_ref());
                if let Some(output) = output {
                    println!("{output}");
                }
                // 与普通审批同理：由 app 按 broker 实时所有权清理，不在此处抹掉并存请求。

            }
        }
    }
    if let Some(error) = dispatch_error {
        return Err(error.into());
    }
    Ok(())
}

/// 从命令行解析 `--provider <name>` / `--provider=<name>` 的**原始字符串**，缺省默认 agent。
///
/// 刻意**不**归一到已注册的 `AgentId`：该参数由我们自己写进各 agent 的 hooks 命令行，但**跨版本**
/// 时更新版 meowo 可能写入本版本尚不认识的 id（已退役的 `gemini` 留下的旧接线也是这种）。若在此回退成 `DEFAULT_ID`，dispatch
/// 就会把这个未知会话落库成默认 agent（甚至因默认不写库而落成 NULL）——等于把未知 provider 冒名成
/// claude，正是 `meowo_agent::resolve` 契约要杜绝的。
///
/// 故原样返回：dispatch 把它原样写进 `sessions.provider`（未知值也保留），仅在需要能力时才对
/// **已注册**插件做 `by_id` 查询，查不到就整段降级。缺省（claude 不带 `--provider`）返回默认 id。
fn parse_provider() -> String {
    let args: Vec<String> = std::env::args().collect();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--provider" {
            if let Some(v) = it.next() {
                return v.clone();
            }
        } else if let Some(v) = a.strip_prefix("--provider=") {
            return v.to_string();
        }
    }
    meowo_agent::DEFAULT_ID.as_str().to_string()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// GUI 审批决策 → （打给 agent 的 hook 输出，审批是否已尘埃落定）。
///
/// 第二个分量只表达决策是否尘埃落定：Allow/Deny 都是「有人做了决定」，提示不再悬着；
/// **Pass 不算**——GUI 消费者消失时交还 agent 原终端（不输出 hook 决策即可恢复原生提示），
/// 用户还没批，标记必须留着，否则卡片会在提示仍悬着时谎报「运行中」。
fn approval_outcome(
    decision: meowo_protocol::broker::ApprovalDecision,
) -> (Option<serde_json::Value>, bool) {
    use meowo_protocol::broker::ApprovalDecision as Decision;
    match decision {
        Decision::Allow => (
            Some(serde_json::json!({
                "hookSpecificOutput": {
                    "hookEventName": "PermissionRequest",
                    "decision": { "behavior": "allow" }
                }
            })),
            true,
        ),
        Decision::AllowWithPermissions(updated) => (
            Some(serde_json::json!({
                "hookSpecificOutput": {
                    "hookEventName": "PermissionRequest",
                    "decision": {
                        "behavior": "allow",
                        "updatedPermissions": updated,
                    }
                }
            })),
            true,
        ),
        // 拒绝（含带理由的拒绝）：回给模型的文本写明下一步，见 DENIED_FOR_MODEL。比丢弃决策（放行被拒的工具）安全。
        Decision::Deny | Decision::DenyWith(_) => (
            Some(serde_json::json!({
                "hookSpecificOutput": {
                    "hookEventName": "PermissionRequest",
                    "decision": {
                        "behavior": "deny",
                        "message": decision.message_for_model().unwrap_or_default(),
                    }
                }
            })),
            true,
        ),
        // 审批桥不会收到代答（协议上可能），无从映射成权限决策 → 不输出，回落终端。
        Decision::Pass | Decision::Answer(_) => (None, false),
    }
}

/// AskUserQuestion 代答桥的决策 → （PreToolUse hook 输出，提问是否已了结）。
///
/// 与 `approval_outcome` 的关键差异：这里**只有 GUI 已代答才产生输出**。
/// Allow/Pass 都静默——工具继续执行、TUI 表单照常出现，提问仍悬着等人（Allow 是旧
/// broker 自动放行段的回包，Pass 是挂起超时/无消费者的降级）；**裸 allow 绝不能发**
/// （会跳过后续权限流程）。代答的 allow 必带 `updatedInput.answers`：CC 对
/// requiresUserInteraction 的工具只认「hook 带了 updatedInput」为交互已满足
/// （2.1.270 源码：`Hook satisfied user interaction … via updatedInput`），工具正常
/// 执行并把 answers 作为结果返回，deny 规则仍能覆盖。
///
/// 答案不走 deny reason：error 回执里自称「用户已回答、请勿重试」的指令文本在模型
/// 看来就是提示注入，会被拒采并反问用户（实拍）。DenyWith 仅为兼容旧版 app 保留。
fn pretooluse_outcome(
    decision: meowo_protocol::broker::ApprovalDecision,
    tool_input: Option<&serde_json::Value>,
) -> (Option<serde_json::Value>, bool) {
    use meowo_protocol::broker::ApprovalDecision as Decision;
    match decision {
        Decision::Answer(answers) => {
            // 原参数拿不到（非对象）就无法拼 updatedInput——静默回落表单，不丢作答机会。
            let Some(mut input) = tool_input.and_then(|v| v.as_object()).cloned() else {
                return (None, false);
            };
            input.insert("answers".into(), serde_json::Value::Object(answers));
            (
                Some(serde_json::json!({
                    "hookSpecificOutput": {
                        "hookEventName": "PreToolUse",
                        "permissionDecision": "allow",
                        "updatedInput": input,
                    }
                })),
                true,
            )
        }
        Decision::DenyWith(reason) => (
            Some(serde_json::json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": reason,
                }
            })),
            true,
        ),
        Decision::Allow | Decision::AllowWithPermissions(_) | Decision::Deny | Decision::Pass => {
            (None, false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{approval_outcome, pretooluse_outcome};
    use meowo_protocol::broker::ApprovalDecision;

    /// 卸载器确实在删文件之前调了这个子命令，且升级（/UPDATE 重装）时不调：升级后 Meowo 启动会
    /// 重新登记，中间撤掉只会让正在用的 CLI 白丢一次配置。名字两边对齐。
    #[test]
    fn uninstaller_calls_cleanup_subcommand_except_on_update() {
        let nsh = include_str!("../../../nsis-hooks.nsh");
        let start = nsh.find("!macro NSIS_HOOK_PREUNINSTALL").expect("卸载器缺 PREUNINSTALL 钩子");
        let body = &nsh[start..start + nsh[start..].find("!macroend").unwrap()];
        assert!(body.contains(&format!("meowo-reporter.exe\" {}", super::UNINSTALL_CLEANUP)), "{body}");
        assert!(body.contains("$UpdateMode <> 1"), "{body}");
    }

    /// Allow/Deny = 决策落地：输出 hook 决策并报告 settled；实际清理由 app 按 broker 所有权执行。
    #[test]
    fn allow_and_deny_settle_the_review() {
        let (output, settled) = approval_outcome(ApprovalDecision::Allow);
        assert!(settled);
        assert_eq!(
            output.unwrap()["hookSpecificOutput"]["decision"]["behavior"],
            "allow"
        );

        let (output, settled) = approval_outcome(ApprovalDecision::Deny);
        assert!(settled);
        assert_eq!(
            output.unwrap()["hookSpecificOutput"]["decision"]["behavior"],
            "deny"
        );

        let suggestion = serde_json::json!({"type": "addRules"});
        let (output, settled) = approval_outcome(ApprovalDecision::AllowWithPermissions(vec![
            suggestion.clone(),
        ]));
        assert!(settled);
        let out = output.unwrap();
        assert_eq!(out["hookSpecificOutput"]["decision"]["behavior"], "allow");
        assert_eq!(
            out["hookSpecificOutput"]["decision"]["updatedPermissions"][0],
            suggestion
        );
    }

    /// Pass = 交还原终端：不输出决策（恢复原生提示），settled=false——用户还没批。
    #[test]
    fn pass_returns_to_terminal_and_keeps_the_review_pending() {
        let (output, settled) = approval_outcome(ApprovalDecision::Pass);
        assert!(output.is_none());
        assert!(!settled);
    }

    /// 代答桥只有 GUI 作答产生 PreToolUse 输出：Answer → allow + 原参数并入 answers
    /// （CC 视为交互已满足，工具正常返回答案）。Allow（旧 broker 自动放行回包）/Pass
    /// （超时降级）/裸 Deny 一律静默——工具继续、表单照常、提问仍悬着。绝不输出裸 allow。
    #[test]
    fn pretooluse_only_answers_settle_the_question() {
        let input = serde_json::json!({
            "questions": [{ "question": "晚饭吃什么？", "options": [{ "label": "火锅" }] }]
        });
        let mut answers = serde_json::Map::new();
        answers.insert("晚饭吃什么？".into(), "火锅".into());
        let (output, settled) =
            pretooluse_outcome(ApprovalDecision::Answer(answers.clone()), Some(&input));
        assert!(settled);
        let out = output.unwrap();
        let hook = &out["hookSpecificOutput"];
        assert_eq!(hook["hookEventName"], "PreToolUse");
        assert_eq!(hook["permissionDecision"], "allow");
        assert_eq!(hook["updatedInput"]["questions"], input["questions"]);
        assert_eq!(hook["updatedInput"]["answers"]["晚饭吃什么？"], "火锅");
        assert!(hook.get("permissionDecisionReason").is_none());

        // 拿不到原参数就拼不出 updatedInput：静默回落表单，绝不发裸 allow。
        let (output, settled) = pretooluse_outcome(ApprovalDecision::Answer(answers), None);
        assert!(output.is_none());
        assert!(!settled);

        // 旧版 app 仍会送 DenyWith：兼容输出 deny + reason。
        let (output, settled) =
            pretooluse_outcome(ApprovalDecision::DenyWith("旧答案".into()), Some(&input));
        assert!(settled);
        assert_eq!(
            output.unwrap()["hookSpecificOutput"]["permissionDecision"],
            "deny"
        );

        for decision in [
            ApprovalDecision::Allow,
            ApprovalDecision::AllowWithPermissions(vec![]),
            ApprovalDecision::Deny,
            ApprovalDecision::Pass,
        ] {
            let (output, settled) = pretooluse_outcome(decision, Some(&input));
            assert!(output.is_none());
            assert!(!settled);
        }
    }

    /// 审批桥收到 DenyWith（不该发生但协议允许）按普通拒绝处理并透传文本，
    /// 不得静默丢弃决策放行被拒的工具。
    #[test]
    fn approval_outcome_passes_deny_with_message_through() {
        let (output, settled) = approval_outcome(ApprovalDecision::DenyWith("原因".into()));
        assert!(settled);
        let out = output.unwrap();
        assert_eq!(out["hookSpecificOutput"]["decision"]["behavior"], "deny");
        let message = out["hookSpecificOutput"]["decision"]["message"].as_str().unwrap();
        assert!(message.contains("原因") && message.contains("instead of retrying"), "{message}");
    }

    /// 普通拒绝回给模型的文本写明下一步：别重试、别换工具绕过去（只写「被拒了」模型常原样重试）。
    #[test]
    fn approval_outcome_deny_tells_model_not_to_retry() {
        let (output, settled) = approval_outcome(ApprovalDecision::Deny);
        assert!(settled);
        let message = output.unwrap()["hookSpecificOutput"]["decision"]["message"].as_str().unwrap().to_string();
        assert!(message.contains("Do not retry"), "{message}");
    }
}
