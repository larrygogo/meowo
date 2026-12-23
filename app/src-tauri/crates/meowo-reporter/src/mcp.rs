//! `meowo-reporter mcp`：给 agent 用的 stdio MCP 服务器，提供「操作 Meowo 对话窗面板里的
//! 浏览器」这组工具。调用经 broker 的 TCP 通道转给 Meowo 执行（app 侧 browser_agent.rs）。
//!
//! 只在 Meowo 托管的会话里有用：那里的 agent 环境带着 `MEOWO_PTY_ENDPOINT` 和按会话签发的
//! `MEOWO_PTY_TOKEN`，Meowo 凭它知道是哪个会话、该操作哪个面板浏览器。别处（外部终端、
//! Kimi Code 桌面版也读同一份 kimi `mcp.json`）没有这两个变量，工具列表就是空的，不添乱。
//!
//! 另有一个与浏览器无关的工具 `send_image`：agent 想让用户看到一张图时调用，Meowo 把图复制进
//! 自己的持久目录（`~/.meowo/images/sent`），对话里显示成 agent 发来的图片消息（app 侧
//! chat_images.rs）。浏览器开关关掉时以 `mcp --no-browser` 启动，只列这一个工具。
//!
//! 协议是 MCP 的 stdio 传输：每行一条 JSON-RPC 2.0 消息。只实现用得到的几个方法。

use std::io::{BufRead, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use meowo_protocol::broker::{write_v2_handshake, BrokerRequest};
use serde_json::{json, Value};

/// 一次浏览器操作最多等多久（页面加载 + 脚本执行，app 侧各自另有上限）。
const CALL_TIMEOUT: Duration = Duration::from_secs(120);

/// 只给发图工具、不给浏览器工具的启动参数（用户关了「允许 agent 操作面板浏览器」时）。
pub const NO_BROWSER_FLAG: &str = "--no-browser";

/// 发图工具名。app 侧 pty.rs 按这个名字分流，不走浏览器。
const SEND_IMAGE: &str = "send_image";
/// 改前改后对照工具名。和发图一样不走浏览器、不受浏览器开关约束。
const COMPARE_IMAGES: &str = "compare_images";

/// 方案卡工具名。同样不走浏览器、不受浏览器开关约束。
const OFFER_CHOICES: &str = "offer_choices";

/// 交文件、主动提醒：同样不走浏览器、不受浏览器开关约束。
const SEND_FILE: &str = meowo_agent::images::SEND_FILE;
const NOTIFY_USER: &str = meowo_agent::images::NOTIFY_USER;
const ASK_FORM: &str = meowo_agent::images::ASK_FORM;
const SHOW_HTML: &str = meowo_agent::images::SHOW_HTML;
const SHOW_COPYABLE: &str = meowo_agent::images::SHOW_COPYABLE;
const ADD_ITEM: &str = "add_item";
const UPDATE_ITEM: &str = "update_item";
const FINISH_ITEM: &str = "finish_item";

/// 不受浏览器开关约束的那组（发图、对照、方案卡、交文件、提醒、表单、视图卡）。
fn is_image_tool(name: &str) -> bool {
    meowo_agent::images::IMAGE_TOOLS.contains(&name)
}

/// 失败回执要带 `[Image error: …]` 前缀的：只有图片三件套（前端按这个前缀画「图片发送失败」）。
fn wants_image_error(name: &str) -> bool {
    name == SEND_IMAGE || name == COMPARE_IMAGES || name == OFFER_CHOICES
}

#[derive(Clone, Copy)]
struct Options {
    browser: bool,
}

pub fn run(args: &[String]) {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let channel = broker();
    let options = Options {
        browser: !args.iter().any(|a| a == NO_BROWSER_FLAG),
    };
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(reply) = respond(&message, channel.as_ref(), options) {
            let _ = writeln!(stdout, "{reply}");
            let _ = stdout.flush();
        }
    }
}

fn broker() -> Option<(String, String)> {
    let endpoint = std::env::var("MEOWO_PTY_ENDPOINT")
        .ok()
        .filter(|v| !v.is_empty())?;
    let token = std::env::var("MEOWO_PTY_TOKEN")
        .ok()
        .filter(|v| !v.is_empty())?;
    Some((endpoint, token))
}

/// 处理一条消息；通知（没有 id）不回。
fn respond(message: &Value, channel: Option<&(String, String)>, options: Options) -> Option<Value> {
    let id = message.get("id")?.clone();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => {
            let result = json!({
                "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2025-06-18"),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "meowo", "version": env!("CARGO_PKG_VERSION") },
            });
            // 工具能力通过 tools/list 的 schema 暴露。不要再把行为规则拼进 MCP 的全局
            // instructions，它会变成模型的额外提示，无法保证和真实产品行为保持一致。
            result
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": if channel.is_some() { tools(options) } else { Vec::new() } }),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let (content, is_error) = match channel {
                Some(_) if !matches!(name, ADD_ITEM | UPDATE_ITEM | FINISH_ITEM | "session_context" | "memory_save" | "memory_review" | "memory_search" | "memory_update" | "memory_forget" | "memory_feedback") && !is_image_tool(name) && !options.browser => (
                    vec![json!({ "type": "text", "text": "用户在 Meowo 设置里关掉了「允许 agent 操作面板浏览器」，这组工具现在不能用。" })],
                    true,
                ),
                Some(channel) => match call(channel, name, prepare_args(name, args)) {
                    Ok(content) => (content, false),
                    Err(error) => (vec![json!({ "type": "text", "text": error_text(name, error) })], true),
                },
                None => (
                    vec![
                        json!({ "type": "text", "text": error_text(name, "只有在 Meowo 里托管的会话才能用这组工具".into()) }),
                    ],
                    true,
                ),
            };
            json!({ "content": content, "isError": is_error })
        }
        _ => {
            return Some(
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("不支持的方法：{method}") } }),
            );
        }
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

/// 发图失败的回执固定以 `[Image error: <code>] ` 开头（contract.md）：app 侧的失败已带前缀，
/// 这里补上连不上 Meowo 这类通道层失败，前端只认一种形态。
fn error_text(tool: &str, error: String) -> String {
    if !wants_image_error(tool) || error.starts_with(meowo_agent::images::ERROR_PREFIX) {
        return error;
    }
    meowo_agent::images::ImageError::new(meowo_agent::images::ImageErrorCode::Forbidden, error)
        .receipt()
}

/// 发图的本地相对路径按本进程的工作目录补全：本服务器由 agent 拉起，工作目录就是 agent 的；
/// Meowo 那边不知道 agent 在哪个目录。`~/` 也在这里展开。网址原样转发。
fn prepare_args(tool: &str, mut args: Value) -> Value {
    if tool == OFFER_CHOICES {
        let cwd = std::env::current_dir().ok();
        if let Some(options) = args.get_mut("options").and_then(Value::as_array_mut) {
            for option in options {
                for key in ["image", "html_path"] {
                    let Some(source) = option.get(key).and_then(Value::as_str).map(str::trim) else {
                        continue;
                    };
                    if let Some(path) = absolute_source(source, cwd.as_deref()) {
                        option[key] = json!(path.to_string_lossy());
                    }
                }
            }
        }
        return args;
    }
    if tool == ADD_ITEM {
        let cwd = std::env::current_dir().ok();
        if let Some(images) = args.get_mut("images").and_then(Value::as_array_mut) {
            for img in images {
                let Some(source) = img.as_str().map(str::trim) else {
                    continue;
                };
                if let Some(path) = absolute_source(source, cwd.as_deref()) {
                    *img = json!(path.to_string_lossy());
                }
            }
        }
        return args;
    }
    let keys: &[&str] = match tool {
        SEND_IMAGE => &["source"],
        COMPARE_IMAGES => &["before", "after"],
        SEND_FILE | SHOW_HTML => &["path"],
        _ => return args,
    };
    let cwd = std::env::current_dir().ok();
    for key in keys {
        let Some(source) = args.get(*key).and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if let Some(path) = absolute_source(source, cwd.as_deref()) {
            args[*key] = json!(path.to_string_lossy());
        }
    }
    args
}

fn absolute_source(source: &str, cwd: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    if source.is_empty() {
        return None;
    }
    // 网址（含 file:）原样转发；Windows 盘符 `C:` 不算网址方案。
    if let Some((scheme, _)) = source.split_once(':') {
        if scheme.len() > 1
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        {
            return None;
        }
    }
    if let Some(rest) = source.strip_prefix("~/").or_else(|| source.strip_prefix("~\\")) {
        return meowo_agent::home_dir().map(|home| home.join(rest));
    }
    let path = std::path::Path::new(source);
    if path.is_absolute() {
        return None;
    }
    cwd.map(|cwd| cwd.join(path))
}

/// 转给 Meowo 执行，回来的是 MCP 的 content 列表：文字一段，截图另加一张图。
fn call(
    (endpoint, token): &(String, String),
    tool: &str,
    args: Value,
) -> Result<Vec<Value>, String> {
    let addr = endpoint
        .to_socket_addrs()
        .ok()
        .and_then(|mut addrs| addrs.next())
        .ok_or("连不上 Meowo（地址无效）")?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
        .map_err(|_| "连不上 Meowo，它可能已经退出了".to_string())?;
    let _ = stream.set_read_timeout(Some(CALL_TIMEOUT));
    write_v2_handshake(
        &mut stream,
        &BrokerRequest::Browser {
            token: token.clone(),
            tool: tool.to_string(),
            args,
        },
    )
    .map_err(|_| "向 Meowo 发送请求失败".to_string())?;
    let mut reply = String::new();
    stream
        .read_to_string(&mut reply)
        .map_err(|_| "等 Meowo 回应超时".to_string())?;
    if reply.trim().is_empty() {
        // 旧版 Meowo 不认识这种请求，会直接断开。
        return Err("Meowo 没有回应：可能版本太旧，不支持面板浏览器".into());
    }
    let value: Value =
        serde_json::from_str(&reply).map_err(|_| "Meowo 的回应无法解析".to_string())?;
    if value.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(content_of(&value))
    } else {
        Err(value
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("操作失败")
            .to_string())
    }
}

fn content_of(value: &Value) -> Vec<Value> {
    let mut content = Vec::new();
    if let (Some(data), Some(mime)) = (
        value.get("image").and_then(Value::as_str),
        value.get("mime").and_then(Value::as_str),
    ) {
        content.push(json!({ "type": "image", "data": data, "mimeType": mime }));
    }
    let text = value.get("text").and_then(Value::as_str).unwrap_or("");
    content.push(json!({ "type": "text", "text": text }));
    content
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": { "type": "object", "properties": properties, "required": required },
    })
}

fn compare_images_tool() -> Value {
    tool(
        COMPARE_IMAGES,
        "对两张本地截图做像素级比较，并在对话里显示对照卡和差异图。支持拖动比较，返回变化比例与像素范围。支持 PNG、JPEG、GIF、WebP，单张不超过 20MB，不接受网址。",
        json!({
            "before": { "type": "string", "description": "改之前的截图：本地路径（绝对路径，或相对当前工作目录）" },
            "after": { "type": "string", "description": "改之后的截图：本地路径（绝对路径，或相对当前工作目录）" },
            "caption": { "type": "string", "description": "可选。随对照卡显示给用户的一句说明，比如改了什么" }
        }),
        &["before", "after"],
    )
}

fn send_image_tool() -> Value {
    tool(
        SEND_IMAGE,
        "在对话里显示一张本地图片，用户可以查看和保存。支持 PNG、JPEG、GIF、WebP、SVG，单张不超过 20MB，不接受网址。调用结果只返回确认文本。",
        json!({
            "source": { "type": "string", "description": "图片文件的本地路径（绝对路径，或相对当前工作目录）。不接受网址" },
            "caption": { "type": "string", "description": "可选。随图显示给用户的一句说明" }
        }),
        &["source"],
    )
}

fn offer_choices_tool() -> Value {
    tool(
        OFFER_CHOICES,
        "在对话里显示 2 到 4 个可选择的方案卡。每个方案可以带本地截图或 HTML 预览。用户选择后会以用户消息形式回传，也可以不选。截图支持 PNG、JPEG、GIF、WebP、SVG，单张不超过 20MB，不接受网址。调用结果立即返回确认文本。",
        json!({
            "question": { "type": "string", "description": "要用户决定的问题，一句话，比如「设置页用哪种布局？」" },
            "options": {
                "type": "array",
                "minItems": 2,
                "maxItems": 4,
                "description": "2~4 个方案，按你推荐的顺序排",
                "items": {
                    "type": "object",
                    "properties": {
                        "label": { "type": "string", "description": "方案的短名字，几个字，比如「列表式」" },
                        "description": { "type": "string", "description": "可选。一句说明这个方案的特点或代价" },
                        "image": { "type": "string", "description": "可选。这个方案的截图：本地路径（绝对路径，或相对当前工作目录）" },
                        "html": { "type": "string", "description": "可选。这个方案的可交互预览：一段自带全部内容的 HTML（要求同 show_html）。用户能在卡片里点着试。和 image、html_path 三选一" },
                        "html_path": { "type": "string", "description": "可选。同 html，但给本机 .html 文件的路径" }
                    },
                    "required": ["label"]
                }
            }
        }),
        &["question", "options"],
    )
}

fn send_file_tool() -> Value {
    tool(
        SEND_FILE,
        "用户要你发送、提供或下载本机文件时，必须调用这个工具。交付物包括安装包、报告、导出的表格或 PDF、日志压缩包和生成的配置文件。工具会复制一份文件快照，并在对话里显示文件卡，电脑端可以打开、定位或另存，手机端可以下载。不要生成 sandbox: 下载链接，不要只用复制命令（如 Copy-Item 或 cp），也不要在回复里贴路径让用户自己找。文本格式会自动附上一段受限内容预览。只接受单个本地文件，不接受文件夹和网址，单个不超过 512MB。调用结果不会返回完整文件内容。",
        json!({
            "path": { "type": "string", "description": "文件的本地路径（绝对路径，或相对当前工作目录）" },
            "caption": { "type": "string", "description": "可选。随文件卡显示给用户的一句说明，比如这是什么、怎么用" }
        }),
        &["path"],
    )
}

fn notify_user_tool() -> Value {
    use meowo_agent::images::NotifyLevel;
    let levels: Vec<_> = NotifyLevel::ALL.iter().map(|level| level.as_str()).collect();
    tool(
        NOTIFY_USER,
        "在对话里显示提醒卡片，并按 level 处理桌面与手机通知。progress 只显示在对话中。回执会返回实际投递结果。",
        json!({
            "message": { "type": "string", "description": "提醒的内容，一两句话，说清发生了什么、要用户做什么" },
            "level": { "type": "string", "enum": levels, "description": "done 长任务已完成（默认）。progress 关键进度。preview 页面可预览，可带 url。review 成果待验收，写明检查点。warning 有影响结果的风险。error 任务失败，说明原因和下一步。action 需要用户本人登录或授权。needs_you 需要用户决定才能继续。info 其他重要消息。" },
            "percent": { "type": "integer", "minimum": 0, "maximum": 100, "description": "仅 progress 可选。填写有依据的完成百分比，未知时省略。" },
            "url": { "type": "string", "maxLength": 2048, "description": "可选，卡片里可点击的 HTTP 或 HTTPS 地址，例如预览页面、验收用的 PR。请省略含账号、令牌等敏感信息的链接。" }
        }),
        &["message"],
    )
}

fn ask_form_tool() -> Value {
    let field = json!({
        "type": "object",
        "properties": {
            "label": { "type": "string", "description": "问题，一句短话，比如「部署到哪个环境」。表单内不重名" },
            "type": { "type": "string", "enum": ["text", "long_text", "choice", "multi_choice", "yes_no"], "description": "可选，默认 text。text 一行文字；long_text 多行文字；choice 单选；multi_choice 多选；yes_no 是或否" },
            "options": { "type": "array", "items": { "type": "string" }, "minItems": 2, "maxItems": 8, "description": "choice / multi_choice 必填：2~8 个选项" },
            "help": { "type": "string", "description": "可选。问题下面的一句说明，比如选了会有什么后果" },
            "placeholder": { "type": "string", "description": "可选。text / long_text 输入框里的提示，比如「比如 0.9.0」" },
            "default": { "type": "string", "description": "可选。预先填好的答案：text / long_text 给文字，choice 给其中一项，yes_no 给 \"true\" 或 \"false\"。multi_choice 不用这个，用 defaults" },
            "defaults": { "type": "array", "items": { "type": "string" }, "description": "可选，只给 multi_choice：预先勾上的几项" },
            "allow_other": { "type": "boolean", "description": "可选，只给 choice / multi_choice：多一个「其他」，用户可以填选项以外的答案" },
            "optional": { "type": "boolean", "description": "可选，默认 false（必填）。true 表示用户可以不填" }
        },
        "required": ["label"]
    });
    tool(
        ASK_FORM,
        "在对话里显示一个可填写的表单。用户提交后，卡片会以用户消息形式返回答案，也可以不填。支持 1 到 8 个字段，调用结果立即返回确认文本。",
        json!({
            "title": { "type": "string", "description": "表单标题，几个字，比如「部署配置」" },
            "intro": { "type": "string", "description": "可选。标题下的一句说明，比如为什么要问这些" },
            "fields": { "type": "array", "minItems": 1, "maxItems": 8, "description": "1~8 个字段，按要用户填的顺序排", "items": field }
        }),
        &["title", "fields"],
    )
}

fn show_html_tool() -> Value {
    tool(
        SHOW_HTML,
        "在对话里嵌入一块可交互的 HTML 页面。页面以调用时的快照显示，支持手机端和深浅主题。HTML、CSS、JS、SVG 与图片必须内联，页面不能联网或访问外部资源。支持 html 或本地 path，单页不超过 2MB。页面可调用 meowo.send 将文字放入用户输入框。调用结果只返回确认文本。",
        json!({
            "title": { "type": "string", "description": "卡片标题，几个字，比如「按钮动效对比」" },
            "html": { "type": "string", "description": "完整的 HTML 文本（可以只是一个片段，Meowo 会补上文档外壳）。和 path 二选一" },
            "path": { "type": "string", "description": "本机 .html 文件的路径（绝对路径，或相对当前工作目录）。和 html 二选一" },
            "height": { "type": "integer", "minimum": 80, "maximum": 1600, "description": "可选。固定卡片高度（像素）。不给就跟着页面内容高度走，最高约半屏，再高在卡内滚动" }
        }),
        &["title"],
    )
}

fn show_copyable_tool() -> Value {
    let item = json!({
        "type": "object",
        "properties": {
            "label": { "type": "string", "description": "可选。这条文案的短标签，比如「简短版」「详细版」「邮件正文」" },
            "text": { "type": "string", "description": "要给用户复制的完整纯文本内容，保留分段换行" }
        },
        "required": ["text"]
    });
    tool(
        SHOW_COPYABLE,
        "在对话里显示可一键复制的纯文案卡片。支持单段 text，或 1 到 6 个带标签的 items。调用结果立即返回确认文本。",
        json!({
            "title": { "type": "string", "description": "可选。卡片标题或用途，几个字，比如「回复章然」「群公告草稿」" },
            "text": { "type": "string", "description": "单段可复制纯文本，保留换行。和 items 二选一" },
            "items": { "type": "array", "minItems": 1, "maxItems": 6, "description": "多段可复制条目（如简短版/详细版、主题/正文）。和 text 二选一", "items": item },
            "note": { "type": "string", "description": "可选。卡片底部的简短提示，比如适用对象或发送前需确认的占位信息" }
        }),
        &[],
    )
}

fn add_item_tool() -> Value {
    tool(
        ADD_ITEM,
        "在 Meowo 工作区记下一条新事项（未开始状态，不启动新会话）。用户在当前会话中提到「记下来」「回头弄」或发现另一个待处理问题时调用。来源由 Meowo 按当前会话自动填写，不需要自己写。支持附带本机图片路径。",
        json!({
            "title": { "type": "string", "description": "事项标题，一句话说清要做什么（动词开头，60 字以内）" },
            "note": { "type": "string", "description": "可选。背景、复现步骤、现象说明或链接" },
            "workspace": { "type": "string", "description": "可选。目标工作区名称或目录；不填则记进当前会话所在工作区" },
            "images": {
                "type": "array",
                "items": { "type": "string" },
                "description": "可选。要附带的本机图片路径列表（会复制到 Meowo 持久目录）"
            }
        }),
        &["title"],
    )
}

fn update_item_tool() -> Value {
    let ledger_entry = json!({
        "type": "object",
        "properties": {
            "id": { "type": "string", "description": "可选。条目稳定编号" },
            "text": { "type": "string", "description": "这项具体内容（一句话）" },
            "status": { "type": "string", "enum": ["open", "active", "done", "dropped"], "description": "open=待处理，active=正在做，done=已做完，dropped=决定不做" },
            "note": { "type": "string", "description": "可选。补充说明或阶段结论" }
        },
        "required": ["text", "status"]
    });
    tool(
        UPDATE_ITEM,
        "更新当前会话关联事项的备注、当前方案、阶段结论或进展台账（只允许改当前会话关联的事项）。调研完或推进完一步后调用，这样用户在右侧进展面板就能一眼看到方案、已做/未做/不做的项，换另一个会话继续时也能自动带上结论。",
        json!({
            "item_id": { "type": "integer", "description": "可选。事项编号；不填则自动更新当前会话关联的事项" },
            "note": { "type": "string", "description": "可选。更新事项备注或追加说明" },
            "plan": { "type": "string", "description": "可选。当前推进方案（简明几句话）" },
            "conclusion": { "type": "string", "description": "可选。阶段结论或根因总结（下次派子会话或换 Agent 继续时会自动带上）" },
            "ledger": {
                "type": "array",
                "items": ledger_entry,
                "description": "可选。整份最新进展台账列表（会替换旧台账）"
            }
        }),
        &[],
    )
}

fn finish_item_tool() -> Value {
    tool(
        FINISH_ITEM,
        "把当前会话关联的事项标记为已完成并收起。只在确认这件事项已经收尾交付时调用。",
        json!({
            "item_id": { "type": "integer", "description": "可选。事项编号；不填则完成当前会话关联的事项" },
            "conclusion": { "type": "string", "description": "可选。最终结论（比如改了什么、PR 或验证结果）" }
        }),
        &[],
    )
}

fn tools(options: Options) -> Vec<Value> {
    let mut list = vec![send_image_tool(), compare_images_tool(), offer_choices_tool(), send_file_tool(), notify_user_tool(), ask_form_tool(), show_html_tool(), show_copyable_tool(), add_item_tool(), update_item_tool(), finish_item_tool()];
    let keywords = json!({"type":"array","maxItems":12,"items":{"type":"string","maxLength":64}});
    let fields = json!({
        "scope":{"type":"string","enum":["global","workspace","project"]},
        "text":{"type":"string","maxLength":500},
        "type":{"type":"string","enum":["decision","preference","correction","fact","lesson","task"]},
        "topic":{"type":"string","maxLength":64,"description":"单一决定或偏好的稳定主题，如 remote.turn"},
        "keywords": keywords,
        "review":{"type":"boolean","description":"推测、歧义必须传 true 等待确认"},
        "project":{"type":"string","description":"多目录工作区中已挂载的目录绝对路径"},
        "evidence":{"type":"string","description":"当前会话中用户表达决定的完整单条原话，仅用于核实，禁止包含秘密"}
    });
    list.push(tool("memory_save", "保存一条记忆记录。字段包含范围、文本、类型、主题、检索关键词和是否需要复核。",fields.clone(), &["scope","text","review"]));
    let mut update = fields;
    update["supersedes"]=json!({"type":"integer","description":"被替代记忆的编号"});
    update["completed"]=json!({"type":"boolean","description":"任务完成并归档，仅限 task"});
    update["version"]=json!({"type":"integer","description":"检索到的原版本号"});
    list.push(tool("memory_update","更新一条已有记忆记录，并提交被替代的编号与版本。",update,&["scope","text","review","supersedes","version"]));
    list.push(tool("memory_forget","删除一条已有记忆记录，需要提交编号和版本。",json!({
        "id":{"type":"integer"},"version":{"type":"integer"}
    }),&["id","version"]));
    list.push(tool("memory_feedback","反馈本会话已召回记忆的质量。",json!({
        "id":{"type":"integer"},"reaction":{"type":"string","enum":["helpful","irrelevant","outdated"]}
    }),&["id","reaction"]));
    list.push(tool("memory_review", "提交 session_context 返回的历史筛选结果。choices 为空表示没有可保存的记录。", json!({
        "batch":{"type":"string"},
        "choices":{"type":"array","maxItems":8,"items":{"type":"object","properties":{
            "index":{"type":"integer","minimum":0},
            "scope":{"type":"string","enum":["global","workspace","project"]}
        },"required":["index","scope"],"additionalProperties":false}}
    }), &["batch","choices"]));
    let search = json!({
        "keywords":keywords,
        "topics":keywords,
        "project":{"type":"string","description":"多目录工作区选定的项目绝对路径"},
        "query": {"type":"string", "description":"传入空格分隔的任务关键词以召回相关公共记忆，例如 Bun 发布。"}
    });
    list.push(tool("memory_search","切换任务、项目或压缩后按需检索。用关键词和别名查询当前有效记忆。",search.clone(),&["query"]));
    list.push(tool("session_context", "返回当前会话上下文和可用记忆，支持按关键词、主题或项目查询。", search,&[]));
    if options.browser {
        list.extend(browser_tools());
    }
    list
}

fn browser_tools() -> Vec<Value> {
    let r = json!({ "type": "string", "description": "元素编号，来自 browser_snapshot，如 e12" });
    vec![
        tool(
            "browser_open",
            "在面板浏览器中打开网址并返回页面快照。没有页签时会新建，给出 url 时会跳转。",
            json!({ "url": { "type": "string", "description": "可选。网址，localhost:5173 这类会自动补 http://" } }),
            &[],
        ),
        tool(
            "browser_navigate",
            "在面板浏览器里打开网址，等加载完返回页面快照。",
            json!({ "url": { "type": "string" } }),
            &["url"],
        ),
        tool(
            "browser_snapshot",
            "读取当前页面：标题、网址、文字，以及可交互元素和它们的编号。",
            json!({}),
            &[],
        ),
        tool(
            "browser_click",
            "按编号点击元素，返回点击后的页面快照。",
            json!({ "ref": r }),
            &["ref"],
        ),
        tool(
            "browser_type",
            "往输入框里填文字（会替换原有内容），可选同时提交表单。返回页面快照。",
            json!({ "ref": r, "text": { "type": "string" }, "submit": { "type": "boolean", "description": "填完后提交（相当于按回车）" } }),
            &["ref", "text"],
        ),
        tool(
            "browser_select",
            "在下拉框里选一项（按选项文字或值）。",
            json!({ "ref": r, "value": { "type": "string" } }),
            &["ref", "value"],
        ),
        tool(
            "browser_press",
            "向当前焦点元素按一个键，如 Enter、Escape、ArrowDown、Tab。",
            json!({ "key": { "type": "string" } }),
            &["key"],
        ),
        tool(
            "browser_scroll",
            "滚动页面：给 ref 就滚到那个元素，否则按 dy 像素向下滚（负数向上）。",
            json!({ "ref": r, "dy": { "type": "number" } }),
            &[],
        ),
        tool(
            "browser_wait_for",
            "等页面上出现某段文字（最多 seconds 秒）；不给 text 就单纯等待。",
            json!({ "text": { "type": "string" }, "seconds": { "type": "number" } }),
            &[],
        ),
        tool("browser_screenshot", "截下面板浏览器当前的画面（图片）。要看排版、样式、颜色、图表这些快照文字表达不了的东西时用。", json!({}), &[]),
        tool(
            "browser_emulate",
            "模拟设备：设视口尺寸、UA、附加请求头，跳转后仍保持，直到 reset 或关页签。面板窄时响应式网站会显示手机版，要测桌面版用 device: desktop。每次调用整体替换之前的设置：没给的项回到默认（不模拟），要同时保持手机尺寸并加请求头就在一次调用里一起给。附加请求头会随这个页签发出的所有请求发送（包括第三方域名），别放不该外传的令牌。改了 UA 或请求头会自动刷新页面（SSR 才拿得到新的那一版），只改尺寸不刷新。返回新的页面快照。目前只有 Windows 支持。",
            json!({
                "device": { "type": "string", "enum": ["desktop", "tablet", "mobile", "reset"], "description": "desktop=1280×800；tablet=820×1180 触屏、iPad UA；mobile=390×844 触屏、iPhone UA；reset=全部还原成面板实际大小和默认 UA" },
                "width": { "type": "integer", "description": "视口宽（CSS 像素，200～4096），覆盖预设" },
                "height": { "type": "integer", "description": "视口高（CSS 像素，200～4096），覆盖预设" },
                "user_agent": { "type": "string", "description": "自定义 UA，覆盖预设的 UA" },
                "headers": { "type": "object", "additionalProperties": { "type": "string" }, "description": "附加请求头，如 {\"Accept-Language\": \"en-US\"}" }
            }),
            &[],
        ),
        tool("browser_back", "后退。", json!({}), &[]),
        tool("browser_forward", "前进。", json!({}), &[]),
        tool("browser_reload", "刷新页面。", json!({}), &[]),
        tool(
            "browser_close",
            "关闭你正在用的面板浏览器页签（用户自己开的其他页签不动）。网页事情做完、页签不再需要时用；之后再 browser_open 会新开一个。",
            json!({}),
            &[],
        ),
        tool(
            "browser_evaluate",
            "在页面里执行一段 JavaScript 表达式，返回结果（会转成 JSON）。可以用 await（如 await fetch(...).then(r => r.json())），最多等 15 秒。读不到快照里的内容时用。",
            json!({ "expression": { "type": "string" } }),
            &["expression"],
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Options = Options { browser: true };
    const IMAGES_ONLY: Options = Options { browser: false };

    fn names(list: &Value) -> Vec<String> {
        list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn handshake_and_tool_list() {
        let init = respond(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } }), None, ALL).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(init["result"]["serverInfo"]["name"], "meowo");
        // 没有令牌（不在 Meowo 托管的会话里）：不给说明，免得教别处的模型用不存在的工具。
        assert!(init["result"].get("instructions").is_none(), "{init}");
        let channel = ("127.0.0.1:1".to_string(), "t".to_string());
        let init = respond(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }), Some(&channel), ALL).unwrap();
        assert!(init["result"].get("instructions").is_none(), "{init}");
        // 通知不回。
        assert!(respond(
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            None,
            ALL
        )
        .is_none());
        // 不在 Meowo 托管的会话里：没有工具，免得在别处添乱。
        let list = respond(
            &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
            None,
            ALL,
        )
        .unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 0);
        let channel = ("127.0.0.1:1".to_string(), "t".to_string());
        let list = respond(
            &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
            Some(&channel),
            ALL,
        )
        .unwrap();
        let all = names(&list);
        assert!(all.iter().any(|n| n == "browser_snapshot") && all.iter().any(|n| n == "browser_click"));
        assert!(all.iter().any(|n| n == "send_image"));
        let unknown = respond(
            &json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/list" }),
            None,
            ALL,
        )
        .unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
    }

    /// 浏览器开关关掉（`mcp --no-browser`）：只列发图工具，浏览器工具调用被拒。
    #[test]
    fn no_browser_lists_only_send_image() {
        let channel = ("127.0.0.1:1".to_string(), "t".to_string());
        let list = respond(
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
            Some(&channel),
            IMAGES_ONLY,
        )
        .unwrap();
        assert_eq!(
            names(&list),
            ["send_image", "compare_images", "offer_choices", "send_file", "notify_user", "ask_form", "show_html", "show_copyable", "add_item", "update_item", "finish_item", "memory_save", "memory_update", "memory_forget", "memory_feedback", "memory_review", "memory_search", "session_context"].map(String::from).to_vec()
        );
        let reply = respond(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "browser_snapshot" } }), Some(&channel), IMAGES_ONLY).unwrap();
        assert_eq!(reply["result"]["isError"], true);
        let init = respond(&json!({ "jsonrpc": "2.0", "id": 3, "method": "initialize", "params": {} }), Some(&channel), IMAGES_ONLY).unwrap();
        assert!(init["result"].get("instructions").is_none(), "{init}");
    }

    #[test]
    fn browser_default_is_visible_in_tool_list() {
        let all = tools(ALL);
        let open = all.iter().find(|entry| entry["name"] == "browser_open").unwrap();
        assert!(open["description"].as_str().unwrap().contains("返回页面快照"));
        assert!(!open["description"].as_str().unwrap().contains("默认优先"));
    }

    #[test]
    fn notify_user_describes_card_scenarios() {
        let schema = &notify_user_tool()["inputSchema"];
        assert_eq!(schema["required"], json!(["message"]));
        let props = &schema["properties"];
        for name in ["needs_you", "done", "info", "progress", "preview", "review", "action", "warning", "error"] {
            assert!(props["level"]["enum"].as_array().unwrap().contains(&json!(name)), "{name}");
            assert!(props["level"]["description"].as_str().unwrap().contains(name), "{name}");
        }
        assert_eq!(props["percent"]["minimum"], 0);
        assert_eq!(props["percent"]["maximum"], 100);
        assert_eq!(props["url"]["type"], "string");
    }

    #[test]
    fn send_image_schema_and_description() {
        let tool = send_image_tool();
        assert_eq!(tool["inputSchema"]["required"], json!(["source"]));
        assert!(tool["inputSchema"]["properties"]["caption"].is_object());
        assert!(tool["description"].as_str().unwrap().contains("显示一张本地图片"));
    }

    #[test]
    fn send_file_description_documents_inline_text_preview() {
        let tool = send_file_tool();
        let description = tool["description"].as_str().unwrap();
        assert!(description.contains("发送、提供或下载本机文件时，必须调用这个工具"));
        assert!(description.contains("安装包"));
        assert!(description.contains("不要生成 sandbox: 下载链接"));
        assert!(description.contains("Copy-Item 或 cp"));
        assert!(description.contains("文本格式会自动附上一段受限内容预览"));
        assert!(description.contains("手机端可以下载"));
    }

    /// 发图只收本地文件，限制由工具参数和后端校验共同保证。
    #[test]
    fn send_image_is_described_as_local_only() {
        let tool = send_image_tool();
        let description = tool["description"].as_str().unwrap();
        let source = tool["inputSchema"]["properties"]["source"]["description"].as_str().unwrap();
        assert!(description.contains("不接受网址"));
        assert!(source.contains("不接受网址"));
        let init = respond(&json!({ "jsonrpc": "2.0", "id": 9, "method": "initialize", "params": {} }), Some(&("127.0.0.1:1".to_string(), "t".to_string())), ALL).unwrap();
        assert!(init["result"].get("instructions").is_none(), "{init}");
    }

    #[test]
    fn screenshot_reply_becomes_image_content() {
        let content = content_of(
            &json!({ "ok": true, "text": "截图", "image": "QUJD", "mime": "image/jpeg" }),
        );
        assert_eq!(
            content[0],
            json!({ "type": "image", "data": "QUJD", "mimeType": "image/jpeg" })
        );
        assert_eq!(content[1]["text"], "截图");
        assert_eq!(content_of(&json!({ "ok": true, "text": "t" })).len(), 1);
    }

    /// 发图成功回执：app 回的只有文字（一句话 + 引用行），不会出现 image 块。
    #[test]
    fn send_image_reply_is_text_only() {
        let content = content_of(&json!({ "ok": true, "text": "图片已发给用户。\n[Image: source: C:/x.png]" }));
        assert_eq!(content.len(), 1);
        assert_eq!(content[0]["type"], "text");
    }

    #[test]
    fn call_outside_meowo_explains_why() {
        let reply = respond(&json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "browser_snapshot" } }), None, ALL).unwrap();
        assert_eq!(reply["result"]["isError"], true);
        // 发图失败一律带 `[Image error: <code>] ` 前缀（contract.md）。
        let reply = respond(&json!({ "jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": { "name": "send_image", "arguments": { "source": "a.png" } } }), None, ALL).unwrap();
        assert_eq!(reply["result"]["isError"], true);
        assert!(reply["result"]["content"][0]["text"].as_str().unwrap().starts_with("[Image error: forbidden] "));
        // 连不上 Meowo（端口 1 没人听）：同样带前缀。
        let channel = ("127.0.0.1:1".to_string(), "t".to_string());
        let reply = respond(&json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "send_image", "arguments": { "source": "C:/a.png" } } }), Some(&channel), ALL).unwrap();
        assert!(reply["result"]["content"][0]["text"].as_str().unwrap().starts_with("[Image error: "));
    }

    #[test]
    fn relative_source_resolves_against_cwd() {
        let cwd = std::path::Path::new(if cfg!(windows) { "C:/proj" } else { "/proj" });
        assert_eq!(
            absolute_source("out/chart.png", Some(cwd)),
            Some(cwd.join("out/chart.png"))
        );
        // 绝对路径、网址、file: 网址原样转发（None = 不改）。
        let abs = if cfg!(windows) { "C:/a/b.png" } else { "/a/b.png" };
        assert_eq!(absolute_source(abs, Some(cwd)), None);
        assert_eq!(absolute_source("https://x.com/a.png", Some(cwd)), None);
        assert_eq!(absolute_source("file:///C:/a.png", Some(cwd)), None);
        assert_eq!(absolute_source("", Some(cwd)), None);
        let args = prepare_args("browser_open", json!({ "url": "a" }));
        assert_eq!(args, json!({ "url": "a" }));
    }
}
