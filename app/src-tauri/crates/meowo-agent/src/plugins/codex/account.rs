//! Codex（OpenAI Codex CLI）账号 + 用量读取。不写 token。
//!
//! 账号：`~/.codex/auth.json` → 解析 tokens.id_token（OIDC JWT，仅解中段 payload，不验签）。
//! 用量照 Orca `codex-fetcher.ts` 的顺序，三处依次取，取到即止：
//! 1. 起 `codex app-server`，JSON-RPC `account/rateLimits/read`——CLI 自己续 token、自己读 keyring；
//! 2. `chatgpt.com/backend-api/wham/usage`，带 auth.json 里的 access token；
//! 3. 最近一份 rollout 里的 `token_count` 快照（离线兜底：只有跑过会话才有，且可能是旧的）。
//!
//! 只读 rollout 时，没开过 codex 会话就一直没有数字，开过也只是那时的快照（主人 2026-11-30 拿 Orca
//! 对照：Orca 有 Codex 一格，Meowo 没有）。

use serde_json::{json, Value};

use crate::account::{classify_usage_http_error, Account, AccountCap, ProviderUsage, UsageKind, UsageLane, USAGE_EXPIRED};
use crate::ports::{Body, HttpError, HttpRequest, Ports};
use crate::variant::Installation;

// ═══ 账号解析 ═══

/// 从 auth.json 根 Value 解析账号信息（纯函数，便于单测）。
/// auth_mode=="chatgpt"：解 id_token JWT claims；"apikey"：仅标注 login_label。
/// 解析失败一律 None，不冒泡 Err。
pub fn parse_codex_account(auth_json: &Value) -> Option<Account> {
    let auth_mode = auth_json
        .get("auth_mode")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    match auth_mode {
        "chatgpt" => {
            let id_token = auth_json
                .pointer("/tokens/id_token")
                .and_then(|v| v.as_str())?;
            let payload = crate::codec::decode_jwt_payload(id_token)?;

            // email：顶层 claim（空串过滤同 plan/org，避免 Some("") 流出）
            let email = payload
                .get("email")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());

            // plan：https://api.openai.com/auth 命名空间
            let plan = payload
                .pointer("/https:~1~1api.openai.com~1auth/chatgpt_plan_type")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());

            // org
            let organization = payload
                .pointer("/https:~1~1api.openai.com~1auth/organization_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());

            // 至少要有 email 或 plan，否则没有有用信息
            if email.is_none() && plan.is_none() {
                return None;
            }

            Some(Account {
                email,
                display_name: None,
                organization,
                plan,
                login_label: Some("chatgpt".to_string()),
                login_expired: false,
            })
        }
        "apikey" => Some(Account {
            email: None,
            display_name: None,
            organization: None,
            plan: None,
            login_label: Some("API Key".to_string()),
            login_expired: false,
        }),
        _ => None,
    }
}

/// 窗口长度（分钟）→ 泳道种类。codex 现实里只有两种窗口：300 分钟（5 小时滚动窗）与
/// 10080 分钟（7 天）。阈值取 6 小时：短于它的算 5 小时窗，长于它的算周窗。
fn window_kind(minutes: f64) -> UsageKind {
    if minutes <= 360.0 {
        UsageKind::FiveHour
    } else {
        UsageKind::Weekly
    }
}

/// 从 token_count 事件的 payload 解析 ProviderUsage（纯函数）。
///
/// 泳道种类按 **`window_minutes`（窗口长度）** 判定，**不按 `primary`/`secondary` 的位置**。
/// codex 已经改过一次格式：现在 `primary` 装的就是 7 天窗口（`window_minutes: 10080`）、
/// `secondary` 为 `null`。旧实现按位置硬贴标签（primary→5h、secondary→周），于是把周配额
/// 显示成「5 小时配额」，而重置时间又是一周后——两者自相矛盾，正是这个 bug 的现场。
/// 位置语义只在 `window_minutes` 缺失（更老的格式）时作为兜底。
///
/// resets_at 缺失时兼容旧字段 resets_in_seconds（若有则加到记录时间戳）。
pub fn parse_codex_usage(payload: &Value) -> ProviderUsage {
    // 记录时间戳（部分旧格式作为 resets_at 兜底）
    let record_ts = payload.get("timestamp").and_then(|v| v.as_i64());

    let rate_limits = match payload.get("rate_limits") {
        Some(v) => v,
        None => return ProviderUsage::default(),
    };

    let mut lanes: Vec<UsageLane> = Vec::new();

    // 解析一条泳道。`fallback` 仅用于老格式（无 window_minutes）。
    // 该键为 `null`（新格式的 secondary）时，`used_percent` 取不到 → 安全跳过。
    let parse_lane = |key: &str, fallback: UsageKind| -> Option<UsageLane> {
        let rl = rate_limits.get(key)?;
        let used_pct = rl.get("used_percent").and_then(|v| v.as_f64())?;
        let kind = rl
            .get("window_minutes")
            .and_then(|v| v.as_f64())
            .map(window_kind)
            .unwrap_or(fallback);

        // resets_at：优先 unix 秒字段，其次旧版 resets_in_seconds + record_ts
        let resets_at: Option<String> =
            if let Some(ts) = rl.get("resets_at").and_then(|v| v.as_i64()) {
                Some(crate::codec::unix_to_iso8601(ts))
            } else if let (Some(secs), Some(rec)) = (
                rl.get("resets_in_seconds").and_then(|v| v.as_i64()),
                record_ts,
            ) {
                Some(crate::codec::unix_to_iso8601(rec + secs))
            } else {
                None
            };

        Some(UsageLane {
            kind,
            used_pct: Some(used_pct),
            used: None,
            limit: None,
            unit: Some("percent".to_string()),
            resets_at,
            label: None,
        })
    };

    if let Some(lane) = parse_lane("primary", UsageKind::FiveHour) {
        lanes.push(lane);
    }
    if let Some(lane) = parse_lane("secondary", UsageKind::Weekly) {
        lanes.push(lane);
    }
    // 窗口短的在前（5 小时 → 周），与 claude/kimi 的展示顺序一致。种类既然不再由位置决定，
    // 顺序也不能再指望位置。
    lanes.sort_by_key(|l| matches!(l.kind, UsageKind::Weekly));

    // note：仅承载别处未展示的额外信息(credits)；plan_type 已作为账号 plan 徽标展示，不重复进 note。
    let note = credits_balance(payload, rate_limits).map(|c| format!("credits:{c}"));

    ProviderUsage {
        lanes,
        note,
        plan: None,
    }
}

/// credits 余额。
///
/// 本机 0.144～0.166 的 token_count 里余额都在 `rate_limits.credits`，形如
/// `{"has_credits":true,"unlimited":false,"balance":"60783.9282375000"}`，balance 是**字符串**
/// （0.166.0 rollout 5 份、0.162 846 份；research-cli-drift X5，2026-11-12）。原先只读顶层数字
/// `payload.credits`，本机样本里一次都没出现过，余额因此永不显示；顶层数字仍保留兜底。
/// `has_credits:false` 时 balance 是 "0" 或 null，那是没买额度，不显示「余额 0」。
fn credits_balance(payload: &Value, rate_limits: &Value) -> Option<String> {
    if let Some(top) = payload.get("credits").and_then(Value::as_f64) {
        return Some(top.to_string());
    }
    let credits = rate_limits.get("credits")?;
    if credits.get("has_credits").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let balance = credits.get("balance")?;
    let amount = balance
        .as_f64()
        .or_else(|| balance.as_str().and_then(|s| s.trim().parse::<f64>().ok()))?;
    // 原文带十位小数（"60783.9282375000"），面板只需两位；整数不带小数点。
    let rounded = (amount * 100.0).round() / 100.0;
    Some(if rounded.fract() == 0.0 {
        format!("{rounded:.0}")
    } else {
        format!("{rounded}")
    })
}

// ═══ 文件系统读取 ═══

/// 在 dir 下递归找所有 rollout-*.jsonl 文件（限深 5），返回 (mtime, path) 列表。
fn collect_rollouts(dir: &std::path::Path, depth: usize, out: &mut Vec<(u64, std::path::PathBuf)>) {
    if depth == 0 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_rollouts(&p, depth - 1, out);
        } else if p
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("rollout-") && n.ends_with(".jsonl"))
        {
            let mtime = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            out.push((mtime, p));
        }
    }
}

/// 所有 rollout-*.jsonl，按 mtime 从新到旧（sessions + archived_sessions 合并排序）。
///
/// 返回**列表**而非单个最新文件：最新的那份会话可能还没写过 token_count（刚开一个新会话、
/// 还没发过消息就是这样），只看它就会误报「找不到用量」，让面板上的配额时有时无。
/// 调用方据此顺次回退到次新的会话——rate_limits 是账号级的滚动窗口快照，从稍早一点的会话
/// 里读出来一样有效。
fn rollouts_newest_first(codex_home: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut candidates: Vec<(u64, std::path::PathBuf)> = Vec::new();
    for sub in ["sessions", "archived_sessions"] {
        let dir = codex_home.join(sub);
        if dir.exists() {
            collect_rollouts(&dir, 5, &mut candidates);
        }
    }
    candidates.sort_by_key(|c| std::cmp::Reverse(c.0));
    candidates.into_iter().map(|(_, p)| p).collect()
}

/// 从最新的 rollout 起顺次回退，取第一条能读出的 token_count payload。
/// 扫描上限 20 份：再往前的会话其 rate_limits 快照已经太旧，读出来只会误导。
fn latest_token_count(codex_home: &std::path::Path) -> Option<Value> {
    rollouts_newest_first(codex_home)
        .iter()
        .take(20)
        .find_map(|p| tail_scan_token_count(p))
}

/// 倒序扫描 JSONL 文件，找最后一条 `payload.type=="token_count"` 行，返回其 payload。
/// 只读尾部 256KB（token_count 随每回合写入、本来就在文件末尾；与 telemetry 读上下文占用同一份
/// 有界读）：调用方最多顺次扫 20 份 rollout，每份可达数十 MB，全量 `lines().collect()` 会把
/// 它们逐个整个读进内存。尾部首行若被截断，JSON 解析失败自然跳过，不影响更靠后的完整行。
fn tail_scan_token_count(path: &std::path::Path) -> Option<Value> {
    const TAIL_BYTES: u64 = 256 * 1024;
    let text = super::telemetry::read_tail(path, TAIL_BYTES)?;
    for line in text.lines().rev() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        // 支持两种结构：顶层 {type, payload} 或 {payload: {type, ...}}
        let payload_type = v
            .get("payload")
            .and_then(|p| p.get("type"))
            .and_then(|t| t.as_str());
        if payload_type == Some("token_count") {
            return v.get("payload").cloned();
        }
    }
    None
}

// ═══ auth.json 读取 ═══

/// 凭据位置由**传入的**实况给出（默认账号 or 某个 profile 的私有目录），不在此拼路径。
fn read_auth_json(inst: &Installation) -> Option<Value> {
    let path = inst.credentials_path()?;
    let s = std::fs::read_to_string(&path).ok()?;
    serde_json::from_str(&s).ok()
}

/// app-server 冷启动在 Windows 上要几秒；Orca 给握手 30 秒、请求 10 秒，这里合计 20 秒。
const RPC_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);
const BACKEND_USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";

/// app-server `account/rateLimits/read` 的回执 → 用量。字段是驼峰（codex 0.169 实测：
/// `rateLimits.primary = {usedPercent, windowDurationMins, resetsAt}`），换成 rollout 的
/// 蛇形写法后交给 [`parse_codex_usage`]，窗口分类和 credits 只写一份。
pub fn parse_rpc_rate_limits(result: &Value) -> Option<ProviderUsage> {
    let limits = result.get("rateLimits")?;
    let window = |key: &str| {
        let w = limits.get(key).filter(|w| !w.is_null())?;
        Some(json!({
            "used_percent": w.get("usedPercent")?,
            "window_minutes": w.get("windowDurationMins"),
            "resets_at": w.get("resetsAt"),
        }))
    };
    let credits = limits.get("credits").filter(|c| !c.is_null()).map(|c| {
        json!({ "has_credits": c.get("hasCredits"), "balance": c.get("balance") })
    });
    let usage = parse_codex_usage(&json!({ "rate_limits": {
        "primary": window("primary"),
        "secondary": window("secondary"),
        "credits": credits,
    }}));
    (!usage.lanes.is_empty()).then_some(usage)
}

/// `wham/usage` 的回执 → 用量（Orca `requestCodexBackendUsage`）。窗口长度给的是秒。
/// 没有 `plan_type` 的回执 Orca 视为不可用，这里同样返回 None。
pub fn parse_backend_usage(body: &Value) -> Option<ProviderUsage> {
    body.get("plan_type")?.as_str()?;
    let window = |key: &str| {
        let w = body.pointer(&format!("/rate_limit/{key}")).filter(|w| !w.is_null())?;
        let minutes = w
            .get("limit_window_seconds")
            .and_then(Value::as_f64)
            .filter(|s| *s > 0.0)
            .map(|s| (s / 60.0).ceil());
        Some(json!({
            "used_percent": w.get("used_percent")?,
            "window_minutes": minutes,
            "resets_at": w.get("reset_at"),
        }))
    };
    let usage = parse_codex_usage(&json!({ "rate_limits": {
        "primary": window("primary_window"),
        "secondary": window("secondary_window"),
    }}));
    (!usage.lanes.is_empty()).then_some(usage)
}

/// 用 auth.json 里的 ChatGPT access token 查 `wham/usage`。API key 登录、keyring 存储（没有
/// auth.json 或里面没 token）→ None，让调用方继续往下找。请求头照 Orca `codexBackendAuthHeaders`。
fn backend_usage(auth: &Value, ports: &Ports) -> Option<Result<ProviderUsage, String>> {
    let token = auth.pointer("/tokens/access_token")?.as_str().filter(|t| !t.is_empty())?;
    let bearer = format!("Bearer {token}");
    let mut headers = vec![
        ("Authorization", bearer.as_str()),
        ("User-Agent", "codex-cli"),
        ("OpenAI-Beta", "codex-1"),
        ("originator", "Codex Desktop"),
    ];
    if let Some(account) = auth.pointer("/tokens/account_id").and_then(Value::as_str) {
        headers.push(("ChatGPT-Account-Id", account));
    }
    let request = HttpRequest {
        method: "GET",
        url: BACKEND_USAGE_URL,
        headers: &headers,
        body: Body::Empty,
        timeout: std::time::Duration::from_secs(10),
    };
    Some(match ports.http.send(&request) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .ok()
            .as_ref()
            .and_then(parse_backend_usage)
            .ok_or_else(|| "wham/usage 回执里没有可用窗口".to_string()),
        // 只有 401 算凭据失效；403 可能是 Cloudflare 拦截，不该让人去重新登录。
        Err(HttpError::Status(401, _)) => Err(USAGE_EXPIRED.to_string()),
        Err(HttpError::Status(403, _)) => Err(crate::account::USAGE_SERVER.to_string()),
        Err(e) => Err(classify_usage_http_error(&e)),
    })
}

// ═══ AccountCap impl ═══

pub struct CodexAccount;
pub static ACCOUNT: CodexAccount = CodexAccount;

impl AccountCap for CodexAccount {
    fn account(&self, inst: &Installation, ports: &Ports) -> Option<Account> {
        match credential_store(inst)?.as_str() {
            "file" => parse_codex_account(&read_auth_json(inst)?),
            "keyring" | "auto" => {
                // Codex 0.162.1 在 Windows 默认使用加密 secrets 后端，不能把 keyring 当 auth.json 读。
                // 让 CLI 自己解析后端；只取登录类型，不导出 token，也不误读残留文件里的旧账号。
                let mut argv = inst.launch_argv();
                argv.extend(["login".into(), "status".into()]);
                let env = vec![(
                    "CODEX_HOME".into(),
                    inst.data_dir.to_string_lossy().into_owned(),
                )];
                parse_login_status(&ports.local_cli.capture(&argv, &env)?)
            }
            // ephemeral 凭据属于运行中的进程，另起 CLI 无法证明它的登录身份。
            _ => None,
        }
    }

    /// 三处依次取（见模块说明）。都失败时报最能说明问题的那个：后端说凭据失效最优先，
    /// 其次是后端的网络/服务错误，最后才是「rollout 里也没有」。
    ///
    /// app-server 和 rollout 都在该 profile 的 CODEX_HOME 下，多账号时天然是这个账号自己的用量。
    fn fetch_usage(&self, inst: &Installation, ports: &Ports) -> Result<ProviderUsage, String> {
        let mut argv = inst.launch_argv();
        // Orca CODEX_SHORT_LIVED_PROBE_APP_SERVER_ARGS：不弹审批；短命探针不加载插件（插件市场的
        // clone 会比探针活得久）。
        argv.extend(
            ["-c", "approval_policy=never", "-c", "features.plugins=false", "app-server"]
                .map(String::from),
        );
        let env = vec![("CODEX_HOME".to_string(), inst.data_dir.to_string_lossy().into_owned())];
        if let Ok(result) = ports.local_cli.json_rpc(&argv, &env, "account/rateLimits/read", RPC_TIMEOUT) {
            if let Some(usage) = parse_rpc_rate_limits(&result) {
                return Ok(usage);
            }
        }
        let backend = read_auth_json(inst).and_then(|auth| backend_usage(&auth, ports));
        match backend {
            Some(Ok(usage)) => return Ok(usage),
            Some(Err(code)) if code == USAGE_EXPIRED => return Err(code),
            _ => {}
        }
        if let Some(payload) = latest_token_count(&inst.data_dir) {
            return Ok(parse_codex_usage(&payload));
        }
        match backend {
            Some(Err(code)) => Err(code),
            _ => Err("rollout 里没有 token_count 记录".into()),
        }
    }

    fn usage_supported(&self, inst: &Installation, ports: &Ports) -> bool {
        // 仅 chatgpt 模式（订阅）有 rate_limits
        self.account(inst, ports)
            .is_some_and(|account| account.login_label.as_deref() == Some("chatgpt"))
    }
}

fn credential_store(inst: &Installation) -> Option<String> {
    let raw = match std::fs::read_to_string(inst.data_dir.join("config.toml")) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Some("file".into()),
        Err(_) => return None,
    };
    let doc = raw.parse::<toml_edit::DocumentMut>().ok()?;
    Some(
        doc.get("cli_auth_credentials_store")
            .map_or(Some("file"), |item| item.as_str())?
            .into(),
    )
}

fn parse_login_status(output: &str) -> Option<Account> {
    let label = if output
        .lines()
        .any(|line| line.trim() == "Logged in using ChatGPT")
    {
        "chatgpt"
    } else if output.lines().any(|line| {
        let line = line.trim();
        // 0.166.0 的 `codex login status` 改成 `API key configured - <打码的 key>`，旧句
        // `Logged in using an API key` 在 codex.exe 里 0 处（cli/src/login.rs 一带的字符串，
        // research-cli-drift「有风险」项，2026-11-12 取证确认）。新旧都认。
        line.starts_with("Logged in using an API key") || line.starts_with("API key configured - ")
    }) {
        "API Key"
    } else {
        return None;
    };
    Some(Account {
        email: None,
        display_name: None,
        organization: None,
        plan: None,
        login_label: Some(label.into()),
        login_expired: false,
    })
}

// ═══ Tests ═══

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// codex 0.169 app-server 的真实回执形状（数值改过）：周窗口在 primary、secondary 为 null。
    #[test]
    fn rpc_rate_limits_map_by_window_length() {
        let result = json!({ "rateLimits": {
            "primary": { "usedPercent": 12, "windowDurationMins": 10080, "resetsAt": 1796458360 },
            "secondary": null,
            "credits": { "hasCredits": false, "unlimited": false, "balance": "0" },
            "planType": "pro",
        }});
        let usage = parse_rpc_rate_limits(&result).unwrap();
        assert_eq!(usage.lanes.len(), 1);
        assert_eq!(usage.lanes[0].kind, UsageKind::Weekly);
        assert_eq!(usage.lanes[0].used_pct, Some(12.0));
        assert!(usage.lanes[0].resets_at.is_some());
        assert_eq!(usage.note, None, "没买额度不显示余额 0");

        let both = json!({ "rateLimits": {
            "primary": { "usedPercent": 30.5, "windowDurationMins": 300, "resetsAt": 1796458360 },
            "secondary": { "usedPercent": 8, "windowDurationMins": 10080, "resetsAt": 1796958360 },
            "credits": { "hasCredits": true, "balance": "12.345" },
        }});
        let usage = parse_rpc_rate_limits(&both).unwrap();
        let kinds: Vec<_> = usage.lanes.iter().map(|l| l.kind).collect();
        assert_eq!(kinds, [UsageKind::FiveHour, UsageKind::Weekly]);
        assert_eq!(usage.note.as_deref(), Some("credits:12.35"));

        assert!(parse_rpc_rate_limits(&json!({ "rateLimits": { "primary": null } })).is_none());
    }

    #[test]
    fn backend_usage_reads_window_seconds_and_requires_plan() {
        let body = json!({
            "plan_type": "pro",
            "rate_limit": {
                "primary_window": { "used_percent": 40, "limit_window_seconds": 18000, "reset_at": 1796458360 },
                "secondary_window": { "used_percent": 5, "limit_window_seconds": 604800, "reset_at": 1796958360 },
            },
        });
        let usage = parse_backend_usage(&body).unwrap();
        let kinds: Vec<_> = usage.lanes.iter().map(|l| l.kind).collect();
        assert_eq!(kinds, [UsageKind::FiveHour, UsageKind::Weekly]);
        assert_eq!(usage.lanes[0].used_pct, Some(40.0));
        assert!(parse_backend_usage(&json!({ "rate_limit": body["rate_limit"] })).is_none());
    }

    /// 顺序照 Orca：app-server 有数就不联网；app-server 失败才问 wham/usage；401 报凭据失效，
    /// 不再拿旧 rollout 冒充当前额度。
    #[test]
    fn fetch_prefers_rpc_then_backend() {
        use crate::ports::{HttpError, HttpPort, HttpRequest, LocalCliPort};
        use std::sync::Mutex;
        struct Rpc(Option<Value>);
        impl LocalCliPort for Rpc {
            fn json_rpc(&self, argv: &[String], env: &[(String, String)], method: &str, _t: std::time::Duration) -> Result<Value, String> {
                assert_eq!(argv.last().map(String::as_str), Some("app-server"));
                assert_eq!(env[0].0, "CODEX_HOME");
                assert_eq!(method, "account/rateLimits/read");
                self.0.clone().ok_or_else(|| "RPC 超时".into())
            }
        }
        struct Http(Mutex<Vec<String>>, Result<String, u16>);
        impl HttpPort for Http {
            fn send(&self, req: &HttpRequest) -> Result<String, HttpError> {
                let auth = req.headers.iter().find(|(k, _)| *k == "Authorization").map(|(_, v)| v.to_string());
                self.0.lock().unwrap().push(format!("{} {}", req.url, auth.unwrap_or_default()));
                self.1.clone().map_err(|code| HttpError::Status(code, String::new()))
            }
            fn download(&self, _: &str, _: &std::path::Path, _: std::time::Duration, _: &mut dyn FnMut(u64, Option<u64>)) -> Result<u64, HttpError> {
                unreachable!()
            }
        }
        let root = std::env::temp_dir().join(format!("meowo-codex-usage-order-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("auth.json"), r#"{"auth_mode":"chatgpt","tokens":{"access_token":"tok","account_id":"acc"}}"#).unwrap();
        let inst = super::super::VARIANTS[0].installation_at(crate::id::CODEX, root.clone(), None);
        let rpc_ok = Rpc(Some(json!({ "rateLimits": { "primary": { "usedPercent": 1, "windowDurationMins": 300 } } })));
        let ports = Ports { http: &crate::ports::test_doubles::NoHttp, keychain: &crate::ports::NoKeychain, local_cli: &rpc_ok };
        assert_eq!(ACCOUNT.fetch_usage(&inst, &ports).unwrap().lanes[0].used_pct, Some(1.0));

        let backend = r#"{"plan_type":"plus","rate_limit":{"primary_window":{"used_percent":7,"limit_window_seconds":18000}}}"#;
        let http = Http(Mutex::new(vec![]), Ok(backend.into()));
        let ports = Ports { http: &http, keychain: &crate::ports::NoKeychain, local_cli: &Rpc(None) };
        assert_eq!(ACCOUNT.fetch_usage(&inst, &ports).unwrap().lanes[0].used_pct, Some(7.0));
        assert_eq!(http.0.lock().unwrap().as_slice(), [format!("{BACKEND_USAGE_URL} Bearer tok")]);

        let expired = Http(Mutex::new(vec![]), Err(401));
        let ports = Ports { http: &expired, keychain: &crate::ports::NoKeychain, local_cli: &Rpc(None) };
        assert_eq!(ACCOUNT.fetch_usage(&inst, &ports).unwrap_err(), USAGE_EXPIRED);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn configured_store_controls_identity_and_never_falls_back_to_stale_credentials() {
        struct Status;
        impl crate::ports::LocalCliPort for Status {
            fn capture(&self, argv: &[String], env: &[(String, String)]) -> Option<String> {
                assert_eq!(&argv[argv.len() - 2..], ["login", "status"]);
                assert_eq!(env.len(), 1);
                assert_eq!(env[0].0, "CODEX_HOME");
                Some("Logged in using ChatGPT\n".into())
            }
        }
        let root = std::env::temp_dir().join(format!("meowo-codex-stores-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let inst = super::super::VARIANTS[0].installation_at(crate::id::CODEX, root.clone(), None);
        std::fs::write(
            root.join("auth.json"),
            r#"{"auth_mode":"apikey","OPENAI_API_KEY":"stale"}"#,
        )
        .unwrap();
        let ports = Ports {
            http: &crate::ports::test_doubles::NoHttp,
            keychain: &crate::ports::NoKeychain,
            local_cli: &Status,
        };
        for mode in ["file", "keyring", "auto", "ephemeral", "unknown"] {
            std::fs::write(
                root.join("config.toml"),
                format!("cli_auth_credentials_store = \"{mode}\"\n"),
            )
            .unwrap();
            let account = ACCOUNT.account(&inst, &ports);
            match mode {
                "file" => assert_eq!(account.unwrap().login_label.as_deref(), Some("API Key")),
                "keyring" | "auto" => {
                    assert_eq!(account.unwrap().login_label.as_deref(), Some("chatgpt"));
                    assert!(ACCOUNT.usage_supported(&inst, &ports));
                    let unavailable = Ports {
                        local_cli: &crate::ports::NoLocalCli,
                        ..ports
                    };
                    assert!(ACCOUNT.account(&inst, &unavailable).is_none());
                }
                _ => assert!(account.is_none()),
            }
        }
        assert!(parse_login_status("Not logged in").is_none());
        // 0.166.0 与旧版的 API key 登录状态行（codex.exe 字符串）
        for line in [
            "API key configured - sk-proj-***abcd",
            "Logged in using an API key - sk-***",
        ] {
            assert_eq!(
                parse_login_status(line)
                    .and_then(|a| a.login_label)
                    .as_deref(),
                Some("API Key"),
                "{line}"
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    // ── base64url ──

    #[test]
    fn base64url_decode_empty() {
        assert_eq!(crate::codec::base64url_decode_nopad(""), Some(vec![]));
    }

    #[test]
    fn base64url_decode_known_vectors() {
        // "Man" → TWFu（标准 base64，无填充，- _ 无关）
        let decoded = crate::codec::base64url_decode_nopad("TWFu").unwrap();
        assert_eq!(decoded, b"Man");

        // "f" → Zg（2 chars, 1 byte）
        assert_eq!(crate::codec::base64url_decode_nopad("Zg").unwrap(), b"f");

        // "fo" → Zm8（3 chars, 2 bytes）
        assert_eq!(crate::codec::base64url_decode_nopad("Zm8").unwrap(), b"fo");
    }

    #[test]
    fn base64url_decode_invalid_char_returns_none() {
        // '!' 非合法 base64url 字符
        assert_eq!(crate::codec::base64url_decode_nopad("TW!u"), None);
        // '+' 是标准 base64 而非 base64url
        assert_eq!(crate::codec::base64url_decode_nopad("TW+u"), None);
    }

    #[test]
    fn base64url_decode_url_safe_chars() {
        // '-' 和 '_' 应合法
        // base64url for bytes [0xFB, 0xFF] = "-_8" (3 chars, but only 2 bytes due to padding)
        // Let's verify by encoding manually: 0xFB=11111011, 0xFF=11111111
        // 6-bit groups: 111110 110111 111111 → 62(='-'), 55(='3'), 63(='_')
        // Actually let me use a known example: RFC 4648 test vector
        // ">>" → "Pj4" in base64, but in base64url same (no + or /)
        let decoded = crate::codec::base64url_decode_nopad("Pj4").unwrap();
        assert_eq!(decoded, b">>");
    }

    // ── JWT ──

    fn make_test_jwt(payload: &Value) -> String {
        // 造一个假 JWT（不需真正签名，仅测试解码路径）
        let header = base64url_encode(br#"{"alg":"RS256","typ":"JWT"}"#);
        let body = base64url_encode(serde_json::to_string(payload).unwrap().as_bytes());
        let sig = "fakesig";
        format!("{header}.{body}.{sig}")
    }

    fn base64url_encode(data: &[u8]) -> String {
        // 测试辅助：encode（不加依赖）
        const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::new();
        let mut buf: u32 = 0;
        let mut bits: u32 = 0;
        for &b in data {
            buf = (buf << 8) | (b as u32);
            bits += 8;
            while bits >= 6 {
                bits -= 6;
                out.push(CHARS[((buf >> bits) & 0x3F) as usize] as char);
            }
        }
        if bits > 0 {
            out.push(CHARS[((buf << (6 - bits)) & 0x3F) as usize] as char);
        }
        out
    }

    #[test]
    fn decode_jwt_payload_extracts_claims() {
        let claims = json!({
            "email": "user@example.com",
            "https://api.openai.com/auth": {
                "chatgpt_plan_type": "pro",
                "organization_id": "org-123"
            }
        });
        let jwt = make_test_jwt(&claims);
        let decoded = crate::codec::decode_jwt_payload(&jwt).unwrap();
        assert_eq!(decoded["email"].as_str(), Some("user@example.com"));
    }

    #[test]
    fn decode_jwt_payload_too_few_segments_returns_none() {
        assert!(crate::codec::decode_jwt_payload("onlyone").is_none());
        assert!(crate::codec::decode_jwt_payload("two.parts").is_none());
    }

    #[test]
    fn decode_jwt_payload_bad_base64_returns_none() {
        assert!(crate::codec::decode_jwt_payload("header.!!!.sig").is_none());
    }

    #[test]
    fn decode_jwt_payload_non_json_returns_none() {
        let garbage = base64url_encode(b"not-json-at-all");
        assert!(crate::codec::decode_jwt_payload(&format!("h.{garbage}.s")).is_none());
    }

    // ── parse_codex_account ──

    fn make_auth_chatgpt(email: &str, plan: &str, org: &str) -> Value {
        let claims = json!({
            "email": email,
            "https://api.openai.com/auth": {
                "chatgpt_plan_type": plan,
                "organization_id": org
            }
        });
        let jwt = make_test_jwt(&claims);
        json!({
            "auth_mode": "chatgpt",
            "tokens": {
                "id_token": jwt,
                "account_id": "user-abc"
            }
        })
    }

    #[test]
    fn parse_codex_account_chatgpt_extracts_all_fields() {
        let auth = make_auth_chatgpt("alice@example.com", "pro", "org-xyz");
        let acc = parse_codex_account(&auth).unwrap();
        assert_eq!(acc.email.as_deref(), Some("alice@example.com"));
        assert_eq!(acc.plan.as_deref(), Some("pro"));
        assert_eq!(acc.organization.as_deref(), Some("org-xyz"));
        assert_eq!(acc.login_label.as_deref(), Some("chatgpt"));
    }

    #[test]
    fn parse_codex_account_chatgpt_missing_claims_degrade_gracefully() {
        // JWT 里缺少 plan/org，只有 email → 仍返回 Account
        let claims = json!({"email": "bob@test.com"});
        let jwt = make_test_jwt(&claims);
        let auth = json!({"auth_mode": "chatgpt", "tokens": {"id_token": jwt}});
        let acc = parse_codex_account(&auth).unwrap();
        assert_eq!(acc.email.as_deref(), Some("bob@test.com"));
        assert!(acc.plan.is_none());
        assert!(acc.organization.is_none());
    }

    #[test]
    fn parse_codex_account_chatgpt_no_useful_claims_returns_none() {
        // JWT payload 无 email 无 plan → None
        let claims = json!({"sub": "user123"});
        let jwt = make_test_jwt(&claims);
        let auth = json!({"auth_mode": "chatgpt", "tokens": {"id_token": jwt}});
        assert!(parse_codex_account(&auth).is_none());
    }

    #[test]
    fn parse_codex_account_apikey_returns_login_label() {
        let auth = json!({"auth_mode": "apikey"});
        let acc = parse_codex_account(&auth).unwrap();
        assert_eq!(acc.login_label.as_deref(), Some("API Key"));
        assert!(acc.email.is_none());
    }

    #[test]
    fn parse_codex_account_unknown_mode_returns_none() {
        let auth = json!({"auth_mode": "unknown_mode"});
        assert!(parse_codex_account(&auth).is_none());
        // 无 auth_mode 字段
        assert!(parse_codex_account(&json!({})).is_none());
    }

    // ── parse_codex_usage ──

    fn make_token_count_payload(
        primary_pct: f64,
        secondary_pct: f64,
        resets_at_unix: i64,
    ) -> Value {
        json!({
            "type": "token_count",
            "rate_limits": {
                "primary": {
                    "used_percent": primary_pct,
                    "window_minutes": 300,
                    "resets_at": resets_at_unix
                },
                "secondary": {
                    "used_percent": secondary_pct,
                    "window_minutes": 10080,
                    "resets_at": resets_at_unix
                },
                "plan_type": "pro"
            },
            "info": {
                "last_token_usage": {
                    "input_tokens": 1000,
                    "output_tokens": 500,
                    "total_tokens": 1500
                }
            }
        })
    }

    #[test]
    fn parse_codex_usage_extracts_lanes_and_note() {
        // Unix 秒：2026-06-30 12:00:00 UTC = 1751284800
        let payload = make_token_count_payload(45.5, 12.3, 1751284800);
        let pu = parse_codex_usage(&payload);
        assert_eq!(pu.lanes.len(), 2);

        let five_hour = &pu.lanes[0];
        assert_eq!(five_hour.kind, UsageKind::FiveHour);
        assert_eq!(five_hour.used_pct, Some(45.5));
        assert_eq!(five_hour.unit.as_deref(), Some("percent"));
        // 1751284800 = 2025-06-30T12:00:00Z
        assert!(five_hour
            .resets_at
            .as_deref()
            .unwrap_or("")
            .contains("2025-06-30"));

        let weekly = &pu.lanes[1];
        assert_eq!(weekly.kind, UsageKind::Weekly);
        assert_eq!(weekly.used_pct, Some(12.3));

        // plan_type 已作为账号 plan 徽标展示，不再进 note；无 credits 时 note 为空。
        assert!(pu.note.is_none());
    }

    /// credits 余额在 `rate_limits.credits.balance`（字符串）。样本取自本机 0.166.0 /
    /// 0.144 rollout 的 token_count（research-cli-drift X5）。
    #[test]
    fn parse_codex_usage_reads_nested_string_credits_balance() {
        let with = |credits: Value| {
            parse_codex_usage(&json!({
                "type": "token_count",
                "rate_limits": {
                    "limit_id": "codex",
                    "primary": { "used_percent": 1.0, "window_minutes": 300, "resets_at": 1784518666i64 },
                    "secondary": null,
                    "credits": credits,
                    "plan_type": "pro"
                }
            }))
            .note
        };
        // 0.166.0
        assert_eq!(
            with(json!({"has_credits": true, "unlimited": false, "balance": "60783.9282375000"}))
                .as_deref(),
            Some("credits:60783.93")
        );
        // 0.162.1
        assert_eq!(
            with(json!({"has_credits": true, "unlimited": false, "balance": "62500.0000000000"}))
                .as_deref(),
            Some("credits:62500")
        );
        // 0.144：没买额度
        assert_eq!(
            with(json!({"has_credits": false, "unlimited": false, "balance": "0"})),
            None
        );
        assert_eq!(
            with(json!({"has_credits": false, "unlimited": false, "balance": null})),
            None
        );
        assert_eq!(with(Value::Null), None);
        // 旧的顶层数字形态仍认
        let top = parse_codex_usage(&json!({"credits": 45.5, "rate_limits": {"primary": null}}));
        assert_eq!(top.note.as_deref(), Some("credits:45.5"));
    }

    /// 回归：codex 的**新格式**——`primary` 装的是 7 天窗口（window_minutes=10080）、
    /// `secondary` 为 null。（取自真机 rollout。）按位置贴标签会把周配额显示成「5 小时配额」，
    /// 而重置时间又是一周后，自相矛盾。必须按 window_minutes 判定。
    #[test]
    fn parse_codex_usage_new_shape_primary_is_weekly_window() {
        let payload = json!({
            "type": "token_count",
            "rate_limits": {
                "limit_id": "codex",
                "limit_name": null,
                "primary": { "used_percent": 0.0, "window_minutes": 10080, "resets_at": 1784518666i64 },
                "secondary": null,
                "credits": null,
                "plan_type": "pro"
            }
        });
        let pu = parse_codex_usage(&payload);
        assert_eq!(pu.lanes.len(), 1, "secondary 为 null → 只应有一条泳道");
        assert_eq!(
            pu.lanes[0].kind,
            UsageKind::Weekly,
            "10080 分钟是周窗口，不是 5 小时"
        );
        // 1784518666 = 2026-07-20 → 一周后，与周窗口自洽。
        assert!(pu.lanes[0]
            .resets_at
            .as_deref()
            .unwrap()
            .starts_with("2026-07-20"));
    }

    /// 向后兼容绊线：**没升级 codex 的用户**照旧要读得对。改判定依据（位置 → 窗口长度）时
    /// 最容易踩的就是这个——旧版的三种形态都必须与从前的行为**逐字节一致**。
    #[test]
    fn parse_codex_usage_old_shapes_behave_exactly_as_before() {
        // ① 旧版常态：primary=5 小时窗（300）、secondary=周窗（10080）。
        //    按窗口判定得出的结论与按位置判定完全相同 → 老用户无感。
        let classic = parse_codex_usage(&json!({
            "type": "token_count",
            "rate_limits": {
                "primary":   { "used_percent": 45.5, "window_minutes": 300,   "resets_at": 1751284800i64 },
                "secondary": { "used_percent": 12.3, "window_minutes": 10080, "resets_at": 1751284800i64 }
            }
        }));
        assert_eq!(classic.lanes.len(), 2);
        assert_eq!(classic.lanes[0].kind, UsageKind::FiveHour);
        assert_eq!(classic.lanes[0].used_pct, Some(45.5));
        assert_eq!(classic.lanes[1].kind, UsageKind::Weekly);
        assert_eq!(classic.lanes[1].used_pct, Some(12.3));

        // ② 更老的版本：根本没有 window_minutes 字段 → 回落到位置语义（primary=5h、secondary=周）。
        let no_window = parse_codex_usage(&json!({
            "type": "token_count",
            "rate_limits": {
                "primary":   { "used_percent": 30.0 },
                "secondary": { "used_percent": 40.0 }
            }
        }));
        assert_eq!(no_window.lanes[0].kind, UsageKind::FiveHour);
        assert_eq!(no_window.lanes[1].kind, UsageKind::Weekly);

        // ③ 旧版只有 primary（低配额账号没有第二个窗口）：仍是单条 5 小时泳道。
        //    `secondary` 无论是**缺键**还是**为 null**（新版的写法）都要安全跳过，不能造出空泳道。
        for missing in [
            json!({ "primary": { "used_percent": 20.0, "window_minutes": 300 } }),
            json!({ "primary": { "used_percent": 20.0, "window_minutes": 300 }, "secondary": null }),
        ] {
            let pu = parse_codex_usage(&json!({ "type": "token_count", "rate_limits": missing }));
            assert_eq!(pu.lanes.len(), 1, "secondary 缺失/为 null 都只应有一条泳道");
            assert_eq!(pu.lanes[0].kind, UsageKind::FiveHour);
            assert_eq!(pu.lanes[0].used_pct, Some(20.0));
        }
    }

    /// 反过来也要认得：若 codex 把 5 小时窗口放进 secondary，也必须标成 FiveHour，
    /// 且排在周窗口前面——种类和顺序都不再由位置决定。
    #[test]
    fn parse_codex_usage_kind_follows_window_not_position() {
        let payload = json!({
            "type": "token_count",
            "rate_limits": {
                "primary":   { "used_percent": 10.0, "window_minutes": 10080 },
                "secondary": { "used_percent": 20.0, "window_minutes": 300 }
            }
        });
        let pu = parse_codex_usage(&payload);
        assert_eq!(pu.lanes.len(), 2);
        assert_eq!(pu.lanes[0].kind, UsageKind::FiveHour, "短窗口应排在前");
        assert_eq!(pu.lanes[0].used_pct, Some(20.0));
        assert_eq!(pu.lanes[1].kind, UsageKind::Weekly);
        assert_eq!(pu.lanes[1].used_pct, Some(10.0));
    }

    /// 老格式（无 window_minutes）仍按位置兜底：primary→5h、secondary→周。
    #[test]
    fn parse_codex_usage_falls_back_to_position_without_window_minutes() {
        let payload = json!({
            "type": "token_count",
            "rate_limits": {
                "primary":   { "used_percent": 30.0 },
                "secondary": { "used_percent": 40.0 }
            }
        });
        let pu = parse_codex_usage(&payload);
        assert_eq!(pu.lanes[0].kind, UsageKind::FiveHour);
        assert_eq!(pu.lanes[1].kind, UsageKind::Weekly);
    }

    /// 最新的会话还没写过 token_count（刚开新会话、还没发消息）时，必须回退到次新的会话，
    /// 而不是报「找不到用量」——那会让面板上的配额时有时无。
    #[test]
    fn latest_token_count_falls_back_past_rollouts_without_usage() {
        let home = std::env::temp_dir().join(format!("meowo-codex-rollout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home); // 上次跑剩下的文件会污染 mtime 排序
        let day = home.join("sessions").join("2026").join("07").join("13");
        std::fs::create_dir_all(&day).unwrap();

        // 较旧：有 token_count。
        let older = day.join("rollout-2026-07-13T10-00-00-aaa.jsonl");
        std::fs::write(
            &older,
            "{\"payload\":{\"type\":\"turn\"}}\n\
             {\"payload\":{\"type\":\"token_count\",\"rate_limits\":{\"primary\":{\"used_percent\":42.0,\"window_minutes\":300}}}}\n",
        )
        .unwrap();
        // 最新：只有别的事件，没有 token_count（刚开的新会话）。
        let newest = day.join("rollout-2026-07-13T11-00-00-bbb.jsonl");
        std::fs::write(&newest, "{\"payload\":{\"type\":\"turn\"}}\n").unwrap();

        // 两个 mtime 都显式钉死：文件系统的时间戳粒度可能粗到让两次连写落在同一秒，
        // 那样排序就不确定、测试会闪烁。
        set_mtime(&older, 1_700_000_000);
        set_mtime(&newest, 1_700_000_060);

        assert_eq!(
            rollouts_newest_first(&home).first(),
            Some(&newest),
            "最新的应排在最前"
        );
        let payload = latest_token_count(&home).expect("应回退到次新的会话读出用量");
        let pu = parse_codex_usage(&payload);
        assert_eq!(pu.lanes[0].used_pct, Some(42.0));
        assert_eq!(pu.lanes[0].kind, UsageKind::FiveHour);

        let _ = std::fs::remove_dir_all(&home);
    }

    fn set_mtime(path: &std::path::Path, unix_secs: u64) {
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(unix_secs);
        let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        f.set_modified(t).unwrap();
    }

    /// token_count 在大 rollout 的末尾附近时，尾部有界读一样找得到——不必把整个文件读进内存。
    #[test]
    fn tail_scan_finds_token_count_near_end_of_large_rollout() {
        let dir = std::env::temp_dir().join(format!("meowo-codex-tail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rollout-big.jsonl");
        // 头部塞 ~1MB 无关事件（远超 256KB 尾部窗口），token_count 只在末尾。
        let filler = format!(
            "{{\"payload\":{{\"type\":\"turn\",\"data\":\"{}\"}}}}\n",
            "x".repeat(1024)
        );
        let mut body = String::new();
        for _ in 0..1024 {
            body.push_str(&filler);
        }
        body.push_str("{\"payload\":{\"type\":\"token_count\",\"rate_limits\":{\"primary\":{\"used_percent\":77.0,\"window_minutes\":300}}}}\n");
        std::fs::write(&path, body).unwrap();

        let payload = tail_scan_token_count(&path).expect("末尾的 token_count 应被读到");
        assert_eq!(
            payload["rate_limits"]["primary"]["used_percent"],
            json!(77.0)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_codex_usage_missing_rate_limits_returns_empty() {
        let pu = parse_codex_usage(&json!({"type": "token_count"}));
        assert!(pu.lanes.is_empty());
        assert!(pu.note.is_none());
    }

    #[test]
    fn parse_codex_usage_resets_at_fallback_to_resets_in_seconds() {
        // 旧格式：无 resets_at，用 resets_in_seconds + timestamp 兜底
        let payload = json!({
            "type": "token_count",
            "timestamp": 1751280000i64,
            "rate_limits": {
                "primary": {
                    "used_percent": 30.0,
                    "resets_in_seconds": 3600
                }
            }
        });
        let pu = parse_codex_usage(&payload);
        assert_eq!(pu.lanes.len(), 1);
        // 1751280000 + 3600 = 1751283600
        assert!(pu.lanes[0].resets_at.is_some());
    }

    #[test]
    fn parse_codex_usage_no_resets_at_no_fallback_gives_none() {
        let payload = json!({
            "type": "token_count",
            "rate_limits": {
                "primary": {"used_percent": 20.0}
            }
        });
        let pu = parse_codex_usage(&payload);
        assert_eq!(pu.lanes.len(), 1);
        assert!(pu.lanes[0].resets_at.is_none());
    }

    #[test]
    fn unix_to_iso8601_known_date() {
        // 1751284800 = 2025-06-30 12:00:00 UTC（经过验证的已知向量）
        assert_eq!(
            crate::codec::unix_to_iso8601(1751284800),
            "2025-06-30T12:00:00Z"
        );
        // 1782820800 = 2026-06-30 12:00:00 UTC
        assert_eq!(
            crate::codec::unix_to_iso8601(1782820800),
            "2026-06-30T12:00:00Z"
        );
    }

    #[test]
    fn unix_to_iso8601_epoch() {
        assert_eq!(crate::codec::unix_to_iso8601(0), "1970-01-01T00:00:00Z");
    }
}
