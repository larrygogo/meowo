//! 手机与桌面的 Lead 答复共用同一入口：先把答复写进任务文件，再按归属会话的插件声明交给原生续跑
//! 机制（lead_native）。只有任务文件的 consumed 才算业务接手，送达回执不能代签。

use meowo_protocol::ipc::{LeadDeliveryDto, LeadGateAnswerDto};
use std::io::Read;
use std::path::{Path, PathBuf};

pub(crate) fn owner(task: &Path) -> Result<String, String> {
    let mut raw = String::new();
    std::fs::File::open(task.join(".owner"))
        .map_err(|_| "lead/owner_missing")?
        .take(257)
        .read_to_string(&mut raw)
        .map_err(|_| "lead/owner_invalid")?;
    let value = raw.trim_start_matches('\u{feff}').trim();
    if value.is_empty() || raw.len() > 256 || !crate::session_command::is_safe_id(value) {
        return Err("lead/owner_invalid".into());
    }
    Ok(value.to_owned())
}

/// 对话进程登记早于界面标记落盘，退出后则只剩标记。与终端接管时清除的标记用同一来源。
pub(crate) fn chat_owner(store: &meowo_store::Store, id: i64) -> bool {
    crate::acp::owns_session(id)
        || store
            .session_launch_args(id)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
            .is_some_and(|args| args[crate::terminal::CHAT_SESSION_MARKER] == "chat")
}

fn task_for(cwd: &str, gate_id: &str) -> Result<PathBuf, String> {
    let task = meowo_reporter::lead::task_of_gate_checked(cwd, gate_id)?;
    dunce::canonicalize(task).map_err(|_| "lead/gate_missing".into())
}

/// true 表示答复已交给归属会话的原生续跑机制（已送出 / 等待器接手 / 会话不在、已保存待打开后送达）；
/// false 表示这家没有续跑机制（claude 走自己的 asyncRewake，其余面板提示手动继续）。
#[cfg(test)]
pub(crate) fn answer_and_deliver(
    db: &Path,
    cwd: &str,
    gate_id: &str,
    answer: &LeadGateAnswerDto,
    app: Option<tauri::AppHandle>,
) -> Result<bool, String> {
    let task = task_for(cwd, gate_id)?;
    let version = meowo_reporter::lead::read_gate(&task).and_then(|gate| gate.version);
    answer_and_deliver_checked(db, cwd, gate_id, answer, app, version.as_deref())
}

pub(crate) fn answer_and_deliver_checked(
    db: &Path,
    cwd: &str,
    gate_id: &str,
    answer: &LeadGateAnswerDto,
    app: Option<tauri::AppHandle>,
    version: Option<&str>,
) -> Result<bool, String> {
    let task = task_for(cwd, gate_id)?;
    if let Err(reason) = meowo_reporter::lead::answer_gate_checked(&task, gate_id, answer, version) {
        // 手机超时重试可能晚于模型的业务接手；仅原关卡同一答案可幂等成功，不重启旧终端。
        let consumed_same = reason == "lead/gate_closed" && meowo_reporter::lead::read_gate(&task).is_some_and(|gate| {
            gate.id == gate_id && gate.status == "consumed" && gate.answer.as_ref() == Some(answer)
        });
        if consumed_same && deliver(db, &task, app, false)? {
            return Ok(true);
        }
        return Err(reason);
    }
    deliver(db, &task, app, false)
}

pub(crate) fn retry(
    db: &Path,
    cwd: &str,
    gate_id: &str,
    app: Option<tauri::AppHandle>,
) -> Result<(), String> {
    let task = task_for(cwd, gate_id)?;
    if !deliver(db, &task, app, true)? {
        return Err("lead/owner_not_managed".into());
    }
    Ok(())
}

fn deliver(
    db: &Path,
    task: &Path,
    app: Option<tauri::AppHandle>,
    force: bool,
) -> Result<bool, String> {
    let store = crate::open_store(db)?;
    if !task.join(".owner").exists() {
        return Ok(false);
    }
    let native = owner(task)?;
    let Some(id) = store
        .find_session_id_pub(&native)
        .map_err(|e| e.to_string())?
    else {
        // 归属会话不在库里：认不出它是哪家、哪个进程，不猜着投（面板见 owner_unknown_status）。
        return Ok(false);
    };
    // 原生 TUI 会话：按插件声明的机制自动续跑（lead_native）；做不到的返回 false，面板提示手动继续。
    let gate = meowo_reporter::lead::read_gate(task).ok_or("lead/gate_missing")?;
    if gate.status != "answered" {
        return Ok(gate.status == "consumed");
    }
    let provider = store.session_provider(id).map_err(|e| e.to_string())?;
    // 对话宿主没有挂到原生终端的服务上，不向旧终端投递。保留进程内等待器的巡检，
    // 它不会向会话推送，只撤销已退出 CLI 的失效回执，让 hook 有机会重新交付。
    if chat_owner(&store, id) {
        use meowo_agent::lead_install::NativeContinue;
        let waiter = matches!(crate::lead_native::mechanism(&provider), Some(NativeContinue::InSessionWaiter { .. }));
        if force || !waiter {
            return Ok(false);
        }
    }
    let cwd = store.session_cwd(id).map_err(|e| e.to_string())?;
    let message = meowo_reporter::lead::answer_message(task, &gate);
    let target = crate::lead_native::NativeTarget {
        db,
        session_id: id,
        provider: &provider,
        native_session: &native,
        cwd: cwd.as_deref(),
        task,
        gate_id: &gate.id,
        message: &message,
        force,
    };
    if force {
        crate::lead_native::reset_failed(&target);
    }
    match crate::lead_native::deliver(&target, app.as_ref())? {
        crate::lead_native::NativeOutcome::Unsupported => Ok(false),
        _ => Ok(true),
    }
}

pub(crate) fn delivery_status(db: &Path, cwd: &str, gate_id: &str) -> Option<LeadDeliveryDto> {
    let task = task_for(cwd, gate_id).ok()?;
    let store = crate::open_store(db).ok()?;
    let Ok(native) = owner(&task) else {
        return owner_unknown_status(&task, gate_id, cwd);
    };
    let Some(id) = store.find_session_id_pub(&native).ok()? else {
        return owner_unknown_status(&task, gate_id, cwd);
    };
    meowo_reporter::lead::read_gate(&task)
        .filter(|gate| gate.id == gate_id && gate.status == "answered")?;
    let provider = store.session_provider(id).ok()?;
    let chat = chat_owner(&store, id);
    if !chat && crate::lead::auto_resume_on_answer(&provider) {
        return None;
    }
    let session_cwd = store.session_cwd(id).ok().flatten().unwrap_or_else(|| cwd.to_owned());
    let manual = if chat && !crate::acp::owns_session(id) {
        "native_offline"
    } else {
        "native_manual"
    };
    if let Some(mut dto) = crate::lead_native::delivery_status(
        db, &provider, id, session_cwd.clone(), &task, gate_id, &native,
    ) {
        // 从终端转到对话时保留真实回执和不确定状态，但不能再承诺重开对话会触发终端投递。
        if chat {
            dto.can_retry = false;
            if matches!(
                dto.state.as_str(),
                "saved" | "waiting" | "native_on_open" | "native_offline" | "native_manual"
            ) {
                dto.state = manual.into();
            }
        }
        return Some(dto);
    }
    Some(LeadDeliveryDto {
        session_id: id,
        cwd: session_cwd,
        delivery_id: String::new(),
        can_retry: false,
        state: manual.into(),
        reason: None,
    })
}

/// `.owner` 记的会话在库里找不到时的面板状态（做空 N4：原先返回 None，手机上答完什么提示都没有）。
///
/// 什么时候会这样（2026-11-13 核实）：
/// - kimi / antigravity：认领走 hook，reporter 对带 agent_id / agentId≠main 的子代理载荷一律不处理
///   （lead_provider::normalize），子代理当不了 owner；owner 不在库只会是会话本身没被 Meowo 记录
///   （Meowo 的 hook 没装到那个账号、库被清过）。
/// - opencode：认领看 `tool.execute.after` 的 sessionID，子代理（task 工具派出的子会话）改 .lead 时
///   owner 就是子会话；通用上报插件对 `session.created` 不过滤 parentID，子会话一般也在库里，
///   这时照常投递、由 opencode_http 沿 parentID 改投主会话。
/// - codex：子代理 thread 的 hook 会认领（normalize 不认 codex 的子代理字段）；子代理 thread 是否
///   单独入库没有取证，在库就由 codex_app_server 沿 parentThreadId 改投主线程。
///
/// 库里没有就不知道是哪家、哪个进程，宿主不猜着投；如实告诉用户回到主会话说一句话（hook 会带上答复）。
fn owner_unknown_status(task: &Path, gate_id: &str, cwd: &str) -> Option<LeadDeliveryDto> {
    let gate = meowo_reporter::lead::read_gate(task).filter(|gate| gate.id == gate_id)?;
    (gate.status == "answered").then(|| LeadDeliveryDto {
        session_id: 0,
        cwd: cwd.to_owned(),
        delivery_id: String::new(),
        can_retry: false,
        state: "native_owner_unknown".into(),
        reason: None,
    })
}

/// 复用既有关卡巡检，不为普通会话另开任务目录轮询。已存在的稳定投递ID不会再次入队。
pub(crate) fn reconcile_task(db: &Path, task: &Path, app: Option<tauri::AppHandle>) {
    if let Err(error) = meowo_reporter::lead::recover_review(task) {
        eprintln!("Lead 签署恢复未完成: {error}");
        return;
    }
    let _ = deliver(db, task, app, false);
}

/// 巡检里用的投递：挪到独立线程，不拖住巡检循环（做空 R10）。Codex 一次投递最坏要等握手宽限 + 稳定期
/// 再加若干次 15 秒 RPC，服务卡住时同步调用会让所有会话的「待处理」标记与推送都停摆。
///
/// 同一个任务同时只有一个巡检投递在跑：上一轮还没回来就跳过这一轮，不让卡住的服务每 10 秒堆一个线程。
/// 投递本身的互斥与 sending 占位不变——仍由各机制按投递键加锁（codex 的 key_lock + 跨进程 Claim、
/// opencode 的 LOCK），手机作答与巡检并发时照旧只送一次，面板照旧看得到「正在送达」。
pub(crate) fn reconcile_task_detached(db: PathBuf, task: PathBuf, app: Option<tauri::AppHandle>) {
    spawn_reconcile(task.clone(), move || reconcile_task(&db, &task, app));
}

static RECONCILING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<PathBuf>>> =
    std::sync::LazyLock::new(Default::default);

/// 返回是否真的起了线程（同任务上一轮还在跑时为 false）。
fn spawn_reconcile(task: PathBuf, work: impl FnOnce() + Send + 'static) -> bool {
    if !RECONCILING
        .lock()
        .is_ok_and(|mut running| running.insert(task.clone()))
    {
        return false;
    }
    // 线程结束（含 panic）时一定撤掉标记，否则这个任务以后再也不会被巡检投递。
    struct Done(PathBuf);
    impl Drop for Done {
        fn drop(&mut self) {
            if let Ok(mut running) = RECONCILING.lock() {
                running.remove(&self.0);
            }
        }
    }
    let done = Done(task);
    let spawned = std::thread::Builder::new()
        .name("lead-deliver".into())
        .spawn(move || {
            let _done = done;
            work();
        });
    spawned.is_ok()
}

#[cfg(test)]
mod reconcile_tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    /// 做空 R10：巡检投递不在巡检线程里跑；同一任务上一轮没回来就不再起新线程，回来后恢复。
    #[test]
    fn patrol_delivery_runs_off_thread_and_never_piles_up() {
        let task = std::env::temp_dir().join(format!(
            "meowo-reconcile-{}",
            crate::remote::generate_token().unwrap()
        ));
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let (started_tx, started_rx) = mpsc::channel::<std::thread::ThreadId>();
        let (done_tx, done_rx) = mpsc::channel::<()>();
        assert!(spawn_reconcile(task.clone(), move || {
            started_tx.send(std::thread::current().id()).unwrap();
            // 模拟卡住的服务：直到测试放行才返回。
            release_rx.recv().unwrap();
            done_tx.send(()).unwrap();
        }));
        let worker = started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_ne!(worker, std::thread::current().id(), "不在调用方（巡检）线程里跑");
        // 调用方没有被拖住：上面已经返回；同任务再巡检直接跳过。
        assert!(!spawn_reconcile(task.clone(), || panic!("上一轮还在跑，不该再起")));
        // 别的任务不受影响。
        let other = task.with_extension("other");
        let (other_tx, other_rx) = mpsc::channel::<()>();
        assert!(spawn_reconcile(other, move || other_tx.send(()).unwrap()));
        other_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        release_tx.send(()).unwrap();
        done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // 标记在线程收尾时撤掉：稍等即可再次巡检。
        let mut again = false;
        for _ in 0..100 {
            if spawn_reconcile(task.clone(), || {}) {
                again = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(again);
    }

    /// 卡住的那一轮 panic 了也要撤标记，不然这个任务再也不会被巡检投递。
    #[test]
    fn panicking_delivery_releases_the_task() {
        let task = std::env::temp_dir().join(format!(
            "meowo-reconcile-panic-{}",
            crate::remote::generate_token().unwrap()
        ));
        assert!(spawn_reconcile(task.clone(), || panic!("投递崩了")));
        let mut again = false;
        for _ in 0..100 {
            if spawn_reconcile(task.clone(), || {}) {
                again = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(again);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Fixture {
        root: PathBuf,
        task: PathBuf,
        db: PathBuf,
    }
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "meowo-lead-delivery-{}",
                crate::remote::generate_token().unwrap()
            ));
            let task = root.join(".lead/probe");
            std::fs::create_dir_all(&task).unwrap();
            let db = root.join("board.db");
            let store = crate::open_store(&db).unwrap();
            // 未注册的测试 provider：没有续跑机制，保证绝不拉起真实 CLI。
            let project = store
                .upsert_project_by_root(&root.to_string_lossy(), "fixture", 1)
                .unwrap();
            let (id, _) = store.start_session(project, "native-root", 1).unwrap();
            store.set_session_provider(id, "fixture").unwrap();
            std::fs::write(task.join(".owner"), "native-root").unwrap();
            std::fs::write(task.join("gate.json"), json!({"id":"Q-probe","type":"Q","title":"probe","status":"pending","options":[{"id":"go","label":"Continue"}]}).to_string()).unwrap();
            Self { root, task, db }
        }
        fn answer(&self) -> Result<bool, String> {
            answer_and_deliver(
                &self.db,
                &self.root.to_string_lossy(),
                "Q-probe",
                &LeadGateAnswerDto {
                    choice: "go".into(),
                    note: "Continue safely".into(), ..Default::default()
                },
                None,
            )
        }
        fn store(&self) -> meowo_store::Store {
            crate::open_store(&self.db).unwrap()
        }
        fn mark_chat(&self, provider: &str) {
            let store = self.store();
            let id = store.find_session_id_pub("native-root").unwrap().unwrap();
            store.set_session_provider(id, provider).unwrap();
            let args = json!({ (crate::terminal::CHAT_SESSION_MARKER): "chat" });
            store.set_session_launch_args(id, &args.to_string()).unwrap();
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    /// 没有续跑机制的归属会话：答复照样落盘（幂等，手机重复提交不报错），只是不自动送达。
    #[test]
    fn answer_without_native_mechanism_is_saved_and_idempotent() {
        let f = Fixture::new();
        assert_eq!(f.answer(), Ok(false));
        assert_eq!(f.answer(), Ok(false));
        let gate = meowo_reporter::lead::read_gate(&f.task).unwrap();
        assert_eq!(gate.status, "answered");
        assert_eq!(gate.answer.unwrap().note, "Continue safely");
        assert_eq!(
            retry(&f.db, &f.root.to_string_lossy(), "Q-probe", None),
            Err("lead/owner_not_managed".into())
        );
    }

    #[test]
    fn unclaimed_answer_is_saved_but_never_promises_delivery() {
        let f = Fixture::new();
        std::fs::remove_file(f.task.join(".owner")).unwrap();
        let status = || delivery_status(&f.db, &f.root.to_string_lossy(), "Q-probe");
        assert!(status().is_none());
        assert_eq!(f.answer(), Ok(false));
        let dto = status().unwrap();
        assert_eq!((dto.state.as_str(), dto.can_retry, dto.session_id), ("native_owner_unknown", false, 0));
    }

    #[test]
    fn owner_without_a_lead_hook_still_gets_manual_instructions() {
        let f = Fixture::new();
        let store = f.store();
        let id = store.find_session_id_pub("native-root").unwrap().unwrap();
        for provider in ["grok", "qwen-code", "amp", "fixture"] {
            store.set_session_provider(id, provider).unwrap();
            assert_eq!(f.answer(), Ok(false));
            let dto = delivery_status(&f.db, &f.root.to_string_lossy(), "Q-probe").unwrap();
            assert_eq!((dto.state.as_str(), dto.can_retry, dto.session_id), ("native_manual", false, id), "{provider}");
        }
    }

    #[test]
    fn saved_chat_answers_do_not_promise_tui_delivery_when_reopened() {
        for provider in ["codex", "opencode", "claude"] {
            let f = Fixture::new();
            f.mark_chat(provider);
            assert_eq!(f.answer(), Ok(false), "{provider}");
            reconcile_task(&f.db, &f.task, None);
            assert_eq!(
                retry(&f.db, &f.root.to_string_lossy(), "Q-probe", None),
                Err("lead/owner_not_managed".into()),
                "{provider}"
            );
            let dto = delivery_status(&f.db, &f.root.to_string_lossy(), "Q-probe").unwrap();
            assert_eq!((dto.state.as_str(), dto.can_retry), ("native_offline", false), "{provider}");
            assert_eq!(meowo_reporter::lead::read_gate(&f.task).unwrap().status, "answered");
        }
    }

    #[test]
    fn active_chat_has_a_manual_next_step_even_before_the_ui_marker_is_saved() {
        use crate::acp::adapter::{self, Kind};
        let f = Fixture::new();
        // 全局适配器表与其他并行测试共用，不能拿临时库从 1 开始的自增 id 注册。
        let store = f.store();
        rusqlite::Connection::open(&f.db).unwrap()
            .execute("UPDATE sqlite_sequence SET seq = 861218789123 WHERE name = 'sessions'", []).unwrap();
        let project = store.upsert_project_by_root(&f.root.to_string_lossy(), "fixture", 1).unwrap();
        let (sid, _) = store.start_session(project, "active-owner", 2).unwrap();
        std::fs::write(f.task.join(".owner"), "active-owner").unwrap();
        for (provider, kind) in [
            ("codex", Kind::Codex),
            ("opencode", Kind::OpencodeHttp),
            ("kimi", Kind::KimiKap),
            ("antigravity", Kind::Acp),
        ] {
            store.set_session_provider(sid, provider).unwrap();
            f.answer().unwrap();
            adapter::bind(sid, kind);
            let dto = delivery_status(&f.db, &f.root.to_string_lossy(), "Q-probe");
            adapter::unbind(sid, kind);
            let dto = dto.unwrap();
            assert_eq!((dto.state.as_str(), dto.can_retry), ("native_manual", false), "{provider}");
        }
    }

    #[test]
    fn waiter_receipt_survives_switch_to_chat() {
        let f = Fixture::new();
        let store = f.store();
        let id = store.find_session_id_pub("native-root").unwrap().unwrap();
        store.set_session_provider(id, "kimi").unwrap();
        f.answer().unwrap();
        std::fs::write(f.task.join(".delivered"), "Q-probe").unwrap();
        f.mark_chat("kimi");
        let dto = delivery_status(&f.db, &f.root.to_string_lossy(), "Q-probe").unwrap();
        assert_eq!((dto.state.as_str(), dto.can_retry), ("consumed", false));
    }

    #[test]
    fn a_dead_waiter_receipt_is_still_revoked_after_switching_to_chat() {
        let f = Fixture::new();
        let store = f.store();
        let id = store.find_session_id_pub("native-root").unwrap().unwrap();
        store.set_session_provider(id, "kimi").unwrap();
        f.answer().unwrap();
        std::fs::write(f.task.join(".delivered"), "Q-probe").unwrap();
        let handed = json!({"gate": "Q-probe", "cli_pid": std::process::id(), "cli_started": 1});
        std::fs::write(f.task.join(".delivered-to.json"), handed.to_string()).unwrap();
        f.mark_chat("kimi");
        reconcile_task(&f.db, &f.task, None);
        assert!(!f.task.join(".delivered").exists());
        let dto = delivery_status(&f.db, &f.root.to_string_lossy(), "Q-probe").unwrap();
        assert_eq!((dto.state.as_str(), dto.can_retry), ("native_offline", false));
    }

    #[test]
    fn unrelated_legacy_open_gate_does_not_block_host_answer_path() {
        let f = Fixture::new();
        let stale = f.root.join(".lead/20261110-cloud-sale-stable");
        std::fs::create_dir_all(&stale).unwrap();
        let legacy = json!({"id":"D-20261112-handoff","type":"D","status":"open"}).to_string();
        std::fs::write(stale.join("gate.json"), &legacy).unwrap();

        assert_eq!(f.answer(), Ok(false));
        let gate = meowo_reporter::lead::read_gate(&f.task).unwrap();
        assert_eq!(gate.status, "answered");
        assert_eq!(gate.answer.unwrap().note, "Continue safely");
        assert_eq!(std::fs::read_to_string(stale.join("gate.json")).unwrap(), legacy);
    }

    #[test]
    fn late_duplicate_after_business_consumption_is_accepted_but_a_new_decision_is_not() {
        let f = Fixture::new();
        f.answer().unwrap();
        let mut gate: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(f.task.join("gate.json")).unwrap())
                .unwrap();
        gate["status"] = json!("consumed");
        std::fs::write(f.task.join("gate.json"), gate.to_string()).unwrap();
        assert_eq!(f.answer(), Ok(true));
        assert_eq!(
            answer_and_deliver(
                &f.db,
                &f.root.to_string_lossy(),
                "Q-probe",
                &LeadGateAnswerDto {
                    choice: "go".into(),
                    note: "Different decision".into(), ..Default::default()
                },
                None
            ),
            Err("lead/gate_closed".into())
        );
    }

    #[test]
    fn published_mobile_answer_projects_only_frozen_scope_and_consumes_without_draft_writes() {
        use meowo_reporter::lead::{publication, snapshot_for};
        let f = Fixture::new();
        let cwd = f.root.to_string_lossy().into_owned();
        std::fs::write(f.root.join(".lead/active"), "probe").unwrap();
        std::fs::write(f.task.join("progress.md"), "phase: implement").unwrap();
        let items = json!([{"id":"leader","check":"inspect delivery","passes":false,"by":"leader"}]);
        std::fs::write(f.task.join("acceptance.json"), items.to_string()).unwrap();
        publication::initialize(&f.task).unwrap();
        let checks = snapshot_for(&cwd, Some("native-root")).unwrap().checks;
        let draft = json!({"id":"C-mobile","type":"C","title":"review","status":"pending","review":{"revision":"isolated-build-1","checks":checks}}).to_string();
        std::fs::write(f.task.join("gate.json"), &draft).unwrap();
        let gate = publication::publish(&f.task, None).unwrap();
        let args: meowo_protocol::bridge::AnswerLeadGateArgs = serde_json::from_value(json!({
            "cwd":cwd,"gateId":gate.id,"choice":"accept","note":"checked frozen delivery","version":gate.version
        })).unwrap();
        let answer = LeadGateAnswerDto { choice: args.choice.clone(), note: args.note.clone(), ..Default::default() };
        let submit = |version: Option<&str>| answer_and_deliver_checked(&f.db, &args.cwd, &args.gate_id, &answer, None, version);
        assert_eq!(submit(Some("publication-0")), Err("lead/gate_changed".into()));
        assert_eq!(submit(args.version.as_deref()), Ok(false));
        assert_eq!(submit(args.version.as_deref()), Ok(false));
        let view = snapshot_for(&cwd, Some("native-root")).unwrap();
        assert!(view.checks[0].passes);
        assert_eq!(view.gate.unwrap().status, "answered");
        let changed = json!([items[0].clone(), {"id":"later","check":"not in signed review","passes":false,"by":"leader"}]);
        std::fs::write(f.task.join("acceptance.json"), changed.to_string()).unwrap();
        assert_eq!(submit(args.version.as_deref()), Ok(false));
        let view = snapshot_for(&cwd, Some("native-root")).unwrap();
        assert!(view.checks[0].passes);
        assert!(!view.checks[1].passes);
        publication::consume(&f.task, &args.gate_id, args.version.as_deref().unwrap()).unwrap();
        assert_eq!(submit(args.version.as_deref()), Ok(true));
        assert!(snapshot_for(&cwd, Some("native-root")).unwrap().gate.is_none());
        assert_eq!(std::fs::read_to_string(f.task.join("gate.json")).unwrap(), draft);
        assert_eq!(std::fs::read_to_string(f.task.join("acceptance.json")).unwrap(), changed.to_string());
    }

    #[test]
    fn unreadable_publication_cannot_redirect_answer_to_same_id_in_another_task() {
        use meowo_reporter::lead::publication;
        let f = Fixture::new();
        let second = f.root.join(".lead/other");
        std::fs::create_dir_all(&second).unwrap();
        std::fs::copy(f.task.join("gate.json"), second.join("gate.json")).unwrap();
        let first_gate = publication::publish(&f.task, None).unwrap();
        let second_gate = publication::publish(&second, None).unwrap();
        assert_eq!(first_gate.version, second_gate.version);
        std::fs::write(f.task.join(".gate-publications.json"), "broken").unwrap();
        let original = std::fs::read(second.join(".gate-publications.json")).unwrap();
        assert_eq!(answer_and_deliver_checked(
            &f.db, &f.root.to_string_lossy(), &first_gate.id,
            &LeadGateAnswerDto { choice: "go".into(), note: "held before corruption".into(), ..Default::default() },
            None, first_gate.version.as_deref(),
        ), Err("lead/publication_invalid".into()));
        assert_eq!(std::fs::read(second.join(".gate-publications.json")).unwrap(), original);
        assert_eq!(publication::read(&second).unwrap().unwrap().status, "pending");
    }

    #[test]
    fn withdrawn_or_reissued_task_cannot_redirect_old_request_to_another_task() {
        use meowo_reporter::lead::publication;
        for reissue in [false, true] {
            let f = Fixture::new();
            let first = publication::publish(&f.task, None).unwrap();
            let second = f.root.join(".lead/other");
            std::fs::create_dir_all(&second).unwrap();
            std::fs::copy(f.task.join("gate.json"), second.join("gate.json")).unwrap();
            publication::publish(&second, None).unwrap();
            if reissue {
                std::fs::write(f.task.join("gate.json"), json!({"id":"next","type":"A","title":"next","status":"pending"}).to_string()).unwrap();
                publication::publish(&f.task, first.version.as_deref()).unwrap();
            } else {
                publication::withdraw(&f.task, &first.id, first.version.as_deref().unwrap()).unwrap();
            }
            let before = std::fs::read(second.join(".gate-publications.json")).unwrap();
            assert_eq!(answer_and_deliver_checked(
                &f.db, &f.root.to_string_lossy(), &first.id,
                &LeadGateAnswerDto { choice: "go".into(), note: "old card".into(), ..Default::default() },
                None, first.version.as_deref(),
            ), Err("lead/gate_ambiguous".into()));
            assert_eq!(std::fs::read(second.join(".gate-publications.json")).unwrap(), before);
        }
    }

    #[test]
    fn duplicate_gate_ids_fail_before_writing_either_answer() {
        let f = Fixture::new();
        let second = f.root.join(".lead/other");
        std::fs::create_dir_all(&second).unwrap();
        std::fs::copy(f.task.join("gate.json"), second.join("gate.json")).unwrap();
        assert_eq!(f.answer(), Err("lead/gate_ambiguous".into()));
        assert_eq!(
            meowo_reporter::lead::read_gate(&f.task).unwrap().status,
            "pending"
        );
    }

    #[test]
    fn external_owner_answer_is_saved_but_never_auto_delivered_to_a_pty_session() {
        let f = Fixture::new();
        let store = f.store();
        let project = store
            .upsert_project_by_root(&f.root.to_string_lossy(), "external", 3)
            .unwrap();
        let (legacy, _) = store.start_session(project, "external-root", 4).unwrap();
        std::fs::write(f.task.join(".owner"), "external-root").unwrap();

        // 外部 TUI 没有可证明的协议投递语义；答复可安全落盘，但不能猜按键或偷偷接管它。
        assert_eq!(f.answer(), Ok(false));
        assert_eq!(
            meowo_reporter::lead::read_gate(&f.task).unwrap().status,
            "answered"
        );
        // claude 原生会话有自己的 wait hook 唤醒，面板不另挂投递条。
        assert!(delivery_status(&f.db, &f.root.to_string_lossy(), "Q-probe").is_none());
        // 其余 provider 的原生会话不会自行开新回合：如实告诉用户下一步，而不是什么都不显示（做空指出）。
        // codex 经宿主 app-server 投递，有真实送达记录：这里还没投（作答时会话不是 codex），显示「已保存」可重试。
        store.set_session_provider(legacy, "codex").unwrap();
        let status = delivery_status(&f.db, &f.root.to_string_lossy(), "Q-probe").unwrap();
        assert_eq!((status.state.as_str(), status.can_retry), ("saved", true));
        // opencode 经宿主 HTTP 服务投递，同样有真实送达记录（不再是「手动继续」）。
        store.set_session_provider(legacy, "opencode").unwrap();
        let status = delivery_status(&f.db, &f.root.to_string_lossy(), "Q-probe").unwrap();
        assert_ne!(status.state, "native_manual");
        for provider in ["kimi", "antigravity"] {
            store.set_session_provider(legacy, provider).unwrap();
            let status = delivery_status(&f.db, &f.root.to_string_lossy(), "Q-probe").unwrap();
            // TUI 不在：只保存，提示打开会话后说一句（leader 2026-11-13「不需要离线」）。
            assert_eq!(status.state, "native_offline", "{provider}");
            assert!(!status.can_retry, "{provider}");
            assert_eq!(status.session_id, legacy);
        }
        // OpenCode 经宿主 HTTP 投递，面板显示真实送达状态：尚未投递 = 已保存待送达，可重试。
        store.set_session_provider(legacy, "opencode").unwrap();
        let status = delivery_status(&f.db, &f.root.to_string_lossy(), "Q-probe").unwrap();
        assert_eq!(status.state, "saved");
        assert!(status.can_retry);
        store.set_session_provider(legacy, "kimi").unwrap();
        std::fs::write(f.task.join(".delivered"), "Q-probe").unwrap();
        assert_eq!(delivery_status(&f.db, &f.root.to_string_lossy(), "Q-probe").unwrap().state, "consumed");
        // 作答入口对已退出的 TUI 不起任何后台进程，任务目录里不留续写记录。
        assert_eq!(retry(&f.db, &f.root.to_string_lossy(), "Q-probe", None), Ok(()));
        assert_eq!(delivery_status(&f.db, &f.root.to_string_lossy(), "Q-probe").unwrap().state, "consumed");
        assert!(std::fs::read_dir(&f.task).unwrap().filter_map(Result::ok).all(|e| !e.file_name().to_string_lossy().starts_with(".native-offline")));

        // 做空 M6：CLI 版本低于续跑机制查证过的版本时不起等待器，面板如实给手动提示。
        std::fs::remove_file(f.task.join(".delivered")).unwrap();
        for (provider, old) in [("kimi", "2.5.3"), ("antigravity", "1.5.17")] {
            store.set_session_provider(legacy, provider).unwrap();
            crate::lead_native::test_version::set(Some(Some(old)));
            let status = delivery_status(&f.db, &f.root.to_string_lossy(), "Q-probe").unwrap();
            assert_eq!(status.state, "native_manual", "{provider} {old}");
            crate::lead_native::test_version::set(Some(None));
            let status = delivery_status(&f.db, &f.root.to_string_lossy(), "Q-probe").unwrap();
            assert_eq!(status.state, "native_manual", "{provider} 读不出版本");
            crate::lead_native::test_version::set(None);
        }
    }

    /// 做空 H3 / N4：`.owner` 指向库里没有的会话（子代理、未被记录的会话）时，答复只落盘、不标送达，
    /// 面板明确提示回到主会话说一句话，而不是什么都不显示。走生产入口 answer_and_deliver / reconcile。
    #[test]
    fn owner_missing_from_db_is_saved_and_reported_not_silent() {
        let f = Fixture::new();
        let store = f.store();
        let project = store
            .upsert_project_by_root(&f.root.to_string_lossy(), "external", 3)
            .unwrap();
        let (main, _) = store.start_session(project, "session_main", 4).unwrap();
        store.set_session_provider(main, "kimi").unwrap();
        // 子代理的会话 id 没有自己的 DB 会话。
        std::fs::write(f.task.join(".owner"), "session_main-subagent-1").unwrap();
        assert_eq!(f.answer(), Ok(false));
        reconcile_task(&f.db, &f.task, None);
        let status = delivery_status(&f.db, &f.root.to_string_lossy(), "Q-probe").unwrap();
        assert_eq!(
            (status.state.as_str(), status.can_retry),
            ("native_owner_unknown", false)
        );
        assert_eq!(status.cwd, f.root.to_string_lossy());
        let leftovers: Vec<_> = std::fs::read_dir(&f.task)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".native-offline") || name == ".delivered")
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }
}
