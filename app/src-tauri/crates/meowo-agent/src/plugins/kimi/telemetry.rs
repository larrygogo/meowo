//! kimi-code 会话记录解析。kimi 的 Stop hook **不带** AI 正文（只有 session_id/cwd），
//! 故需从会话的 `agents/main/wire.jsonl` 里读最近一条 AI 文本。
//!
//! wire.jsonl 结构（kimi-code 0.19.2 实测）：每行一个事件，AI 正文在
//! `type="context.append_loop_event"` 且 `event.type="content.part"` 且 `event.part.type="text"`
//! 的 `event.part.text` 里（`part.type="think"` 是思考过程：聊天窗口展示，但不计入最终 AI 正文）。
//! 用户输入则是 `type="turn.prompt"`
//! 或 `type="context.append_message"` 且 `message.role="user"`——遇到即清空缓冲，使最终缓冲恰为
//! 「最后一条用户输入之后的 AI 文本」。用户消息里的 `image_url` part（粘贴图片，blobref 指向
//! wire.jsonl 旁的 `blobs/<sha>`，或内嵌 data: URL）由 [`user_message_text`] 落盘后补
//! `[Image: source: …]` 引用行，与 claude 侧形制一致。
//! 压缩完成的边界行是 `type="full_compaction.complete"`（映射成分隔条；begin/cancel 不映射，
//! 「正在压缩」的进行中指示由 PreCompact hook 通道负责）。

use std::path::{Path, PathBuf};

#[cfg(test)]
use crate::transcript::ChatItem;
use crate::transcript::{
    preview_text, SubagentOutcome, SubagentRef, SubagentSpec, SubagentStream, ToolDetail,
    ToolFacts, ToolKind, TranscriptEvent, TranscriptInfo, TranscriptParser, TranscriptSpec,
};

fn chat_id(prefix: &str, line: &str) -> String {
    let mut hash = crate::codec::FNV1A_OFFSET;
    crate::codec::fnv1a(&mut hash, line.as_bytes());
    format!("kimi-{prefix}-{hash:016x}")
}

/// epoch 毫秒 → ISO-8601 UTC 字符串（`2026-08-14T03:37:12.036Z`）。`ChatItem.timestamp`
/// 是字符串，claude 侧填的就是这种 ISO 形态，kimi 的数字时间统一转成同一表示。
/// 历法换算用 Howard Hinnant 的 civil_from_days（与 Unix 时间同样无闰秒），
/// 不为一个字段引整只时间库。
fn iso_from_epoch_ms(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3_600_000,
        rem / 60_000 % 60,
        rem / 1000 % 60,
        rem % 1000
    )
}

/// wire 行的时间。实档字段是 `time`（epoch 毫秒**数字**，kimi-code 0.19/0.2x 实测每行
/// 都带）；此前误读成 `timestamp`，所有 kimi 消息无时间（实拍回归）。ISO 字符串形态的
/// `timestamp` 保留成兼容兜底。
fn line_timestamp(value: &serde_json::Value) -> Option<String> {
    value
        .get("time")
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
        .map(iso_from_epoch_ms)
        .or_else(|| {
            value
                .get("timestamp")
                .and_then(|v| v.as_str())
                .map(str::to_string)
        })
}

fn value_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(|text| text.as_str()))
            .collect::<Vec<_>>()
            .join(""),
        other => other.to_string(),
    }
}

const DETAIL_TEXT_MAX_CHARS: usize = 16_000;

fn clip_detail(text: &str) -> (String, bool) {
    if text.chars().count() > DETAIL_TEXT_MAX_CHARS {
        (text.chars().take(DETAIL_TEXT_MAX_CHARS).collect(), true)
    } else {
        (text.to_string(), false)
    }
}

/// Kimi 的编辑参数与 Claude 同语义但路径叫 `path`。必须在这里落成结构化详情，
/// 前端的增删行数、diff 与语法高亮才有输入；此前 detail 恒为 None，只剩一行结果文案。
fn tool_detail(name: &str, input: Option<&serde_json::Value>) -> Option<ToolDetail> {
    let input = input?;
    if name == KIMI_SEND_IMAGE {
        return ToolDetail::image_from_args(input);
    }
    let text = |key: &str| input.get(key).and_then(|v| v.as_str()).map(str::to_string);
    let path = || text("path").or_else(|| text("file_path"));
    let num = |key: &str| {
        input
            .get(key)
            .and_then(|v| v.as_u64())
            .map(|v| v.min(u32::MAX as u64) as u32)
    };
    match name {
        "Write" => {
            let full = text("content")?;
            let lines = full.lines().count() as u32;
            let (content, truncated) = clip_detail(&full);
            Some(ToolDetail::Write {
                path: path()?,
                content,
                lines,
                truncated,
            })
        }
        "Edit" => {
            let (old, old_cut) = clip_detail(&text("old_string")?);
            let (new, new_cut) = clip_detail(&text("new_string")?);
            Some(ToolDetail::Edit {
                path: path()?,
                old,
                new,
                replace_all: input
                    .get("replace_all")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                truncated: old_cut || new_cut,
            })
        }
        "Bash" => Some(ToolDetail::Command {
            command: text("command")?,
            description: text("description"),
        }),
        "Read" => Some(ToolDetail::Read {
            path: path()?,
            offset: num("offset"),
            limit: num("limit"),
        }),
        // 本机实测入参：FetchURL {url}、WebSearch {query}。不给详情时摘要是整包 JSON。
        "FetchURL" => Some(ToolDetail::Web { url: Some(text("url")?), query: None, more: 0 }),
        "WebSearch" => Some(ToolDetail::Web { url: None, query: Some(text("query")?), more: 0 }),
        "Grep" | "Glob" => Some(ToolDetail::Search {
            pattern: text("pattern")?,
            path: path(),
            glob: text("glob"),
        }),
        _ => None,
    }
}

/// NotifyUser 的固定回执（本机 417 次调用全是这一句）。
const NOTIFY_USER_ACK: &str = "Update shown to the user.";

/// Kimi 的 NotifyUser 是回合中途写给用户的一段进展说明（参数 title 可选、message 必有，
/// 本机 451 次调用全是这个形状），不是要执行的操作。按工具行显示时摘要是整包 JSON，
/// 改成一段 Agent 发言：有标题就加粗放第一行。缺 message 时照旧按工具显示。
fn notify_user_text(name: &str, args: Option<&serde_json::Value>) -> Option<String> {
    if name != "NotifyUser" {
        return None;
    }
    let args = args?;
    let message = args.get("message").and_then(|v| v.as_str()).map(str::trim).filter(|text| !text.is_empty())?;
    let title = args.get("title").and_then(|v| v.as_str()).map(str::trim).filter(|text| !text.is_empty());
    Some(match title {
        Some(title) => format!("**{title}**\n\n{message}"),
        None => message.to_string(),
    })
}

/// Kimi 内置工具 → 语义类别（工具名取自本机 164 份主链 wire 的实际调用）。MCP 与其余
/// 内部工具（TaskOutput / NotifyUser / WaitFor…）为 Other。
fn tool_kind(name: &str) -> ToolKind {
    match name {
        "Bash" => ToolKind::Run,
        "Read" | "ReadMediaFile" => ToolKind::Read,
        "Write" => ToolKind::Write,
        "Edit" => ToolKind::Edit,
        "Grep" | "Glob" => ToolKind::Search,
        "FetchURL" | "WebSearch" => ToolKind::Web,
        "Agent" | "AgentSwarm" => ToolKind::Agent,
        "TodoList" => ToolKind::Todo,
        KIMI_SEND_IMAGE => ToolKind::Image,
        _ => ToolKind::Other,
    }
}

/// Meowo 发图工具在 kimi 里的全名（2.6.3 qualifyMcpToolName：`mcp__<服务器>__<工具>`）。
const KIMI_SEND_IMAGE: &str = "mcp__meowo__send_image";

/// 图片 mime → 扩展名。渲染端按扩展名认图（Message.tsx 的 IMAGE_EXTENSIONS），未知类型不落盘。
fn image_ext(mime: &str) -> Option<&'static str> {
    match mime {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        _ => None,
    }
}

/// 用户消息里 image_url part 的 url（kimi 实测是 camelCase 的 `imageUrl`，snake 形态兼容）。
fn image_part_url(part: &serde_json::Value) -> Option<&str> {
    if part.get("type").and_then(|t| t.as_str()) != Some("image_url") {
        return None;
    }
    part.get("imageUrl")
        .or_else(|| part.get("image_url"))
        .and_then(|u| u.get("url"))
        .or_else(|| part.get("url"))
        .and_then(|u| u.as_str())
}

/// 把用户消息里的图片 part 落成本地文件，返回可写进 `[Image: source: …]` 引用的绝对路径。
/// 两种 url 形态（kimi-code 0.2x 实测）：
///
/// - `blobref:<mime>;<sha256>`：正文在 wire.jsonl 旁的 `blobs/<sha256>`（无扩展名），读出复制
/// - `data:<mime>;base64,<data>`：内嵌 base64，解码落盘（同 claude 排队插图的处理）
///
/// 统一落在 `paste_root()/queued/`（asset 协议 scope 内，前端才能渲染缩略图），按内容 sha /
/// 行 id 命名做幂等——增量解析 reset 时会重放同一行。任何失败返回 None：正文照常显示，
/// 这张图退化为不显示。
fn mcp_image_url(part: &serde_json::Value) -> Option<String> {
    if let Some(url) = image_part_url(part) { return Some(url.to_string()); }
    if part.get("type").and_then(|v| v.as_str()) != Some("image") { return None; }
    if let Some(source) = part.get("source") {
        return Some(format!("data:{};base64,{}", source.get("media_type")?.as_str()?, source.get("data")?.as_str()?));
    }
    let mime = part.get("mimeType").or_else(|| part.get("mime_type")).or_else(|| part.get("media_type"))?.as_str()?;
    Some(format!("data:{mime};base64,{}", part.get("data")?.as_str()?))
}

fn tool_result_media(value: Option<&serde_json::Value>, wire_dir: Option<&Path>, base_id: &str) -> (Option<String>, Vec<String>) {
    let Some(value) = value else { return (None, Vec::new()) };
    let owned = match value { serde_json::Value::String(raw) => serde_json::from_str::<serde_json::Value>(raw).ok(), _ => None };
    let value = owned.as_ref().unwrap_or(value);
    let Some(parts) = value.as_array().or_else(|| value.get("content").and_then(|v| v.as_array())) else { return (None, Vec::new()) };
    let text = parts.iter().filter_map(|part| part.get("text").and_then(|v| v.as_str())).collect::<Vec<_>>().join("\n");
    let images = parts.iter().enumerate().filter_map(|(index, part)| {
        let url = mcp_image_url(part)?;
        // 回执里的图落进持久目录 `images/tool/`（按内容哈希），不再进会被清理的临时目录。
        let path = persist_image_url(wire_dir, base_id, index, &url, &persist_tool_image)?;
        Some(crate::images::image_ref_line(&path))
    }).collect();
    (Some(text), images)
}

/// 落盘方式：用户消息里的图仍进粘贴临时目录（与粘贴附件同生命周期），工具回执里的图进
/// 持久图片目录（见 [`persist_tool_image`]）。参数是 (文件名主干, 扩展名, 字节)。
type Persist<'a> = &'a dyn Fn(&str, &str, &[u8]) -> Option<PathBuf>;

fn persist_paste_image(stem: &str, ext: &str, bytes: &[u8]) -> Option<PathBuf> {
    crate::fsutil::persist_paste_bytes(stem, ext, bytes)
}

/// 工具回执内嵌图：按内容哈希存进 `images/tool/`，文件头不是图片就不收。
fn persist_tool_image(_stem: &str, _ext: &str, bytes: &[u8]) -> Option<PathBuf> {
    crate::images::store_bytes(crate::images::ImageKind::Tool, bytes).ok()
}

fn persist_image_url(
    wire_dir: Option<&Path>,
    base_id: &str,
    index: usize,
    url: &str,
    persist: Persist<'_>,
) -> Option<PathBuf> {
    use crate::fsutil::PASTE_MAX_BYTES;
    if let Some(rest) = url.strip_prefix("blobref:") {
        let (mime, sha) = rest.split_once(';')?;
        let ext = image_ext(mime)?;
        // sha 直接拼进文件名与路径，过滤成 hex，挡掉脏数据里的路径分隔符。
        let sha: String = sha
            .chars()
            .filter(|c| c.is_ascii_hexdigit())
            .take(128)
            .collect();
        if sha.is_empty() {
            return None;
        }
        let src = wire_dir?.join("blobs").join(&sha);
        let len = std::fs::metadata(&src).ok()?.len();
        if len == 0 || len > PASTE_MAX_BYTES as u64 {
            return None;
        }
        let bytes = std::fs::read(&src).ok()?;
        return persist(&format!("kimi-{sha}"), ext, &bytes);
    }
    if let Some(rest) = url.strip_prefix(KIMI_FILE_SCHEME) {
        return persist_kimi_file(wire_dir?, rest, persist);
    }
    if let Some(rest) = url.strip_prefix("data:") {
        let (mime, data) = rest.split_once(";base64,")?;
        let ext = image_ext(mime)?;
        let safe_id: String = base_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(64)
            .collect();
        if safe_id.is_empty() {
            return None;
        }
        // 编码后长度 ≈ 4/3 原始大小：先按编码长度挡超大 payload，再解码（同粘贴附件的写法）。
        if data.len() > PASTE_MAX_BYTES / 3 * 4 + 4 {
            return None;
        }
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data.as_bytes())
            .ok()?;
        return persist(&format!("kimi-{safe_id}-{index}"), ext, &bytes);
    }
    None
}

/// kimi 2.5 起粘贴图片的 url 形态（包内 `KIMI_FILE_SCHEME` / parseDaemonFileUrl：取 12 个
/// 字符后的部分，`?` 之后是查询串）。
const KIMI_FILE_SCHEME: &str = "kimi-file://";

/// `kimi-file://<文件 id>` 的正文有两处落点（本机 kimi 2.5.1 实样，2026-11-12）：
///
/// - 会话目录的 `media/<id>.<扩展名>`，旁边 `media/meta/<id>.json` 记着
///   `{"key":"<id>.png","mediaType":"image/png"}`。wire.jsonl 在 `<会话>/agents/<agent>/`，
///   所以会话目录是 wire 目录往上两级。
/// - 数据目录的 `files/<id>`（无扩展名，FileServiceImpl 的 `BLOB_SCOPE = "files"`），
///   数据目录是会话目录往上三级（`<数据目录>/sessions/<wd_…>/<会话>`）。
///
/// 只认图片：扩展名或文件头是 png/jpeg/gif/webp 才落盘。都找不到（kimi 会按期清理
/// `files/`）就返回 None，正文照常显示。
fn persist_kimi_file(wire_dir: &Path, rest: &str, persist: Persist<'_>) -> Option<PathBuf> {
    use crate::fsutil::PASTE_MAX_BYTES;
    let raw_id = rest.split('?').next().unwrap_or("");
    // id 直接拼进路径与文件名：只留 id 字符集，挡掉脏数据里的路径分隔符与 `..`。
    let id: String = raw_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(128)
        .collect();
    if id.is_empty() || id.len() != raw_id.len() {
        return None;
    }
    let read_image = |path: &Path| -> Option<(Vec<u8>, &'static str)> {
        let len = std::fs::metadata(path).ok()?.len();
        if len == 0 || len > PASTE_MAX_BYTES as u64 {
            return None;
        }
        let bytes = std::fs::read(path).ok()?;
        let ext = sniff_image_ext(&bytes)?;
        Some((bytes, ext))
    };
    let mut candidates: Vec<PathBuf> = Vec::new();
    let session = wire_dir.parent().and_then(Path::parent);
    for dir in [session, Some(wire_dir)].into_iter().flatten() {
        let media = dir.join("media");
        if let Some(key) = std::fs::read_to_string(media.join("meta").join(format!("{id}.json")))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|meta| meta.get("key").and_then(|k| k.as_str()).map(str::to_string))
        {
            // key 同样过滤：只接受 `<id>.<扩展名>`，不让 meta 把路径带出 media 目录。
            if key.strip_prefix(id.as_str()).is_some_and(|ext| {
                ext.starts_with('.') && ext[1..].chars().all(|c| c.is_ascii_alphanumeric())
            }) {
                candidates.push(media.join(key));
            }
        }
        for ext in ["png", "jpg", "jpeg", "gif", "webp"] {
            candidates.push(media.join(format!("{id}.{ext}")));
        }
    }
    if let Some(share) = session
        .and_then(Path::parent)
        .and_then(Path::parent)
        .and_then(Path::parent)
    {
        candidates.push(share.join("files").join(&id));
    }
    let (bytes, ext) = candidates.iter().find_map(|path| read_image(path))?;
    persist(&format!("kimi-{id}"), ext, &bytes)
}

/// 按文件头认图片格式（`files/<id>` 没有扩展名）。扩展名不可信时也以文件头为准。
fn sniff_image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

/// 用户消息正文 + 图片。kimi 把粘贴的图片记成 `image_url` part（blobref 指向 wire.jsonl 旁
/// 的 `blobs/<sha>`，或内嵌 data: URL），而 `value_text` 只拼 text part——图片被静默丢掉，
/// 纯图消息整条消失（实拍反馈：对话里看不到 kimi 会话的图）。这里把图片落盘后补
/// `[Image: source: …]` 行，与 claude 记录粘贴图片的形制一致，前端现成的缩略图链路直接接住。
fn user_message_text(
    value: Option<&serde_json::Value>,
    wire_dir: Option<&Path>,
    base_id: &str,
) -> String {
    let Some(value) = value else {
        return String::new();
    };
    let Some(parts) = value.as_array() else {
        return value_text(value);
    };
    let mut text = strip_hook_results(&strip_image_compression_notes(
        &parts
            .iter()
            .filter_map(|part| part.get("text").and_then(|text| text.as_str()))
            .collect::<Vec<_>>()
            .join(""),
    ));
    for (index, part) in parts.iter().enumerate() {
        let Some(url) = image_part_url(part) else {
            continue;
        };
        if let Some(path) = persist_image_url(wire_dir, base_id, index, url, &persist_paste_image) {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&format!("[Image: source: {}]", path.display()));
        }
    }
    text
}

/// 图片超限被压缩时，kimi 在用户正文里图片所在处插一段 `<system>Image compressed to fit
/// model limits: … </system>`（写给模型的，附原图路径），对话页会把它当用户原话显示（实拍
/// 反馈）。只剥这一种开头的 `<system>` 段，没有闭合标签就原样保留。
const IMAGE_COMPRESSION_NOTE: &str = "<system>Image compressed";

fn strip_image_compression_notes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(IMAGE_COMPRESSION_NOTE) {
        let Some(len) = rest[start..].find("</system>") else {
            break;
        };
        out.push_str(&rest[..start]);
        rest = &rest[start + len + "</system>".len()..];
    }
    out.push_str(rest);
    out
}

/// 提交 hook 带回的上下文（Meowo 的 lead 提醒等），kimi 以 `<hook_result hook_event="…">…</hook_result>`
/// 一段 text part 拼在用户原话前面写进记录（本机 wire 57 条）。那是写给模型的，不是用户说的话：
/// 修前对话页把整段 hook 文字当成用户消息显示（2026-11-17 实拍）。没有闭合标签就原样保留。
const HOOK_RESULT_OPEN: &str = "<hook_result";
const HOOK_RESULT_CLOSE: &str = "</hook_result>";

fn strip_hook_results(text: &str) -> String {
    if !text.contains(HOOK_RESULT_OPEN) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(HOOK_RESULT_OPEN) {
        let Some(len) = rest[start..].find(HOOK_RESULT_CLOSE) else {
            break;
        };
        out.push_str(&rest[..start]);
        rest = &rest[start + len + HOOK_RESULT_CLOSE.len()..];
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// 用户敲 `/技能名 参数` 激活技能时，kimi 不记用户输入的那一行，只记一条
/// `origin.kind=skill_activation` 的 turn.prompt，正文是整份技能说明（写给模型的，动辄
/// 上百行）。还原成用户实际敲的命令行；非用户斜杠触发的返回 None（整条不显示）。
/// 参数取自 `<kimi-skill-loaded … args="…">`，本机样本 args 全为空，非空时的转义形态
/// 未实测，取到下一个 `">` 为止。
fn skill_activation_command(value: &serde_json::Value) -> Option<String> {
    let origin = value.get("origin")?;
    if origin.get("trigger").and_then(|v| v.as_str()) != Some("user-slash") {
        return None;
    }
    let name = origin
        .get("skillName")
        .and_then(|v| v.as_str())
        .filter(|name| !name.is_empty())?;
    let body = value_text(value.get("input")?);
    let args = body
        .find("<kimi-skill-loaded ")
        .map(|start| &body[start..])
        .and_then(|tag| tag.find(" args=\"").map(|at| &tag[at + 7..]))
        .and_then(|rest| rest.find("\">").map(|end| rest[..end].trim()))
        .unwrap_or("");
    Some(if args.is_empty() {
        format!("/{name}")
    } else {
        format!("/{name} {args}")
    })
}

fn parse_events(line: &str, wire_dir: Option<&Path>) -> Vec<TranscriptEvent> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
        return Vec::new();
    };
    let timestamp = line_timestamp(&value);
    // 事件 id：宿主拿它当唯一身份（React key、水位线去重），整行内容哈希会让**内容相同
    // 的两行**必然同 id。loop 事件自带全局唯一且跨读取稳定的 `event.uuid`（kimi-code
    // 0.2x 实测；step.begin/end 成对共享 uuid，但那些行不产出事件），优先用它；其余行
    // 兜底整行哈希——行里带毫秒级 `time` 字段，跨回合的同文案行天然不同。
    let event_uuid = value
        .pointer("/event/uuid")
        .and_then(|v| v.as_str())
        .filter(|uuid| !uuid.is_empty());
    let stable_id = |prefix: &str| match event_uuid {
        Some(uuid) => format!("kimi-{prefix}-{uuid}"),
        None => chat_id(prefix, line),
    };
    match value.get("type").and_then(|v| v.as_str()).unwrap_or("") {
        // 用户按 Esc 打断主回合：kimi 记 `turn.ended reason=cancelled`（本机 164 份主链里 17 次）。
        // 画成与 claude 同款的中断分隔条，标明上方那轮不是自然结束。子代理的回合不算。
        "turn.ended"
            if value.get("reason").and_then(|v| v.as_str()) == Some("cancelled")
                && value
                    .get("agentId")
                    .and_then(|v| v.as_str())
                    .is_none_or(|id| id == "main") =>
        {
            vec![TranscriptEvent::Metadata {
                id: chat_id("interrupted", line),
                timestamp,
                kind: "interrupted".into(),
                compaction: None,
            }]
        }
        "turn.ended" => failure(&value)
            .map(|error| TranscriptEvent::TurnError {
                id: chat_id("error", line),
                timestamp,
                label: error.label,
                text: error.raw,
            })
            .into_iter()
            .collect(),
        "task.terminated" => {
            let info = value.get("info");
            let tool_call_id = info
                .and_then(|info| info.get("parentToolCallId"))
                .and_then(|v| v.as_str())
                .map(str::to_string);
            if info
                .and_then(|info| info.get("kind"))
                .and_then(|v| v.as_str())
                != Some("agent")
            {
                return Vec::new();
            }
            let Some(tool_call_id) = tool_call_id else {
                return Vec::new();
            };
            let failed = match info
                .and_then(|info| info.get("status"))
                .and_then(|v| v.as_str())
            {
                Some("completed") => false,
                Some("failed" | "lost" | "killed" | "cancelled") => true,
                _ => return Vec::new(),
            };
            // 后台 Agent 的启动 tool.result 永远写 running；task.terminated 才是结局。
            // 归回 parentToolCallId，让折叠卡与任务面板不必展开侧车也能收到终态。
            vec![TranscriptEvent::ToolResult {
                id: chat_id("subagent-terminal", line),
                timestamp,
                tool_call_id: Some(tool_call_id),
                subagent: Some(SubagentOutcome {
                    running: 0,
                    completed: usize::from(!failed) as u32,
                    failed: u32::from(failed),
                    background_running: false,
                    task_id: None,
                    interrupted: false,
                }),
                patch: None,
                text: String::new(),
                is_error: failed,
                facts: ToolFacts::default(),
            }]
        }
        "turn.prompt" => {
            let id = chat_id("user", line);
            // turn.prompt 也承载非用户输入（真机 main wire 统计：origin 为 task 的后台任务完成
            // 通知、skill_activation 的技能说明）。只点名处理这两种：子任务 wire 的首条
            // prompt 是 system_trigger，那是子任务侧车里该显示的任务描述，不能一并丢。
            match value.pointer("/origin/kind").and_then(|v| v.as_str()) {
                Some("task") => return Vec::new(),
                Some("skill_activation") => {
                    return skill_activation_command(&value)
                        .map(|text| TranscriptEvent::UserMessage {
                            id,
                            timestamp,
                            text,
                            interjected: false,
                            turn_id: None,
                        })
                        .into_iter()
                        .collect();
                }
                // 带 promptId 的用户提交一定紧跟一条 message.id 相同的 context.append_message
                // （本机 wire 398/398 条），那一条才是记录；这里不再出一条。修前两行靠「2 秒内同文」
                // 判成双写合一，结果 Kimi 真收了两遍的同一句（如 7ms 内连着两条「继续」，2026-11-17
                // 实拍）也被合成一条，对话页看不出重复；带 hook 文字的那条又因正文对不上合不掉。
                // 没有 promptId 的旧版照旧，交给通用层判双写。
                None | Some("user") if value.get("promptId").is_some_and(|id| id.is_string()) => {
                    return Vec::new();
                }
                _ => {}
            }
            let text = user_message_text(
                value
                    .get("input")
                    .or_else(|| value.get("prompt"))
                    .or_else(|| value.get("message")),
                wire_dir,
                &id,
            );
            (!text.trim().is_empty())
                .then_some(TranscriptEvent::UserMessage {
                    id,
                    timestamp,
                    text,
                    interjected: false,
                    turn_id: None,
                })
                .into_iter()
                .collect()
        }
        "context.append_message"
            if value
                .get("message")
                .and_then(|message| message.get("role"))
                .and_then(|role| role.as_str())
                == Some("user") =>
        {
            let Some(message) = value.get("message") else {
                return Vec::new();
            };
            // Kimi 也用 role=user 承载 system reminder、后台任务通知等内部注入。只排除明确
            // 标成非 user 的 origin；旧版没有 origin 的纯用户消息仍需兼容。
            if message
                .get("origin")
                .and_then(|origin| origin.get("kind"))
                .and_then(|kind| kind.as_str())
                .is_some_and(|kind| kind != "user")
            {
                return Vec::new();
            }
            let id = chat_id("user", line);
            let text = user_message_text(
                message.get("content").or_else(|| message.get("text")),
                wire_dir,
                &id,
            );
            // 回合进行中插入的话（steer）：kimi 给 origin 打 inTurn（包内 markInTurnOrigin），
            // 另写 turn.steer、不写 turn.prompt。标出来既给「回合中插入」角标，也让撤回的
            // 轮数计数跳过它——kimi 的 /undo 不把插话算一轮（isUndoAnchorOrigin）。
            let interjected = message
                .pointer("/origin/inTurn")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            (!text.trim().is_empty())
                .then_some(TranscriptEvent::UserMessage {
                    id,
                    timestamp,
                    text,
                    interjected,
                    turn_id: None,
                })
                .into_iter()
                .collect()
        }
        "context.append_loop_event" => {
            let Some(event) = value.get("event") else {
                return Vec::new();
            };
            let event_type = event.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if matches!(event_type, "tool.result" | "tool_result") {
                let output = event.get("output").or_else(|| event.pointer("/result/output")).or_else(|| event.get("result"));
                // NotifyUser 的回执：调用已经显示成一段发言（见 notify_user_text），这句固定回执不再单列。
                if output.and_then(|v| v.as_str()) == Some(NOTIFY_USER_ACK) {
                    return Vec::new();
                }
                let mut text = output.map(value_text).unwrap_or_default();
                let tool_call_id = event.get("callId").or_else(|| event.get("call_id")).or_else(|| event.get("toolCallId")).and_then(|v| v.as_str()).map(str::to_string);
                let id = event_uuid.map(|uuid| format!("kimi-result-{uuid}")).or_else(|| tool_call_id.as_ref().map(|id| format!("kimi-result-{id}"))).unwrap_or_else(|| chat_id("result", line));
                let (plain, images) = tool_result_media(output, wire_dir, &id);
                if !images.is_empty() {
                    if let Some(plain) = plain { text = plain; }
                    for image in images {
                        if !text.is_empty() { text.push('\n'); }
                        text.push_str(&image);
                    }
                }
                return vec![TranscriptEvent::ToolResult {
                    id,
                    timestamp,
                    tool_call_id,
                    subagent: KIMI_SUBAGENTS.detect_result(&text),
                    patch: None,
                    text,
                    is_error: event.get("isError").or_else(|| event.get("is_error")).or_else(|| event.pointer("/result/isError")).and_then(|v| v.as_bool()).unwrap_or(false),
                    facts: ToolFacts::default(),
                }];
            }
            let part = if event_type == "content.part" {
                event.get("part")
            } else if matches!(event_type, "tool.call" | "tool_call") {
                Some(event)
            } else {
                None
            };
            let Some(part) = part else { return Vec::new() };
            match part
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or(event_type)
            {
                "text" => part
                    .get("text")
                    .and_then(|v| v.as_str())
                    .filter(|text| !text.is_empty())
                    .map(|text| TranscriptEvent::AssistantChunk {
                        id: stable_id("assistant"),
                        timestamp,
                        text: text.to_string(),
                    })
                    .into_iter()
                    .collect(),
                "think" | "thinking" => part
                    .get("think")
                    .or_else(|| part.get("thinking"))
                    .or_else(|| part.get("text"))
                    .and_then(|v| v.as_str())
                    .filter(|text| !text.is_empty())
                    .map(|text| TranscriptEvent::ReasoningChunk {
                        id: stable_id("reasoning"),
                        timestamp,
                        text: text.to_string(),
                    })
                    .into_iter()
                    .collect(),
                "tool.call" | "tool_call" | "tool" => {
                    let name = part
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("tool")
                        .to_string();
                    let args = part
                        .get("input")
                        .or_else(|| part.get("arguments"))
                        .or_else(|| part.get("args"));
                    if let Some(text) = notify_user_text(&name, args) {
                        let id = part.get("toolCallId").or_else(|| part.get("id")).and_then(|v| v.as_str()).map(|id| format!("kimi-notify-{id}"));
                        return vec![TranscriptEvent::AssistantMessage { id: id.unwrap_or_else(|| stable_id("notify")), timestamp, text }];
                    }
                    let subagent = KIMI_SUBAGENTS.detect_call(&name, args);
                    vec![TranscriptEvent::ToolCall {
                        id: part
                            .get("id")
                            .or_else(|| part.get("callId"))
                            .or_else(|| part.get("toolCallId"))
                            .and_then(|v| v.as_str())
                            .map(str::to_string)
                            .unwrap_or_else(|| stable_id("tool")),
                        timestamp,
                        kind: tool_kind(&name),
                        name: name.clone(),
                        // 子任务的摘要取那句描述；否则整包 args（含上千字 prompt）会把摘要行淹掉。
                        summary: if name == KIMI_SEND_IMAGE {
                            crate::images::send_image_call(args.unwrap_or(&serde_json::Value::Null)).1
                        } else {
                            subagent
                                .as_ref()
                                .map(|call| call.description.clone())
                                .filter(|description| !description.is_empty())
                                .or_else(|| args.map(value_text))
                                .unwrap_or_default()
                        },
                        subagent,
                        detail: tool_detail(&name, args),
                        plan: part
                            .get("display")
                            .and_then(|display| display.get("plan"))
                            .and_then(|plan| plan.as_str())
                            .filter(|plan| !plan.trim().is_empty())
                            .map(str::to_string),
                    }]
                }
                _ => Vec::new(),
            }
        }
        // 压缩完成的边界。真实落盘序列：full_compaction.begin →（压缩进行期间零字节，
        // 进行中指示由 PreCompact hook 通道负责）→ usage.record → context.apply_compaction
        // → config.update → full_compaction.complete；手动压缩可 Esc 取消，取消时是
        // full_compaction.cancel。只映射 complete：apply_compaction 与 complete 同次出现，
        // 双映射会出两条分隔条。此前写的 "context.compact" / "context.compacted" 是引入时
        // 的推测名——在 kimi 0.26/0.29 二进制与 300 份真实 wire.jsonl 里均不存在，从未触发。
        "full_compaction.complete" => vec![TranscriptEvent::Metadata {
            id: chat_id("compact", line),
            timestamp,
            kind: "compact".into(),
            compaction: None,
        }],
        _ => Vec::new(),
    }
}

/// 撤回回放的行标记（kimi.exe 包内取证）：
/// - 一轮的起点 = `turn.prompt`，且 origin 是用户亲自发的（kind 缺省/`user`），或用户斜杠触发的
///   技能/插件命令（`trigger=user-slash`）——同包内 `isUndoAnchorTurnOrigin`。后台任务通知、
///   重试、注入不算；插话不写 turn.prompt（另写 turn.steer），天然不算。
/// - `/undo N` 追加三行：`agent.switched`（分支树）、`context.undo {count}`（给顺序读者的兼容行）、
///   `context.undone`。只认中间那行，分支树不必懂。
fn chat_line_mark(line: &str) -> Option<crate::ChatLineMark> {
    // 绝大多数行两样都不是：先按字面量筛，免得每行整解析一次 JSON。
    if !line.contains("\"turn.prompt\"") && !line.contains("\"context.undo\"") {
        return None;
    }
    let value = serde_json::from_str::<serde_json::Value>(line).ok()?;
    match value.get("type").and_then(|v| v.as_str())? {
        "context.undo" => value
            .get("count")
            .and_then(|v| v.as_u64())
            .filter(|count| *count > 0)
            .map(|count| crate::ChatLineMark::Undo(count as usize)),
        "turn.prompt" => {
            let origin = value.get("origin");
            let kind = origin.and_then(|o| o.get("kind")).and_then(|v| v.as_str());
            let trigger = origin
                .and_then(|o| o.get("trigger"))
                .and_then(|v| v.as_str());
            let anchor = match kind {
                None | Some("user") => true,
                Some("skill_activation" | "plugin_command") => trigger == Some("user-slash"),
                Some(_) => false,
            };
            anchor.then_some(crate::ChatLineMark::TurnStart)
        }
        _ => None,
    }
}

#[cfg(test)]
fn parse_chat_items(line: &str) -> Vec<ChatItem> {
    parse_chat_items_in(None, line)
}

#[cfg(test)]
fn parse_chat_items_in(wire_dir: Option<&Path>, line: &str) -> Vec<ChatItem> {
    parse_events(line, wire_dir)
        .into_iter()
        .map(ChatItem::from)
        .collect()
}

/// Kimi 的子任务侧车布局（kimi-code 0.2x 实测）：
///
/// ```text
/// sessions/<wd>/session_<id>/agents/main/wire.jsonl       ← 主流
/// sessions/<wd>/session_<id>/agents/agent-0/wire.jsonl    ← 子任务，同格式
/// sessions/<wd>/session_<id>/agents/agent-1/wire.jsonl
/// ```
///
/// 与 claude 不同，kimi **没有 meta 文件做外键**：主链 `Agent` 调用的归属只写在对应
/// `tool.result` 的**输出正文**里（`agent_id: agent-0` 这样的纯文本行）。故定位要回扫主流，
/// 找到该 callId 的结果再抠 id——正是这种差异让子任务能力必须落在插件而非共享路径。
pub struct KimiSubagents;
pub static KIMI_SUBAGENTS: KimiSubagents = KimiSubagents;

/// 紧跟 `key` 之后的取值（跳过 `:`/`=`/引号/空白），只取字母数字与 `-_`。
fn value_after(text: &str, key: &str) -> Option<String> {
    let rest = text.split(key).nth(1)?;
    let rest = rest.trim_start_matches([':', '=', '"', '\'', ' ', '\t']);
    let value: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    (!value.is_empty()).then_some(value)
}

/// kimi 的状态词 → 归一化的 `running` / `completed` / `failed`。
fn normalize_status(raw: &str) -> Option<&'static str> {
    match raw {
        "completed" | "done" | "success" => Some("completed"),
        "failed" | "error" | "cancelled" | "aborted" => Some("failed"),
        "running" | "not_ready" | "pending" | "queued" => Some("running"),
        _ => None,
    }
}

/// 从工具结果正文里抠出每个子任务的 (agent_id, 状态)。kimi 只以自然语言/XML 形式回吐
/// 这些信息，没有结构化字段：
///
/// - 单发 `Agent`：`agent_id: agent-0` 与 `status: running` 分行写在同一段里
/// - `AgentSwarm`：`<subagent mode="resume" agent_id="agent-3" outcome="completed">`，一份结果里多个
///
/// 两种写法都只认 `agent_id` 这个键（`task_id` 长得很像但不是它），并约束成
/// `agent-<字母数字>`，以免把正文里的其它词当成目录名。保序去重：分支顺序即此顺序。
fn agent_states_from_result(text: &str) -> Vec<(String, Option<String>)> {
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    // XML 形态：逐个 <subagent …> 标签，id 与 outcome 同在标签属性里，必须成对取。
    if text.contains("<subagent") {
        for chunk in text.split("<subagent").skip(1) {
            let attrs = chunk.split('>').next().unwrap_or("");
            let Some(id) = value_after(attrs, "agent_id") else {
                continue;
            };
            if !id.starts_with("agent-") || id.len() <= "agent-".len() {
                continue;
            }
            let status = value_after(attrs, "outcome")
                .as_deref()
                .and_then(normalize_status)
                .map(str::to_string);
            if !out.iter().any(|(seen, _)| *seen == id) {
                out.push((id, status));
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    // 纯文本形态（单发 Agent）：整段只描述一个子任务，且 `status:` 常写在 `agent_id:`
    // 之前，故从整段取状态而不是从 id 之后找。
    let status = value_after(text, "status")
        .as_deref()
        .and_then(normalize_status)
        .map(str::to_string);
    for chunk in text.split("agent_id").skip(1) {
        let rest = chunk.trim_start_matches([':', '=', '"', '\'', ' ', '\t']);
        let id: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        if !id.starts_with("agent-") || id.len() <= "agent-".len() {
            continue;
        }
        if !out.iter().any(|(seen, _)| *seen == id) {
            out.push((id, status.clone()));
        }
    }
    out
}

/// 取**最长的不含 JSON 转义字符**的片段当特征串：JSON 只转义 `"`、`\` 与控制字符，
/// 避开它们的片段必然在 wire.jsonl 里原样出现，于是无需解析整行就能做子串匹配。
///
/// 取最长而非开头：同一批派发的子任务常常共用一大段开场白（"调研 X 项目（工作目录 …）"），
/// 前缀切片会把它们全配到同一个目录上。最长片段落在各自的正文里，实测能唯一命中。
fn distinctive_slice(text: &str) -> Option<&str> {
    let mut best: Option<(usize, usize)> = None;
    let mut start = 0usize;
    let push = |start: usize, end: usize, best: &mut Option<(usize, usize)>| {
        if end > start && best.is_none_or(|(a, b)| end - start > b - a) {
            *best = Some((start, end));
        }
    };
    for (offset, c) in text.char_indices() {
        if c == '"' || c == '\\' || c.is_control() {
            push(start, offset, &mut best);
            start = offset + c.len_utf8();
        }
    }
    push(start, text.len(), &mut best);
    // 太短的特征串会误配到别的子任务上。
    best.filter(|(a, b)| b - a >= 24).map(|(a, b)| &text[a..b])
}

/// 读文件头部若干字节（lossy）。子 agent 的开场 prompt 在最前面几行，
/// 但其中的 systemPrompt 可能很大，故给足窗口。
fn read_head(path: &Path, limit: u64) -> Option<String> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(limit)
        .read_to_end(&mut buf)
        .ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// 侧车尾部的读取窗口。一条 `llm.request` 行会把整份工具表写进去（实测单行近 46 KiB），
/// 窗口必须远大于它，才能保证越过末尾那几条大行看到最后一次 `step.end`。
const TAIL_LIMIT: u64 = 512 * 1024;

impl KimiSubagents {
    // 日志里的 agent_id 是当前会话内的目录名。不能接收相对路径，也不能沿链接去另一个会话。
    fn wire_path(agents: &Path, id: &str) -> Option<PathBuf> {
        let suffix = id.strip_prefix("agent-")?;
        if suffix.is_empty() || !suffix.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')) {
            return None;
        }
        let path = agents.join(id).join("wire.jsonl");
        let expected = agents.canonicalize().ok()?.join(id).join("wire.jsonl");
        (path.canonicalize().ok()? == expected && path.is_file()).then_some(path)
    }

    fn stream(agents: &Path, id: &str, status: Option<String>) -> Option<SubagentStream> {
        let path = Self::wire_path(agents, id)?;
        let (tail, finished_at) = Self::tail_state(&path);
        Some(SubagentStream {
            time_window_ms: None,
            label: Some(id.to_string()),
            status: status.or(tail),
            finished_at,
            path,
        })
    }

    /// 从侧车尾部实测一条子任务流此刻的状态——主链回执还没落盘时的唯一来源。
    ///
    /// kimi 每一步收尾都写 `step.end`：`finishReason` 为 `tool_use` 说明它接着还要调工具
    /// （还在跑），其余（`end_turn` 等）就是这一轮结束。读不到任何 `step.end` 时返回 None，
    /// 交由调用方按「还在跑」处理——**不能**反过来把「没读到」当成已结束。
    ///
    /// 返回 (状态, 最后一次 `step.end` 的时刻)。
    fn tail_state(path: &Path) -> (Option<String>, Option<String>) {
        use std::io::{Read, Seek, SeekFrom};
        let Ok(mut file) = std::fs::File::open(path) else {
            return (None, None);
        };
        let Ok(len) = file.metadata().map(|meta| meta.len()) else {
            return (None, None);
        };
        let truncated = len > TAIL_LIMIT;
        if truncated && file.seek(SeekFrom::Start(len - TAIL_LIMIT)).is_err() {
            return (None, None);
        }
        let mut bytes = Vec::new();
        if file.read_to_end(&mut bytes).is_err() {
            return (None, None);
        }
        // JSONL 行可能含非法 UTF-8（截断的多字节），lossy 读避免整份作废（同 read_stream）。
        let text = String::from_utf8_lossy(&bytes);
        let mut lines = text.lines();
        // 超限时从中间切入，首行多半是半条 JSON，丢掉。
        if truncated {
            lines.next();
        }
        let mut state = (None, None);
        for line in lines {
            // 恢复旧分支后，到新一轮首个 step.end 之前不能沿用上一轮的结局。
            if !line.contains("step.end") && !line.contains("turn.prompt") {
                continue;
            }
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            if value["type"] == "turn.prompt" {
                state = (Some("running".to_string()), None);
                continue;
            }
            let Some(event) = value.get("event") else {
                continue;
            };
            if event.get("type").and_then(|v| v.as_str()) != Some("step.end") {
                continue;
            }
            let reason = event
                .get("finishReason")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let status = match reason {
                "tool_use" => "running",
                // 未知词按「这一轮结束了」算：finishReason 本就是收尾理由，把没见过的值
                // 当成还在跑，会让已经收工的子任务永远挂着转圈。异常收场另行认领。
                r if r.contains("error") || r.contains("abort") || r.contains("cancel") => "failed",
                _ => "completed",
            };
            state = (Some(status.to_string()), line_timestamp(&value));
        }
        state
    }

    /// 子任务还在跑时结果尚未写入，`agent_id` 无处可取——而这恰恰是用户最想看进度的时刻。
    /// 好在派发内容会原样出现在对应子 agent 的开场 prompt 里（fan-out 的每个 `item` 经
    /// `prompt_template` 渲染，单发 `Agent` 则是整段 `prompt`），据此反查目录。
    /// 按派发顺序返回，与 TUI 里的 001/002… 编号一致。
    fn locate_by_prompt(agents_dir: &Path, items: &[String]) -> Vec<SubagentStream> {
        /// 开场 prompt 在文件最前面；1 MiB 足以越过 systemPrompt。
        const HEAD_LIMIT: u64 = 1024 * 1024;
        let Ok(entries) = std::fs::read_dir(agents_dir) else {
            return Vec::new();
        };
        let mut heads: Vec<(String, PathBuf, String)> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_str()?.to_string();
                let path = Self::wire_path(agents_dir, &name)?;
                let head = read_head(&path, HEAD_LIMIT)?;
                Some((name, path, head))
            })
            .collect();
        // 目录名里的编号按数值排序，让同分数的匹配保持 agent-2 < agent-10。
        heads.sort_by_key(|(name, _, _)| {
            name.trim_start_matches("agent-")
                .parse::<u64>()
                .unwrap_or(u64::MAX)
        });
        let mut used = std::collections::HashSet::new();
        items
            .iter()
            .filter_map(|item| {
                let needle = distinctive_slice(item)?;
                let (name, path, _) = heads
                    .iter()
                    .find(|(name, _, head)| !used.contains(name) && head.contains(needle))?;
                used.insert(name.clone());
                // 走到这条路径只说明**结果**还没落盘——那是整批并行委派一起写的，不代表
                // 这一条还在跑。真状态去侧车尾部实测；读不出终结标记才算还在跑。
                let (status, finished_at) = Self::tail_state(path);
                Some(SubagentStream {
                    time_window_ms: None,
                    label: Some(name.clone()),
                    status: Some(status.unwrap_or_else(|| "running".to_string())),
                    finished_at,
                    path: path.clone(),
                })
            })
            .collect()
    }
}

impl SubagentSpec for KimiSubagents {
    fn detect_call(
        &self,
        tool_name: &str,
        input: Option<&serde_json::Value>,
    ) -> Option<SubagentRef> {
        // `Agent` 单发一个；`AgentSwarm` 一次派一批——两种形态：
        // fan-out（`items` 每项一个子任务）与 resume（`resume_agent_ids` 恢复既有的一批）。
        if !matches!(tool_name, "Agent" | "AgentSwarm") {
            return None;
        }
        let input = input?;
        let count = input
            .get("items")
            .and_then(|v| v.as_array())
            .map(|items| items.len())
            .or_else(|| {
                input
                    .get("resume_agent_ids")
                    .and_then(|v| v.as_object())
                    .map(|ids| ids.len())
            })
            .unwrap_or(1);
        Some(SubagentRef {
            description: input
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            agent_type: input
                .get("subagent_type")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            count: count.max(1) as u32,
        })
    }

    fn locate_streams(&self, main_transcript: &Path, tool_use_id: &str) -> Vec<SubagentStream> {
        // .../agents/main/wire.jsonl → .../agents/
        let Some(agents_dir) = main_transcript.parent().and_then(Path::parent) else {
            return Vec::new();
        };
        let Ok(main) = std::fs::read_to_string(main_transcript) else {
            return Vec::new();
        };
        let mut ids: Vec<(String, Option<String>)> = Vec::new();
        let mut fanout_items: Vec<String> = Vec::new();
        for line in main.lines() {
            // 只解析确实提到这个 callId 的行，避免为整份主流做全量 JSON 解析。
            if !line.contains(tool_use_id) {
                continue;
            }
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let Some(event) = value.get("event") else {
                continue;
            };
            let call_id = event
                .get("callId")
                .or_else(|| event.get("call_id"))
                .or_else(|| event.get("toolCallId"))
                .and_then(|v| v.as_str());
            if call_id != Some(tool_use_id) {
                continue;
            }
            match event.get("type").and_then(|v| v.as_str()) {
                // resume 形态的权威名单直接写在调用参数里，不必等结果。
                Some("tool.call" | "tool_call") => {
                    if let Some(resume) = event
                        .pointer("/args/resume_agent_ids")
                        .or_else(|| event.pointer("/input/resume_agent_ids"))
                        .and_then(|v| v.as_object())
                    {
                        // 恢复的一批在结果落盘前都在跑；真实结局稍后由结果覆盖。
                        ids.extend(
                            resume
                                .keys()
                                .map(|id| (id.clone(), Some("running".to_string()))),
                        );
                    }
                    // 派发内容：swarm 是 items 逐项，单发 Agent 是整段 prompt。
                    // 两者都用于「结果尚未写入时」按开场 prompt 反查目录。
                    match event
                        .pointer("/args/items")
                        .or_else(|| event.pointer("/input/items"))
                        .and_then(|v| v.as_array())
                    {
                        Some(items) => fanout_items.extend(
                            items
                                .iter()
                                .filter_map(|item| item.as_str())
                                .map(str::to_string),
                        ),
                        None => {
                            if let Some(prompt) = event
                                .pointer("/args/prompt")
                                .or_else(|| event.pointer("/input/prompt"))
                                .and_then(|v| v.as_str())
                            {
                                fanout_items.push(prompt.to_string());
                            }
                        }
                    }
                }
                // fan-out 形态的 id 只在结果里（`<subagent agent_id="agent-3">`）。
                Some("tool.result" | "tool_result") => {
                    if let Some(output) = event
                        .get("output")
                        .or_else(|| event.pointer("/result/output"))
                        .or_else(|| event.get("result"))
                        .map(value_text)
                    {
                        ids.extend(agent_states_from_result(&output));
                    }
                }
                _ => {}
            }
        }
        // 同一批 id 会被参数（resume）和结果各报一次。保序去重，并让**后出现**的状态胜出：
        // 参数只能说明"已派出"，结果才带真实结局。
        let mut merged: Vec<(String, Option<String>)> = Vec::new();
        for (id, status) in ids {
            match merged.iter_mut().find(|(seen, _)| *seen == id) {
                Some(entry) => {
                    if status.is_some() {
                        entry.1 = status;
                    }
                }
                None => merged.push((id, status)),
            }
        }
        // fan-out 的 agent_id 只写在结果里。swarm 仍在跑时结果还没落盘——正是用户最想看
        // 进度的时刻——只能靠开场 prompt 反查目录。
        if merged.is_empty() && !fanout_items.is_empty() {
            return Self::locate_by_prompt(agents_dir, &fanout_items);
        }
        merged
            .into_iter()
            .filter_map(|(id, status)| Self::stream(agents_dir, &id, status))
            .collect()
    }

    fn streams_for_threads(&self, main: Option<&Path>, ids: &[String]) -> Vec<SubagentStream> {
        let Some(agents) = main.and_then(Path::parent).and_then(Path::parent) else {
            return Vec::new();
        };
        let mut seen = std::collections::HashSet::new();
        ids.iter()
            .filter(|id| seen.insert(id.as_str()))
            .filter_map(|id| Self::stream(agents, id, None))
            .collect()
    }

    fn parse_stream_line(&self, line: &str) -> Vec<TranscriptEvent> {
        // 子 agent 的 wire.jsonl 与主流同格式，直接复用。子任务的「用户消息」是编排方
        // 的 prompt，不含粘贴图片，无需 blobref 的目录上下文。
        parse_events(line, None)
    }

    fn detect_result(&self, output: &str) -> Option<SubagentOutcome> {
        let states = agent_states_from_result(output);
        if states.is_empty() {
            return None;
        }
        let mut outcome = SubagentOutcome {
            running: 0,
            completed: 0,
            failed: 0,
            background_running: false,
            // kimi 的结局直接写在委派自己的回执里，不存在需要跨调用路由的场景。
            task_id: None,
            interrupted: false,
        };
        for (_, status) in &states {
            match status.as_deref() {
                Some("completed") => outcome.completed += 1,
                Some("failed") => outcome.failed += 1,
                // 没写状态的分支按「在跑」计——派出去了但还没有结局。
                _ => outcome.running += 1,
            }
        }
        Some(outcome)
    }
}

pub struct KimiTranscript;
pub static KIMI_TRANSCRIPT: KimiTranscript = KimiTranscript;

/// 看板轮询用的定位缓存：几个账号目录都要查一遍、比写入时间（见 [`session_dir`]），
/// 每 ~2 秒对每条 kimi 会话都做一遍太费；记 30 秒，与 codex 同口径。
static POLLED_WIRES: crate::transcript::PolledPaths =
    crate::transcript::PolledPaths::new(std::time::Duration::from_secs(30));

impl TranscriptSpec for KimiTranscript {
    fn new_parser(&self) -> Box<dyn TranscriptParser> {
        Box::new(KimiParser::default())
    }

    fn resolve_transcript_path_polled(&self, cwd: Option<&str>, session_id: &str) -> Option<PathBuf> {
        POLLED_WIRES.get_or_resolve(session_id, || self.resolve_transcript_path(None, cwd, session_id))
    }

    fn resolve_transcript_path(
        &self,
        transcript_path: Option<&str>,
        _cwd: Option<&str>,
        session_id: &str,
    ) -> Option<PathBuf> {
        transcript_path
            .map(PathBuf::from)
            .filter(|p| p.exists())
            .or_else(|| {
                session_dir(session_id)
                    .map(|dir| dir.join("agents").join("main").join("wire.jsonl"))
                    .filter(|path| path.exists())
            })
    }

    fn resolve_transcript_for_installation(
        &self,
        installation: &crate::Installation,
        _cwd: Option<&str>,
        session_id: &str,
    ) -> Option<PathBuf> {
        let dir = session_dir_in(&installation.data_dir, session_id)?;
        let path = dir.join("agents").join("main").join("wire.jsonl");
        path.exists().then_some(path)
    }

    /// kimi 自己的会话标题：`state.json` 的 `title`，只认它起的（`titleKind: generated`）
    /// 和用户改的（`custom` / `isCustomTitle`）。`replaceable` 是首句截出来的临时名，和
    /// Meowo 自己的临时标题同源，不采。
    fn resolve_title(
        &self,
        _transcript_path: Option<&str>,
        _cwd: Option<&str>,
        session_id: &str,
    ) -> Option<String> {
        let dir = session_dir(session_id)?;
        let text = std::fs::read_to_string(dir.join("state.json")).ok()?;
        let state: serde_json::Value = serde_json::from_str(&text).ok()?;
        kimi_state_title(&state)
    }

    fn parse_transcript_line(&self, line: &str) -> Vec<TranscriptEvent> {
        parse_events(line, None)
    }

    fn parse_transcript_line_in(&self, path: &Path, line: &str) -> Vec<TranscriptEvent> {
        // wire.jsonl 旁的 blobs/ 目录是用户图片 blobref 的解析基准。
        parse_events(line, path.parent())
    }

    fn agent_modes_from_line(&self, line: &str) -> Vec<crate::AgentMode> {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            return Vec::new();
        };
        match value.get("type").and_then(|v| v.as_str()).unwrap_or("") {
            "permission.set_mode" => value
                .get("mode")
                .and_then(|v| v.as_str())
                .map(|mode| vec![crate::AgentMode::new("permission", mode)])
                .unwrap_or_default(),
            "plan_mode.enter" => vec![crate::AgentMode::new("work", "plan")],
            // `plan_mode.cancel`：`/plan off` 与 Shift+Tab 关掉计划模式时写的是它，不是 exit
            // （kimi 2.5.1 包内回放器 `case "plan_mode.cancel": case "plan_mode.exit":` 同样
            // 落成 enabled:false；本机 wire.jsonl 实样 10 条，2026-11-12 取证）。只认 exit
            // 时标签停在「计划」，直到下次 enter/exit 才纠正。exit 留着：计划批准后仍写 exit。
            "plan_mode.exit" | "plan_mode.cancel" => {
                vec![crate::AgentMode::new("work", "default")]
            }
            _ => Vec::new(),
        }
    }

    fn chat_line_mark(&self, line: &str) -> Option<crate::ChatLineMark> {
        chat_line_mark(line)
    }

    fn default_agent_modes(&self) -> Vec<crate::AgentMode> {
        vec![
            crate::AgentMode::new("work", "default"),
            crate::AgentMode::new("permission", "manual"),
        ]
    }

    fn supports_chat(&self) -> bool {
        true
    }

    fn records_agent_modes(&self) -> bool {
        true
    }

    /// 长会话首开只解析尾部一屏。wire.jsonl 逐行独立解析（parse_events 只看本行与 blobs 目录），
    /// 跨行的撤回、双写判重由通用读取层回放，判不准时它自己扩窗。模式只来自三种 type
    /// （agent_modes_from_line），计划只来自工具调用的 `display.plan`，子串必在行内。
    fn tail_read(&self) -> Option<crate::transcript::TailRead> {
        Some(crate::transcript::TailRead {
            mode_markers: &[
                "permission.set_mode",
                "plan_mode.enter",
                "plan_mode.exit",
                "plan_mode.cancel",
            ],
            plan_markers: &["\"plan\""],
        })
    }

    fn subagents(&self) -> Option<&'static dyn SubagentSpec> {
        Some(&KIMI_SUBAGENTS)
    }

    fn supports_analysis(&self) -> bool {
        true
    }
}

/// kimi 的看板分析解析器：预览、主回合错误与正式完成时间。
///
/// 为什么非要有它：kimi 的 Stop hook 不带 AI 正文（见模块头），`last_ai_text` 要等一轮
/// 结束才落库——于是整个「正在干活」的时段里，卡片的 AI 动态行是空的，而同屏的 claude
/// 卡片都有（实拍：一条跑了五分钟的 kimi 卡只有「你」那一行）。看板的预览兜底走的正是
/// 这条分析路径，此前 `supports_analysis` 关着，兜底根本没接上。
///
/// 其余字段留空是**故意**的，不是没写完：
/// - `title`：标题仍从原生 state.json 读取；错误仅信任主 agent 的 turn.ended 结构化失败，
///   不从正文或重试提示猜测，避免把短暂重试也标成最终失败。
/// - `busy_subagents`：那是给「主回合停了但后台还在跑」用的。kimi 的 `AgentSwarm` 是主
///   agent 阻塞等结果，委派期间主回合本就是 working，不存在这个错判窗口。
#[derive(Default)]
struct KimiParser {
    /// 正在累积的那条 assistant 消息的事件 id。kimi 的正文按 `content.part` 逐块落盘，
    /// 同一条消息的块共享 id——换 id 即换消息，从头累积。
    chunk_id: Option<String>,
    text: String,
    error: Option<crate::transcript::TurnError>,
    completed_at: Option<i64>,
    /// 主回合结束时间，不分原因（见 `TranscriptInfo::ended_at`）。
    ended_at: Option<i64>,
    /// 每条 `usage.record` 是一次模型调用的花费（含 `usageScope:"session"` 的压缩请求），逐条相加。
    tokens: crate::transcript::TokenTotals,
    /// `tokens` 按时间分桶。
    timeline: crate::transcript::TokenTimeline,
}

impl KimiParser {
    fn fold_usage(&mut self, line: &str) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            return;
        };
        if v.get("type").and_then(|t| t.as_str()) != Some("usage.record") {
            return;
        }
        let Some(u) = v.get("usage") else { return };
        let g = |k: &str| u.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
        let call = [g("inputOther"), g("inputCacheRead"), g("inputCacheCreation"), g("output")];
        self.tokens.add_call(call[0], call[1], call[2], call[3]);
        if let Some(ms) = v.get("time").and_then(|x| x.as_i64()) {
            self.timeline.add(ms, call);
            self.tokens.last_call_ms = Some(ms);
        }
    }
}

// 2.5.3 隔离探针在连接失败时写下 turn.ended/error；按结构判断，避免正文提到错误时误报。
fn failure(value: &serde_json::Value) -> Option<crate::transcript::TurnError> {
    if value.get("reason").and_then(|v| v.as_str()) != Some("failed")
        || value
            .get("agentId")
            .and_then(|v| v.as_str())
            .is_some_and(|id| id != "main")
    {
        return None;
    }
    let error = value.get("error")?;
    let code = error
        .get("code")
        .and_then(|v| v.as_str())
        .unwrap_or("provider.error");
    let status = error
        .pointer("/details/statusCode")
        .and_then(|v| v.as_u64());
    // 本机实拍：413 请求体过大时 message 是空串。此前整条失败被吞，出错卡和侧栏都不出，
    // 会话静静停着。有状态码就拿它当原文。
    let raw = match error
        .get("message")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        Some(message) => message.to_string(),
        None => format!("HTTP {}", status?),
    };
    // 不可重试的 400/413：接口拒收的是上下文本身（实拍：Kimi 自己读了动图 webp 后
    // 「Invalid request Error」连错 5 次；image_url blob 不存在连错 6 次）。重发同一段
    // 上下文必然再错，单独成类，出错卡据此不给「继续」、改给「新开会话」。
    let rejected = error.get("retryable").and_then(|v| v.as_bool()) == Some(false)
        && matches!(status, Some(400 | 413));
    let label = if code.contains("connection") {
        "无法连接 API"
    } else if code.contains("auth") {
        "认证失败"
    } else if rejected {
        "请求被拒"
    } else {
        "API 请求出错"
    };
    Some(crate::transcript::TurnError {
        label: label.into(),
        raw,
        fingerprint: format!("kimi:{code}"),
    })
}

#[cfg(test)]
mod compatibility_errors {
    use super::*;

    #[test]
    fn completed_main_turn_is_cleared_only_by_the_next_main_turn() {
        let mut parser = KimiParser::default();
        parser.fold_line(r#"{"type":"turn.ended","agentId":"main","reason":"completed","time":1794802683220}"#);
        assert_eq!(parser.to_info().completed_at, Some(1794802683220));
        parser.fold_line(r#"{"type":"turn.prompt","agentId":"agent-1","time":1794802683221}"#);
        parser.fold_line(r#"{"type":"turn.ended","agentId":"agent-1","reason":"failed","time":1794802683222}"#);
        assert_eq!(parser.to_info().completed_at, Some(1794802683220));
        parser.fold_line(r#"{"type":"turn.prompt","agentId":"main","time":1794802683223}"#);
        assert_eq!(parser.to_info().completed_at, None);
        parser.fold_line(r#"{"type":"turn.ended","agentId":"agent-1","reason":"completed","time":1794802683224}"#);
        assert_eq!(parser.to_info().completed_at, None);
    }

    /// 自发回合以失败结束（实测场景：模型返回 503）：没有 `completed_at`，但要有不分原因的结束时间，
    /// 对话界面凭它收掉 agent 自己开的回合；下一个主回合开始即清空，子 agent 的结束不算。
    #[test]
    fn failed_main_turn_still_records_end_time() {
        let mut parser = KimiParser::default();
        parser.fold_line(r#"{"type":"turn.ended","agentId":"main","turnId":3,"reason":"failed","error":{"code":"provider.api_error","message":"Service Unavailable","details":{"statusCode":503}},"time":1794802683300}"#);
        let info = parser.to_info();
        assert_eq!((info.completed_at, info.ended_at), (None, Some(1794802683300)));
        parser.fold_line(r#"{"type":"turn.ended","agentId":"agent-1","reason":"completed","time":1794802683400}"#);
        assert_eq!(parser.to_info().ended_at, Some(1794802683300));
        parser.fold_line(r#"{"type":"turn.prompt","agentId":"main","time":1794802683500}"#);
        assert_eq!(parser.to_info().ended_at, None);
        parser.fold_line(r#"{"type":"turn.ended","agentId":"main","reason":"completed","time":1794802683600}"#);
        let info = parser.to_info();
        assert_eq!((info.completed_at, info.ended_at), (Some(1794802683600), Some(1794802683600)));
    }

    #[test]
    fn completion_requires_an_explicit_reason_and_valid_timestamp() {
        for ending in [
            r#"{"type":"turn.ended","reason":"completed"}"#,
            r#"{"type":"turn.ended","reason":"completed","time":0}"#,
            r#"{"type":"turn.ended","reason":"completed","time":-1}"#,
            r#"{"type":"turn.ended","reason":"completed","time":"100"}"#,
            r#"{"type":"turn.ended","reason":"cancelled","time":100}"#,
            r#"{"type":"turn.ended","reason":"failed","time":100}"#,
            r#"{"type":"turn.ended","reason":"unknown","time":100}"#,
        ] {
            let mut parser = KimiParser::default();
            parser.fold_line(r#"{"type":"turn.ended","reason":"completed","time":50}"#);
            parser.fold_line(ending);
            assert_eq!(parser.to_info().completed_at, None, "{ending}");
        }
    }

    #[test]
    fn compatibility_kimi_failure_is_reported_then_cleared() {
        let mut parser = KimiParser::default();
        parser.fold_line(r#"{"type":"turn.ended","agentId":"main","reason":"failed","error":{"code":"provider.connection_error","message":"Connection error.","name":"APIConnectionError","retryable":true}}"#);
        assert!(parser.to_info().error.is_some());
        parser.fold_line(r#"{"type":"turn.prompt","input":[{"type":"text","text":"retry"}]}"#);
        assert!(parser.to_info().error.is_none());
        parser.fold_line(r#"{"type":"turn.ended","agentId":"main","reason":"failed","error":{"code":"provider.rate_limit","message":"limit"}}"#);
        assert!(parser.to_info().error.is_some());
        parser.fold_line(r#"{"type":"turn.ended","agentId":"main","reason":"finished"}"#);
        assert!(parser.to_info().error.is_none());
    }

    #[test]
    fn compatibility_kimi_retry_text_and_subagent_failure_do_not_mark_main_failed() {
        let mut parser = KimiParser::default();
        parser.fold_line(r#"{"type":"turn.step.retrying","error_name":"APIConnectionError","error_message":"Connection error."}"#);
        parser.fold_line(r#"{"type":"turn.ended","agentId":"agent-1","reason":"failed","error":{"code":"provider.connection_error","message":"Connection error."}}"#);
        assert!(parser.to_info().error.is_none());
        assert!(parse_events(r#"{"type":"turn.ended","agentId":"agent-1","reason":"failed","error":{"code":"provider.connection_error","message":"Connection error."}}"#, None).is_empty());
        let events = parse_events(
            r#"{"type":"turn.ended","agentId":"main","reason":"failed","error":{"code":"provider.connection_error","message":"Connection error."}}"#,
            None,
        );
        assert!(
            matches!(events.as_slice(), [TranscriptEvent::TurnError { label, .. }] if label == "无法连接 API")
        );
    }

    fn turn_error_of(line: &str) -> Option<(String, String)> {
        match parse_events(line, None).as_slice() {
            [TranscriptEvent::TurnError { label, text, .. }] => Some((label.clone(), text.clone())),
            _ => None,
        }
    }

    /// 真实 wire（kimi-code 2.6.1）：Kimi 自己读了动图 webp 后每轮都 400，重发必错。
    /// 对话流和侧栏都要标成「请求被拒」，出错卡据此改给「新开会话」。
    #[test]
    fn compatibility_kimi_non_retryable_400_is_request_rejected() {
        let samples = [
            r#"{"type":"turn.ended","agentId":"main","turnId":1,"reason":"failed","error":{"code":"provider.api_error","message":"Invalid request Error","name":"APIStatusError","details":{"statusCode":400,"requestId":null,"traceId":"8cb46f81222dc4b02f45827fec180e12","diagnostics":{"requestId":"8cb46f81222dc4b02f45827fec180e12"}},"retryable":false},"durationMs":730,"time":1794712270553}"#,
            r#"{"type":"turn.ended","agentId":"main","turnId":0,"reason":"failed","error":{"code":"provider.api_error","message":"Invalid request: failed to validate image_url content: blob ID k3.FvdBQWLEe1d9ZibiH6bKyO6wiX3u does not exist","name":"APIStatusError","details":{"statusCode":400,"requestId":null,"traceId":"e53bbe75ab544831f4e455aac5a81bf3"},"retryable":false},"durationMs":75,"time":1793866417860}"#,
        ];
        for line in samples {
            let (label, _) = turn_error_of(line).expect("出错卡");
            assert_eq!(label, "请求被拒");
            let mut parser = KimiParser::default();
            parser.fold_line(line);
            assert_eq!(parser.to_info().error.map(|e| e.label), Some("请求被拒".into()));
        }
        // 可重试的 400、未标 retryable 的 500 照旧是一般 API 错误；401 仍是认证失败。
        let retryable = r#"{"type":"turn.ended","agentId":"main","reason":"failed","error":{"code":"provider.api_error","message":"busy","details":{"statusCode":400},"retryable":true}}"#;
        assert_eq!(turn_error_of(retryable).unwrap().0, "API 请求出错");
        let server = r#"{"type":"turn.ended","agentId":"main","reason":"failed","error":{"code":"provider.api_error","message":"oops","details":{"statusCode":500},"retryable":false}}"#;
        assert_eq!(turn_error_of(server).unwrap().0, "API 请求出错");
        let auth = r#"{"type":"turn.ended","agentId":"main","turnId":0,"reason":"failed","error":{"code":"provider.auth_error","message":"401 A valid API key is required","name":"APIStatusError","details":{"statusCode":401,"requestId":null,"traceId":null},"retryable":false},"durationMs":28,"time":1793868198089}"#;
        assert_eq!(turn_error_of(auth).unwrap().0, "认证失败");
    }

    /// 真实 wire：413 请求体过大时 message 是空串。此前整条失败被吞，出错卡不出、侧栏不报错。
    #[test]
    fn compatibility_kimi_empty_message_failure_still_reported() {
        let line = r#"{"type":"turn.ended","agentId":"main","turnId":9,"reason":"failed","error":{"code":"provider.api_error","message":"","name":"APIStatusError","details":{"statusCode":413,"requestId":null,"traceId":null},"retryable":false},"durationMs":75,"time":1793866417860}"#;
        assert_eq!(
            turn_error_of(line),
            Some(("请求被拒".to_string(), "HTTP 413".to_string()))
        );
        let mut parser = KimiParser::default();
        parser.fold_line(line);
        assert!(parser.to_info().error.is_some());
        // 既没有 message 也没有状态码：仍不凭空造错。
        assert!(turn_error_of(r#"{"type":"turn.ended","agentId":"main","reason":"failed","error":{"code":"provider.api_error","message":""}}"#).is_none());
    }
}

impl TranscriptParser for KimiParser {
    fn exact_token_times(&mut self) {
        self.timeline = crate::transcript::TokenTimeline::exact();
    }
    fn fold_line(&mut self, line: &str) {
        if line.contains("\"usage.record\"") {
            self.fold_usage(line);
            return;
        }
        if line.contains("turn.ended") || line.contains("turn.prompt") {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(line) {
                if value
                    .get("agentId")
                    .and_then(|v| v.as_str())
                    .is_none_or(|id| id == "main")
                {
                    match value.get("type").and_then(|v| v.as_str()) {
                        Some("turn.prompt") => {
                            self.error = None;
                            self.completed_at = None;
                            self.ended_at = None;
                        }
                        Some("turn.ended") => {
                            self.error = failure(&value);
                            self.completed_at = (value.get("reason").and_then(|v| v.as_str())
                                == Some("completed"))
                                .then(|| value.get("time").and_then(|v| v.as_i64()))
                                .flatten()
                                .filter(|time| *time > 0);
                            self.ended_at = value
                                .get("time")
                                .and_then(|v| v.as_i64())
                                .filter(|time| *time > 0);
                        }
                        _ => {}
                    }
                }
            }
        }
        // 廉价预筛：AI 正文块只可能来自 `content.part` 事件，其余行不值得整行 serde 解析
        // （wire.jsonl 里工具调用/结果占绝大多数，且看板每轮轮询都要 fold 增量）。
        // kimi 若改了事件名，这里会**静默**失效——预览为空时先来核对这个字面量。
        if !line.contains("content.part") {
            return;
        }
        for event in parse_events(line, None) {
            let (id, text) = match event {
                TranscriptEvent::AssistantChunk { id, text, .. }
                | TranscriptEvent::AssistantMessage { id, text, .. } => (id, text),
                _ => continue,
            };
            if self.chunk_id.as_deref() != Some(id.as_str()) {
                self.chunk_id = Some(id);
                self.text.clear();
            }
            self.text.push_str(&text);
        }
    }

    fn to_info(&self) -> TranscriptInfo {
        TranscriptInfo {
            preview: preview_text(&self.text),
            error: self.error.clone(),
            completed_at: self.completed_at,
            ended_at: self.ended_at,
            tokens: Some(self.tokens).filter(|t| !t.is_empty()),
            token_timeline: self.timeline.clone(),
            ..TranscriptInfo::default()
        }
    }
}

/// kimi 在本机的实况（走哪个变体、数据目录/配置/凭据/可执行在哪）。变体表见
/// `meowo_agent::plugins::kimi`：新版 Node「Kimi Code」`~/.kimi-code` 优先，旧 Python 版
/// `kimi-cli` 的 `~/.kimi` 兼容（两者 hook 格式一致）；都没装则给出新版的默认落点。
/// 检测/接线/状态/账号凭据/会话读取全部经此一处解析路径。
pub fn kimi_install() -> Option<crate::Installation> {
    crate::registry::installation(crate::id::KIMI)
}

/// kimi 数据根。`kimi_install()` 的便捷取值——调用方只关心目录时用它。
pub fn kimi_share_dir() -> Option<PathBuf> {
    kimi_install().map(|i| i.data_dir)
}

/// Meowo 管理的 kimi profile 数据目录（每个 profile 根就是它的 `KIMI_CODE_HOME`，见
/// `plugins/kimi` 的 `PROFILE` 声明）。多账号会话的 `session_index.jsonl` 落在这些目录里，
/// 而 meowo-app 进程没有 `KIMI_CODE_HOME`——只查默认目录会让 profile 会话的
/// 改名/摘要/上下文全部静默落空，故会话目录查找必须把它们纳入候选。
/// 目录布局与 claude 侧 `managed_projects_dirs` 同源（`~/.meowo/profiles/<agent>/<id>`），
/// 数据根解析与目录枚举（含 symlink/junction 解引用）收敛在 `crate::managed_profile_dirs`。
fn managed_share_dirs() -> Vec<PathBuf> {
    crate::managed_profile_dirs(crate::id::KIMI.as_str())
}

/// kimi 的启动 argv（单元素：可执行绝对路径；找不到回退裸名 "kimi" 走 PATH）。
/// resume/launch 用：meowo-app 拉起的终端 PATH 未必含 kimi（或 kimi 是 shim/别名），故优先绝对路径，
/// 避免 wt/powershell「系统找不到指定的文件」。
pub fn kimi_launch_argv() -> Vec<String> {
    kimi_install()
        .map(|i| i.launch_argv())
        .unwrap_or_else(|| vec!["kimi".to_string()])
}

/// kimi 可执行是否真实落在某个已知位置（区别于 `kimi_launch_argv` 找不到时回退裸名）。
pub fn kimi_installed() -> bool {
    kimi_install().is_some_and(|i| i.is_launchable())
}

/// 从 `session_index.jsonl` 查 session_id 对应的会话目录（kimi 的目录名带哈希，靠此索引而非自己算）。
/// 查默认数据目录与全部受管 profile 目录。切号恢复会把会话目录拷进新账号，kimi 之后只写那份，
/// 所以几个目录都有时取里面文件最近写过的一份，不取第一个找到的。
/// reporter 由 profile 里的 kimi 派生时自带 `KIMI_CODE_HOME`，`kimi_share_dir()` 即命中；
/// meowo-app 没有该变量，profile 会话靠 `managed_share_dirs()` 兜底。
fn session_dir(session_id: &str) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    candidates.extend(kimi_share_dir());
    candidates.extend(managed_share_dirs());
    candidates
        .into_iter()
        .filter_map(|dir| session_dir_in(&dir, session_id))
        .max_by_key(|dir| newest_write(dir))
}

/// 目录里文件最近一次写入的时刻（往下看三层：对话日志在 `agents/main/wire.jsonl`）。
/// 目录自身的时间只在增删文件时变，追加写不算，所以要看文件。
fn newest_write(dir: &Path) -> Option<std::time::SystemTime> {
    fn walk(dir: &Path, depth: usize) -> Option<std::time::SystemTime> {
        std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .filter_map(|entry| {
                let meta = entry.metadata().ok()?;
                if meta.is_dir() {
                    (depth > 0).then(|| walk(&entry.path(), depth - 1)).flatten()
                } else {
                    meta.modified().ok()
                }
            })
            .max()
    }
    walk(dir, 3)
}

/// 在**某个**数据目录里查 session_id 的会话目录：先读 `session_index.jsonl`，查不到再扫
/// `sessions/*/<session-id>/`。
///
/// 扫目录这条兜底是给**跨账号搬过来的会话**用的：切账号时 meowo 只把会话目录整棵拷进新账号
/// （kimi 自己扫 `sessions/**` 就能 resume，实测见 plugins/kimi 的 `CROSS_ACCOUNT`），并不改
/// 目标账号的索引——索引里的 `sessionDir` 是**绝对路径**，替 kimi 编一条进去，等于拿我们的
/// 猜测去覆盖它自己维护的账本。没有这条兜底，搬过去的会话在新账号下读不到 transcript：
/// 对话页空白、上下文与改名一并静默落空。
fn session_dir_in(share_dir: &Path, session_id: &str) -> Option<PathBuf> {
    if let Some(dir) = session_dir_from_index(share_dir, session_id) {
        // 迁移后索引可能失效或仍指向旧账号，这两种情况都继续在本账号里找。
        if dir.is_dir() && matches!(
            (std::fs::canonicalize(share_dir), std::fs::canonicalize(&dir)),
            (Ok(root), Ok(path)) if path.starts_with(&root)
        ) {
            return Some(dir);
        }
    }
    // 会话目录名就是 session id（实测 session_index.jsonl：sessionDir 末段 == sessionId）。
    std::fs::read_dir(share_dir.join("sessions"))
        .ok()?
        .flatten()
        .map(|entry| entry.path().join(session_id))
        .find(|dir| dir.is_dir())
}

fn session_dir_from_index(share_dir: &Path, session_id: &str) -> Option<PathBuf> {
    let idx = share_dir.join("session_index.jsonl");
    let content = std::fs::read_to_string(idx).ok()?;
    for line in content.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if v.get("sessionId").and_then(|s| s.as_str()) == Some(session_id) {
            return v
                .get("sessionDir")
                .and_then(|s| s.as_str())
                .map(PathBuf::from);
        }
    }
    None
}

/// 从 wire.jsonl 提取的会话摘要。
#[derive(Debug, Default, PartialEq)]
pub struct WireSummary {
    /// 最近一条 AI 正文（最后一条用户输入之后拼接的 text 片段）。
    pub last_ai: Option<String>,
    /// 模型展示名（由模型 alias 映射，见 model_display）。
    pub model: Option<String>,
    /// 最近一次生效的模型别名（`config.update.modelAlias`）：读文件时据它到 config.toml
    /// 换成 `display_name`（纯解析阶段不碰文件系统）。
    pub model_alias: Option<String>,
    /// 当前思考程度：`config.update`（切换时写）与每次 `llm.request`（每回合都带）里的
    /// `thinkingEffort`，取最后一条（2.4.0 实测：high/max/on/off）。
    pub effort: Option<String>,
}

/// 模型 alias → 展示名。alias 形如 "kimi-code/kimi-for-coding"；取末段，已知模型映射成 kimi
/// 自己显示的名字，未知则用末段本身（不致空白）。
fn model_display(alias: &str) -> String {
    let last = alias.rsplit('/').next().unwrap_or(alias);
    match last {
        "kimi-for-coding" => "K2.7 Code".to_string(),
        // kimi CLI 底栏自己显示 "K3"。
        "k3" => "K3".to_string(),
        other => other.to_string(),
    }
}

/// 纯解析：从 wire.jsonl 文本取最近 AI 文本（拼接最后一回合的 text 片段、跳过 think）+ 模型展示名。
/// 便于单测，不碰文件系统。
pub fn parse_wire(content: &str) -> WireSummary {
    let mut buf = String::new();
    let mut model: Option<String> = None;
    let mut model_alias: Option<String> = None;
    let mut effort: Option<String> = None;
    for line in content.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let kind = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
        if kind == "config.update" || kind == "llm.request" {
            if let Some(level) = v.get("thinkingEffort").and_then(|x| x.as_str()) {
                effort = Some(level.to_string());
            }
        }
        match kind {
            // 新用户回合开始 → 清空，使最终缓冲只剩最后一回合的 AI 文本。
            "turn.prompt" => buf.clear(),
            "context.append_message" => {
                let role = v
                    .get("message")
                    .and_then(|m| m.get("role"))
                    .and_then(|r| r.as_str());
                if role == Some("user") {
                    buf.clear();
                }
            }
            "config.update" => {
                if let Some(a) = v.get("modelAlias").and_then(|m| m.as_str()) {
                    model = Some(model_display(a));
                    model_alias = Some(a.to_string());
                }
            }
            "context.append_loop_event" => {
                let part = v
                    .get("event")
                    .filter(|e| e.get("type").and_then(|t| t.as_str()) == Some("content.part"));
                let part = part.and_then(|e| e.get("part"));
                if part.and_then(|p| p.get("type")).and_then(|t| t.as_str()) == Some("text") {
                    if let Some(t) = part.and_then(|p| p.get("text")).and_then(|t| t.as_str()) {
                        buf.push_str(t);
                    }
                }
            }
            _ => {}
        }
    }
    let s = buf.trim();
    WireSummary {
        last_ai: (!s.is_empty()).then(|| s.to_string()),
        model,
        model_alias,
        effort,
    }
}

/// 小文件全量读的上限；超过则改头/尾有界读，避免长会话下每个 Stop 都全量读+解析（近 O(n²)）。
const FULL_READ_CAP: u64 = 512 * 1024;
/// 大文件时：头部读这么多取模型（config.update 在文件靠前），尾部读这么多取最近 AI 正文。
const HEAD_BYTES: u64 = 16 * 1024;
const TAIL_BYTES: u64 = 256 * 1024;
/// 重建待办时从尾部向前回溯的块数上限（每块 TAIL_BYTES，合计至多 1MB）。
/// 长会话里最后一次 TodoList 可能落在尾部窗口外，不回溯就重建不出；但不设上限
/// 等于变相全量读，正是 FULL_READ_CAP 要防的，故回溯也要有界。
const BACKTRACK_CHUNKS: u64 = 4;

/// 读文件 [offset, offset+len) 的原始字节。回溯扫描要按块拼接——若先逐块 lossy
/// 成 String 再拼，跨界的多字节 UTF-8 字符会被切碎。
fn read_range_bytes(path: &Path, offset: u64, len: u64) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = Vec::with_capacity(len.min(TAIL_BYTES) as usize);
    f.take(len).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// 读文件 [offset, offset+len) 字节为 lossy UTF-8（边界处的半截行交给 parse_wire 跳过）。
fn read_range(path: &Path, offset: u64, len: u64) -> Option<String> {
    read_range_bytes(path, offset, len).map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// 读某 kimi 会话的 wire.jsonl 并解析（定位失败/读失败返回 None）。
/// wire.jsonl 是只增的会话日志，长会话可达数 MB；模型在头部、最近 AI 正文在尾部，故大文件分别
/// 头/尾有界读，small 文件仍一次全读。set_last_ai_text 本就截断 200 字，尾部窗口足够。
pub fn read_summary(session_id: &str) -> Option<WireSummary> {
    let wire = session_dir(session_id)?
        .join("agents")
        .join("main")
        .join("wire.jsonl");
    let size = std::fs::metadata(&wire).ok()?.len();
    if size <= FULL_READ_CAP {
        return Some(with_display_name(parse_wire(
            &std::fs::read_to_string(&wire).ok()?,
        )));
    }
    let head = read_range(&wire, 0, HEAD_BYTES).unwrap_or_default();
    let tail = read_range(&wire, size.saturating_sub(TAIL_BYTES), TAIL_BYTES).unwrap_or_default();
    let tail_summary = parse_wire(&tail);
    let head_summary = parse_wire(&head);
    Some(with_display_name(WireSummary {
        // 模型**不只**在头部：会话中途 `/model` 切换会在文件后段再写一条 `config.update`
        // （实测尾部可见 `kimi-for-coding → k3 → kimi-for-coding` 这样的切换序列）。
        // 只读头部的话，切换后界面永远停在最初那个模型上。尾部优先、头部兜底。
        model: tail_summary.model.or(head_summary.model),
        model_alias: tail_summary.model_alias.or(head_summary.model_alias),
        // 每回合的 llm.request 都带档位，尾部窗口里几乎必有；头部兜底新会话。
        effort: tail_summary.effort.or(head_summary.effort),
        last_ai: tail_summary.last_ai,
    }))
}

/// 模型名换成 config.toml 里用户看到的 `display_name`（K3.1 Pro，而不是别名末段 k3.1-pro）：
/// kimi 自己的底栏与 /model 菜单都显示它，GUI 按钮也该一致，模型菜单的打勾才对得上。
/// 配置读不到或没写 display_name 时保留原映射。
fn with_display_name(mut summary: WireSummary) -> WireSummary {
    let display = summary.model_alias.as_deref().and_then(|alias| {
        let content = std::fs::read_to_string(kimi_install()?.config_path()).ok()?;
        super::parse_model_catalog(&content)
            .into_iter()
            .find(|entry| entry.id == alias && entry.label != alias)
            .map(|entry| entry.label)
    });
    if display.is_some() {
        summary.model = display;
    }
    summary
}

/// 从 wire.jsonl 文本取**最后一次**上下文占用 (used_tokens, model_alias)。
///
/// 两类记录，谁在后谁说了算：
/// - `usage.record`：used = inputOther + inputCacheRead + inputCacheCreation（≈ 该回合请求
///   发送时的 context 输入量）；output 不计。模型别名只从这里来。
/// - `token_counting.{measured,truncated,rebased,turn_recorded}` 的 `tokens`：kimi 2.5 起自己
///   的上下文计数，TUI 的 Context 读的就是它（包内回放器 `case "token_counting.*":
///   contextTokens = rec.tokens`）。压缩后写 `rebased`（实样 `"tokens":34584`），撤回后写
///   `truncated`（撤到底时 `"tokens":0`）。
///
/// `usageScope:"session"` 的 usage.record 跳过：那是压缩请求自己的花费（实样
/// `inputOther 263123`，紧跟着 context.apply_compaction），不是压缩后的上下文。修复前取到它，
/// 压缩后 Context% 一直停在压缩前的值，直到下一回合（本机 wire.jsonl，2026-11-12）。
/// 旧版没有 usageScope 和 token_counting，退回只看 usage.record，结果不变。
pub fn parse_context(content: &str) -> Option<(i64, String)> {
    let mut used: Option<i64> = None;
    let mut model: Option<String> = None;
    for line in content.lines() {
        // 先做廉价的子串筛，避免为整份日志做全量 JSON 解析。
        if !line.contains("usage.record") && !line.contains("token_counting.") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let kind = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
        if matches!(
            kind,
            "token_counting.measured"
                | "token_counting.truncated"
                | "token_counting.rebased"
                | "token_counting.turn_recorded"
        ) {
            if let Some(tokens) = v.get("tokens").and_then(|x| x.as_i64()) {
                used = Some(tokens.max(0));
            }
            continue;
        }
        if kind != "usage.record" {
            continue;
        }
        if v.get("usageScope").and_then(|x| x.as_str()) == Some("session") {
            continue;
        }
        let Some(u) = v.get("usage") else { continue };
        let field = |k: &str| u.get(k).and_then(|x| x.as_i64()).unwrap_or(0);
        used = Some(field("inputOther") + field("inputCacheRead") + field("inputCacheCreation"));
        model = Some(
            v.get("model")
                .and_then(|m| m.as_str())
                .unwrap_or("")
                .to_string(),
        );
    }
    // 没有任何 usage.record 时没有模型别名可算窗口，与旧行为一致返回 None。
    Some((used?, model?))
}

/// 读 config.toml 里 `[models."<alias>"]` 的 `max_context_size`；找不到回退 262144。
/// 逐行启发式解析（不引 toml 依赖，同 account/kimi.rs 既有范式）。
pub fn context_window(model_alias: &str) -> i64 {
    const FALLBACK: i64 = 262_144;
    let Some(inst) = kimi_install() else {
        return FALLBACK;
    };
    let Ok(content) = std::fs::read_to_string(inst.config_path()) else {
        return FALLBACK;
    };
    let want = format!("[models.\"{model_alias}\"]");
    let mut in_section = false;
    for line in content.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_section = t == want;
            continue;
        }
        if !in_section || t.starts_with('#') {
            continue;
        }
        if let Some(rest) = t.strip_prefix("max_context_size") {
            if let Some(after) = rest.trim_start().strip_prefix('=') {
                if let Ok(n) = after.trim().parse::<i64>() {
                    if n > 0 {
                        return n;
                    }
                }
            }
        }
    }
    FALLBACK
}

/// 读某 kimi 会话最近的上下文占用：wire.jsonl 尾部取最后一条 usage.record，used/window 算百分比。
/// 定位/读/解析失败返回 None。大文件尾部有界读（与 read_summary 同款）。
/// 从 wire.jsonl 文本取**最后一次** `TodoList` 调用的整份待办快照。
/// 状态词原样带出（kimi 写 `done`），归一化留给 DB 层。
pub fn parse_todos(content: &str) -> Option<Vec<crate::caps::TodoSnapshot>> {
    let mut last = None;
    for line in content.lines() {
        // 先做廉价的子串筛，避免为整份日志做全量 JSON 解析。
        if !line.contains("TodoList") {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let Some(event) = value.get("event") else {
            continue;
        };
        if !matches!(
            event.get("type").and_then(|v| v.as_str()),
            Some("tool.call" | "tool_call")
        ) || event.get("name").and_then(|v| v.as_str()) != Some("TodoList")
        {
            continue;
        }
        // 用 continue 而不是 `?`：某一行格式异常只该跳过它，不能让整个函数提前返回、
        // 把前面已经找到的快照一并丢掉。
        let Some(todos) = event
            .pointer("/args/todos")
            .or_else(|| event.pointer("/input/todos"))
            .and_then(|v| v.as_array())
        else {
            continue;
        };
        last = Some(
            todos
                .iter()
                .map(|todo| {
                    // 缺标题的行给占位文案保留（与 hook 侧 RawTodo 同口径）：静默丢掉会让
                    // 快照只剩部分行、进度计数失真——宁可占位，不可静默丢。
                    let content = todo
                        .get("title")
                        .or_else(|| todo.get("content"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("（未命名事项）");
                    crate::caps::TodoSnapshot {
                        content: content.to_string(),
                        status: todo
                            .get("status")
                            .and_then(|v| v.as_str())
                            .unwrap_or("pending")
                            .to_string(),
                    }
                })
                .collect(),
        );
    }
    last
}

/// 读某 kimi 会话当前的待办快照。整读上限内全读；超限从尾部按块回溯找最后一次
/// TodoList（见 [`read_todos_from_wire`]）。
pub fn read_todos(session_id: &str) -> Option<Vec<crate::caps::TodoSnapshot>> {
    let wire = session_dir(session_id)?
        .join("agents")
        .join("main")
        .join("wire.jsonl");
    read_todos_from_wire(&wire)
}

/// 从 wire.jsonl 文件重建待办快照。小文件全读；大文件只读尾部窗口不够——长会话里
/// 最后一次 TodoList 可能落在窗口外（之后只有正文/工具行），只读尾部会让重建变 no-op、
/// 陈旧清单继续挂。故从尾部按块（TAIL_BYTES 步进）向前回溯，找到含 TodoList 的最近一块
/// 即停；最多 BACKTRACK_CHUNKS 块，仍找不到就维持现状（None，不拿空清单覆盖 DB）。
/// 块边界可能切行：新块按**字节**拼在已扫区域前再整体解析，跨界行自然拼回完整；
/// 最早块的首行可能仍是半截，与 read_range 既有约定相同——半截行 JSON 解析失败被跳过。
fn read_todos_from_wire(wire: &Path) -> Option<Vec<crate::caps::TodoSnapshot>> {
    let size = std::fs::metadata(wire).ok()?.len();
    if size <= FULL_READ_CAP {
        return parse_todos(&std::fs::read_to_string(wire).ok()?);
    }
    let mut scanned: Vec<u8> = Vec::new();
    let mut start = size;
    for _ in 0..BACKTRACK_CHUNKS {
        let chunk_start = start.saturating_sub(TAIL_BYTES);
        let mut chunk = read_range_bytes(wire, chunk_start, start - chunk_start)?;
        chunk.extend_from_slice(&scanned);
        scanned = chunk;
        start = chunk_start;
        if let Some(todos) = parse_todos(&String::from_utf8_lossy(&scanned)) {
            return Some(todos);
        }
        // 已到文件头仍没找到：再回溯也没有新内容了。
        if start == 0 {
            break;
        }
    }
    None
}

pub fn read_context(session_id: &str) -> Option<crate::caps::ContextUsage> {
    let wire = session_dir(session_id)?
        .join("agents")
        .join("main")
        .join("wire.jsonl");
    let size = std::fs::metadata(&wire).ok()?.len();
    let text = if size <= FULL_READ_CAP {
        std::fs::read_to_string(&wire).ok()?
    } else {
        read_range(&wire, size.saturating_sub(TAIL_BYTES), TAIL_BYTES)?
    };
    let (used, model) = parse_context(&text)?;
    let window = context_window(&model);
    if window <= 0 {
        return None;
    }
    let pct = (used * 100 / window).clamp(0, 100);
    Some(crate::caps::ContextUsage {
        used_pct: pct,
        window,
        // usage.record 里就带着模型别名,顺手转成展示名带出——否则模型要等第一次 Stop
        // 才落库,新会话第一回合期间界面上一直是空的。
        model: (!model.is_empty()).then(|| model_display(&model)),
    })
}

/// `state.json` 里可采用的标题（见 KimiTranscript::resolve_title）。
fn kimi_state_title(state: &serde_json::Value) -> Option<String> {
    let kind = state.get("titleKind").and_then(|k| k.as_str());
    let custom = state.get("isCustomTitle").and_then(|c| c.as_bool()) == Some(true);
    if !(custom || matches!(kind, Some("generated") | Some("custom"))) {
        return None;
    }
    state
        .get("title")
        .and_then(|t| t.as_str())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// 把某 kimi 会话改成自定义标题：改写 session `state.json` 的 `title` + `isCustomTitle=true`
/// （后者阻止 kimi 之后用 AI 标题覆盖，与 claude 的 custom-title 同义），使 kimi 自身会话列表与
/// `kimi -r` 列表也显示新名。其余字段原样保留。写回走 [`crate::fsutil::write_atomic`]
/// （pid+序号临时名 + rename + 失败清理），避免与运行中的 kimi 并发写 state.json 撕裂，
/// 也避免并发改名互踩同一个固定临时名、崩溃后残留临时文件。定位/读/解析/写失败返回 false。
pub fn set_custom_title(session_id: &str, title: &str) -> bool {
    let Some(dir) = session_dir(session_id) else {
        return false;
    };
    let path = dir.join("state.json");
    let Ok(content) = std::fs::read_to_string(&path) else {
        return false;
    };
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&content) else {
        return false;
    };
    let Some(obj) = v.as_object_mut() else {
        return false;
    };
    obj.insert(
        "title".to_string(),
        serde_json::Value::String(title.to_string()),
    );
    obj.insert("isCustomTitle".to_string(), serde_json::Value::Bool(true));
    let Ok(s) = serde_json::to_string(&v) else {
        return false;
    };
    crate::fsutil::write_atomic(&path, &s).is_ok()
}

// ═══ 能力槽 ═══

pub struct KimiTelemetry;
pub static TELEMETRY: KimiTelemetry = KimiTelemetry;

impl crate::caps::TelemetryCap for KimiTelemetry {
    /// kimi 的 Stop hook 不带正文/模型 → 从 wire.jsonl 一次读出两者（避免双读）。
    fn stop_outputs(&self, ctx: &crate::caps::HookContext) -> crate::caps::StopOutputs {
        match read_summary(ctx.session_id) {
            Some(s) => crate::caps::StopOutputs {
                last_ai: s.last_ai,
                model: s.model,
                effort: s.effort,
            },
            None => crate::caps::StopOutputs::default(),
        }
    }

    fn read_context(&self, ctx: &crate::caps::HookContext) -> Option<crate::caps::ContextUsage> {
        read_context(ctx.session_id)
    }

    fn read_todos(&self, ctx: &crate::caps::HookContext) -> Option<Vec<crate::caps::TodoSnapshot>> {
        read_todos(ctx.session_id)
    }

    fn write_rename(&self, session_id: &str, _cwd: Option<&str>, title: &str) -> bool {
        set_custom_title(session_id, title)
    }

    fn resolves_transcript_title(&self) -> bool {
        true
    }

    fn transcript_title_generated(&self) -> bool {
        true
    }

    fn transcript(&self) -> Option<&'static dyn TranscriptSpec> {
        Some(&KIMI_TRANSCRIPT)
    }
}

#[cfg(test)]
mod tests {
    /// 面板浏览器截图的真实回执（本机 kimi 2.6.3 wire.jsonl 第 1626–1627 行，2026-11-20）：
    /// 图不内嵌，是 `kimi-file://f_mcp_…`，原图在会话目录的 `media/`。要复制进持久目录
    /// `images/tool/`——kimi 会清理会话、用户会删会话目录，历史里的截图不能跟着没。
    #[test]
    fn real_screenshot_result_kimi_file_is_copied_to_tool_dir() {
        let base = std::env::temp_dir().join(format!("meowo-kimi-shot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let session = base.join("sessions").join("wd_ai_b6af78c099d4").join("session_53a00519");
        let wire_dir = session.join("agents").join("main");
        std::fs::create_dir_all(&wire_dir).unwrap();
        std::fs::create_dir_all(session.join("media")).unwrap();
        let id = "f_mcp_f980f7aab6abcdeff69d197592491a66f3da600a904e74a2333398f06668ddb7";
        // 最小 JPEG 头（SOI + APP0 + SOF0 640×480），按文件头认图。
        let jpg = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x01, 0xE0, 0x02, 0x80, 0x03, 0x4B];
        std::fs::write(session.join("media").join(format!("{id}.jpg")), jpg).unwrap();
        let call = r#"{"type":"context.append_loop_event","agentId":"main","event":{"type":"tool.call","uuid":"a18e6f42-2156-4d21-9408-a24b9285c77b","turnId":"9","step":27,"stepUuid":"96e6e7e7","toolCallId":"tool_DGQwCfYv3EgrOv43OQe6TqNO","name":"mcp__meowo__browser_screenshot","args":{}},"time":1794812465279}"#;
        let result = format!(
            r#"{{"type":"context.append_loop_event","agentId":"main","event":{{"type":"tool.result","parentUuid":"a18e6f42-2156-4d21-9408-a24b9285c77b","toolCallId":"tool_DGQwCfYv3EgrOv43OQe6TqNO","result":{{"output":[{{"type":"image_url","imageUrl":{{"url":"kimi-file://{id}"}}}},{{"type":"text","text":"面板浏览器截图（57 KB）\n    "}},{{"type":"text","text":"Original attachment saved at: \"media/{id}.jpg\""}}],"durationMs":83}}}},"time":1794812465362}}"#
        );
        assert!(!super::parse_events(call, Some(&wire_dir)).is_empty());
        let events = super::parse_events(&result, Some(&wire_dir));
        let text = events
            .iter()
            .find_map(|e| match e {
                crate::transcript::TranscriptEvent::ToolResult { text, .. } => Some(text.clone()),
                _ => None,
            })
            .expect("应有回执");
        let line = text.lines().find(|l| l.starts_with("[Image: source: ")).unwrap_or_else(|| panic!("{text}"));
        let path = std::path::PathBuf::from(line.trim_start_matches("[Image: source: ").trim_end_matches(']'));
        assert!(path.starts_with(crate::images::images_root().unwrap().join("tool")), "{text}");
        // 会话目录删掉后副本还在（验收 #7）。
        let _ = std::fs::remove_dir_all(&base);
        assert!(path.exists());
    }

    /// 真机样本（2026-11-21，kimi 2.6.3 `kimi -p`，default_permission_mode=manual 下靠 config.toml
    /// 的 `[[permission.rules]]` 放行；探针目录前缀换成 C:\probe）。
    #[test]
    fn real_send_image_sample_parses_to_image_message() {
        let lines: Vec<&str> = include_str!("../../../tests/fixtures/chat-replay/kimi.probe-send-image.jsonl").lines().collect();
        let call = super::parse_events(lines[0], None);
        let Some(crate::transcript::TranscriptEvent::ToolCall { kind, summary, .. }) = call.first() else { panic!("{call:?}") };
        assert_eq!((*kind, summary.as_str()), (super::ToolKind::Image, "kimi 手动模式探针"));
        let result = super::parse_events(lines[1], None);
        let text = result
            .iter()
            .find_map(|e| match e {
                crate::transcript::TranscriptEvent::ToolResult { text, .. } => Some(text.clone()),
                _ => None,
            })
            .expect("应有回执");
        assert!(text.lines().any(|l| l == r"[Image: source: C:\probe\images\sent\0c6eebdca4b84ccf186723b705349400.png]"), "{text}");
    }

    /// 发图工具（`mcp__meowo__send_image`）→ Image 类，摘要是说明，详情带来源。
    #[test]
    fn send_image_call_maps_to_image_kind() {
        let call = r#"{"type":"context.append_loop_event","agentId":"main","event":{"type":"tool.call","uuid":"u1","turnId":"3","step":2,"toolCallId":"tool_img","name":"mcp__meowo__send_image","args":{"source":"C:/repo/out/chart.png","caption":"本周趋势"}},"time":1794812465279}"#;
        let events = super::parse_events(call, None);
        let Some(crate::transcript::TranscriptEvent::ToolCall { kind, summary, detail, .. }) = events.first() else {
            panic!("{events:?}")
        };
        assert_eq!(*kind, super::ToolKind::Image);
        assert_eq!(summary, "本周趋势");
        assert_eq!(
            detail,
            &Some(super::ToolDetail::Image { source: "C:/repo/out/chart.png".into(), caption: Some("本周趋势".into()) })
        );
    }

    #[test]
    fn browser_mcp_image_becomes_text_and_receipt_reference() {
        use serde_json::json;
        let value = json!({"content":[{"type":"text","text":"面板浏览器截图"},{"type":"image","mimeType":"image/jpeg","data":"/9j/wAARCAABAAEDASIAAhEBAxEB/9k="}]});
        let (plain, images) = super::tool_result_media(Some(&value), None, "kimi-browser-test");
        assert_eq!(plain.as_deref(), Some("面板浏览器截图"));
        assert_eq!(images.len(), 1);
        let path = images[0].split("[Image: source: ").nth(1).and_then(|rest| rest.strip_suffix(']')).map(std::path::PathBuf::from).unwrap();
        assert!(path.exists());
        // 回执图进持久目录 images/tool/，不再进会被清理的 $TEMP/meowo-paste。按内容哈希去重，
        // 别的测试可能存了同一张图，故不删。
        assert!(path.starts_with(crate::images::images_root().unwrap().join("tool")));
    }


    #[test]
    fn state_title_only_counts_generated_or_custom() {
        use serde_json::json;
        let title = super::kimi_state_title;
        assert_eq!(
            title(&json!({"title": "排查报错", "titleKind": "generated"})).as_deref(),
            Some("排查报错")
        );
        assert_eq!(
            title(&json!({"title": "我的名字", "titleKind": "custom", "isCustomTitle": true}))
                .as_deref(),
            Some("我的名字")
        );
        assert_eq!(
            title(&json!({"title": "旧版自定义", "isCustomTitle": true})).as_deref(),
            Some("旧版自定义")
        );
        // 首句截出来的临时名、没有标记的老会话：不采。
        assert_eq!(
            title(&json!({"title": "帮我看看这个报错", "titleKind": "replaceable"})),
            None
        );
        assert_eq!(title(&json!({"title": "老会话"})), None);
        assert_eq!(
            title(&json!({"title": "  ", "titleKind": "generated"})),
            None
        );
    }
    /// 跨账号搬过来的会话在目标账号里**没有索引条目**（索引是 kimi 自己维护的账本，
    /// `sessionDir` 还是绝对路径，我们不替它编）。没有扫目录这条兜底，搬过去的会话读不到
    /// transcript：对话页空白、上下文与改名一并静默落空。
    #[test]
    fn session_lookup_falls_back_to_scanning_when_the_index_has_no_entry() {
        let root = std::env::temp_dir().join(format!("kimi_scan_{}", std::process::id()));
        let session = format!("session_scan_{}", std::process::id());
        let dir = root.join("sessions/wd_proj_abc").join(&session);
        std::fs::create_dir_all(dir.join("agents/main")).unwrap();
        std::fs::write(dir.join("agents/main/wire.jsonl"), "{}\n").unwrap();

        // 索引压根不存在 → 扫 sessions/*/<session-id>/ 命中。
        assert_eq!(
            super::session_dir_in(&root, &session).as_deref(),
            Some(dir.as_path())
        );

        // 索引有条目时以它为准（kimi 的目录名带工作区哈希，靠索引而非自己算）。
        let indexed = root.join("sessions/wd_other_def").join(&session);
        std::fs::create_dir_all(&indexed).unwrap();
        std::fs::write(
            root.join("session_index.jsonl"),
            format!(
                "{{\"sessionId\":\"{session}\",\"sessionDir\":\"{}\"}}
",
                indexed.display().to_string().replace('\\', "/")
            ),
        )
        .unwrap();
        assert_eq!(
            super::session_dir_in(&root, &session).map(|p| p.to_string_lossy().replace('\\', "/")),
            Some(indexed.to_string_lossy().replace('\\', "/"))
        );

        // 搬过目录之后索引可能仍指向旧地址。
        std::fs::remove_dir(&indexed).unwrap();
        assert_eq!(super::session_dir_in(&root, &session), Some(dir));

        let _ = std::fs::remove_dir_all(&root);
    }

    use super::*;

    /// 选副本看的是对话日志（agents/main/wire.jsonl）的写入时间，不是会话目录顶层的 state.json。
    #[test]
    fn newest_write_looks_into_the_wire_log() {
        let root = std::env::temp_dir().join(format!("meowo-kimi-newest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.as_path();
        std::fs::create_dir_all(dir.join("agents/main")).unwrap();
        std::fs::write(dir.join("state.json"), "{}").unwrap();
        let state_at = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options().write(true).open(dir.join("state.json")).unwrap().set_modified(state_at).unwrap();
        std::fs::write(dir.join("agents/main/wire.jsonl"), "{}\n").unwrap();
        let wire_at = std::fs::metadata(dir.join("agents/main/wire.jsonl")).unwrap().modified().unwrap();
        assert_eq!(newest_write(dir), Some(wire_at));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 看板卡片的 AI 动态行（`preview`）。kimi 的 Stop hook 不带正文，跑动期间 DB 的
    /// `last_ai_text` 一直是空——预览兜底就是这条分析路径，`supports_analysis` 关着时
    /// 整个时段的卡片只有「你」那一行（实拍）。
    #[test]
    fn parser_previews_the_latest_assistant_text() {
        let part = |uuid: &str, kind: &str, field: &str, text: &str| {
            format!(
                r#"{{"type":"context.append_loop_event","time":1,"event":{{"type":"content.part","uuid":"{uuid}","part":{{"type":"{kind}","{field}":"{text}"}}}}}}"#
            )
        };
        let mut parser = KimiParser::default();
        // think 是思考过程，不是正文——聊天窗口展示它，卡片预览不该被它顶掉。
        parser.fold_line(&part("a", "think", "think", "内心戏"));
        assert_eq!(parser.to_info().preview, None);
        // 同一条消息按块落盘（uuid 相同）→ 拼起来。
        parser.fold_line(&part("b", "text", "text", "先看"));
        parser.fold_line(&part("b", "text", "text", "一下现状"));
        assert_eq!(parser.to_info().preview.as_deref(), Some("先看一下现状"));
        // 换 uuid = 换一条消息，从头累积，不与上一条串味。
        parser.fold_line(&part("c", "text", "text", "改完了"));
        assert_eq!(parser.to_info().preview.as_deref(), Some("改完了"));
    }

    /// 预筛的钉子：正文只可能来自 `content.part`，其余行整行跳过（wire.jsonl 里工具
    /// 调用/结果占绝大多数，看板每轮轮询都要 fold 增量）。kimi 改了事件名就会**静默**
    /// 失效，这条测试连同 `fold_line` 里的注释一起把那个字面量钉住。
    #[test]
    fn parser_skips_lines_that_cannot_carry_text() {
        let mut parser = KimiParser::default();
        parser.fold_line(r#"{"type":"turn.prompt","time":1,"input":"帮我看看"}"#);
        parser.fold_line(
            r#"{"type":"context.append_loop_event","time":2,"event":{"type":"tool.call","uuid":"t","name":"Read","input":{}}}"#,
        );
        assert_eq!(parser.to_info().preview, None);
    }

    /// 造一份 kimi 会话骨架：`agents/main/wire.jsonl` + 若干子 agent 侧车，返回主流路径。
    fn kimi_session(tag: &str, main_lines: &str, sidecars: &[(&str, String)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("kimi_probe_{}_{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let agents = root.join("agents");
        std::fs::create_dir_all(agents.join("main")).unwrap();
        let main = agents.join("main").join("wire.jsonl");
        std::fs::write(&main, main_lines).unwrap();
        for (name, body) in sidecars {
            std::fs::create_dir_all(agents.join(name)).unwrap();
            std::fs::write(agents.join(name).join("wire.jsonl"), body).unwrap();
        }
        main
    }

    fn agent_call(id: &str, prompt: &str) -> String {
        format!(
            r#"{{"type":"context.append_loop_event","event":{{"type":"tool.call","toolCallId":"{id}","name":"Agent","args":{{"subagent_type":"explore","description":"审查","prompt":"{prompt}"}}}},"time":1787811843000}}"#
        )
    }

    fn sidecar(prompt: &str, finish_reason: &str, time: i64) -> String {
        format!(
            concat!(
                r#"{{"type":"turn.prompt","input":[{{"type":"text","text":"{}"}}],"time":1787811843683}}"#,
                "\n",
                r#"{{"type":"context.append_loop_event","event":{{"type":"step.end","step":13,"finishReason":"{}"}},"time":{}}}"#,
                "\n",
            ),
            prompt, finish_reason, time
        )
    }

    const PROMPT_DONE: &str = "审查配置构建与依赖问题：CI 工作流与发布产物";
    const PROMPT_BUSY: &str = "审查 Rust 后端安全问题：命令注入与路径穿越";

    #[test]
    fn parity_kimi_journal_threads_show_progress_in_their_own_session() {
        use crate::transcript::{probe_subagent_threads, read_subagent_threads};
        let call = r#"{"type":"context.append_loop_event","event":{"type":"tool.call","toolCallId":"t","name":"Bash","args":{"command":"cargo test"}}}"#;
        let main = kimi_session("threads", "", &[
            ("agent-3", sidecar(PROMPT_DONE, "stop", 1787811844000)),
            ("agent-4", format!("{}{}\n", sidecar(PROMPT_BUSY, "tool_use", 1787811845000), call)),
            ("agent-5", sidecar("失败", "error", 1787811846000)),
        ]);
        let ids = ["agent-3", "agent-4", "agent-3", "agent-4/../agent-5", "main"].map(String::from);
        let runs = read_subagent_threads(&KIMI_TRANSCRIPT, Some(&main), &ids);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].status.as_deref(), Some("completed"));
        assert_eq!(runs[1].label.as_deref(), Some("agent-4"));
        let probe = probe_subagent_threads(&KIMI_TRANSCRIPT, Some(&main), &ids).unwrap();
        assert_eq!(probe.status, "running");
        assert_eq!(probe.activity.unwrap().name, "Bash");
        let probe = probe_subagent_threads(&KIMI_TRANSCRIPT, Some(&main), &["agent-5".into()]).unwrap();
        assert_eq!(probe.status, "failed");
        assert!(probe.finished_at.is_some());
        assert!(read_subagent_threads(&KIMI_TRANSCRIPT, None, &ids).is_empty());
        let incomplete = ["agent-3".into(), "agent-6".into()];
        let probe = probe_subagent_threads(&KIMI_TRANSCRIPT, Some(&main), &incomplete);
        assert!(!probe.is_some_and(|p| p.status == "completed"));
        std::fs::remove_dir_all(main.ancestors().nth(3).unwrap()).unwrap();
    }

    /// 并行委派的回执要等同一步里的工具**全部**跑完才一起写盘，先收工的子任务在主链上
    /// 毫无痕迹——实拍：4 个 explore 里 1 个已 Completed，进度面板仍是 0/4，四行耗时一律
    /// 按「委派时刻→现在」算。结局只能从侧车尾部的 `step.end` 实测。
    #[test]
    fn finished_parallel_subagent_reads_completed_from_sidecar_tail() {
        let main = kimi_session(
            "parallel",
            &format!(
                "{}\n{}\n",
                agent_call("tool_done", PROMPT_DONE),
                agent_call("tool_busy", PROMPT_BUSY)
            ),
            &[
                ("agent-0", sidecar(PROMPT_DONE, "end_turn", 1787812194269)),
                ("agent-1", sidecar(PROMPT_BUSY, "tool_use", 1787812037362)),
            ],
        );
        let done = crate::transcript::probe_subagent_state(&KIMI_TRANSCRIPT, &main, "tool_done");
        // `tool_use` = 这一步之后它还要接着调工具，也就是还在跑。
        let busy = crate::transcript::probe_subagent_state(&KIMI_TRANSCRIPT, &main, "tool_busy");
        assert_eq!(done.as_ref().map(|p| p.status.as_str()), Some("completed"));
        assert_eq!(busy.as_ref().map(|p| p.status.as_str()), Some("running"));
        // 结束时刻取自侧车最后一次 step.end：面板据此把耗时纠正成真实执行时长。
        assert_eq!(
            done.and_then(|p| p.finished_at).as_deref(),
            Some("2026-08-27T06:29:54.269Z")
        );
        // 还在跑的没有「结束时刻」可言——侧车尾部的时间只是最近一次落盘。
        assert_eq!(busy.and_then(|p| p.finished_at), None);
    }

    /// 主链回执一旦落盘就是权威结局：侧车尾部写着 `end_turn`（正常收尾），但结果里
    /// 标着 `failed`，实测不得把它翻回「完成」。
    #[test]
    fn landed_receipt_outcome_outranks_sidecar_tail() {
        let result = concat!(
            r#"{"type":"context.append_loop_event","event":{"type":"tool.result","#,
            r#""toolCallId":"tool_done","output":"<subagent agent_id=\"agent-0\" outcome=\"failed\">x</subagent>"}}"#
        );
        let main = kimi_session(
            "landed",
            &format!("{}\n{}\n", agent_call("tool_done", PROMPT_DONE), result),
            &[("agent-0", sidecar(PROMPT_DONE, "end_turn", 1787812194269))],
        );
        assert_eq!(
            crate::transcript::probe_subagent_state(&KIMI_TRANSCRIPT, &main, "tool_done")
                .map(|p| p.status),
            Some("failed".to_string())
        );
    }

    /// 读不出任何 `step.end` 时按「还在跑」处理——「没读到」不等于「已结束」，
    /// 反过来判会让刚派出去的子任务瞬间显示完成。
    #[test]
    fn sidecar_without_step_end_stays_running() {
        let main = kimi_session(
            "nostepend",
            &format!("{}\n", agent_call("tool_new", PROMPT_DONE)),
            &[(
                "agent-0",
                format!(
                    r#"{{"type":"turn.prompt","input":[{{"type":"text","text":"{PROMPT_DONE}"}}],"time":1787811843683}}"#
                ) + "\n",
            )],
        );
        assert_eq!(
            crate::transcript::probe_subagent_state(&KIMI_TRANSCRIPT, &main, "tool_new")
                .map(|p| p.status),
            Some("running".to_string())
        );
    }

    #[test]
    fn extracts_independent_permission_and_work_modes() {
        assert_eq!(
            KIMI_TRANSCRIPT
                .agent_modes_from_line(r#"{"type":"permission.set_mode","mode":"yolo"}"#,),
            vec![crate::AgentMode::new("permission", "yolo")]
        );
        assert_eq!(
            KIMI_TRANSCRIPT.agent_modes_from_line(r#"{"type":"plan_mode.enter"}"#),
            vec![crate::AgentMode::new("work", "plan")]
        );
        assert_eq!(
            KIMI_TRANSCRIPT.agent_modes_from_line(r#"{"type":"plan_mode.exit"}"#),
            vec![crate::AgentMode::new("work", "default")]
        );
    }

    /// kimi 2.5.1 关计划模式写 `plan_mode.cancel`（本机 wire.jsonl 实样，2026-11-12：
    /// `wd_account-manage…/session_dffeea20…` 里 enter → cancel → enter → exit）。
    /// 只认 exit 时标签停在「计划」。旧版的 exit 照认。
    #[test]
    fn plan_mode_cancel_returns_to_default_work_mode() {
        let lines = [
            r#"{"type":"plan_mode.enter","id":"donna-troy-blue-beetle-orphan","time":1784863257505}"#,
            r#"{"type":"plan_mode.cancel","time":1784863258011}"#,
        ];
        assert_eq!(
            KIMI_TRANSCRIPT.agent_modes_from_line(lines[0]),
            vec![crate::AgentMode::new("work", "plan")]
        );
        assert_eq!(
            KIMI_TRANSCRIPT.agent_modes_from_line(lines[1]),
            vec![crate::AgentMode::new("work", "default")]
        );
        // 尾读的模式标记必须含 cancel：长会话首开只读尾部，标记缺它就读不到最后一次关闭。
        let markers = KIMI_TRANSCRIPT
            .tail_read()
            .expect("kimi 声明尾读")
            .mode_markers;
        assert!(markers
            .iter()
            .any(|m| lines[1].contains(m) && m.contains("cancel")));
    }

    /// 从会话日志重建待办：取**最后一次** TodoList 的整份快照，状态词原样带出
    /// （kimi 写 `done`，归一化是 DB 层的事），标题字段 title/content 都认。
    #[test]
    fn parse_todos_takes_last_snapshot_and_keeps_agent_wording() {
        // wire.jsonl 是 JSONL：**每行必须是完整 JSON**，不能跨行。
        let wire = r#"
{"type":"context.append_loop_event","event":{"type":"tool.call","name":"TodoList","args":{"todos":[{"title":"旧的一条","status":"pending"}]}}}
{"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"text","text":"干活"}}}
{"type":"context.append_loop_event","event":{"type":"tool.call","name":"TodoList","args":{"todos":[{"title":"定位根因","status":"done"},{"title":"修复并验证","status":"in_progress"},{"content":"推送分支","status":"pending"}]}}}
"#;
        let todos = parse_todos(wire).expect("应读到待办快照");
        assert_eq!(
            todos
                .iter()
                .map(|t| (t.content.as_str(), t.status.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("定位根因", "done"),
                ("修复并验证", "in_progress"),
                ("推送分支", "pending"),
            ],
            "应取最后一次快照，且保留 agent 自己的状态词"
        );

        // 没有 TodoList 调用时返回 None——「读不到」不等于「清单为空」，
        // 上层据此保持 DB 现状，不能拿空列表覆盖 hook 已落好的数据。
        assert!(parse_todos(r#"{"type":"usage.record","model":"x"}"#).is_none());
    }

    /// 缺标题的行给占位文案保留（与 hook 侧同口径）：静默丢掉会让快照只剩部分行、
    /// 进度计数失真——宁可占位，不可静默丢。
    #[test]
    fn parse_todos_keeps_untitled_row_with_placeholder() {
        let wire = r#"{"type":"context.append_loop_event","event":{"type":"tool.call","name":"TodoList","args":{"todos":[{"status":"done"},{"title":"有标题","status":"pending"}]}}}"#;
        let todos = parse_todos(wire).expect("应读到待办快照");
        assert_eq!(todos.len(), 2);
        assert_eq!(todos[0].content, "（未命名事项）");
        assert_eq!(todos[0].status, "done");
        assert_eq!(todos[1].content, "有标题");
    }

    /// 造大 wire 的填充行：合法 JSON、不含 "TodoList"，只负责把文件垫过 FULL_READ_CAP。
    fn pad_wire(mut s: String, target: usize) -> String {
        let line = format!(
            "{{\"type\":\"context.append_loop_event\",\"event\":{{\"type\":\"content.part\",\"part\":{{\"type\":\"text\",\"text\":\"{}\"}}}}}}\n",
            "x".repeat(4096)
        );
        while s.len() < target {
            s.push_str(&line);
        }
        s
    }

    fn todo_line(title: &str, status: &str) -> String {
        format!(
            r#"{{"type":"context.append_loop_event","event":{{"type":"tool.call","name":"TodoList","args":{{"todos":[{{"title":"{title}","status":"{status}"}}]}}}}}}"#
        )
    }

    /// 回归（长会话）：wire 超 FULL_READ_CAP 且最后一次 TodoList 落在尾部窗口之外时，
    /// 重建不能是 no-op——从尾部按块回溯，找到最近一次快照即停。
    #[test]
    fn read_todos_backtracks_past_tail_window_for_last_snapshot() {
        let dir = std::env::temp_dir().join(format!("meowo-kimi-todos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wire = dir.join("wire.jsonl");
        // TodoList 在文件开头，之后垫 ~700KB 正文：超 FULL_READ_CAP，且距尾 700KB > TAIL_BYTES，
        // 修复前只读尾部 256KB 根本看不到它，打开对话窗的重建是 no-op。
        std::fs::write(
            &wire,
            pad_wire(
                format!("{}\n", todo_line("窗口外的旧待办", "done")),
                700 * 1024,
            ),
        )
        .unwrap();
        let todos = read_todos_from_wire(&wire).expect("应回溯找到窗口外的 TodoList");
        assert_eq!(todos.len(), 1);
        assert_eq!(todos[0].content, "窗口外的旧待办");
        assert_eq!(todos[0].status, "done");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 回溯不破坏「取最后一次」语义：尾部窗口里有更新的快照时，不能被更靠前的旧快照顶掉。
    #[test]
    fn read_todos_prefers_newest_snapshot_when_backtracking() {
        let dir =
            std::env::temp_dir().join(format!("meowo-kimi-todos-newest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wire = dir.join("wire.jsonl");
        let mut s = pad_wire(format!("{}\n", todo_line("旧的", "pending")), 600 * 1024);
        s.push_str(&todo_line("新的", "in_progress"));
        s.push('\n');
        std::fs::write(&wire, s).unwrap();
        let todos = read_todos_from_wire(&wire).expect("应读到待办快照");
        assert_eq!(todos.len(), 1);
        assert_eq!(todos[0].content, "新的");
        assert_eq!(todos[0].status, "in_progress");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 大文件里完全没有 TodoList → None（「读不到」不等于「清单为空」，上层保持 DB 现状）；
    /// TodoList 在回溯上限（BACKTRACK_CHUNKS 块）之外 → 同样 None，不为找它变相全量读。
    #[test]
    fn read_todos_none_when_missing_or_beyond_backtrack_limit() {
        let dir =
            std::env::temp_dir().join(format!("meowo-kimi-todos-none-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let no_todos = dir.join("wire-none.jsonl");
        std::fs::write(&no_todos, pad_wire(String::new(), 700 * 1024)).unwrap();
        assert!(read_todos_from_wire(&no_todos).is_none());

        // 1.3MB > FULL_READ_CAP + BACKTRACK_CHUNKS × TAIL_BYTES：TodoList 在回溯可达范围之外。
        let too_far = dir.join("wire-far.jsonl");
        std::fs::write(
            &too_far,
            pad_wire(format!("{}\n", todo_line("太远的", "done")), 1_300_000),
        )
        .unwrap();
        assert!(read_todos_from_wire(&too_far).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_context_takes_last_usage_record_and_sums_inputs() {
        let wire = r#"
{"type":"usage.record","model":"kimi-code/kimi-for-coding","usage":{"inputOther":100,"output":5,"inputCacheRead":200,"inputCacheCreation":0}}
{"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"text","text":"hi"}}}
{"type":"usage.record","model":"kimi-code/kimi-for-coding","usage":{"inputOther":727,"output":815,"inputCacheRead":20480,"inputCacheCreation":13}}
"#;
        // 取最后一条：727 + 20480 + 13 = 21220；output 不计。
        assert_eq!(
            parse_context(wire),
            Some((21220, "kimi-code/kimi-for-coding".to_string()))
        );
    }

    #[test]
    fn parse_context_none_when_no_usage_record() {
        let wire = r#"{"type":"turn.prompt","input":"hi"}"#;
        assert_eq!(parse_context(wire), None);
    }

    /// kimi 2.5.1 手动压缩的真实序列（本机 `wd_meowo…/session_4f41d9c0…` 第 2226-2231 行，
    /// 2026-11-12，summary 截短）：压缩请求写一条 `usageScope:"session"` 的 usage.record
    /// （inputOther 263123，是压缩前的大上下文），随后 `token_counting.rebased` 给出压缩后的
    /// 34584。修复前取最后一条 usage.record，Context% 停在压缩前。
    #[test]
    fn parse_context_after_compaction_uses_rebased_tokens_not_session_scope_usage() {
        let wire = concat!(
            r#"{"type":"usage.record","agentId":"main","model":"kimi-code/kimi-for-coding","usage":{"inputOther":2000,"output":300,"inputCacheRead":250000,"inputCacheCreation":0},"usageScope":"turn","time":1792043900000}"#,
            "\n",
            r#"{"type":"full_compaction.begin","source":"manual","agentId":"main","time":1792043918057}"#,
            "\n",
            r#"{"type":"usage.record","agentId":"main","model":"kimi-code/kimi-for-coding","usage":{"inputOther":263123,"output":1421,"inputCacheRead":16640,"inputCacheCreation":0},"usageScope":"session","time":1792043997320}"#,
            "\n",
            r#"{"type":"context.apply_compaction","agentId":"main","summary":"交接摘要","time":1792043997321}"#,
            "\n",
            r#"{"type":"token_counting.rebased","agentId":"main","length":12,"tokens":34584,"measured":false,"time":1792043997330}"#,
            "\n",
            r#"{"type":"full_compaction.complete","agentId":"main","time":1792043997331}"#,
            "\n",
        );
        assert_eq!(
            parse_context(wire),
            Some((34584, "kimi-code/kimi-for-coding".to_string()))
        );
        // 只有 session 范围的那条、没有 rebased（中途截断的尾窗）：退回上一条 turn 记录，
        // 不拿压缩请求的花费冒充上下文。
        let no_rebase = wire.lines().take(3).collect::<Vec<_>>().join("\n");
        assert_eq!(
            parse_context(&no_rebase),
            Some((252000, "kimi-code/kimi-for-coding".to_string()))
        );
        // 下一回合的 usage.record 在 rebased 之后，照常以它为准。
        let next = format!(
            "{wire}{}\n",
            r#"{"type":"usage.record","agentId":"main","model":"kimi-code/kimi-for-coding","usage":{"inputOther":500,"output":20,"inputCacheRead":34560,"inputCacheCreation":0},"usageScope":"turn","time":1792044000000}"#
        );
        assert_eq!(
            parse_context(&next),
            Some((35060, "kimi-code/kimi-for-coding".to_string()))
        );
    }

    /// `/undo` 撤回后 kimi 写 `token_counting.truncated`，撤到底时 `"tokens":0`（本机实样：
    /// `context.undo` → `context.undone` → `token_counting.truncated`），Context% 跟着降。
    #[test]
    fn parse_context_truncated_resets_to_zero() {
        let wire = concat!(
            r#"{"type":"usage.record","model":"kimi-code/kimi-for-coding","usage":{"inputOther":727,"output":815,"inputCacheRead":20480,"inputCacheCreation":13}}"#,
            "\n",
            r#"{"type":"token_counting.truncated","agentId":"main","length":0,"tokens":0,"time":1}"#,
            "\n",
        );
        assert_eq!(
            parse_context(wire),
            Some((0, "kimi-code/kimi-for-coding".to_string()))
        );
    }

    /// usage 通道的模型展示名(read_context 会带出,PostToolUse 就落库,不必等 Stop):
    /// 已知别名映射成 kimi 自己显示的名字,未知取末段原样。
    #[test]
    fn model_display_maps_known_aliases() {
        assert_eq!(model_display("kimi-code/kimi-for-coding"), "K2.7 Code");
        assert_eq!(model_display("kimi-code/k3"), "K3");
        assert_eq!(model_display("k3"), "K3");
        assert_eq!(model_display("vendor/some-new-model"), "some-new-model");
    }

    #[test]
    fn extracts_last_ai_text_and_model_skipping_think_and_prior_turns() {
        // 两个回合；应只取第二回合的 text，跳过 think、忽略第一回合；模型由 alias 映射。
        let wire = r#"
{"type":"config.update","modelAlias":"kimi-code/kimi-for-coding"}
{"type":"turn.prompt","input":"hi"}
{"type":"context.append_message","message":{"role":"user","content":"hi"}}
{"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"think","think":"想一下"}}}
{"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"text","text":"Hi! "}}}
{"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"text","text":"How can I help?"}}}
{"type":"turn.prompt","input":"再见"}
{"type":"context.append_message","message":{"role":"user","content":"再见"}}
{"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"text","text":"再见！"}}}
"#;
        let s = parse_wire(wire);
        assert_eq!(s.last_ai.as_deref(), Some("再见！"));
        assert_eq!(s.model.as_deref(), Some("K2.7 Code"));
    }

    /// 思考程度取最后一条 config.update / llm.request 的 thinkingEffort（2.4.0 实测形制：
    /// 切换时 config.update 写一次，之后每次请求都带）。
    #[test]
    fn parse_wire_tracks_latest_thinking_effort() {
        let wire = r#"
{"type":"config.update","modelAlias":"kimi-code/k3.1-pro","thinkingEffort":"high"}
{"type":"llm.request","thinkingEffort":"high"}
{"type":"config.update","thinkingEffort":"max"}
{"type":"llm.request","thinkingEffort":"max"}
"#;
        let s = parse_wire(wire);
        assert_eq!(s.effort.as_deref(), Some("max"));
        assert_eq!(s.model_alias.as_deref(), Some("kimi-code/k3.1-pro"));
        assert_eq!(parse_wire("{\"type\":\"turn.prompt\"}").effort, None);
    }

    /// 每条用户消息双写（turn.prompt + append_message，戳差 ≤1ms），整读只留一条；
    /// 真人隔几秒连发两条相同消息两条都留（接续会话的前序段整读、不经前端 reducer）。
    #[test]
    fn full_read_drops_double_written_user_prompt() {
        let wire = concat!(
            r#"{"type":"turn.prompt","input":[{"type":"text","text":"改一下"}],"origin":{"kind":"user"},"time":1793243645616}"#,
            "\n",
            r#"{"type":"context.append_message","message":{"role":"user","content":[{"type":"text","text":"改一下"}],"origin":{"kind":"user"}},"time":1793243645617}"#,
            "\n",
            r#"{"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"text","text":"好"}},"time":1793243646000}"#,
            "\n",
            r#"{"type":"turn.prompt","input":"继续","time":1793243700000}"#,
            "\n",
            r#"{"type":"context.append_message","message":{"role":"user","content":"继续"},"time":1793243700001}"#,
            "\n",
            r#"{"type":"turn.prompt","input":"继续","time":1793243705000}"#,
            "\n",
            r#"{"type":"context.append_message","message":{"role":"user","content":"继续"},"time":1793243705000}"#,
            "\n",
        );
        let dir = std::env::temp_dir().join(format!("meowo-kimi-dup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wire.jsonl");
        std::fs::write(&path, wire).unwrap();
        let delta = crate::transcript::read_chat_delta(&KIMI_TRANSCRIPT, &path, 0, None);
        let users: Vec<_> = delta
            .items
            .iter()
            .filter_map(|item| match item {
                ChatItem::UserText { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(users, vec!["改一下", "继续", "继续"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 2026-11-17 实拍 wire（正文截短）：「继续」先在 07:03:11 交给内核排着，07:07:35 又作为插话交了
    /// 一次，07:11:24 两条前后 8ms 落盘。第一条的 turn.prompt 前面拼着 lead 提交 hook 的上下文。
    /// 修前对话页显示「<hook_result …」一条加「继续」一条（第二条「继续」被当成双写吞掉）。
    #[test]
    fn full_read_keeps_both_real_duplicates_and_hides_hook_text() {
        let wire = concat!(
            r#"{"type":"turn.prompt","agentId":"main","input":[{"type":"text","text":"<hook_result hook_event=\"UserPromptSubmit\">\n[lead] 这个项目有进行中的任务\n</hook_result>"},{"type":"text","text":"继续"}],"origin":{"kind":"user"},"promptId":"msg_01M7M5267TZ897SQK60JTFKEC4","turnId":44,"trigger":"normal","time":1794899484566}"#,
            "\n",
            r#"{"type":"context.append_message","agentId":"main","message":{"role":"user","content":[{"type":"text","text":"继续"}],"toolCalls":[],"id":"msg_01M7M5267TZ897SQK60JTFKEC4","origin":{"kind":"user"}},"time":1794899484567}"#,
            "\n",
            r#"{"type":"turn.ended","agentId":"main","turnId":44,"reason":"completed","durationMs":0,"stopReason":"prompt_only","time":1794899484570}"#,
            "\n",
            r#"{"type":"prompt.completed","agentId":"main","promptId":"msg_01M7M5267TZ897SQK60JTFKEC4","reason":"completed","time":1794899484571}"#,
            "\n",
            r#"{"type":"turn.prompt","agentId":"main","input":[{"type":"text","text":"继续"}],"origin":{"kind":"user"},"promptId":"msg_01M7M5A80F55Y8ZZKNW27XT41X","turnId":45,"trigger":"notify","time":1794899484574}"#,
            "\n",
            r#"{"type":"context.append_message","agentId":"main","message":{"role":"user","content":[{"type":"text","text":"继续"}],"toolCalls":[],"id":"msg_01M7M5A80F55Y8ZZKNW27XT41X","origin":{"kind":"user"}},"time":1794899484575}"#,
            "\n",
            // 旧形态：hook 文字写在 append_message 正文里（本机 57 条），同样不显示。
            r#"{"type":"context.append_message","message":{"role":"user","content":[{"type":"text","text":"<hook_result hook_event=\"UserPromptSubmit\">\n提醒\n</hook_result>"},{"type":"text","text":"1用本机编译"}]},"time":1794899490000}"#,
            "\n",
        );
        let dir = std::env::temp_dir().join(format!("meowo-kimi-steer-dup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wire.jsonl");
        std::fs::write(&path, wire).unwrap();
        let delta = crate::transcript::read_chat_delta(&KIMI_TRANSCRIPT, &path, 0, None);
        let users: Vec<_> = delta
            .items
            .iter()
            .filter_map(|item| match item {
                ChatItem::UserText { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(users, vec!["继续", "继续", "1用本机编译"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn strip_hook_results_keeps_unclosed_and_plain_text() {
        assert_eq!(strip_hook_results("继续"), "继续");
        assert_eq!(strip_hook_results("<hook_result a>x</hook_result>\n继续"), "继续");
        assert_eq!(strip_hook_results("<hook_result a>没闭合"), "<hook_result a>没闭合");
    }

    /// `/undo N` 的回放（记录形态取自 kimi.exe 包内 buildUndoSwitchRecords）：撤回追加
    /// agent.switched / context.undo / context.undone 三行，只按中间那行收回最近 N 轮。
    /// 插话（origin.inTurn）不算一轮、标 interjected；增量读到撤回改为整读并带 reset+undone。
    #[test]
    fn undo_record_retracts_recent_turns() {
        let turn = |text: &str, time: u64| {
            format!(
                concat!(
                    r#"{{"type":"turn.prompt","input":[{{"type":"text","text":"{t}"}}],"origin":{{"kind":"user"}},"time":{a}}}"#,
                    "\n",
                    r#"{{"type":"context.append_message","message":{{"role":"user","content":[{{"type":"text","text":"{t}"}}],"origin":{{"kind":"user"}}}},"time":{b}}}"#,
                    "\n",
                    r#"{{"type":"context.append_loop_event","event":{{"type":"content.part","uuid":"p{a}","part":{{"type":"text","text":"答{t}"}}}},"time":{c}}}"#,
                    "\n",
                ),
                t = text,
                a = time,
                b = time + 1,
                c = time + 500,
            )
        };
        let steer = concat!(
            r#"{"type":"turn.steer","input":"顺便看看","time":1793243720000}"#,
            "\n",
            r#"{"type":"context.append_message","message":{"role":"user","content":"顺便看看","origin":{"kind":"user","inTurn":true}},"time":1793243720001}"#,
            "\n",
        );
        let undo = |count: u32| {
            format!(
                concat!(
                    r#"{{"type":"agent.switched","agentId":"main","branch":"b1","reason":"undo","turns":{n},"time":1}}"#,
                    "\n",
                    r#"{{"type":"context.undo","agentId":"main","count":{n},"time":1}}"#,
                    "\n",
                    r#"{{"type":"context.undone","agentId":"main","turns":{n},"time":1}}"#,
                    "\n",
                ),
                n = count,
            )
        };
        let users = |items: &[ChatItem]| -> Vec<(String, bool)> {
            items
                .iter()
                .filter_map(|item| match item {
                    ChatItem::UserText {
                        text, interjected, ..
                    } => Some((text.clone(), *interjected)),
                    _ => None,
                })
                .collect()
        };
        let dir = std::env::temp_dir().join(format!("meowo-kimi-undo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wire.jsonl");
        let mut wire = format!(
            "{}{}{steer}",
            turn("甲", 1793243600000),
            turn("乙", 1793243700000)
        );
        std::fs::write(&path, &wire).unwrap();
        let first = crate::transcript::read_chat_delta(&KIMI_TRANSCRIPT, &path, 0, None);
        assert_eq!(
            users(&first.items),
            vec![
                ("甲".into(), false),
                ("乙".into(), false),
                ("顺便看看".into(), true)
            ]
        );
        assert!(!first.undone);

        // 撤 1 轮：乙连同回合中的插话一起收回，甲那一轮原样保留。
        wire.push_str(&undo(1));
        std::fs::write(&path, &wire).unwrap();
        let delta =
            crate::transcript::read_chat_delta(&KIMI_TRANSCRIPT, &path, first.offset, first.mtime);
        assert!(delta.reset && delta.undone, "增量里出现撤回必须整读重灌");
        assert_eq!(users(&delta.items), vec![("甲".into(), false)]);
        // 回答正文跟着各自那一轮走（正文块的条目形态不在本测试关心范围，按内容判）。
        let shown = format!("{:?}", delta.items);
        assert!(
            shown.contains("答甲") && !shown.contains("答乙"),
            "items={shown}"
        );

        // 撤回后接着聊，再把剩下的全撤：结果为空也带 undone（前端据此放行空 reset）。
        wire.push_str(&turn("丙", 1793243800000));
        std::fs::write(&path, &wire).unwrap();
        let next =
            crate::transcript::read_chat_delta(&KIMI_TRANSCRIPT, &path, delta.offset, delta.mtime);
        assert!(!next.reset);
        assert_eq!(users(&next.items), vec![("丙".into(), false)]);
        wire.push_str(&undo(2));
        std::fs::write(&path, &wire).unwrap();
        let empty =
            crate::transcript::read_chat_delta(&KIMI_TRANSCRIPT, &path, next.offset, next.mtime);
        assert!(empty.reset && empty.undone);
        assert!(empty.items.is_empty(), "items={:?}", empty.items);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 轮起点只认用户亲自发的 turn.prompt 与用户斜杠触发的技能（同 kimi isUndoAnchorTurnOrigin）。
    #[test]
    fn turn_start_mark_follows_kimi_undo_anchor_rule() {
        use crate::ChatLineMark::TurnStart;
        let mark = |origin: &str| {
            chat_line_mark(&format!(
                r#"{{"type":"turn.prompt","input":"x","origin":{origin}}}"#
            ))
        };
        assert_eq!(mark(r#"{"kind":"user"}"#), Some(TurnStart));
        assert_eq!(
            chat_line_mark(r#"{"type":"turn.prompt","input":"x"}"#),
            Some(TurnStart)
        );
        assert_eq!(
            mark(r#"{"kind":"skill_activation","trigger":"user-slash"}"#),
            Some(TurnStart)
        );
        assert_eq!(
            mark(r#"{"kind":"skill_activation","trigger":"model"}"#),
            None
        );
        assert_eq!(mark(r#"{"kind":"task"}"#), None);
        assert_eq!(chat_line_mark(r#"{"type":"context.undo","count":0}"#), None);
        assert_eq!(
            chat_line_mark(r#"{"type":"context.append_message","message":{"role":"user"}}"#),
            None
        );
    }

    #[test]
    fn none_when_no_text_parts() {
        let wire = r#"{"type":"turn.prompt","input":"hi"}
{"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"think","think":"only thinking"}}}"#;
        assert_eq!(parse_wire(wire).last_ai, None);
    }

    /// 压缩完成边界只认实档里存在的 `full_compaction.complete`（真实序列：
    /// begin → usage.record → apply_compaction → config.update → complete；取消是 cancel）。
    /// begin/cancel/apply_compaction 一律不产出事件——进行中指示走 PreCompact hook，
    /// apply_compaction 与 complete 同次出现，双映射会出两条分隔条。
    #[test]
    fn compaction_complete_maps_to_meta_boundary_only() {
        let complete = r#"{"type":"full_compaction.complete","time":1786678632036}"#;
        assert!(matches!(
            &parse_chat_items(complete)[0],
            ChatItem::Meta { kind, timestamp: Some(ts), .. }
                if kind == "compact" && ts == "2026-08-14T03:37:12.036Z"
        ));
        for line in [
            r#"{"type":"full_compaction.begin","time":1786678632000}"#,
            r#"{"type":"full_compaction.cancel","time":1786678632010}"#,
            r#"{"type":"context.apply_compaction","time":1786678632020}"#,
        ] {
            assert!(parse_chat_items(line).is_empty(), "{line} 不应产出事件");
        }
    }

    #[test]
    fn chat_parser_emits_user_and_mergeable_assistant_deltas() {
        let user = r#"{"type":"turn.prompt","input":"继续"}"#;
        let first = r#"{"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"text","text":"正在"}}}"#;
        let second = r#"{"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"text","text":"处理"}}}"#;
        let thinking = r#"{"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"think","think":"先分析"}}}"#;
        assert!(
            matches!(&parse_chat_items(user)[0], ChatItem::UserText { text, .. } if text == "继续")
        );
        assert!(
            matches!(&parse_chat_items(first)[0], ChatItem::AssistantDelta { text, .. } if text == "正在")
        );
        assert!(
            matches!(&parse_chat_items(second)[0], ChatItem::AssistantDelta { text, .. } if text == "处理")
        );
        assert!(matches!(
            &parse_chat_items(thinking)[0],
            ChatItem::ReasoningDelta { text, .. } if text == "先分析"
        ));
    }

    fn user_texts(line: &str) -> Vec<String> {
        parse_events(line, None)
            .into_iter()
            .filter_map(|event| match event {
                TranscriptEvent::UserMessage { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    }

    /// 样本取自真机 main wire（正文截短）。
    #[test]
    fn chat_parser_hides_injected_turn_prompts() {
        let task = r#"{"type":"turn.prompt","input":[{"type":"text","text":"<notification id=\"task:bash-eplyi8ls:completed\" category=\"task\">\nTitle: Background process completed\n</notification>"}],"origin":{"kind":"task"}}"#;
        assert!(user_texts(task).is_empty());

        let skill = r#"{"type":"turn.prompt","origin":{"kind":"skill_activation","skillName":"sub-skill.review","trigger":"user-slash"},"input":[{"type":"text","text":"User activated the skill \"sub-skill.review\". Follow the loaded skill instructions.\n\n<kimi-skill-loaded name=\"sub-skill.review\" trigger=\"user-slash\" source=\"builtin\" dir=\"builtin://sub-skill/review\" args=\"\">\n# Review sub-skills\n</kimi-skill-loaded>"}]}"#;
        assert_eq!(user_texts(skill), vec!["/sub-skill.review"]);
        let with_args = skill.replace(r#"args=\"\""#, r#"args=\"src/a.ts\""#);
        assert_eq!(user_texts(&with_args), vec!["/sub-skill.review src/a.ts"]);
        let not_slash = skill.replace("\"trigger\":\"user-slash\"", "\"trigger\":\"model\"");
        assert!(user_texts(&not_slash).is_empty());

        // 子任务 wire 的首条 prompt（system_trigger）照常显示。
        let subagent = r#"{"type":"turn.prompt","origin":{"kind":"system_trigger","name":"subagent"},"input":[{"type":"text","text":"审查这个文件"}]}"#;
        assert_eq!(user_texts(subagent), vec!["审查这个文件"]);
    }

    #[test]
    fn chat_parser_strips_image_compression_note() {
        let line = r#"{"type":"turn.prompt","origin":{"kind":"user"},"input":[{"type":"text","text":"还有为什么会显示这个<system>Image compressed to fit model limits: original 2025x218 image/png (63 KB) -> sent 2000x215 image/png (75 KB). Fine detail may be lost.</system>"},{"type":"text","text":"，能不能不要显示"}]}"#;
        assert_eq!(
            user_texts(line),
            vec!["还有为什么会显示这个，能不能不要显示"]
        );
        // 没有闭合标签、或不是压缩提示的 <system> 段，原样保留。
        for text in [
            "看 <system>Image compressed 没闭合",
            "<system>别的</system>",
        ] {
            assert_eq!(strip_image_compression_notes(text), text);
        }
    }

    #[test]
    fn chat_parser_emits_context_append_message_user_content() {
        let string_content = r#"{"type":"context.append_message","timestamp":"2026-07-18T01:02:03Z","message":{"role":"user","content":"从这里继续"}}"#;
        let array_content = r#"{"type":"context.append_message","message":{"role":"user","content":[{"type":"text","text":"第一段"},{"type":"text","text":"第二段"}]}}"#;
        let assistant = r#"{"type":"context.append_message","message":{"role":"assistant","content":"不要重复解析"}}"#;
        let injected = r#"{"type":"context.append_message","message":{"role":"user","content":"hidden reminder","origin":{"kind":"injection"}}}"#;

        assert!(matches!(
            &parse_chat_items(string_content)[0],
            ChatItem::UserText { timestamp: Some(timestamp), text, .. }
                if timestamp == "2026-07-18T01:02:03Z" && text == "从这里继续"
        ));
        assert!(matches!(
            &parse_chat_items(array_content)[0],
            ChatItem::UserText { text, .. } if text == "第一段第二段"
        ));
        assert!(parse_chat_items(assistant).is_empty());
        assert!(parse_chat_items(injected).is_empty());
    }

    /// 回归：wire 行的时间字段是 `time`（epoch 毫秒**数字**，实档每行都带），不是
    /// `timestamp`——读错字段时所有 kimi 消息无时间。转换成与 claude 一致的 ISO-8601
    /// UTC 字符串；旧形态的 ISO 字符串 `timestamp` 保留兜底。
    #[test]
    fn line_time_epoch_ms_becomes_iso_timestamp() {
        assert_eq!(iso_from_epoch_ms(0), "1970-01-01T00:00:00.000Z");
        // 闰日边界。
        assert_eq!(
            iso_from_epoch_ms(951_867_296_789),
            "2000-02-29T23:34:56.789Z"
        );
        // 实档取样值。
        assert_eq!(
            iso_from_epoch_ms(1_786_678_632_036),
            "2026-08-14T03:37:12.036Z"
        );

        let line = r#"{"type":"turn.prompt","input":"hi","time":1786678632036}"#;
        assert!(matches!(
            &parse_chat_items(line)[0],
            ChatItem::UserText { timestamp: Some(ts), .. } if ts == "2026-08-14T03:37:12.036Z"
        ));
        let legacy = r#"{"type":"turn.prompt","input":"hi","timestamp":"2026-07-18T01:02:03Z"}"#;
        assert!(matches!(
            &parse_chat_items(legacy)[0],
            ChatItem::UserText { timestamp: Some(ts), .. } if ts == "2026-07-18T01:02:03Z"
        ));
    }

    /// 回归：id 是宿主的唯一身份（React key、水位线去重），整行内容哈希会让内容相同的
    /// 两条记录同 id。loop 事件用自带的 event.uuid（不同事件必不同 id）；同一行重放
    /// （增量 reset）id 必须稳定；工具结果没有 uuid，callId 是它的稳定唯一键。
    #[test]
    fn chat_ids_are_unique_per_record_and_stable_across_reads() {
        let first = r#"{"type":"context.append_loop_event","time":1,"event":{"type":"content.part","uuid":"u-1","part":{"type":"text","text":"好的"}}}"#;
        let twin = r#"{"type":"context.append_loop_event","time":1,"event":{"type":"content.part","uuid":"u-2","part":{"type":"text","text":"好的"}}}"#;
        let id_of = |line: &str| match &parse_chat_items(line)[0] {
            ChatItem::AssistantDelta { id, .. } => id.clone(),
            other => panic!("应是 AssistantDelta：{other:?}"),
        };
        assert_ne!(id_of(first), id_of(twin), "同文案不同事件必须不同 id");
        assert_eq!(id_of(first), id_of(first), "同一行重放 id 必须稳定");

        let result = r#"{"type":"context.append_loop_event","time":2,"event":{"type":"tool.result","toolCallId":"tool-9","result":{"output":"ok"}}}"#;
        assert!(matches!(
            &parse_chat_items(result)[0],
            ChatItem::ToolResult { id, .. } if id == "kimi-result-tool-9"
        ));
    }

    /// kimi 2.5.1 粘贴图片的 url 是 `kimi-file://f_<uuid>`（本机 wire.jsonl 实样，
    /// 2026-11-12，`wd_meowo…/session_4f41d9c0…` 第 1914 行），正文在会话目录的
    /// `media/<id>.png`（旁有 `media/meta/<id>.json`），或数据目录的 `files/<id>`（无扩展名）。
    /// 修复前只认 blobref:/data:，对话页这张图不显示。
    #[test]
    fn user_message_kimi_file_images_are_persisted_from_media_and_files() {
        let root = std::env::temp_dir().join(format!("kimi-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let session = root
            .join("sessions")
            .join("wd_meowo_ec7a1f97c4e4")
            .join("session_x");
        let wire_dir = session.join("agents").join("main");
        std::fs::create_dir_all(&wire_dir).unwrap();
        std::fs::create_dir_all(session.join("media").join("meta")).unwrap();
        std::fs::create_dir_all(root.join("files")).unwrap();
        let pid = std::process::id();
        let media_id = format!("f_6b47c8a2-206e-419e-b7a7-{pid:012}");
        let files_id = format!("f_1aa95065-8ae1-42a0-a961-{pid:012}");
        let png = b"\x89PNG\r\n\x1a\nmedia-bytes".to_vec();
        let jpg = b"\xFF\xD8\xFF\xE0files-bytes".to_vec();
        std::fs::write(session.join("media").join(format!("{media_id}.png")), &png).unwrap();
        std::fs::write(
            session.join("media").join("meta").join(format!("{media_id}.json")),
            format!(r#"{{"version":1,"key":"{media_id}.png","name":"pasted-image.png","mediaType":"image/png"}}"#),
        )
        .unwrap();
        std::fs::write(root.join("files").join(&files_id), &jpg).unwrap();

        let line = format!(
            r#"{{"type":"context.append_message","agentId":"main","message":{{"role":"user","content":[{{"type":"image_url","imageUrl":{{"url":"kimi-file://{media_id}"}}}},{{"type":"image_url","imageUrl":{{"url":"kimi-file://{files_id}?v=1"}}}},{{"type":"image_url","imageUrl":{{"url":"kimi-file://f_gone"}}}},{{"type":"text","text":" 不要默认显示这个"}}],"id":"1e68cc97","toolCalls":[],"origin":{{"kind":"user"}}}},"time":1792036710952}}"#
        );
        let queued = crate::fsutil::paste_root().join("queued");
        let path1 = queued.join(format!("kimi-{media_id}.png"));
        let path2 = queued.join(format!("kimi-{files_id}.jpg"));
        let _ = std::fs::remove_file(&path1);
        let _ = std::fs::remove_file(&path2);

        let items = parse_chat_items_in(Some(&wire_dir), &line);
        let Some(ChatItem::UserText { text, .. }) = items.first() else {
            panic!("应解析成用户消息：{items:?}");
        };
        // 找不到正文的那张（kimi 清理过 files/）不显示，文字和其余图照常。
        assert_eq!(
            text,
            &format!(
                " 不要默认显示这个\n[Image: source: {}]\n[Image: source: {}]",
                path1.display(),
                path2.display()
            )
        );
        assert_eq!(std::fs::read(&path1).unwrap(), png);
        assert_eq!(std::fs::read(&path2).unwrap(), jpg);

        // 带路径分隔符的 id 是脏数据，不拼路径。
        assert!(persist_kimi_file(&wire_dir, "../../files/x", &persist_paste_image).is_none());

        let _ = std::fs::remove_file(&path1);
        let _ = std::fs::remove_file(&path2);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 用户粘贴的图片在 wire.jsonl 里是 `image_url` part：blobref 指向 wire 旁的
    /// `blobs/<sha>`（无扩展名）。修复前只拼 text part——图片静默丢失、纯图消息整条消失
    /// （实拍反馈：kimi 会话的图在对话里看不到）。落盘到 paste_root/queued/（asset scope
    /// 内），以 `[Image: source: …]` 行并入正文，前端现成的缩略图链路直接接住。
    #[test]
    fn user_message_blobref_images_are_persisted_and_referenced() {
        let root = std::env::temp_dir().join(format!("kimi-img-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let wire_dir = root.join("agents").join("main");
        std::fs::create_dir_all(wire_dir.join("blobs")).unwrap();
        let sha1 = format!("{:064x}", std::process::id());
        let sha2 = format!("{:064x}", std::process::id() as u64 + 1);
        std::fs::write(wire_dir.join("blobs").join(&sha1), b"png-bytes-1").unwrap();
        std::fs::write(wire_dir.join("blobs").join(&sha2), b"png-bytes-2").unwrap();

        let line = format!(
            r#"{{"type":"turn.prompt","input":[{{"type":"image_url","imageUrl":{{"url":"blobref:image/png;{sha1}"}}}},{{"type":"image_url","imageUrl":{{"url":"blobref:image/png;{sha2}"}}}},{{"type":"text","text":" 做成类似这样的"}}]}}"#
        );
        let queued = crate::fsutil::paste_root().join("queued");
        let path1 = queued.join(format!("kimi-{sha1}.png"));
        let path2 = queued.join(format!("kimi-{sha2}.png"));
        let _ = std::fs::remove_file(&path1);
        let _ = std::fs::remove_file(&path2);

        let items = parse_chat_items_in(Some(&wire_dir), &line);
        let ChatItem::UserText { text, .. } = &items[0] else {
            panic!("应解析成用户消息");
        };
        assert_eq!(
            text,
            &format!(
                " 做成类似这样的\n[Image: source: {}]\n[Image: source: {}]",
                path1.display(),
                path2.display()
            )
        );
        assert_eq!(std::fs::read(&path1).unwrap(), b"png-bytes-1");
        assert_eq!(std::fs::read(&path2).unwrap(), b"png-bytes-2");

        // 无目录上下文（旧调用形态）时图片解析不出、退化不显示，但文字不丢。
        let items = parse_chat_items(&line);
        assert!(matches!(&items[0], ChatItem::UserText { text, .. } if text == " 做成类似这样的"));

        let _ = std::fs::remove_file(&path1);
        let _ = std::fs::remove_file(&path2);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 纯图消息（没有 text part）也要产出用户消息——修复前被空文本检查整条吞掉。
    #[test]
    fn pure_image_user_message_survives() {
        let root = std::env::temp_dir().join(format!("kimi-imgonly-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let wire_dir = root.join("agents").join("main");
        std::fs::create_dir_all(wire_dir.join("blobs")).unwrap();
        let sha = format!("{:064x}", std::process::id() as u64 + 2);
        std::fs::write(wire_dir.join("blobs").join(&sha), b"only-image").unwrap();

        let line = format!(
            r#"{{"type":"context.append_message","message":{{"role":"user","content":[{{"type":"image_url","imageUrl":{{"url":"blobref:image/png;{sha}"}}}}]}}}}"#
        );
        let path = crate::fsutil::paste_root()
            .join("queued")
            .join(format!("kimi-{sha}.png"));
        let _ = std::fs::remove_file(&path);

        let items = parse_chat_items_in(Some(&wire_dir), &line);
        assert!(
            matches!(&items[0], ChatItem::UserText { text, .. } if text == &format!("[Image: source: {}]", path.display())),
            "实际：{:?}",
            items
        );

        // blob 已被清理的旧会话：解析不出图也没有文字，消息照旧不出现（与 claude 一致）。
        let missing = line.replace(&sha, &"f".repeat(64));
        assert!(parse_chat_items_in(Some(&wire_dir), &missing).is_empty());

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// data: URL 形态（内嵌 base64）：解码落盘，与 claude 排队插图同一条路径。
    #[test]
    fn user_message_data_url_image_is_decoded() {
        use base64::Engine;
        let data = base64::engine::general_purpose::STANDARD.encode(b"inline-png-bytes");
        let line = format!(
            r#"{{"type":"turn.prompt","input":[{{"type":"image_url","imageUrl":{{"url":"data:image/png;base64,{data}"}}}},{{"type":"text","text":"看图"}}]}}"#
        );
        let path = crate::fsutil::paste_root()
            .join("queued")
            .join(format!("kimi-{}-0.png", chat_id("user", &line)));
        let _ = std::fs::remove_file(&path);

        let items = parse_chat_items(&line);
        let ChatItem::UserText { text, .. } = &items[0] else {
            panic!("应解析成用户消息");
        };
        assert_eq!(text, &format!("看图\n[Image: source: {}]", path.display()));
        assert_eq!(std::fs::read(&path).unwrap(), b"inline-png-bytes");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn chat_parser_matches_real_kimi_tool_fields() {
        let call = r#"{"type":"context.append_loop_event","event":{"type":"tool.call","toolCallId":"tool-1","name":"Bash","args":{"command":"cargo test"}}}"#;
        let result = r#"{"type":"context.append_loop_event","event":{"type":"tool.result","toolCallId":"tool-1","result":{"output":"all green"}}}"#;
        assert!(matches!(
            &parse_chat_items(call)[0],
            ChatItem::ToolUse { id, summary, .. }
                if id == "tool-1" && summary.contains("cargo test")
        ));
        assert!(matches!(
            &parse_chat_items(result)[0],
            ChatItem::ToolResult { tool_use_id: Some(id), text, .. }
                if id == "tool-1" && text == "all green"
        ));
    }

    #[test]
    fn edit_call_carries_diff_detail() {
        let line = r#"{"type":"context.append_loop_event","event":{"type":"tool.call","toolCallId":"edit-1","name":"Edit","args":{"path":"src/auth.rs","old_string":"let a = 1;","new_string":"let a = 1;\nlet b = 2;","replace_all":false}}}"#;
        let ChatItem::ToolUse {
            detail:
                Some(ToolDetail::Edit {
                    path,
                    old,
                    new,
                    replace_all,
                    truncated,
                }),
            ..
        } = &parse_chat_items(line)[0]
        else {
            panic!("Edit 应带结构化 diff 详情");
        };
        assert_eq!(path, "src/auth.rs");
        assert_eq!(old, "let a = 1;");
        assert_eq!(new, "let a = 1;\nlet b = 2;");
        assert!(!replace_all);
        assert!(!truncated);
    }

    #[test]
    fn exit_plan_mode_carries_plan_document() {
        let line = r##"{"type":"context.append_loop_event","event":{"type":"tool.call","toolCallId":"plan-1","name":"ExitPlanMode","args":{},"display":{"kind":"plan_review","plan":"# 改造计划\n\n## 第一步"}}}"##;
        let ChatItem::ToolUse {
            plan: Some(plan), ..
        } = &parse_chat_items(line)[0]
        else {
            panic!("ExitPlanMode 应保留完整计划文档");
        };
        assert_eq!(plan, "# 改造计划\n\n## 第一步");
    }

    /// kimi 的子任务归属只写在 `Agent` 工具结果的**自然语言正文**里，没有结构化字段。
    /// 这个抠取是整条链路最脆的一环，钉死它的边界。
    #[test]
    fn extracts_agent_ids_and_status_from_free_form_and_swarm_results() {
        let ids = |text: &str| {
            agent_states_from_result(text)
                .into_iter()
                .map(|(id, _)| id)
                .collect::<Vec<_>>()
        };
        // 单发 Agent：纯文本 `agent_id: agent-0`，且状态写在 id **之前**，要能取到。
        assert_eq!(
            agent_states_from_result(
                "task_id: agent-3hzhkhtr\nstatus: running\nagent_id: agent-0\n"
            ),
            vec![("agent-0".to_string(), Some("running".to_string()))]
        );
        // AgentSwarm：一份结果里多个 XML 属性形式的 id，各带自己的 outcome，保序去重。
        assert_eq!(
            agent_states_from_result(
                r#"<agent_swarm_result><summary>completed: 3</summary>
                   <subagent mode="resume" agent_id="agent-3" outcome="completed">甲</subagent>
                   <subagent agent_id="agent-4" outcome="failed">乙</subagent>
                   <subagent agent_id="agent-3" outcome="completed">重复的不再计一次</subagent>"#
            ),
            vec![
                ("agent-3".to_string(), Some("completed".to_string())),
                ("agent-4".to_string(), Some("failed".to_string())),
            ]
        );
        // 状态必须按分支各取各的，不能让某一个的 outcome 串到别的分支上。
        assert_eq!(
            agent_states_from_result(
                r#"<subagent agent_id="agent-1" outcome="failed">x</subagent>
                   <subagent agent_id="agent-2">没写 outcome</subagent>"#
            ),
            vec![
                ("agent-1".to_string(), Some("failed".to_string())),
                ("agent-2".to_string(), None),
            ]
        );
        // task_id 长得很像但不是它要的那个；必须认 `agent_id` 这个键。
        assert!(ids("task_id: agent-3hzhkhtr\nstatus: running\n").is_empty());
        // 目录名不能被正文里后续的词污染。
        assert_eq!(
            ids("agent_id: agent-12 (resume 用这个 id)"),
            vec!["agent-12"]
        );
        // 光有前缀没有编号不是合法目录名。
        assert!(ids("agent_id: agent-").is_empty());
        assert!(ids("完全无关的输出").is_empty());
    }

    /// AgentSwarm 一次派一批：调用侧要报出规模，定位侧要给出全部分支。
    #[test]
    fn swarm_call_reports_batch_size_and_locates_every_branch() {
        let fanout = r#"{"type":"context.append_loop_event","event":{"type":"tool.call","toolCallId":"tool_s","name":"AgentSwarm","args":{"description":"分组审查全部代码","subagent_type":"explore","items":["甲","乙","丙"],"prompt_template":"审查 {{item}}"}}}"#;
        let ChatItem::ToolUse {
            summary, subagent, ..
        } = &parse_chat_items(fanout)[0]
        else {
            panic!("应解析成工具调用");
        };
        assert_eq!(summary, "分组审查全部代码");
        let subagent = subagent.as_ref().expect("AgentSwarm 也是子任务委派");
        assert_eq!(subagent.count, 3, "fan-out 的规模来自 items 条数");

        // resume 形态：规模来自 resume_agent_ids。
        let resume = r#"{"type":"context.append_loop_event","event":{"type":"tool.call","toolCallId":"tool_r","name":"AgentSwarm","args":{"description":"恢复暂停的 agent","resume_agent_ids":{"agent-3":"继续","agent-4":"继续"}}}}"#;
        let ChatItem::ToolUse { subagent, .. } = &parse_chat_items(resume)[0] else {
            panic!("应解析成工具调用");
        };
        assert_eq!(subagent.as_ref().unwrap().count, 2);

        let root = std::env::temp_dir().join(format!("kimi-swarm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let agents = root.join("agents");
        std::fs::create_dir_all(agents.join("main")).unwrap();
        let main_path = agents.join("main/wire.jsonl");
        let branch = |id: &str, text: &str| {
            std::fs::create_dir_all(agents.join(id)).unwrap();
            std::fs::write(
                agents.join(id).join("wire.jsonl"),
                format!(
                    r#"{{"type":"context.append_loop_event","event":{{"type":"content.part","part":{{"type":"text","text":"{text}"}}}}}}"#
                ) + "\n",
            )
            .unwrap();
        };
        branch("agent-3", "甲的结论");
        branch("agent-4", "乙的结论");
        std::fs::write(
            &main_path,
            format!(
                "{}\n{}\n",
                resume.replace("tool_r", "tool_s"),
                r#"{"type":"context.append_loop_event","event":{"type":"tool.result","callId":"tool_s","output":"<agent_swarm_result><subagent agent_id=\"agent-3\">甲</subagent><subagent agent_id=\"agent-4\">乙</subagent>"}}"#
            ),
        )
        .unwrap();

        let runs = crate::transcript::read_subagent_chat(&KIMI_TRANSCRIPT, &main_path, "tool_s");
        assert_eq!(runs.len(), 2, "一次 swarm 的每个分支都要能展开");
        assert_eq!(runs[0].label.as_deref(), Some("agent-3"));
        assert_eq!(runs[1].label.as_deref(), Some("agent-4"));
        assert!(
            matches!(&runs[0].items[0], ChatItem::AssistantDelta { text, .. } if text == "甲的结论"),
            "实际：{:?}",
            runs[0].items
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 状态挂在主链的工具回执上——折叠状态下就能显示进度，不必先展开去读侧车流。
    #[test]
    fn tool_result_carries_subagent_outcome_for_the_collapsed_badge() {
        let swarm = r#"{"type":"context.append_loop_event","event":{"type":"tool.result","callId":"tool_s","output":"<agent_swarm_result><subagent agent_id=\"agent-1\" outcome=\"completed\">甲</subagent><subagent agent_id=\"agent-2\" outcome=\"failed\">乙</subagent><subagent agent_id=\"agent-3\">还在跑</subagent>"}}"#;
        let ChatItem::ToolResult { subagent, .. } = &parse_chat_items(swarm)[0] else {
            panic!("应解析成工具结果");
        };
        let outcome = subagent.as_ref().expect("swarm 回执应带结局统计");
        assert_eq!(
            (outcome.completed, outcome.failed, outcome.running),
            (1, 1, 1)
        );

        // 单发 Agent 刚派出去：结果里写着 running。
        let single = r#"{"type":"context.append_loop_event","event":{"type":"tool.result","callId":"tool_x","output":"task_id: agent-zzz\nstatus: running\nagent_id: agent-0"}}"#;
        let ChatItem::ToolResult { subagent, .. } = &parse_chat_items(single)[0] else {
            panic!("应解析成工具结果");
        };
        assert_eq!(subagent.as_ref().unwrap().running, 1);

        // 普通工具的回执不该被安上子任务结局。
        let plain = r#"{"type":"context.append_loop_event","event":{"type":"tool.result","callId":"t2","output":"cargo test 通过"}}"#;
        let ChatItem::ToolResult { subagent, .. } = &parse_chat_items(plain)[0] else {
            panic!("应解析成工具结果");
        };
        assert!(subagent.is_none());
    }

    /// 实档：后台 Agent 的启动结果是 running，结局另写 task.terminated，并由
    /// info.parentToolCallId 指回启动调用。缺了这条映射，折叠卡会永远显示进行中。
    #[test]
    fn terminated_background_agent_overrides_the_running_launch_receipt() {
        let launch = r#"{"type":"context.append_loop_event","event":{"type":"tool.result","toolCallId":"tool_agent","output":"task_id: agent-task\nstatus: running\nagent_id: agent-2"}}"#;
        let done = r#"{"type":"task.terminated","info":{"taskId":"agent-task","status":"completed","kind":"agent","agentId":"agent-2","parentToolCallId":"tool_agent"},"time":1794650262185}"#;
        let items = [launch, done]
            .into_iter()
            .flat_map(parse_chat_items)
            .collect::<Vec<_>>();
        assert_eq!(items.len(), 2);
        let ChatItem::ToolResult {
            tool_use_id,
            subagent,
            is_error,
            ..
        } = &items[1]
        else {
            panic!("终态应合成主链工具结果");
        };
        assert_eq!(tool_use_id.as_deref(), Some("tool_agent"));
        assert!(!is_error);
        let outcome = subagent.as_ref().unwrap();
        assert_eq!(
            (outcome.running, outcome.completed, outcome.failed),
            (0, 1, 0)
        );

        let failed = done.replace("\"completed\"", "\"failed\"");
        let ChatItem::ToolResult {
            subagent, is_error, ..
        } = &parse_chat_items(&failed)[0]
        else {
            panic!("失败终态应合成主链工具结果");
        };
        assert!(*is_error);
        assert_eq!(subagent.as_ref().unwrap().failed, 1);

        // 后台 Bash 的 task.terminated 不能冒充 Agent 结局。
        let bash = done.replace("\"kind\":\"agent\"", "\"kind\":\"bash\"");
        assert!(parse_chat_items(&bash).is_empty());
    }

    /// 主链识别 + 摘要取描述（args 里的 prompt 上千字，不能进摘要行）。
    #[test]
    fn agent_tool_call_carries_subagent_ref_and_readable_summary() {
        let line = r#"{"type":"context.append_loop_event","event":{"type":"tool.call","toolCallId":"tool_x","name":"Agent","args":{"subagent_type":"explore","description":"评估反混淆效果","prompt":"你在评估一个很长的项目……"}}}"#;
        let ChatItem::ToolUse {
            summary, subagent, ..
        } = &parse_chat_items(line)[0]
        else {
            panic!("应解析成工具调用");
        };
        assert_eq!(summary, "评估反混淆效果");
        let subagent = subagent.as_ref().expect("Agent 调用应带 SubagentRef");
        assert_eq!(subagent.agent_type.as_deref(), Some("explore"));

        // 普通工具不受影响：摘要仍是参数原文，且不标成子任务。
        let plain = r#"{"type":"context.append_loop_event","event":{"type":"tool.call","toolCallId":"t2","name":"Bash","args":{"command":"cargo test"}}}"#;
        let ChatItem::ToolUse { subagent, .. } = &parse_chat_items(plain)[0] else {
            panic!("应解析成工具调用");
        };
        assert!(subagent.is_none());
    }

    /// 2026-11-18 手机实拍：NotifyUser 显示成一行「通知 {"message":"接口规则已经问出来了…」。
    /// 它是写给用户的进展说明，应显示成一段发言；固定回执不单列。
    #[test]
    fn notify_user_shows_as_assistant_text() {
        let wire = concat!(
            r#"{"type":"context.append_loop_event","event":{"type":"tool.call","uuid":"u1","toolCallId":"call_n","name":"NotifyUser","args":{"title":"规则问出来了","message":"是个字体签名门槛，不是计数。"}},"time":1794934260000}"#,
            "\n",
            r#"{"type":"context.append_loop_event","event":{"type":"tool.result","parentUuid":"u1","toolCallId":"call_n","result":{"output":"Update shown to the user.","isError":false}},"time":1794934260057}"#,
            "\n",
            r#"{"type":"context.append_loop_event","event":{"type":"tool.call","toolCallId":"call_m","name":"NotifyUser","args":{"message":"只有正文"}}}"#,
        );
        let items: Vec<ChatItem> = wire.lines().flat_map(parse_chat_items).collect();
        let texts: Vec<&str> = items.iter().filter_map(|item| match item {
            ChatItem::AssistantText { text, .. } => Some(text.as_str()),
            _ => None,
        }).collect();
        assert_eq!(texts, ["**规则问出来了**\n\n是个字体签名门槛，不是计数。", "只有正文"]);
        assert!(!items.iter().any(|item| matches!(item, ChatItem::ToolUse { .. } | ChatItem::ToolResult { .. })), "{items:?}");
    }

    /// FetchURL / WebSearch 带网页详情，行上显示地址或查询词，不是整包 JSON。
    #[test]
    fn fetch_url_and_web_search_carry_web_detail() {
        let fetch = r#"{"type":"context.append_loop_event","event":{"type":"tool.call","toolCallId":"f","name":"FetchURL","args":{"url":"https://ip.net.coffee/claude/"}}}"#;
        let search = r#"{"type":"context.append_loop_event","event":{"type":"tool.call","toolCallId":"s","name":"WebSearch","args":{"query":"指纹检测"}}}"#;
        let detail = |line: &str| match parse_chat_items(line).into_iter().next() {
            Some(ChatItem::ToolUse { detail, .. }) => detail,
            other => panic!("应解析成工具调用：{other:?}"),
        };
        assert!(matches!(detail(fetch), Some(ToolDetail::Web { url: Some(url), query: None, .. }) if url == "https://ip.net.coffee/claude/"));
        assert!(matches!(detail(search), Some(ToolDetail::Web { url: None, query: Some(query), .. }) if query == "指纹检测"));
    }

    /// 侧车流定位：回扫主流找到该 callId 的结果 → 抠 agent_id → `agents/<id>/wire.jsonl`。
    #[test]
    fn locates_subagent_stream_via_main_wire_result() {
        let root = std::env::temp_dir().join(format!("kimi-subagent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let agents = root.join("agents");
        std::fs::create_dir_all(agents.join("main")).unwrap();
        std::fs::create_dir_all(agents.join("agent-0")).unwrap();
        let main = agents.join("main/wire.jsonl");
        std::fs::write(
            &main,
            format!(
                "{}\n{}\n",
                r#"{"type":"context.append_loop_event","event":{"type":"tool.call","toolCallId":"tool_x","name":"Agent","args":{"description":"查一下"}}}"#,
                r#"{"type":"context.append_loop_event","event":{"type":"tool.result","callId":"tool_x","output":"task_id: agent-zzz\nagent_id: agent-0\nstatus: running"}}"#
            ),
        )
        .unwrap();
        std::fs::write(
            agents.join("agent-0/wire.jsonl"),
            format!("{}\n", r#"{"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"text","text":"子任务结论"}}}"#),
        )
        .unwrap();

        let runs = crate::transcript::read_subagent_chat(&KIMI_TRANSCRIPT, &main, "tool_x");
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].label.as_deref(), Some("agent-0"));
        assert!(
            matches!(&runs[0].items[0], ChatItem::AssistantDelta { text, .. } if text == "子任务结论"),
            "实际：{:?}",
            runs[0].items
        );
        // 没有对应结果行的 callId 不该猜一个流出来。
        assert!(
            crate::transcript::read_subagent_chat(&KIMI_TRANSCRIPT, &main, "tool_none").is_empty()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn install_resolves_config_path_under_share_dir() {
        // 目录优先级本身由 meowo-agent 的变体表单测覆盖（不碰真实 home）；这里只守住薄封装的一致性：
        // config.toml 必须落在 share_dir 下，argv 非空且指向 kimi。
        // env_guard：两次实况解析之间若有并行测试改写 home/SHARE_DIR 类环境变量，左右两边
        // 会各看到一份（CI 实拍：左侧真 home、右侧别的测试的临时目录）。本测试不写环境，
        // 但读环境，同样要排队。
        let _env = crate::env_guard();
        let inst = kimi_install().expect("resolve 应总能给出实况或默认落点");
        assert_eq!(
            inst.config_path(),
            kimi_share_dir().unwrap().join("config.toml")
        );
        let argv = kimi_launch_argv();
        assert_eq!(argv.len(), 1);
        assert!(argv[0].to_ascii_lowercase().contains("kimi"));
    }

    /// 回归（多账号）：profile 会话的 `session_index.jsonl` 落在 `~/.meowo/profiles/kimi/<id>/`
    /// 下，而 meowo-app 进程没有 `KIMI_CODE_HOME`。修复前 `session_dir` 只查默认目录，profile
    /// 会话定位不到 → 改名静默不生效（meowo 里改了名，kimi 自己的会话列表还是旧名）。
    #[test]
    fn session_lookup_and_rename_cover_managed_profile_dirs() {
        let _env = crate::env_guard();
        let home = std::env::temp_dir().join(format!("meowo-kimi-rename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);

        // 默认账号的数据目录也在，且索引里有**别的**会话——默认目录的查找不能因新候选而回退。
        let default_sid = format!("kimi-default-sid-{}", std::process::id());
        let default_share = home.join(".kimi-code");
        let default_session = default_share.join("sessions/wd/session_default");
        std::fs::create_dir_all(&default_session).unwrap();
        std::fs::write(
            default_share.join("session_index.jsonl"),
            serde_json::json!({"sessionId": default_sid, "sessionDir": default_session})
                .to_string()
                + "\n",
        )
        .unwrap();

        // profile 数据目录 = profile 根（`KIMI_CODE_HOME` 就指向它，见 plugins/kimi 的 PROFILE）。
        let profile_sid = format!("kimi-profile-sid-{}", std::process::id());
        let profile_share = home
            .join(".meowo")
            .join("profiles")
            .join("kimi")
            .join("work");
        let profile_session = profile_share.join("sessions/wd/session_profile");
        std::fs::create_dir_all(&profile_session).unwrap();
        std::fs::write(
            profile_share.join("session_index.jsonl"),
            serde_json::json!({"sessionId": profile_sid, "sessionDir": profile_session})
                .to_string()
                + "\n",
        )
        .unwrap();
        std::fs::write(profile_session.join("state.json"), r#"{"title":"旧名"}"#).unwrap();

        let old_userprofile = std::env::var("USERPROFILE").ok();
        let old_home = std::env::var("HOME").ok();
        // meowo PTY 里跑测试会带着指向真库的 MEOWO_DB——数据根解析优先读它，
        // 不一并指进临时 home 的话，managed 目录会扫到真实 profile 而不是本用例造的。
        let old_db = std::env::var("MEOWO_DB").ok();
        std::env::set_var("USERPROFILE", &home);
        std::env::set_var("HOME", &home);
        std::env::set_var("MEOWO_DB", home.join(".meowo").join("board.db"));

        // 默认目录的会话照常命中；profile 目录的会话也查得到（修复前这里返回 None）。
        assert_eq!(
            session_dir(&default_sid).as_deref(),
            Some(default_session.as_path())
        );
        assert_eq!(
            session_dir(&profile_sid).as_deref(),
            Some(profile_session.as_path())
        );
        assert_eq!(session_dir("no-such-sid"), None);

        // 端到端：profile 会话的改名真正写进它自己目录的 state.json。
        assert!(set_custom_title(&profile_sid, "新名字"));
        let state: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(profile_session.join("state.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(state["title"], "新名字");
        assert_eq!(state["isCustomTitle"], true);
        assert!(!set_custom_title("no-such-sid", "x"));

        match old_userprofile {
            Some(v) => std::env::set_var("USERPROFILE", v),
            None => std::env::remove_var("USERPROFILE"),
        }
        match old_home {
            Some(v) => std::env::set_var("HOME", v),
            None => std::env::remove_var("HOME"),
        }
        match old_db {
            Some(v) => std::env::set_var("MEOWO_DB", v),
            None => std::env::remove_var("MEOWO_DB"),
        }
        let _ = std::fs::remove_dir_all(&home);
    }
    /// 每条 usage.record（含压缩请求那条）都是一次调用的花费，逐条相加。
    #[test]
    fn token_totals_sum_every_usage_record() {
        let mut p = KimiParser::default();
        p.fold_line(r#"{"type":"usage.record","agentId":"main","usage":{"inputOther":8190,"output":108,"inputCacheCreation":0},"usageScope":"turn","time":1}"#);
        p.fold_line(r#"{"type":"usage.record","agentId":"main","usage":{"inputOther":3623,"output":302,"inputCacheRead":8192,"inputCacheCreation":5},"usageScope":"session","time":2}"#);
        let t = p.to_info().tokens.expect("tokens");
        assert_eq!((t.input, t.cache_read, t.cache_write, t.output), (11813, 8192, 5, 410));
        assert_eq!(t.last_call_ms, Some(2));
    }

    /// 时间线：每条 usage.record 按它的 time 落桶。
    #[test]
    fn token_timeline_buckets_each_usage_record() {
        let mut p = KimiParser::default();
        p.fold_line(r#"{"type":"usage.record","usage":{"inputOther":10,"output":1},"time":60000}"#);
        p.fold_line(r#"{"type":"usage.record","usage":{"inputOther":5,"inputCacheRead":20,"output":2},"time":120000}"#);
        p.fold_line(r#"{"type":"usage.record","usage":{"inputOther":1,"output":1},"time":900000}"#);
        assert_eq!(p.to_info().token_timeline.buckets(), &[(0, [15, 20, 0, 3]), (900_000, [1, 0, 0, 1])]);
    }

}
