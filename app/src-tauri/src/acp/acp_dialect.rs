//! ACP 方言：各家 `session/update` 里工具输出、失败提示的写法不同，翻译成对话日志前先按这里规整。
//! 钩子和每家的判断规则取自 Orca 的 `acp-dialect.ts`、`kimi-dialect.ts`、`opencode-dialect.ts`、
//! `antigravity-dialect.ts`、`antigravity-executor-error.ts`、`antigravity-quota-notice.ts`（MIT），
//! 只取第二期用得到的几个钩子（见任务 design-p2.md）。
//!
//! 用哪份由插件在 `AcpLaunchSpec::dialect` 声明，宿主不按 agent 名字分支。

use std::sync::OnceLock;

use meowo_agent::acp::AcpDialect;
use regex::Regex;
use serde_json::{json, Map, Value};

pub(crate) struct Dialect {
    /// 把工具更新规整成通用形状：`rawInput.command / cwd`、`rawOutput.stdout / exitCode`。
    pub normalize_tool: fn(&mut Value),
    /// 覆盖工具名。
    pub tool_name: fn(&Value) -> Option<String>,
    /// 回复正文里其实是失败提示：返回给人看的原因，这段正文不进回复。
    pub reply_failure: fn(&str) -> Option<String>,
    /// 回复正文里其实是重试提示：返回原因，这段正文不进回复。
    pub reply_retry: fn(&str) -> Option<String>,
    /// `session_info_update` 里的重试标记：`Some(Some(原因))` 在重试，`Some(None)` 重试结束，`None` 没有标记。
    pub info_retry: fn(&Value) -> Option<Option<String>>,
    /// `session/prompt` 出错时给人看的原因（`message`、`data`）。
    pub prompt_error_detail: fn(&str, Option<&Value>) -> Option<String>,
    /// 回合 `end_turn` 后工具可能还在后台跑（Orca 的 `reactiveWakeups`）：收尾时记完成而不是失败。
    pub reactive: bool,
    /// 回合报 `end_turn` 却一个字没回：去这家自己的记录里查这一回合是不是其实失败了，返回给人看的原因。
    /// 参数是 ACP 会话 id 和启动时给进程的环境变量（账号目录）。
    pub silent_failure: SilentFailure,
    /// 会自己开回合（后台任务结束的通知）、回合里不收新 prompt，回合结束由宿主凭它自己的记录收尾
    /// （`AcpJournal::on_agent_idle`）。这种回合要算「在跑」：会话标运行中，排着的话等它结束再发。
    pub self_turns: bool,
    /// `ToolKind::Agent` 调用是后台异步启动（Antigravity 的 `invoke_subagent` ~150ms 即报 completed，
    /// 实际子代理刚在后台开跑）：工具完成回执只标成后台运行中，真正结局由主会话记录/侧车状态补齐。
    pub async_subagent: bool,
    /// 走 `AGY_LLM_GATEWAY_*` 网关模型列表：屏蔽默认的 model / thought_level 选项改用网关模型，
    /// 并在 OpenAI 协议含思考档后缀模型时由本机网关把拆开的 `reasoning_effort` 还原回模型名。
    pub gateway_models: bool,
    /// 回合进行中再发一条 `session/prompt` 会并入当前回合（`agy acp` 1.5.0+）。
    /// 2026-12-29 实测 agy 1.6.4：并发发出约 11ms 后首条返回 `end_turn` 并把在跑工具移交给新条；
    /// 等待审批/提问时立即报 -32603（`waiting for a permission or question answer`）。
    pub concurrent_steer: bool,
}

/// 方言钩子：(ACP 会话 id, 启动环境变量) → 回合其实失败时的原因。
pub(crate) type SilentFailure = fn(&str, &[(String, String)]) -> Option<String>;

fn keep(_: &mut Value) {}
fn none_name(_: &Value) -> Option<String> {
    None
}
fn none_text(_: &str) -> Option<String> {
    None
}
fn none_info(_: &Value) -> Option<Option<String>> {
    None
}
fn none_error(_: &str, _: Option<&Value>) -> Option<String> {
    None
}
fn none_silent(_: &str, _: &[(String, String)]) -> Option<String> {
    None
}

static GENERIC: Dialect = Dialect {
    normalize_tool: keep,
    tool_name: none_name,
    reply_failure: none_text,
    reply_retry: none_text,
    info_retry: none_info,
    prompt_error_detail: none_error,
    reactive: false,
    silent_failure: none_silent,
    self_turns: false,
    async_subagent: false,
    gateway_models: false,
    concurrent_steer: false,
};

// Kimi 2.9.0：后台命令结束会自己开一轮（wire 里 `turn.prompt` 的 origin.kind 为 task），回合中再发
// `session/prompt` 报 -32600「another turn is already in progress」（实拍 2026-12-08，会话 3627）。
static KIMI: Dialect =
    Dialect { normalize_tool: kimi_normalize, silent_failure: kimi_silent_failure, self_turns: true, ..GENERIC };

static OPENCODE: Dialect = Dialect {
    normalize_tool: opencode_normalize,
    info_retry: opencode_info_retry,
    // Orca 启动表里 OpenCode 也开了 reactiveWakeups（acp-launch-registry.ts）。
    reactive: true,
    ..GENERIC
};

static ANTIGRAVITY: Dialect = Dialect {
    normalize_tool: antigravity_normalize,
    tool_name: antigravity_tool_name,
    reply_failure: antigravity_reply_failure,
    reply_retry: antigravity_reply_retry,
    info_retry: none_info,
    prompt_error_detail: antigravity_prompt_error_detail,
    reactive: true,
    silent_failure: none_silent,
    self_turns: false,
    async_subagent: true,
    gateway_models: true,
    concurrent_steer: true,
};

pub(crate) fn of(dialect: AcpDialect) -> &'static Dialect {
    match dialect {
        AcpDialect::Generic => &GENERIC,
        AcpDialect::Kimi => &KIMI,
        AcpDialect::Opencode => &OPENCODE,
        AcpDialect::Antigravity => &ANTIGRAVITY,
    }
}

/// 通用：`error.data` 是字符串就用它，否则取 `data.details`（Orca `acpErrorDataWords`）。
pub(crate) fn error_data_words(data: Option<&Value>) -> Option<String> {
    let data = data?;
    data.as_str().or_else(|| data["details"].as_str()).map(str::to_string).filter(|s| !s.trim().is_empty())
}

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("方言正则"))
}

fn is_text_block(block: &Value) -> bool {
    block["type"] == "content" && block["content"]["type"] == "text"
}

fn object(v: &Value) -> Option<&Map<String, Value>> {
    v.as_object()
}

fn first_str<'a>(o: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| o.get(*k).and_then(Value::as_str))
}

fn first_int(o: &Map<String, Value>, keys: &[&str]) -> Option<i64> {
    keys.iter().find_map(|k| o.get(*k).and_then(Value::as_i64))
}

// ---------- Kimi ----------

/// Kimi 跑工具过程中发的文本块是流式参数，不是输出；跑完的 shell 输出是一句英文，规整成 stdout + 退出码。
fn kimi_normalize(u: &mut Value) {
    let status = u["status"].as_str().unwrap_or("").to_string();
    if status == "pending" || status == "in_progress" {
        if let Some(content) = u["content"].as_array_mut() {
            content.retain(|b| !is_text_block(b));
        }
        return;
    }
    let Some(raw) = u["rawOutput"].as_str().map(str::to_string) else { return };
    let Some((stdout, exit)) = kimi_shell_result(&raw, &status) else { return };
    u["rawOutput"] = json!({"stdout": stdout, "exitCode": exit});
    if let Some(content) = u["content"].as_array_mut() {
        content.retain(|b| !(is_text_block(b) && b["content"]["text"].as_str() == Some(raw.as_str())));
    }
}

fn kimi_shell_result(output: &str, status: &str) -> Option<(String, i64)> {
    static FAILURE: OnceLock<Regex> = OnceLock::new();
    match status {
        "completed" if output == "Command executed successfully." => Some((String::new(), 0)),
        "failed" => {
            let caps = re(&FAILURE, r"^(?s:(?:(.*)\n)?)Command failed with exit code: (-?\d+)\.$").captures(output)?;
            let exit: i64 = caps.get(2)?.as_str().parse().ok()?;
            let mut stdout = caps.get(1).map_or("", |m| m.as_str()).to_string();
            if stdout == format!("Process exited with code {exit}") {
                stdout.clear();
            }
            Some((stdout, exit))
        }
        _ => None,
    }
}

// ---------- OpenCode ----------

/// OpenCode 的 shell 输出在 `rawOutput.output` 或 `metadata.output`，退出码在 `metadata.exit`。
fn opencode_normalize(u: &mut Value) {
    let Some(raw) = object(&u["rawOutput"]) else { return };
    let output = raw
        .get("output")
        .and_then(Value::as_str)
        .or_else(|| raw.get("metadata").and_then(|m| m["output"].as_str()))
        .map(str::to_string);
    let has_output = ["stdout", "stderr", "output_for_prompt"].iter().any(|k| raw.contains_key(*k));
    let has_exit = raw.contains_key("exitCode") || raw.contains_key("exit_code");
    let exit = raw.get("metadata").and_then(|m| m["exit"].as_i64());
    if !has_output {
        if let Some(output) = output {
            u["rawOutput"]["stdout"] = Value::String(output);
        }
    }
    if !has_exit {
        if let Some(exit) = exit {
            u["rawOutput"]["exitCode"] = json!(exit);
        }
    }
}

/// OpenCode 的重试通知藏在 `session_info_update._meta["opencode/retry"]`，值为 null 表示重试结束。
fn opencode_info_retry(update: &Value) -> Option<Option<String>> {
    let meta = update["_meta"].as_object()?;
    let retry = meta.get("opencode/retry")?;
    if retry.is_null() {
        return Some(None);
    }
    let error = &retry["error"];
    let cause = error["message"]
        .as_str()
        .or_else(|| error["type"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let attempt = retry["attempt"].as_u64().filter(|n| *n > 0);
    Some(Some(match (cause, attempt) {
        (Some(c), Some(n)) => format!("{c}（第 {n} 次重试）"),
        (Some(c), None) => c,
        (None, Some(n)) => format!("第 {n} 次重试"),
        (None, None) => String::new(),
    }))
}

// ---------- Antigravity ----------

/// Antigravity `invoke_subagent` 参数 → 可读的子任务标题（优先 `Role`，其次 `Prompt` 首行）。
pub(crate) fn antigravity_subagent_title(input: &Value) -> Option<String> {
    let o = object(input)?;
    if let Some(role) = first_str(o, &["Role", "role"]).map(str::trim).filter(|s| !s.is_empty()) {
        return Some(role.to_string());
    }
    let prompt = first_str(o, &["Prompt", "prompt"])?;
    let line = prompt.lines().map(str::trim).find(|l| !l.is_empty())?;
    let clipped: String = line.chars().take(120).collect();
    Some(if line.chars().count() > 120 { format!("{clipped}…") } else { clipped })
}

fn antigravity_normalize(u: &mut Value) {
    // 2026-12-13 真机 ACP 样本（session 4309 / 4239）：agy 把子代理调用发成
    // `name: "invoke_subagent", kind: "other", title: "Run invoke_subagent"`，
    // 这里规整成 `kind: "agent"` 并从参数里取可读标题，界面才能按子任务块与子任务面板展示。
    let is_subagent = u["name"].as_str() == Some("invoke_subagent")
        || u["title"].as_str() == Some("Run invoke_subagent");
    if is_subagent {
        u["name"] = Value::String("invoke_subagent".into());
        u["kind"] = Value::String("agent".into());
        if let Some(title) = antigravity_subagent_title(&u["rawInput"]) {
            u["title"] = Value::String(title);
        }
    }
    // 2026-12-17 真机样本：MCP 调用报成 `kind: "execute", title: "MCP Tool show_html"`，真正的服务器、
    // 工具和参数在 `rawInput: {ServerName, ToolName, Arguments}`。拆回 `mcp__<服务器>__<工具>` 与内层参数，
    // 对话页才认得出 Meowo 的卡片工具；拆包后跳过命令行规整，免得参数里的 CommandLine 盖掉整包入参。
    let mut is_mcp = false;
    if let Some(input) = object(&u["rawInput"]) {
        let server = first_str(input, &["ServerName"]).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        let tool = first_str(input, &["ToolName"]).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        if let (Some(server), Some(tool)) = (server, tool) {
            let args = input.get("Arguments").filter(|v| !v.is_null()).cloned().unwrap_or(json!({}));
            u["name"] = Value::String(format!("mcp__{server}__{tool}"));
            u["kind"] = Value::String("other".into());
            // agy 的泛化标题「MCP Tool xxx」不带入参；换成紧凑参数 JSON（同 codex_journal），
            // 前端 toolSummary 才能抽出 url 等关键字段，不把「MCP Tool xxx」重复画在译名旁边。
            if u["title"].as_str().is_none_or(|t| t.starts_with("MCP Tool ")) {
                let summary = match &args {
                    Value::Object(o) if o.is_empty() => String::new(),
                    other => {
                        let raw = other.to_string();
                        let mut clipped: String = raw.chars().take(800).collect();
                        if raw.chars().count() > 800 {
                            clipped.push('…');
                        }
                        clipped
                    }
                };
                u["title"] = Value::String(summary);
            }
            u["rawInput"] = args;
            is_mcp = true;
        }
    }
    if !is_mcp {
        // 急加载形态的 Meowo MCP 工具（`mcp_meowo_<工具>`）同样换成统一名，与终端解析对齐。
        if let Some(raw_name) = u["name"].as_str().filter(|n| n.starts_with("mcp_meowo_")).map(str::to_string) {
            u["name"] = Value::String(meowo_agent::images::canonical_meowo_tool(&raw_name, "mcp_meowo_"));
            if u["kind"] == "execute" {
                u["kind"] = Value::String("other".into());
            }
            is_mcp = true;
        }
    }
    if !is_mcp {
        if let Some(input) = object(&u["rawInput"]) {
            if let Some(command) = first_str(input, &["CommandLine", "command_line", "commandLine"]).map(str::to_string) {
                let cwd = first_str(input, &["Cwd", "WorkingDirectory", "working_dir", "workingDir", "cwd"]).map(str::to_string);
                let mut next = json!({"command": command});
                if let Some(cwd) = cwd {
                    next["cwd"] = Value::String(cwd);
                }
                u["rawInput"] = next;
            }
        }
    }
    if let Some(output) = object(&u["rawOutput"]) {
        let stdout = first_str(output, &["combinedOutput", "combined_output"]).map(str::to_string);
        let exit = first_int(output, &["exitCode", "exit_code"]);
        if stdout.is_some() || exit.is_some() {
            let mut next = json!({});
            if let Some(stdout) = stdout {
                next["stdout"] = Value::String(stdout);
            }
            if let Some(exit) = exit {
                next["exitCode"] = json!(exit);
            }
            u["rawOutput"] = next;
        }
    }
}

/// 跑命令的工具名写死成 execute，免得整条命令行当工具名。
fn antigravity_tool_name(u: &Value) -> Option<String> {
    if let Some(name) = u["name"].as_str().filter(|n| n.starts_with("mcp__")) {
        return Some(name.to_string());
    }
    // 只带状态的后续更新也会报 `kind: "execute"`：标题是 MCP 调用的不当命令，名字留给开头那条定。
    let mcp_title = u["title"].as_str().is_some_and(|t| t.starts_with("MCP Tool "));
    (u["kind"] == "execute" && !mcp_title).then(|| "execute".to_string())
}

const POISONED_MODEL: &str = "Antigravity 丢了模型配置，已重置这条会话。再发一次消息即可继续。";

fn poisoned_model(text: &str) -> bool {
    static KEY: OnceLock<Regex> = OnceLock::new();
    re(&KEY, r"\bunknown model key MODEL_PLACEHOLDER_[A-Za-z0-9_]+\b").is_match(text)
}

fn quota_notice(text: &str) -> bool {
    static LEAD: OnceLock<Regex> = OnceLock::new();
    let t = text.trim();
    text.chars().count() <= 2048
        && !t.contains('\n')
        && re(&LEAD, r"^⚠ (?:Individual quota reached|You have exhausted your (?:quota|capacity) on this model)\b").is_match(t)
}

/// 回复里的失败提示（未登录、执行器出错、配额用完）：整段命中才算。
fn antigravity_reply_failure(text: &str) -> Option<String> {
    static NOTICE: OnceLock<Regex> = OnceLock::new();
    let t = text.trim();
    let failure = re(
        &NOTICE,
        r"^(?:⚠ (?:UNAUTHENTICATED \(code 401\)|agent executor error|failed to construct executor): [^\n]*|API key not valid\. Please pass a valid API key\.|Agent execution error: failed to create Gemini client: [^\n]*|Agent connection was lost and could not be re-established: Failed to rebuild agent: (?s:.*))$",
    )
    .is_match(t);
    if !failure && !quota_notice(text) {
        return None;
    }
    Some(executor_error_words(t).unwrap_or_else(|| t.trim_start_matches('⚠').trim_start().to_string()))
}

/// 执行器报的 Google API 错误换成一句人话（Orca `antigravityExecutorErrorWords`）。
fn executor_error_words(notice: &str) -> Option<String> {
    static API: OnceLock<Regex> = OnceLock::new();
    static KEY_REASON: OnceLock<Regex> = OnceLock::new();
    if poisoned_model(notice) {
        return Some(POISONED_MODEL.into());
    }
    if notice.len() > 16384 {
        return None;
    }
    let caps = re(
        &API,
        r"^(⚠ agent executor error: [^\n]*?Error (\d{3}), Message: ([^\n]*?)), Status: ([A-Z_]+)(?:, Details: ([^\n]*))?$",
    )
    .captures(notice)?;
    let code = caps.get(2)?.as_str();
    let message = caps.get(3)?.as_str();
    let status = caps.get(4)?.as_str();
    let details = caps.get(5).map_or("", |m| m.as_str());
    Some(if message.is_empty() {
        format!("Google 返回错误 {code}（{status}）")
    } else if re(&KEY_REASON, r"\breason:API_KEY_[A-Z_]+").is_match(details) {
        format!("Google 拒绝了 API key：{message}")
    } else {
        format!("Google 返回错误：{message}")
    })
}

fn antigravity_reply_retry(text: &str) -> Option<String> {
    static RETRY: OnceLock<Regex> = OnceLock::new();
    let caps = re(&RETRY, r"^\s*⚠ (Model produced invalid output\.)\s*$").captures(text)?;
    Some(caps.get(1)?.as_str().to_string())
}

fn antigravity_prompt_error_detail(message: &str, data: Option<&Value>) -> Option<String> {
    static CLOUD: OnceLock<Regex> = OnceLock::new();
    let words = error_data_words(data);
    if poisoned_model(message) || words.as_deref().is_some_and(poisoned_model) {
        return Some(POISONED_MODEL.into());
    }
    let text = words.unwrap_or_else(|| message.to_string());
    let m = re(&CLOUD, r"^Cloud Code Assist API error \(\d{3}\):\s*").find(&text)?;
    let parsed: Value = serde_json::from_str(&text[m.end()..]).ok()?;
    parsed["error"]["message"].as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

/// Kimi 的 ACP 把模型报错的回合也报成 `end_turn`，不发任何错误通知。实测（kimi-code，2026-12-03）：
/// 切到 Thinking Off 后所选模型回 400「"thinking.type.disabled" is not supported for this model」，
/// `session/prompt` 回包仍是 `{"stopReason":"end_turn"}`。原因只写在它自己的
/// `<KIMI_CODE_HOME 或 ~/.kimi-code>/sessions/<工作区>/<会话 id>/agents/main/wire.jsonl` 的 `turn.ended` 里。
fn kimi_silent_failure(acp_session_id: &str, env: &[(String, String)]) -> Option<String> {
    if acp_session_id.is_empty() || acp_session_id.contains(['/', '\\']) || acp_session_id.contains("..") {
        return None;
    }
    let home = env
        .iter()
        .find(|(k, v)| k == "KIMI_CODE_HOME" && !v.is_empty())
        .map(|(_, v)| std::path::PathBuf::from(v))
        .or_else(|| meowo_agent::home_dir().map(|h| h.join(".kimi-code")))?;
    let wire = std::fs::read_dir(home.join("sessions"))
        .ok()?
        .flatten()
        .map(|dir| dir.path().join(acp_session_id).join("agents").join("main").join("wire.jsonl"))
        .find(|wire| wire.is_file());
    let Some(wire) = wire else {
        eprintln!("[acp] Kimi 会话 {acp_session_id} 的 wire.jsonl 不在 {}", home.display());
        return None;
    };
    // 回包和记录落盘不同步：回合结局可能晚几百毫秒才写进文件，短等几次。
    for attempt in 0..5 {
        if let Some(reason) = read_tail(&wire, 256 * 1024).and_then(|tail| kimi_last_turn_failure(&tail)) {
            return Some(reason);
        }
        if attempt < 4 {
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
    None
}

/// 文件末尾一段（会话记录可能很大，回合结局总在最后）。第一行可能被截断，解析时自然跳过。
fn read_tail(path: &std::path::Path, max: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(max))).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// 最后一个 `turn.ended` 是 failed：返回它的错误原文。
fn kimi_last_turn_failure(wire: &str) -> Option<String> {
    let ended = wire
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|v| v["type"] == "turn.ended")?;
    if ended["reason"] != "failed" {
        return None;
    }
    Some(ended["error"]["message"].as_str().filter(|m| !m.is_empty()).unwrap_or("回合出错").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kimi_reads_the_failure_behind_a_silent_end_turn() {
        let failed = concat!(
            r#"{"type":"turn.prompt","turnId":0}"#, "\n",
            r#"{"type":"turn.ended","agentId":"main","turnId":0,"reason":"failed","error":{"code":"provider.api_error","message":"\"thinking.type.disabled\" is not supported for this model."}}"#, "\n",
            r#"{"type":"prompt.completed","reason":"failed"}"#, "\n",
        );
        assert_eq!(kimi_last_turn_failure(failed).as_deref(), Some("\"thinking.type.disabled\" is not supported for this model."));
        let ok = concat!(r#"{"type":"turn.ended","turnId":0,"reason":"failed","error":{"message":"x"}}"#, "\n", r#"{"type":"turn.ended","turnId":1,"reason":"completed"}"#);
        assert_eq!(kimi_last_turn_failure(ok), None, "只看最后一回合");
        assert_eq!(kimi_last_turn_failure("{\"type\":\"turn.ended\",\"reason\":\"cancelled\"}"), None);
    }

    #[test]
    fn kimi_silent_failure_finds_the_wire_under_the_account_home() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("sessions").join("wd_x_1").join("session_abc").join("agents").join("main");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("wire.jsonl"), r#"{"type":"turn.ended","reason":"failed","error":{"message":"400 bad"}}"#).unwrap();
        let env = vec![("KIMI_CODE_HOME".to_string(), home.path().to_string_lossy().into_owned())];
        assert_eq!(kimi_silent_failure("session_abc", &env).as_deref(), Some("400 bad"));
        assert_eq!(kimi_silent_failure("session_other", &env), None);
        assert_eq!(kimi_silent_failure("../session_abc", &env), None);
    }

    #[test]
    fn kimi_running_drops_streamed_args_and_parses_shell_results() {
        let mut u = json!({"status": "in_progress", "content": [
            {"type": "content", "content": {"type": "text", "text": "{\"command\":"}},
            {"type": "diff", "path": "a", "newText": "x"}
        ]});
        kimi_normalize(&mut u);
        assert_eq!(u["content"].as_array().unwrap().len(), 1);

        let mut ok = json!({"status": "completed", "rawOutput": "Command executed successfully.",
            "content": [{"type": "content", "content": {"type": "text", "text": "Command executed successfully."}}]});
        kimi_normalize(&mut ok);
        assert_eq!(ok["rawOutput"], json!({"stdout": "", "exitCode": 0}));
        assert!(ok["content"].as_array().unwrap().is_empty());

        let mut failed = json!({"status": "failed", "rawOutput": "boom\nCommand failed with exit code: 2."});
        kimi_normalize(&mut failed);
        assert_eq!(failed["rawOutput"], json!({"stdout": "boom", "exitCode": 2}));

        let mut bare = json!({"status": "failed", "rawOutput": "Process exited with code 1\nCommand failed with exit code: 1."});
        kimi_normalize(&mut bare);
        assert_eq!(bare["rawOutput"]["stdout"], "");
    }

    #[test]
    fn opencode_fills_stdout_and_exit_from_metadata() {
        let mut u = json!({"rawOutput": {"output": "hi\n", "metadata": {"exit": 3}}});
        opencode_normalize(&mut u);
        assert_eq!(u["rawOutput"]["stdout"], "hi\n");
        assert_eq!(u["rawOutput"]["exitCode"], 3);
        let mut shared = json!({"rawOutput": {"stdout": "keep", "metadata": {"output": "x", "exit": 0}}});
        opencode_normalize(&mut shared);
        assert_eq!(shared["rawOutput"]["stdout"], "keep");
    }

    #[test]
    fn opencode_retry_marker() {
        let on = json!({"_meta": {"opencode/retry": {"attempt": 2, "error": {"message": "overloaded"}}}});
        assert_eq!(opencode_info_retry(&on), Some(Some("overloaded（第 2 次重试）".into())));
        assert_eq!(opencode_info_retry(&json!({"_meta": {"opencode/retry": null}})), Some(None));
        assert_eq!(opencode_info_retry(&json!({"_meta": {}})), None);
    }

    #[test]
    fn antigravity_aliases_and_notices() {
        let mut u = json!({"kind": "execute", "rawInput": {"CommandLine": "ls", "Cwd": "/w"},
            "rawOutput": {"combinedOutput": "a\n", "exit_code": 0}});
        antigravity_normalize(&mut u);
        assert_eq!(u["rawInput"], json!({"command": "ls", "cwd": "/w"}));
        assert_eq!(u["rawOutput"], json!({"stdout": "a\n", "exitCode": 0}));
        assert_eq!(antigravity_tool_name(&u).as_deref(), Some("execute"));

        assert!(antigravity_reply_failure("⚠ UNAUTHENTICATED (code 401): please sign in").is_some());
        assert!(antigravity_reply_failure("⚠ Individual quota reached. Resets in 2h.").is_some());
        assert!(antigravity_reply_failure("Sure, here is the plan.").is_none());
        let words = antigravity_reply_failure(
            "⚠ agent executor error: rpc Error 400, Message: API key expired, Status: INVALID_ARGUMENT, Details: reason:API_KEY_INVALID",
        );
        assert_eq!(words.as_deref(), Some("Google 拒绝了 API key：API key expired"));
        assert_eq!(antigravity_reply_retry(" ⚠ Model produced invalid output. ").as_deref(), Some("Model produced invalid output."));
    }

    #[test]
    fn antigravity_prompt_errors() {
        let data = json!("Cloud Code Assist API error (429): {\"error\":{\"message\":\"Resource exhausted\"}}");
        assert_eq!(antigravity_prompt_error_detail("x", Some(&data)).as_deref(), Some("Resource exhausted"));
        assert_eq!(
            antigravity_prompt_error_detail("unknown model key MODEL_PLACEHOLDER_M7", None).as_deref(),
            Some(POISONED_MODEL)
        );
        assert_eq!(error_data_words(Some(&json!({"details": "why"}))).as_deref(), Some("why"));
    }

    #[test]
    fn antigravity_mcp_edge_cases() {
        // 空串不能拆出 `mcp____`，否则后续更新拿不到真名。
        let mut empty = json!({"name": "call_mcp_tool", "kind": "execute", "title": "MCP Tool",
            "rawInput": {"ServerName": " ", "ToolName": "", "Arguments": {}}});
        antigravity_normalize(&mut empty);
        assert_eq!(empty["name"], "call_mcp_tool");

        // MCP 参数里带 CommandLine 不能落进命令行规整而丢掉其它参数。
        let mut with_cmd = json!({"name": "call_mcp_tool", "kind": "execute", "title": "MCP Tool exec",
            "rawInput": {"ServerName": "ssh", "ToolName": "exec", "Arguments": {"CommandLine": "ls", "host": "box"}}});
        antigravity_normalize(&mut with_cmd);
        assert_eq!(with_cmd["name"], "mcp__ssh__exec");
        assert_eq!(with_cmd["kind"], "other");
        assert_eq!(with_cmd["rawInput"], json!({"CommandLine": "ls", "host": "box"}));

        // 泛化的 `MCP Tool xxx` 标题换成内层参数 JSON，前端 toolSummary 才抽得出 url 等关键字段。
        let mut nav = json!({"name": "call_mcp_tool", "kind": "execute", "title": "MCP Tool browser_navigate",
            "rawInput": {"ServerName": "meowo", "ToolName": "browser_navigate", "Arguments": {"url": "https://example.com"}}});
        antigravity_normalize(&mut nav);
        assert_eq!(nav["title"], r#"{"url":"https://example.com"}"#);

        // 急加载形态的 `mcp_meowo_<工具>` 也换成统一名。
        let mut eager = json!({"name": "mcp_meowo_show_html", "kind": "execute", "rawInput": {"html": "<p>x</p>"}});
        antigravity_normalize(&mut eager);
        assert_eq!(eager["name"], "mcp__meowo__show_html");
        assert_eq!(eager["kind"], "other");
    }
}
