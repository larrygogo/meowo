//! Antigravity 的账号与用量（只在 Windows 注册，见 mod.rs `account()`）。
//!
//! # 凭据从哪来
//!
//! agy 用 go-keyring 把 OAuth token 存进系统凭据库：Windows 凭据管理器里 target 为
//! `gemini:antigravity`（cmdkey /list 实测，1.5.18），内容是一段 JSON：
//! `{"token":{"access_token","token_type","refresh_token","expiry","expires_in"},"auth_method","id_token_email","writer_id"}`。
//! `expiry` 是 Go 写的 RFC 3339（带本地时区偏移，如 `2026-11-26T22:34:01.93+08:00`）。
//! 我们**只读不写**：token 由 agy 自己续期（有效期 1 小时），过期了就请用户开一次 agy。
//!
//! macOS 读别家的 Keychain 条目会弹系统授权框，所以那边不注册这项能力（卡片照旧只显示版本）。
//!
//! # 用量接口
//!
//! 服务地址是 `https://daily-cloudcode-pa.googleapis.com/v1internal:`，这是 agy 命令行版的默认值：
//! 它的运行日志里 loadCodeAssist / fetchAvailableModels 都打到这里，程序文件里 `cloud_code_endpoint`
//! 的默认值也是它。不要换成 `cloudcode-pa`（不带 daily）：那边同一个账号、同一个项目也能查，
//! 但额度永远是满的。2026-11-26 实测，跑完一段 Claude Sonnet 后 daily 这边 5 小时额度掉了 3%，
//! 另一边纹丝不动；0.8.8 安装版就因为查错地址一直显示 0%。
//!
//! 两个接口，body 都是 `{"project": <agy 缓存的项目号>}`，项目号在 `<data_dir>/cache/default_project_id.txt`：
//! - `retrieveUserQuotaSummary`：`groups[].buckets[]`，每个 bucket 有 `window`（`5h` / `weekly`）和
//!   `remainingFraction`（剩余比例）。个人账号只返回一组「Claude and GPT models」。
//! - `retrieveUserQuota`：按模型列 `buckets[]{modelId, remainingFraction, resetTime}`。汇总里没有 Gemini，
//!   只能从这里取。实测所有 `gemini-*` 模型的数字完全一样，是同一份额度：用 Gemini 4 Neon、
//!   Gemini 3.8 Flash 都扣这一份，Claude 那几档模型在这里的数字不动（它们算在汇总里）。
//!   窗口是 5 小时：当天第一次用 agy 在 12:51:01Z，Gemini 的 `resetTime` 是 17:51:02Z。
//!
//! 两个接口都要求：带 project（否则 403 SUBSCRIPTION_REQUIRED），User-Agent 以 `antigravity` 开头
//! （否则同样 403；`antigravity`、`antigravity/1.0.0 windows/amd64` 都行，版本号不校验）。
//!
//! # 先问 agy 自己（照 Orca）
//!
//! 上面两个接口拿不到 Gemini 的**每周**额度。Orca（1.4.279 安装包 main 进程）的唯一来源是
//! `agy -p /usage --output-format json --print-timeout 20s`（环境变量 `AGY_CLI_DISABLE_AUTO_UPDATE=true`），
//! 回一行 `{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{name,buckets:[{id,name,
//! remaining_fraction,window,reset_time,disabled}]}]}}}`。agy 的更新日志（程序文件内嵌）写明 print 模式下
//! 只读斜杠命令「不启动 agent 回合、不花额度、不留会话」（1.1.12 条目），1.2.15 条目里还在改进 `-p "/usage"` 的输出。
//!
//! 照 Orca 两道保险：先跑 `--version`，低于 1.1.11 不问；回执里出现 `num_turns`/`conversation_id`
//! （说明这个版本把它当提问跑了一轮）就记下来，本进程再也不问。问不到时退回上面两个接口。
//! 2026-11-30 在 Git Bash 里手跑过一次被当成提问、花了约 1.8 万 token：原因是 Git Bash 把 `/usage`
//! 改写成了 `C:/Program Files/Git/usage`（侧栏里那条会话的标题就是它），宿主直接起进程不经 shell，不会这样。

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::Value;

use crate::account::{Account, AccountCap, ProviderUsage, UsageKind, UsageLane, USAGE_UNSUPPORTED};
use crate::ports::{Body, HttpError, HttpRequest, Ports};
use crate::variant::Installation;

const HTTP_TIMEOUT: Duration = Duration::from_secs(8);
/// agy 命令行版的服务地址（见模块注释，别换成不带 daily 的那个）。
const SUMMARY_URL: &str = "https://daily-cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary";
const PER_MODEL_URL: &str = "https://daily-cloudcode-pa.googleapis.com/v1internal:retrieveUserQuota";
/// 汇总接口不含 Gemini，Meowo 自己补一行，组名用品牌名，不用翻译。
const GEMINI_LABEL: &str = "Gemini";
/// 服务端按 UA 前缀认客户端，别的 UA 一律 403（见模块注释）。
const USER_AGENT: &str = "antigravity";
/// go-keyring 的 service / user（Windows target 即 `gemini:antigravity`）。
const KEYRING_SERVICE: &str = "gemini";
const KEYRING_USER: &str = "antigravity";
/// Orca 的 EWr / DWr / OWr / kWr（见模块注释「先问 agy 自己」）。
const CLI_USAGE_ARGS: [&str; 6] = ["-p", "/usage", "--output-format", "json", "--print-timeout", "20s"];
const CLI_TIMEOUT: Duration = Duration::from_secs(30);
const CLI_ENV: (&str, &str) = ("AGY_CLI_DISABLE_AUTO_UPDATE", "true");
const CLI_MIN_VERSION: (u32, u32, u32) = (1, 1, 11);
/// 这台机器的 agy 把 `/usage` 当提问跑过一轮：本进程不再问（Orca pGr）。
static CLI_ANSWERS_AS_PROMPT: AtomicBool = AtomicBool::new(false);

pub struct AntigravityAccount;
pub static ACCOUNT: AntigravityAccount = AntigravityAccount;

/// 凭据库里那段 JSON 里我们要的几样。
#[derive(Debug, PartialEq)]
struct StoredToken {
    access_token: String,
    /// Unix 秒；解析不出时为 None（当作未过期，交给服务端判）。
    expires_at: Option<i64>,
    email: Option<String>,
}

fn parse_stored_token(text: &str) -> Option<StoredToken> {
    let v: Value = serde_json::from_str(text).ok()?;
    let token = v.get("token")?;
    let access_token = token.get("access_token")?.as_str().filter(|s| !s.is_empty())?.to_string();
    let expires_at = token.get("expiry").and_then(Value::as_str).and_then(rfc3339_to_unix);
    let email = v.get("id_token_email").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    Some(StoredToken { access_token, expires_at, email })
}

fn read_token(ports: &Ports) -> Option<StoredToken> {
    parse_stored_token(&ports.keychain.read_foreign_secret(KEYRING_SERVICE, KEYRING_USER)?)
}

/// RFC 3339（`Z` 或 `±HH:MM` 结尾）→ Unix 秒。[`crate::codec::iso8601_to_unix_ms`] 只认 `Z`，
/// 这里先把偏移剥下来再折回 UTC。
fn rfc3339_to_unix(s: &str) -> Option<i64> {
    if s.ends_with('Z') {
        return crate::codec::iso8601_to_unix_ms(s).map(|ms| ms / 1000);
    }
    let (base, off) = s.split_at(s.len().checked_sub(6)?);
    let sign = match off.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let (h, m) = off[1..].split_once(':')?;
    let offset = sign * (h.parse::<i64>().ok()? * 3600 + m.parse::<i64>().ok()? * 60);
    let local = crate::codec::iso8601_to_unix_ms(&format!("{base}Z"))? / 1000;
    Some(local - offset)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn project_id(inst: &Installation) -> Option<String> {
    let text = std::fs::read_to_string(inst.data_dir.join("cache").join("default_project_id.txt")).ok()?;
    let id = text.trim();
    (!id.is_empty()).then(|| id.to_string())
}

/// `retrieveUserQuotaSummary` 的响应 → 用量泳道。
///
/// 每条都带上组名：这份额度只管 Claude 和 GPT 模型，只写「每周配额」会被当成总额度。`remainingFraction` 是剩余比例，换成已用百分比；重置时间字段没在满额时
/// 见过，按 `resetTime` 读、读不到就不显示。
pub(super) fn parse_quota_summary(v: &Value) -> Option<ProviderUsage> {
    let groups = v.get("groups")?.as_array()?;
    let mut lanes = Vec::new();
    for group in groups {
        let name = group.get("displayName").and_then(Value::as_str).filter(|s| !s.is_empty());
        for bucket in group.get("buckets").and_then(Value::as_array).into_iter().flatten() {
            let kind = match bucket.get("window").and_then(Value::as_str) {
                Some("5h") => UsageKind::FiveHour,
                Some("weekly") => UsageKind::Weekly,
                _ => continue,
            };
            let Some(remaining) = bucket.get("remainingFraction").and_then(Value::as_f64) else { continue };
            lanes.push(UsageLane {
                kind,
                used_pct: Some(used_pct(remaining)),
                used: None,
                limit: None,
                unit: Some("percent".into()),
                resets_at: bucket.get("resetTime").and_then(Value::as_str).map(str::to_string),
                label: name.map(str::to_string),
            });
        }
    }
    (!lanes.is_empty()).then_some(ProviderUsage { lanes, note: None, plan: None })
}

fn used_pct(remaining: f64) -> f64 {
    ((1.0 - remaining.clamp(0.0, 1.0)) * 1000.0).round() / 10.0
}

/// `retrieveUserQuota`（按模型）的响应 → Gemini 那一行。
///
/// 所有 `gemini-*` 共用一份额度（见模块注释），取剩余最少的那个，万一以后拆开了也不会显示得比实际宽松。
/// 只认带 `resetTime` 的：`tab_*`、`chat_*` 这类补全/内部模型没有窗口，不算。
pub(super) fn parse_gemini_lane(v: &Value) -> Option<UsageLane> {
    let mut worst: Option<(f64, Option<String>)> = None;
    for b in v.get("buckets")?.as_array()? {
        let Some(model) = b.get("modelId").and_then(Value::as_str) else { continue };
        let Some(reset) = b.get("resetTime").and_then(Value::as_str) else { continue };
        let Some(remaining) = b.get("remainingFraction").and_then(Value::as_f64) else { continue };
        if !model.starts_with("gemini-") {
            continue;
        }
        if worst.as_ref().is_none_or(|(r, _)| remaining < *r) {
            worst = Some((remaining, Some(reset.to_string())));
        }
    }
    let (remaining, resets_at) = worst?;
    Some(UsageLane {
        kind: UsageKind::FiveHour,
        used_pct: Some(used_pct(remaining)),
        used: None,
        limit: None,
        unit: Some("percent".into()),
        resets_at,
        label: Some(GEMINI_LABEL.into()),
    })
}

/// `agy --version` 的输出里第一个 `x.y.z`。
fn parse_cli_version(text: &str) -> Option<(u32, u32, u32)> {
    text.split(|c: char| !(c.is_ascii_digit() || c == '.')).find_map(|tok| {
        let mut it = tok.split('.').map(|n| n.parse::<u32>().ok());
        let v = (it.next()??, it.next()??, it.next()??);
        Some(v)
    })
}

/// stdout 里每一行能解析成 JSON 对象的（agy 前面可能夹着别的输出，Orca D1 同样逐行试）。
fn json_lines(stdout: &str) -> impl Iterator<Item = Value> + '_ {
    stdout.lines().filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok()).filter(Value::is_object)
}

/// `agy -p /usage --output-format json` 的回执 → 用量泳道（照 Orca WWr/UWr/HWr）。
///
/// 组名原样带上（"Gemini"、"Claude and GPT models"），前端负责缩写；窗口只认 `5h` / `weekly`。
/// 有组却一条都认不出，当作形状变了，返回 None 让调用方退回接口。
pub(super) fn parse_cli_usage(stdout: &str) -> Option<ProviderUsage> {
    json_lines(stdout).find_map(|v| {
        if v.get("status")?.as_str()? != "SUCCESS" {
            return None;
        }
        let command = v.get("command")?;
        if command.get("name")?.as_str()? != "usage" {
            return None;
        }
        let groups = command.get("data")?.get("groups")?.as_array()?;
        let mut lanes = Vec::new();
        for group in groups {
            let Some(name) = group.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()) else { continue };
            for b in group.get("buckets").and_then(Value::as_array).into_iter().flatten() {
                if b.get("disabled").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                let kind = match b.get("window").and_then(Value::as_str) {
                    Some("5h") => UsageKind::FiveHour,
                    Some("weekly") => UsageKind::Weekly,
                    _ => continue,
                };
                let Some(remaining) = b.get("remaining_fraction").and_then(Value::as_f64).filter(|f| f.is_finite()) else { continue };
                lanes.push(UsageLane {
                    kind,
                    used_pct: Some(used_pct(remaining)),
                    used: None,
                    limit: None,
                    unit: Some("percent".into()),
                    resets_at: b.get("reset_time").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string),
                    label: Some(name.to_string()),
                });
            }
        }
        (!lanes.is_empty()).then_some(ProviderUsage { lanes, note: None, plan: None })
    })
}

/// 回执说明 agy 把 `/usage` 当提问跑了一轮（Orca qWr：`num_turns > 0` 或带 `conversation_id`）。
pub(super) fn cli_ran_a_turn(stdout: &str) -> bool {
    json_lines(stdout).any(|v| {
        v.get("num_turns").and_then(Value::as_u64).is_some_and(|n| n > 0)
            || v.get("conversation_id").and_then(Value::as_str).is_some_and(|s| !s.is_empty())
    })
}

/// 问 agy 要用量（见模块注释）。问不到返回 None，调用方退回接口。
fn cli_usage(inst: &Installation, ports: &Ports) -> Option<ProviderUsage> {
    if CLI_ANSWERS_AS_PROMPT.load(Ordering::Relaxed) {
        return None;
    }
    let env = vec![(CLI_ENV.0.to_string(), CLI_ENV.1.to_string())];
    let mut version_argv = inst.launch_argv();
    version_argv.push("--version".into());
    if parse_cli_version(&ports.local_cli.capture(&version_argv, &env)?)? < CLI_MIN_VERSION {
        return None;
    }
    let mut argv = inst.launch_argv();
    argv.extend(CLI_USAGE_ARGS.iter().map(|s| s.to_string()));
    let stdout = ports.local_cli.run_stdout(&argv, &env, CLI_TIMEOUT)?;
    if let Some(usage) = parse_cli_usage(&stdout) {
        return Some(usage);
    }
    if cli_ran_a_turn(&stdout) {
        CLI_ANSWERS_AS_PROMPT.store(true, Ordering::Relaxed);
    }
    None
}

fn post_quota(ports: &Ports, url: &str, bearer: &str, project: &str) -> Result<Value, String> {
    let text = match ports.http.send(&HttpRequest {
        method: "POST",
        url,
        headers: &[("Authorization", bearer), ("User-Agent", USER_AGENT)],
        body: Body::Json(serde_json::json!({ "project": project })),
        timeout: HTTP_TIMEOUT,
    }) {
        Ok(t) => t,
        Err(HttpError::Status(code, _)) => return Err(format!("POST {url} 返回 HTTP {code}")),
        Err(e) => return Err(format!("POST {url} 网络错误：{e}")),
    };
    serde_json::from_str(&text).map_err(|e| format!("配额响应不是合法 JSON：{e}"))
}

impl AccountCap for AntigravityAccount {
    /// 只读本地凭据库（CredReadW，不联网），轮询登录态时调用也便宜。
    fn account(&self, _inst: &Installation, ports: &Ports) -> Option<Account> {
        let token = read_token(ports)?;
        Some(Account { email: token.email, display_name: None, organization: None, plan: None, login_label: None, login_expired: false })
    }

    fn fetch_usage(&self, inst: &Installation, ports: &Ports) -> Result<ProviderUsage, String> {
        let Some(token) = read_token(ports) else { return Err(USAGE_UNSUPPORTED.into()) };
        // agy 自己给的最全（含 Gemini 每周），凭据也由它续期，所以放在过期判断之前。
        if let Some(usage) = cli_usage(inst, ports) {
            return Ok(usage);
        }
        // 我们不替 agy 续期（不碰它的 refresh token），过期了直接说，不白发一次必然 401 的请求。
        if token.expires_at.is_some_and(|t| t <= now_secs()) {
            return Err("antigravity/token_expired：登录凭据已过期，打开一次 Antigravity 会话后再刷新".into());
        }
        let Some(project) = project_id(inst) else {
            return Err("antigravity/no_project：没找到 agy 的项目号，打开一次 Antigravity 会话后再刷新".into());
        };
        let bearer = format!("Bearer {}", token.access_token);
        let summary = post_quota(ports, SUMMARY_URL, &bearer, &project)?;
        let mut usage =
            parse_quota_summary(&summary).ok_or("配额响应里没有可显示的额度（响应形状可能变了）")?;
        // Gemini 那一行是补充：按模型的接口失败了，照样显示 Claude/GPT 两行，不让整张卡报错。
        // 放在最前面：主人的 Orca 截图里 Antigravity 一格是「Gemini … · Claude/GPT …」。
        if let Some(lane) = post_quota(ports, PER_MODEL_URL, &bearer, &project).ok().as_ref().and_then(parse_gemini_lane) {
            usage.lanes.insert(0, lane);
        }
        Ok(usage)
    }

    fn usage_supported(&self, _inst: &Installation, ports: &Ports) -> bool {
        read_token(ports).is_some()
    }

    /// `agy -p /usage` 每次都完整起一遍 agy 并连服务端（约 5 秒）。灵动岛、每个对话窗的状态条各自轮询，
    /// 按默认 60 秒一天要起两三百个 agy（2026-12-10 实测 255 次）。额度按周、按 5 小时算，10 分钟足够新。
    fn usage_refetch_ms(&self) -> i64 {
        10 * 60_000
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 2026-11-26 实拍的响应（个人账号，额度未用）。
    fn real_response() -> Value {
        json!({
            "groups": [{
                "buckets": [
                    {"bucketId": "3p-weekly", "displayName": "Weekly Limit Remaining", "window": "weekly", "remainingFraction": 1},
                    {"bucketId": "3p-5h", "displayName": "Five Hour Limit Remaining", "window": "5h", "remainingFraction": 1}
                ],
                "displayName": "Claude and GPT models",
                "description": "Models within this group: Claude Opus 5.5, Claude Sonnet 5.5, GPT-OSS 120B"
            }],
            "description": "Within each group, models share a weekly limit and a 5-hour limit."
        })
    }

    #[test]
    fn real_response_maps_to_labelled_lanes() {
        let u = parse_quota_summary(&real_response()).unwrap();
        assert_eq!(u.lanes.len(), 2);
        assert_eq!(u.lanes[0].kind, UsageKind::Weekly);
        assert_eq!(u.lanes[1].kind, UsageKind::FiveHour);
        assert!(u.lanes.iter().all(|l| l.used_pct == Some(0.0) && l.label.as_deref() == Some("Claude and GPT models")));
    }

    #[test]
    fn remaining_fraction_becomes_used_percent() {
        let v = json!({"groups": [
            {"displayName": "Claude and GPT models", "buckets": [{"window": "5h", "remainingFraction": 0.25, "resetTime": "2026-11-27T03:00:00Z"}]},
            {"displayName": "Gemini models", "buckets": [{"window": "weekly", "remainingFraction": 0.903}, {"window": "daily", "remainingFraction": 0.5}]}
        ]});
        let u = parse_quota_summary(&v).unwrap();
        assert_eq!(u.lanes.len(), 2, "认不出的窗口跳过");
        assert_eq!(u.lanes[0].used_pct, Some(75.0));
        assert_eq!(u.lanes[0].resets_at.as_deref(), Some("2026-11-27T03:00:00Z"));
        assert_eq!(u.lanes[0].label.as_deref(), Some("Claude and GPT models"));
        assert_eq!(u.lanes[1].used_pct, Some(9.7));
        assert_eq!(u.lanes[1].label.as_deref(), Some("Gemini models"));
    }

    /// 2026-11-26 daily 地址实拍的按模型响应（节选，跑过 Gemini 4 Neon 和 Gemini 3.8 Flash 之后）。
    fn real_per_model_response() -> Value {
        json!({"buckets": [
            {"tokenType": "WTUS", "modelId": "chat_20706", "remainingFraction": 1},
            {"resetTime": "2026-11-26T20:50:36Z", "tokenType": "WTUS", "modelId": "claude-opus-5-5-high", "remainingFraction": 1},
            {"resetTime": "2026-11-26T17:51:02Z", "tokenType": "WTUS", "modelId": "gemini-3-flash", "remainingFraction": 0.9163317},
            {"resetTime": "2026-11-26T17:51:02Z", "tokenType": "WTUS", "modelId": "gemini-4-hydrogen-sonar", "remainingFraction": 0.9163317},
            {"resetTime": "2026-11-26T20:50:36Z", "tokenType": "WTUS", "modelId": "gpt-oss-120b-medium", "remainingFraction": 1},
            {"tokenType": "WTUS", "modelId": "tab_flash_lite_preview", "remainingFraction": 1}
        ]})
    }

    #[test]
    fn gemini_lane_comes_from_per_model_buckets() {
        let lane = parse_gemini_lane(&real_per_model_response()).unwrap();
        assert_eq!(lane.kind, UsageKind::FiveHour);
        assert_eq!(lane.used_pct, Some(8.4));
        assert_eq!(lane.resets_at.as_deref(), Some("2026-11-26T17:51:02Z"));
        assert_eq!(lane.label.as_deref(), Some("Gemini"));
    }

    #[test]
    fn gemini_lane_takes_the_tightest_bucket_and_skips_windowless_models() {
        let v = json!({"buckets": [
            {"resetTime": "2026-11-26T17:00:00Z", "modelId": "gemini-2.5-pro", "remainingFraction": 0.9},
            {"resetTime": "2026-11-26T18:00:00Z", "modelId": "gemini-3-flash", "remainingFraction": 0.4},
            {"modelId": "gemini-x-internal", "remainingFraction": 0.0},
            {"resetTime": "2026-11-26T18:00:00Z", "modelId": "claude-sonnet-5-5-low", "remainingFraction": 0.1}
        ]});
        let lane = parse_gemini_lane(&v).unwrap();
        assert_eq!(lane.used_pct, Some(60.0));
        assert_eq!(lane.resets_at.as_deref(), Some("2026-11-26T18:00:00Z"));
        assert!(parse_gemini_lane(&json!({"buckets": [{"modelId": "claude-opus-5-5-high", "resetTime": "x", "remainingFraction": 1}]})).is_none());
    }

    /// Orca WWr 认的回执形状（组、bucket 字段名照 Orca 解析器；数值照主人 2026-11-30 的 Orca 截图）。
    fn cli_success() -> String {
        let line = json!({"status": "SUCCESS", "command": {"name": "usage", "data": {
            "description": "Within each group, models share a weekly limit and a 5-hour limit.",
            "groups": [
                {"name": "Gemini", "buckets": [
                    {"id": "gemini-weekly", "name": "Weekly Limit Remaining", "window": "weekly", "remaining_fraction": 0.77, "reset_time": "2026-12-03T10:00:00Z"},
                    {"id": "gemini-5h", "name": "Five Hour Limit Remaining", "window": "5h", "remaining_fraction": 1.0}
                ]},
                {"name": "Claude and GPT models", "buckets": [
                    {"id": "3p-weekly", "window": "weekly", "remaining_fraction": 0.98},
                    {"id": "3p-5h", "window": "5h", "remaining_fraction": 1.0},
                    {"id": "3p-daily", "window": "daily", "remaining_fraction": 0.5},
                    {"id": "off", "window": "5h", "remaining_fraction": 0.1, "disabled": true}
                ]}
            ]}}});
        format!("[agy] something else
{line}
")
    }

    /// 2026-11-30 在 Git Bash 里被当成提问跑了一轮时的 stdout（原样）。
    const CLI_RAN_A_TURN: &str = r#"{"conversation_id":"7dbbfbe3-1d8d-4d13-b257-dd9339758efc","status":"ERROR","response":"","error":"print timeout after 20s with the turn still in progress; the response is partial","duration_seconds":11.7713864,"num_turns":1,"usage":{"input_tokens":17893,"output_tokens":439,"thinking_tokens":339,"cache_read_tokens":12112,"total_tokens":18332},"finished_reason":"print_timeout"}"#;

    #[test]
    fn cli_usage_keeps_groups_in_order_and_skips_unknown_or_disabled_windows() {
        let u = parse_cli_usage(&cli_success()).unwrap();
        let got: Vec<_> = u.lanes.iter().map(|l| (l.label.clone().unwrap(), l.kind, l.used_pct.unwrap())).collect();
        assert_eq!(got, vec![
            ("Gemini".into(), UsageKind::Weekly, 23.0),
            ("Gemini".into(), UsageKind::FiveHour, 0.0),
            ("Claude and GPT models".into(), UsageKind::Weekly, 2.0),
            ("Claude and GPT models".into(), UsageKind::FiveHour, 0.0),
        ]);
        assert_eq!(u.lanes[0].resets_at.as_deref(), Some("2026-12-03T10:00:00Z"));
        assert!(parse_cli_usage(CLI_RAN_A_TURN).is_none());
        assert!(parse_cli_usage(r#"{"status":"SUCCESS","command":{"name":"help","data":{"groups":[]}}}"#).is_none());
        assert!(cli_ran_a_turn(CLI_RAN_A_TURN));
        assert!(!cli_ran_a_turn(&cli_success()));
        assert_eq!(parse_cli_version("agy 1.5.20
"), Some((1, 5, 20)));
        assert_eq!(parse_cli_version("1.1.10"), Some((1, 1, 10)));
        assert_eq!(parse_cli_version("unknown"), None);
    }

    /// 先问 agy；版本太旧不问；问出一轮对话就记下、本进程不再问。三种情况都不碰网络
    /// （凭据设成已过期，退回接口时在发请求前就返回）。共用一个进程级标志，所以写在一个测试里。
    #[test]
    fn fetch_asks_agy_first_and_stops_after_it_runs_a_turn() {
        use std::sync::Mutex;
        struct Keys;
        impl crate::ports::KeychainPort for Keys {
            fn read_foreign_secret(&self, service: &str, user: &str) -> Option<String> {
                assert_eq!((service, user), (KEYRING_SERVICE, KEYRING_USER));
                Some(r#"{"token":{"access_token":"tok","expiry":"2000-01-01T00:00:00Z"}}"#.into())
            }
        }
        struct Cli { version: &'static str, out: String, runs: Mutex<Vec<Vec<String>>> }
        impl crate::ports::LocalCliPort for Cli {
            fn capture(&self, argv: &[String], env: &[(String, String)]) -> Option<String> {
                assert_eq!(argv.last().map(String::as_str), Some("--version"));
                assert_eq!(env, [("AGY_CLI_DISABLE_AUTO_UPDATE".to_string(), "true".to_string())]);
                Some(self.version.into())
            }
            fn run_stdout(&self, argv: &[String], env: &[(String, String)], timeout: Duration) -> Option<String> {
                assert_eq!(env, [("AGY_CLI_DISABLE_AUTO_UPDATE".to_string(), "true".to_string())]);
                assert_eq!(timeout, CLI_TIMEOUT);
                self.runs.lock().unwrap().push(argv.to_vec());
                Some(self.out.clone())
            }
        }
        let root = std::env::temp_dir().join(format!("meowo-agy-cli-usage-{}", std::process::id()));
        let inst = super::super::VARIANTS[0].installation_at(crate::id::ANTIGRAVITY, root, None);
        CLI_ANSWERS_AS_PROMPT.store(false, Ordering::Relaxed);

        let ok = Cli { version: "1.5.20", out: cli_success(), runs: Mutex::new(vec![]) };
        let ports = Ports { http: &crate::ports::test_doubles::NoHttp, keychain: &Keys, local_cli: &ok };
        assert_eq!(ACCOUNT.fetch_usage(&inst, &ports).unwrap().lanes.len(), 4);
        let runs = ok.runs.lock().unwrap();
        assert_eq!(&runs[0][runs[0].len() - 6..], CLI_USAGE_ARGS);

        let old = Cli { version: "1.1.10", out: cli_success(), runs: Mutex::new(vec![]) };
        let ports = Ports { http: &crate::ports::test_doubles::NoHttp, keychain: &Keys, local_cli: &old };
        assert!(ACCOUNT.fetch_usage(&inst, &ports).unwrap_err().starts_with("antigravity/token_expired"));
        assert!(old.runs.lock().unwrap().is_empty(), "低于 1.1.11 不问");

        let prompt = Cli { version: "1.5.20", out: CLI_RAN_A_TURN.into(), runs: Mutex::new(vec![]) };
        let ports = Ports { http: &crate::ports::test_doubles::NoHttp, keychain: &Keys, local_cli: &prompt };
        assert!(ACCOUNT.fetch_usage(&inst, &ports).is_err());
        assert!(ACCOUNT.fetch_usage(&inst, &ports).is_err());
        assert_eq!(prompt.runs.lock().unwrap().len(), 1, "当成提问跑过一轮之后不再问");
        CLI_ANSWERS_AS_PROMPT.store(false, Ordering::Relaxed);
    }

    #[test]
    fn empty_or_unknown_response_is_none() {
        assert!(parse_quota_summary(&json!({"groups": []})).is_none());
        assert!(parse_quota_summary(&json!({"error": {}})).is_none());
    }

    #[test]
    fn stored_token_reads_expiry_with_offset() {
        // 形状照凭据库实读（值已替换）。
        let text = r#"{"token":{"access_token":"ya29.x","token_type":"Bearer","refresh_token":"1//y","expiry":"2026-11-26T22:34:01.9303895+08:00","expires_in":3599},"auth_method":"consumer","id_token_email":"a@b.com","writer_id":"w"}"#;
        let t = parse_stored_token(text).unwrap();
        assert_eq!(t.access_token, "ya29.x");
        assert_eq!(t.email.as_deref(), Some("a@b.com"));
        // 22:34:01+08:00 = 14:34:01Z
        assert_eq!(t.expires_at, rfc3339_to_unix("2026-11-26T14:34:01Z"));
        assert!(parse_stored_token(r#"{"token":{"access_token":""}}"#).is_none());
    }

    #[test]
    fn rfc3339_handles_negative_offset_and_garbage() {
        assert_eq!(rfc3339_to_unix("2026-11-26T09:34:01-05:00"), rfc3339_to_unix("2026-11-26T14:34:01Z"));
        assert_eq!(rfc3339_to_unix("garbage"), None);
    }
}
