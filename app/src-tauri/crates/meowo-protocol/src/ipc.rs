//! Rust 后端与 TypeScript 前端之间的 Tauri IPC DTO。

use serde::{Deserialize, Serialize};

/// 发送前需要同一帧的文字和光标；分两次读取会把异步重绘误认为用户移动了光标。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct TerminalScreenFrameDto {
    pub lines: Vec<String>,
    /// 从 0 起的可见网格行。
    pub cursor_row: u16,
    /// 从 0 起的终端格列，不是 UTF-16 字符索引。
    pub cursor_col: u16,
    pub cursor_visible: bool,
    /// 光标所在格是暗色（SGR dim）。占位文字的画法：输入框里那句话是 CLI 画的提示，还是用户
    /// 真打出来的字，文字相同时靠它和光标位置分开（见 meowo-agent 的 composer::read）。
    #[serde(default)]
    #[cfg_attr(test, ts(as = "Option<bool>", optional))]
    pub cursor_dim: bool,
    /// 终端列数。行尾空白不在 `lines` 里，没有框的输入框要靠它才知道一行最多能放多少字
    /// （草稿里相邻两行是折行还是换行，见 meowo-agent 的 ComposerFidelity）。旧宿主不带。
    #[serde(default)]
    #[cfg_attr(test, ts(as = "Option<u16>", optional))]
    pub cols: u16,
    /// 终端行数。有的输入框可视高度跟着终端行数走、超出时不画任何标记（Claude：24 行的终端里
    /// 29 行草稿只画最后 7 行，2026-11-15 实拍），要靠它才知道草稿有没有显示全。旧宿主不带。
    #[serde(default)]
    #[cfg_attr(test, ts(as = "Option<u16>", optional))]
    pub rows: u16,
}

/// 手机看 CLI 会话的整屏画面，带颜色和粗体等样式。手机收不到实时输出，只能定时取整屏；
/// 只取文字会丢掉颜色（2026-12-04 用户问「我们做的这个终端有颜色吗」）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct TerminalPaintDto {
    pub cols: u16,
    pub rows: u16,
    /// 写进同尺寸终端就能还原这一屏的转义序列：先清屏，再逐行带样式写字，最后摆好光标。
    pub data: String,
    /// 这一屏对应的输出位置（与快照的 endOffset 同一把尺子）。手机从这里接着取增量输出，
    /// 往上滚出屏幕的行进 xterm 自己的回看区，画面才能往上翻（2026-12-04 用户：终端在手机上无法滚动）。
    #[cfg_attr(test, ts(type = "number"))]
    pub end: u64,
}

/// 一条待办。`status` 用字面量而非枚举：来源是各家 agent 的自由文本状态，
/// 归一化后仍可能出现本版本不认识的值，前端按未知处理即可，不该让整份反序列化失败。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct TodoDto {
    pub content: String,
    /// `pending` / `in_progress` / `completed`。
    pub status: String,
    /// 「上一任务」残留标记（用户开新回合时置位；transcript 重建路径没有此概念，恒 false）。
    /// true 的行不计入当前进度，前端渲染为弱化的「上一任务」区。
    pub stale: bool,
}

/// 一次子任务委派的展示信息。真正的子任务时间线不在这里——它住在 provider 的侧车流里，
/// 由 `get_subagent_transcript` 按 `ToolUse.id` 在用户展开时才读取。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct SubagentRef {
    /// 委派时写的一句话任务描述（claude/kimi 的 `description` 参数）。
    pub description: String,
    /// 子 agent 类型（`subagent_type`，如 general-purpose / explore）。
    pub agent_type: Option<String>,
    /// 这次调用派出几个子任务。kimi 的 `AgentSwarm` 一次可以派出十几个，
    /// 展开前就把规模显示出来；普通单发委派为 1。
    pub count: u32,
}

/// 编辑类工具回执里的一段统一 diff（claude 的 `toolUseResult.structuredPatch` 原样搬运）。
/// `lines` 每行首字符是 ` `/`-`/`+`；起始行号让对话页像终端一样标真实行号。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct DiffHunk {
    pub old_start: u32,
    pub new_start: u32,
    pub lines: Vec<String>,
}

/// 一次委派的结局统计。挂在**主链的工具结果**上，于是折叠状态下就能显示进度——
/// 不必先展开（展开要读侧车流，那是按需 I/O）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct SubagentOutcome {
    pub running: u32,
    pub completed: u32,
    pub failed: u32,
    /// 已交结论、但它自己派出的后台活儿还在跑（claude「is waiting on its own background work」通知）。
    /// 按完成算（completed=1），徽标次行提示「后台仍在运行」；之后 finished 到了就不再带它。
    /// 不按「进行中」算：本机实拍 9 次里 4 次之后再无 finished，挂着进行中会永远占着面板（做空第二轮）。
    /// false 时不下发，旧前端照旧。
    #[serde(default, skip_serializing_if = "is_false")]
    #[cfg_attr(test, ts(as = "Option<bool>", optional))]
    pub background_running: bool,
    /// 后台委派的任务 id（claude 启动回执里的 `agentId`）。后台子任务的真结局可能不走
    /// task-notification，而是主 agent 用 `TaskOutput` 拉取——那条回执挂在 TaskOutput 自己的
    /// 调用上，只有这个 id 能把它归回原委派。前端按「同 id 首见者为委派本体」路由。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    /// 这个子任务被叫停了（codex 的 `interrupt_agent`）：没跑完，也不是失败。此时三个计数都是 0，
    /// 前端显示「已中断」。false 时不下发。
    #[serde(default, skip_serializing_if = "is_false")]
    #[cfg_attr(test, ts(as = "Option<bool>", optional))]
    pub interrupted: bool,
}

/// 一个子任务的完整时间线。一次委派可能对应多条（kimi 的 `AgentSwarm`），
/// 故 `get_subagent_transcript` 返回的是列表而不是单份 items。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct SubagentRun {
    /// 分支标签（kimi 的 `agent-3`）。单发委派没有可显示的分支名时为 None。
    pub label: Option<String>,
    /// 归一化状态：`running` / `completed` / `failed`。None = 该 provider 没有留下状态
    /// 信号（claude 的 meta.json 只记身份不记结果）。
    pub status: Option<String>,
    pub items: Vec<ChatItem>,
}

/// 一次委派里**单条分支**的侧车实测状态（kimi `AgentSwarm` 的 `agent-N`）。
/// 面板把多发委派展开成逐分支一行后，每行的状态从各自的侧车流读，不再共用聚合结论。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct SubagentBranchProbeDto {
    /// 分支标签（kimi 的 `agent-3`）。单发委派没有可显示的分支名时为 None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// 归一化状态：`running` / `completed` / `failed`。该分支没留下状态信号时保持
    /// `running`——不能反过来断言它已结束（与聚合口径同一条规则）。
    pub status: String,
    /// 该分支侧车最后一次落盘的时刻（ISO-8601）；仅已结束的分支携带。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
}

/// 一次**未结**委派的侧车实测状态。折叠状态下的结局统计只来自主链回执，而并行委派的
/// 回执必须等同一步里的工具**全部**跑完才一起写盘——整批跑完之前，先收工的子任务在
/// 主链上毫无痕迹（实拍：4 个 explore 里 1 个已完成，进度面板仍是 0/4，四行耗时一律
/// 按「委派时刻→现在」算）。而侧车流自己带着终结标记，这里据此实测补齐。
///
/// 按需读取（用户展开进度面板时），不进历史轮询热路径——同 `SubagentRun`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct SubagentProbeDto {
    /// 归一化状态：`running` / `completed` / `failed`；侧车没留下状态信号、只读到了用量时
    /// 为 `unknown`（claude 的侧车不记结局，状态以主链回执为准，这里只补 token）。
    pub status: String,
    /// 子代理到此刻用掉的 token，口径对齐 Claude Code 终端子代理行的「↓ 387.8k tokens」
    /// （2.1.327 包内 `latestInputTokens + cumulativeOutputTokens`）：**最近一条**回复的输入
    /// （含缓存写入与缓存读取，即此刻的上下文大小）+ **每条**回复的输出累加。同一个子代理被
    /// SendMessage 续上后写的还是同一个侧车文件，这里是整个子代理的累计。
    /// None = 该 provider 的侧车不带用量（拿不到就不显示，不估算）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional, type = "number"))]
    pub tokens: Option<u64>,
    /// 侧车元数据里记的这次委派的说明（claude 的 `agent-<id>.meta.json` 的 description）。面板里由
    /// SendMessage 代表、最初委派不在已载入窗口里的子代理，靠它显示原来的名字，而不是续上时那句话。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub description: Option<String>,
    /// 侧车最后一次落盘的时刻（ISO-8601）。面板据此把耗时从「委派→现在」纠正成
    /// 真实执行时长；还在跑时为 None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    /// 逐分支实测状态，与侧车流的定位顺序一致（与面板展开的分支行按序号对应）。
    /// 旧前端没有此字段时按 `#[serde(default)]` 拿到空列表，退回聚合 `status` 的口径。
    #[serde(default)]
    pub branches: Vec<SubagentBranchProbeDto>,
    /// 还在跑时它此刻在做的一步：侧车里最近的一次工具调用。对话里折叠的子任务行据此写「读取 src/a.ts」，
    /// 不用展开就知道它在干什么。已结束、或侧车尾部还没有工具调用时为 None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub activity: Option<SubagentStepDto>,
}

/// 子任务的一步（见 [`SubagentProbeDto::activity`]）：和对话里的工具行同一组字段，界面用同一套动词和摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct SubagentStepDto {
    pub name: String,
    pub kind: ToolKind,
    pub summary: String,
}

/// 工具调用的语义类别。由各家插件在适配层按**自己的工具名表**给出，前端只认这个字段，
/// 不再按工具名的子串去猜（猜的规则是照 Claude 的命名调的，当时 gemini 的 read_file / replace
/// 全落进「其他」，Codex 的 wait_agent 因为名字含 agent 被当成子任务）。
/// 插件不认识的工具一律 `Other`，界面显示原始工具名。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    /// 读文件（含看图）。
    Read,
    /// 整文件写入。
    Write,
    /// 局部修改（替换、补丁、笔记本单元格）。
    Edit,
    /// 终端命令。
    Run,
    /// 搜索（内容、文件名）。
    Search,
    /// 网页（抓取、联网搜索）。
    Web,
    /// 子任务委派。
    Agent,
    /// 待办清单。
    Todo,
    /// agent 主动发给用户的图（Meowo MCP 的 `send_image`）。对话页把它显示成一条图片消息，
    /// 不是收起的工具行：图片路径在回执的 `[Image: source: …]` 引用行里，说明在 detail 里。
    Image,
    /// agent 向用户提问并等待作答（Claude `AskUserQuestion`、agy `ask_question`、qwen `ask_user_question`、
    /// OpenCode `question` 等）。对话页把它画成提问回执，而不是折叠进工作过程的普通工具行。
    Ask,
    #[default]
    Other,
}

/// 一道提问的题目与回答（[`ToolDetail::Ask`] 用）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct AskAnswerPair {
    pub question: String,
    pub answer: String,
}

/// 一次补丁里对单个文件的改动（codex 的 `apply_patch` 一次可以改多个文件）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct PatchFile {
    pub path: String,
    /// `add` / `update` / `delete`。
    pub op: String,
    /// 改名或移动时的新路径。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(type = "string", optional))]
    pub move_to: Option<String>,
    /// 各段改动。补丁格式不带行号时 `old_start` / `new_start` 为 0，前端据此不标行号。
    pub hunks: Vec<DiffHunk>,
    /// 完整的增删行数（hunks 可能已截断，行数不受影响）。
    pub added: u32,
    pub removed: u32,
    pub truncated: bool,
}

/// 工具调用的结构化详情：对话页「像终端那样」展开看——写了什么、改了什么、跑了什么
/// （用户实拍：终端里 Write 一行「Wrote 225 lines to …」+ 正文预览 + 「+262 lines」，
/// 对话页只有一个路径摘要）。只有插件认得的工具才填，认不得的留 None，前端退回
/// 摘要 + 回执。正文有上限（见各插件），超限置 truncated，前端据此标「已截断」而不是
/// 默默少一截。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ToolDetail {
    /// 整文件写入。`lines` 是**完整**行数（content 可能已截断，行数不受影响）。
    Write {
        path: String,
        content: String,
        lines: u32,
        truncated: bool,
    },
    /// 局部替换：old → new。
    Edit {
        path: String,
        old: String,
        new: String,
        replace_all: bool,
        truncated: bool,
    },
    /// 终端命令。
    Command {
        command: String,
        description: Option<String>,
    },
    /// 读文件，可带行范围。
    Read {
        path: String,
        offset: Option<u32>,
        limit: Option<u32>,
    },
    /// 搜索（Grep / Glob）。
    Search {
        pattern: String,
        path: Option<String>,
        glob: Option<String>,
    },
    /// 补丁式修改：一次调用改一到多个文件，diff 在调用时就有（codex 的 `apply_patch`）。
    Patch { files: Vec<PatchFile> },
    /// 网页：抓取的地址或联网搜索的查询词。一次调用可以带多个，这里列第一个，其余计数。
    Web {
        url: Option<String>,
        query: Option<String>,
        /// 除已列出的那个之外，这次调用还带了几个地址或查询。
        more: u32,
    },
    /// 发图（[`ToolKind::Image`]）：agent 给的来源（本地路径或网址，原样）与随图说明。
    /// 显示用的持久副本路径不在这里，在回执的引用行里（调用时还没复制）。
    Image {
        source: String,
        caption: Option<String>,
    },
    /// 向用户提问（[`ToolKind::Ask`]）：结构化题目列表，以及（若能从回执/宿主拿到）问答对。
    /// 前端优先读这里的题目和问答，不再依赖 Claude 专属的 `AskUserQuestion` 名称和英文回执正则。
    Ask {
        questions: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        answers: Option<Vec<AskAnswerPair>>,
    },
}

impl ToolDetail {
    /// 从发图工具的实参（`{source, caption}`）取详情；五家插件共用，参数名是 Meowo 自己定的。
    pub fn image_from_args(args: &serde_json::Value) -> Option<Self> {
        let text = |key: &str| {
            args.get(key)
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        Some(Self::Image {
            source: text("source")?,
            caption: text("caption"),
        })
    }
}

/// Provider 日志经插件解析后交给聊天归一化层的稳定消息单元。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChatItem {
    UserText {
        id: String,
        timestamp: Option<String>,
        text: String,
        /// 回合进行中被 CLI 插入的话（claude queued_command）。前端据此标「回合中插入」、
        /// 结算插话回执。false 不下发，旧前端/旧缓存缺字段按 false。
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        #[cfg_attr(test, ts(type = "boolean", optional))]
        interjected: bool,
        /// 这条消息所属回合的 id，provider 的记录里有才填（codex 的 `turn_id`）。同一回合里的
        /// 第二条起就是回合中途送进去的话：前端据此不把它当成「上一回合到此结束」。
        /// 与 `interjected` 分开，是因为后者还管撤回的轮数——codex 的回溯把插话也算一轮，
        /// 标成 interjected 会让撤回数错。None 不下发。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(type = "string", optional))]
        turn_id: Option<String>,
        /// 这句话是发给某个子代理的（claude：用户切到子代理视图直接发），值是它的任务描述。
        /// 正文只记在子代理侧车里，主链没有这条（2.1.322 实拍），不标出来前端既找不到它
        /// 判「未确认送达」，也说不清后面的回复是谁给的。None 不下发。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(type = "string", optional))]
        to_agent: Option<String>,
    },
    AssistantText {
        id: String,
        timestamp: Option<String>,
        text: String,
    },
    AssistantDelta {
        id: String,
        timestamp: Option<String>,
        text: String,
    },
    /// 回合级错误（API Error 等，CC 以 model=`<synthetic>` 写盘的系统插入文案）。
    /// 独立变体而非复用 AssistantText：前端要渲染成错误气泡，不能与模型正文同皮——
    /// 「API Error: Overloaded」被当成模型的话平铺在对话里，用户读不出这是故障。
    TurnError {
        id: String,
        timestamp: Option<String>,
        /// 短中文标签（与看板卡片的 error_label 同源，见 claude 插件 classify_error）。
        label: String,
        text: String,
    },
    Reasoning {
        id: String,
        timestamp: Option<String>,
        text: String,
    },
    ReasoningDelta {
        id: String,
        timestamp: Option<String>,
        text: String,
    },
    ToolUse {
        id: String,
        timestamp: Option<String>,
        name: String,
        /// 语义类别（见 [`ToolKind`]）。旧缓存缺字段按 `Other` 读回。
        #[serde(default)]
        kind: ToolKind,
        summary: String,
        /// Some = 这条是子任务委派（claude/kimi 的 `Agent` 工具）。委派出去的工作记在主
        /// transcript 之外的侧车流里，前端据此渲染成可展开条目，展开时才按需拉取。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subagent: Option<SubagentRef>,
        /// 结构化详情（见 [`ToolDetail`]）；插件认不得的工具为 None。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<ToolDetail>,
        /// ExitPlanMode 的完整计划文档（Kimi 在 display.plan 中携带）；普通工具为 None。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plan: Option<String>,
    },
    ToolResult {
        id: String,
        timestamp: Option<String>,
        tool_use_id: Option<String>,
        text: String,
        is_error: bool,
        /// 这条结果是某次子任务委派的回执时，带上各分支的结局统计。前端按
        /// `tool_use_id` 配到对应的委派上，于是折叠状态下也能显示状态。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subagent: Option<SubagentOutcome>,
        /// 编辑类工具的统一 diff（带真实行号与上下文）；插件拿不到时为 None，
        /// 前端退回按 ToolDetail 的旧段/新段两块展示。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        patch: Option<Vec<DiffHunk>>,
        /// 命令的退出码。provider 的回执里有才填；非零时 `is_error` 同时为 true。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(type = "number", optional))]
        exit_code: Option<i32>,
        /// 真实数量：读文件是读到的行数，搜索是命中条数。回执正文会被截断或包成 JSON，
        /// 按正文行数去数会少报或恒为 1；provider 给了结构化数字才填，没有则前端退回数正文。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(type = "number", optional))]
        count: Option<u32>,
        /// 这次调用没有跑完就被打断了（用户中断、所在回合被越过）。它是终态，不是失败：
        /// 前端显示「已中断」而不是红色报错。false 不下发。
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        #[cfg_attr(test, ts(type = "boolean", optional))]
        interrupted: bool,
    },
    Meta {
        id: String,
        timestamp: Option<String>,
        kind: String,
        /// 分隔条的附加事实（目前只有压缩：触发方式、压缩前 token、摘要正文）。
        /// provider 拿不到时为 None，前端照旧只显示一句「上下文已压缩」。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compaction: Option<CompactionDetail>,
    },
    /// 送达回执：CLI 正忙，把这条用户消息收进了自己的队列（对照 Kimi 的 prompt:accepted）。
    /// 不进对话时间线，前端只拿它推进发出消息的状态（发送中 → 已排队 → 已读到）。
    PromptQueued {
        id: String,
        timestamp: Option<String>,
        text: String,
    },
}

/// 压缩分隔条的细节（对照 Kimi 的「已自动压缩上下文（before → after tokens）· 查看摘要」）。
/// 压缩后用户最想知道的是「它还记得什么」：摘要正文就是答案，此前被整条丢弃。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct CompactionDetail {
    /// "auto"（上下文将满时 CLI 自己压的）/ "manual"（用户 /compact）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
    /// 压缩前的上下文 token 数。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(type = "number | null", optional))]
    pub pre_tokens: Option<u64>,
    /// 压缩摘要正文（喂回模型的那份上下文）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

/// 对话协议收到回合中输入后的处理时机。宿主代排队时不填。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub enum ChatMidTurnDelivery {
    CurrentTurn,
    /// 立即交给 Agent，由它安排处理。
    Agent,
}

/// 对话里能单独停下哪些进行中的工作。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub enum ChatTaskStop {
    /// 只能停子任务。
    Subagents,
    /// 子任务和后台命令都能停。
    All,
}

/// 对话协议原位撤回的影响范围。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub enum ChatUndoScope {
    Conversation,
    Workspace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "snake_case")]
pub enum PendingReviewKind {
    Approval,
    Question,
    Plan,
    /// Lead 关卡等 leader 拍板。
    Gate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "snake_case")]
pub enum LoginOutcome {
    Success,
    Cancelled,
    Timeout,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct LoginDoneEvent {
    pub operation_id: String,
    pub provider: String,
    pub outcome: LoginOutcome,
}

impl PendingReviewKind {
    pub fn from_stored(value: &str) -> Option<Self> {
        match value {
            "approval" => Some(Self::Approval),
            "question" => Some(Self::Question),
            "plan" => Some(Self::Plan),
            "gate" => Some(Self::Gate),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct AgentModeDto {
    pub dimension: String,
    pub value: String,
}
/// 对话界面的一次失败（见 [`ChatHistoryDto::acp_failure`]）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ChatFailureDto {
    /// 单调递增：前端据此判断是不是新的一条。
    pub seq: u32,
    /// `auth` 未登录或凭据失效（给去登录的入口）；`provider` 服务商拒绝（额度、密钥、模型）；
    /// `other` 其余（握手、进程退出等）。
    pub kind: String,
    /// 给用户看的一句话。
    pub message: String,
    /// CLI 或服务商的原话、stderr 末尾，折叠显示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub detail: Option<String>,
}


/// 对话界面会话里 Agent 自己报的一条命令或技能（见 [`ChatHistoryDto::acp_commands`]）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ChatCommandDto {
    /// 不带前缀的名字，如 `compact`、`review`、`skill:docs`。
    pub name: String,
    /// `command` 命令（`/name` 发出）；`skill` 技能（输入时的前缀见 `token`）。
    pub kind: String,
    /// 输入框里调用它时写的前缀：多数是 `/`，Codex 的技能是 `$`。
    pub token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub description: Option<String>,
    /// 参数提示，如 `[instructions]`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub argument_hint: Option<String>,
}

/// 对话界面会话里 Agent 报的可选项（模型、思考档），见 [`ChatHistoryDto::acp_options`]。
/// 选了以后存进会话的启动选择，下一条消息发出前由宿主按协议写给 Agent。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ChatOptionsDto {
    /// Agent 报的模型。空 = 没报（Codex 的模型清单另有来源）。
    pub models: Vec<ChatModelDto>,
    /// 当前模型：用户选过的优先，否则 Agent 报的当前值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub model: Option<String>,
    /// 不随模型变的思考档（ACP 的 thought_level 配置项）。随模型变的写在各模型的 `efforts` 里。
    pub efforts: Vec<String>,
    /// 当前思考档：用户选过的优先，否则 Agent 报的当前值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub effort: Option<String>,
}

/// Agent 报的一个模型。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ChatModelDto {
    pub id: String,
    pub label: String,
    /// 这个模型可选的思考档（Claude 每个模型各报一份）。
    pub efforts: Vec<String>,
    /// 切换模型时，原来的档位不适用就采用该模型声明的默认档。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub default_effort: Option<String>,
}

/// 已停用的「Meowo 托管」会话的对话页提示。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct RetiredManagedDto {
    /// 绑定过 CLI 自己的会话 id：可以走原生恢复路径用官方 CLI 打开；没绑定过只能看说明。
    pub resumable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ChatHistoryDto {
    /// 已停用的「Meowo 托管」会话（PR #172 删除了托管路线，旧库里的这类会话只读保留）。
    /// 前端据此把「会话已结束」换成「这种会话已停用」，有原生会话 id 时给「用官方 CLI 打开」。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub retired_managed: Option<RetiredManagedDto>,
    #[cfg_attr(test, ts(type = "number"))]
    pub session_id: i64,
    /// CLI 侧会话 id：前端以它为键的动作（重命名 rename_session、置顶 STAR_KEY）
    /// 从对话窗标题菜单发起时需要，数字主键替代不了。
    pub cc_session_id: String,
    pub title: String,
    pub status: String,
    pub provider: String,
    pub cwd: Option<String>,
    pub supported: bool,
    pub items: Vec<ChatItem>,
    /// 最近的完整计划。items 只是首屏尾部窗口，计划可能已经被裁出窗口。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub plan: Option<String>,
    #[cfg_attr(test, ts(type = "number"))]
    pub offset: u64,
    pub reset: bool,
    /// 这次 reset 源于 CLI 撤回了最近几轮（transcript 里出现撤回记录）。前端平时不采信
    /// 「reset 但 items 为空」（文件重写途中的瞬态），撤掉唯一一轮时整读结果确实为空，
    /// 靠它放行。false 不下发。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(test, ts(type = "boolean", optional))]
    pub undone: bool,
    pub pending_review: Option<PendingReviewKind>,
    pub model: Option<String>,
    /// 当前思考程度（statusline 的 `effort.level`，如 "high"）。模型不支持思考程度时
    /// CLI 不报，这里为 None，前端据此不显示档位控件。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub effort: Option<String>,
    pub agent_modes: Vec<AgentModeDto>,
    #[cfg_attr(test, ts(type = "number | null"))]
    pub context_pct: Option<i64>,
    #[cfg_attr(test, ts(type = "number | null"))]
    pub context_window: Option<i64>,
    /// 本会话累计的 token 去向与缓存时钟。None = 这家日志读不到拆分用量。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub token_usage: Option<TokenUsageDto>,
    /// 会话跑在哪个账号（profile id）上；缺省 = 默认账号。上下文卡片据此查这个对话所用账号的额度。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub profile: Option<String>,
    pub current_activity: Option<String>,
    /// 会话进程是否仍被认为存活（与看板 `session_connected` 同口径：pid 在进程表里，
    /// 或距最近事件不足宽限期）。status 是 hook 驱动的离散快照，进程死后 reaper 收尾前
    /// DB 里可能残留 running——前端展示运行态必须以此校正，否则出现「假运行中」。
    pub connected: bool,
    /// 托管 PTY 的实时屏幕状态（"working" | "idle" | "blocked"，非托管为 None），与侧栏/看板
    /// `LiveItem.screen_state` 同源。对话页的运行态必须同样经它校正：DB 的 running 可能
    /// 迟迟没有事件纠正，只看 DB 的对话页会把空闲会话当成「运行中」，发消息按了排队键而非回车——
    /// 正文停在输入框里发不出去（前科：0.6.11 实机，已移除的 gemini 插件 0.64，SessionStart 就置
    /// running、首个 BeforeAgent 之前没有事件纠正）。
    pub screen_state: Option<String>,
    /// 无规则命中的 idle 不代表确认空闲，必须与状态一起传给统一活动判定。
    #[serde(default)]
    pub screen_assumed: bool,
    /// CLI 经 OSC 7501 自报 blocked 时的原因："permission"（等批准）/ "question"（等回答）/
    /// "auth"（等登录）。认屏幕得出的 blocked 没有原因，为 None。屏幕上还没认出卡、hook 也没
    /// 报待处理时，对话页据此先拦住发送并说清在等什么（正文打进终端里的框会丢）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub screen_blocked_kind: Option<String>,
    /// 最近一轮以错误收场（transcript 分析口径，与侧栏/贴纸的 `LiveItem.errored` 同源）。
    /// 五家都报：claude / kimi / antigravity 的分析解析器本来就有，codex 与 opencode 的错误判据
    /// 与各自时间线的错误卡共用一个函数。
    pub errored: bool,
    /// 还在跑的后台子任务数，含定时唤醒（与侧栏/贴纸的 `LiveItem.busy_subagents` 同源）。主回合停了但
    /// 后台子任务还在跑时，活动态是「运行中」：此前对话窗拿不到这个数，侧栏和灵动岛是
    /// 「运行中」，对话窗里却没有运行条，撤回、分叉、发送键都按空闲处理（走查 A9）。
    #[serde(default)]
    pub busy_subagents: u32,
    /// 还在跑的后台命令数（与 `LiveItem.busy_shells` 同源）。主回合停了、没有子任务、只剩后台命令时，
    /// 活动态是「后台运行」：不算闲着，但也不画成在干活（不呼吸、不计时）。
    #[serde(default)]
    pub busy_shells: u32,
    /// 本 GUI 进程正托管着该会话的 PTY。决定「结束会话」入口的可见性：只有自己托管的
    /// 进程才能从 GUI 结束；外部终端里跑的会话（connected 但非托管）不该亮这个入口。
    pub pty_managed: bool,
    /// 「结束会话」入口的口径：托管 PTY，或会话进程仍活着（ConPTY kill 静默无效、broker
    /// 已收掉 PTY 记录的孤儿会话，stop_managed_terminal 会按 pid 杀树兜底）。后台会话
    /// （agent 守护进程托管）恒 false——杀了也会被 supervisor 拉回。pty_managed 的语义
    /// 不变，这里只是把它和「进程存活」并成入口门控。
    pub endable: bool,
    /// 由 agent 自己的后台守护进程托管（claude FleetView 的后台会话），与看板
    /// `LiveItem.background` 同源。这类会话既不在用户的终端里，也接管不了（杀进程会被
    /// supervisor 拉回来），输入框的引导文案必须换一套——让用户回终端的 FleetView。
    pub background: bool,
    /// 外部会话：进程活着，但既不在本进程的托管终端里、也不是对话界面会话、也没有被 Meowo
    /// 拉进外部终端过——即用户在别处手起、被 Meowo 捕捉到的会话（判据单点见 meowo-app
    /// session_query::is_external_session，与看板 `LiveItem.external` 同口径）。前端只读它，
    /// 不再拿 pty_managed / acp 自己拼。
    #[serde(default)]
    pub external: bool,
    /// 走对话界面（ACP）的会话：宿主持有 `<cli> acp` 子进程，没有终端。对话页发消息走
    /// `send_acp_prompt`、中断走 `cancel_acp_turn`，不去拉托管终端。进程退出后翻 false，
    /// 输入框回到既有的「恢复」门卡——恢复即在终端里接着这个会话（ACP 与 TUI 共用会话存储）。
    #[serde(default)]
    pub acp: bool,
    /// 对话界面会话里切不了的栏（launch option id）：ACP 宿主只按权限档设 mode，计划等栏在对话里不生效，
    /// 对话页不显示它们的开关。终端会话恒为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub acp_fixed_modes: Option<Vec<String>>,
    /// 对话界面最近一次失败（回合出错、未登录、服务商拒绝）。下一句发出时清掉。
    /// 把错误做成对话里可见的一行，不让用户只看到「什么都没发生」。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub acp_failure: Option<ChatFailureDto>,
    /// 对话界面会话里 Agent 自己报的命令目录（Claude 握手回复与 system 帧、ACP 的
    /// available_commands_update、Codex 的 skills/list）。None = 还没报（进程刚起或不在跑）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub acp_commands: Option<Vec<ChatCommandDto>>,
    /// 对话界面会话里 Agent 报的模型与思考档（Claude 握手回复的 models、ACP 的 configOptions）。
    /// None = 不是对话会话、进程不在跑，或这家的清单另有来源（Codex）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub acp_options: Option<ChatOptionsDto>,
    /// 对话界面会话能 `/fork`（Claude、Codex；ACP 看这家声明了分叉能力没有）。
    #[serde(default)]
    pub acp_fork: bool,
    /// 对话会话回合进行中能直接收话（Claude、Codex、Kimi KAP、OpenCode HTTP）。false 的（通用 ACP）回合中发的话进宿主排队卡片。
    #[serde(default)]
    pub chat_mid_turn_input: bool,
    /// 能单独停下哪些子任务和后台命令。None = 不支持，界面不显示停止按钮。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub chat_task_stop: Option<ChatTaskStop>,
    /// 对话中直接发送时的处理方式，和终端的按键行为分开。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub chat_mid_turn_delivery: Option<ChatMidTurnDelivery>,
    /// 宿主能在同一次调用中领取对话队列、交给适配器并结算，旧宿主由页面分步处理。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub chat_queue_dispatch: Option<bool>,
    /// 对话会话支持原位撤回上一轮（Kimi KAP `:undo`、OpenCode `/revert`、Codex `thread/rollback`）。
    #[serde(default)]
    pub chat_undo: bool,
    /// 撤回是否可能改动工作区，供客户端在发起前确认。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub chat_undo_scope: Option<ChatUndoScope>,
    /// 对话会话支持中断/失败后原位继续上一轮（Kimi KAP `:continue`）。
    #[serde(default)]
    pub chat_continue: bool,
    /// 对话会话支持接管被另一窗口占用的会话（Kimi KAP `:takeover`）。
    #[serde(default)]
    pub chat_takeover: bool,
    /// 这一段是对话里 `/clear` 接出来的：时间线里和上一段之间的分界线写「已清空上下文」。
    #[serde(default)]
    pub cleared_context: bool,
    /// 这条会话是在对话里开的（启动选择里带对话标记），进程停了也是。对话页据此不给它
    /// 「切到终端画面」和恢复门卡：发消息时自动重新打开对话进程。
    #[serde(default)]
    pub chat_session: bool,
    /// 内容来自 Meowo 的对话日志（适配器写入、`chat-journal` 事件推送）。桌面对话页订阅推送拿内容，
    /// 不用这里的 items；手机页没有事件通道，照旧用 items。
    #[serde(default)]
    pub journal: bool,
    /// 已归档（与看板 `LiveItem.archived` 同一列）。对话窗标题栏据此在「归档 / 取消归档」
    /// 之间切换：归档只改看板可见性，不动会话本身——归档态的会话照样能继续对话。
    pub archived: bool,
    /// 工作目录已经不在磁盘上（worktree 被清理、目录被手动删掉），且会话进程不在。与侧栏
    /// `LiveItem.cwd_missing` 同口径。对话页据此只读回看：输入区换成「目录已删除，不能继续」
    /// 与「新开会话」，不给「恢复会话」——agent 按目录找会话记录，换个目录续不上，原目录又没了。
    #[serde(default)]
    pub cwd_missing: bool,
    /// 目录已删时推得出的原项目（主检出根目录，仍在磁盘上；见 wtnew::origin::origin_for_missing）。
    /// 「在原项目新开会话」预填它；推不出、或目录还在时为 None（不下发）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub origin_root: Option<String>,
    /// 目录已删、推得出原项目，且这家 Agent 实测能在原项目主目录里用原会话 id 续接（插件声明
    /// `resume_elsewhere`）：对话页的主按钮换成「在原项目里继续」（`continue_in_origin`）。
    /// 为 false 时照旧只给「在原项目新开会话」，不给点了注定续不上的按钮。
    #[serde(default)]
    pub origin_continue: bool,
    /// Agent 自己维护的待办清单（快照式待办工具经 hook 落库）。空 = 该会话没有清单，
    /// 或该 agent 的待办是增量事件而非快照（当前版本的 Claude Code 即如此）。
    pub todos: Vec<TodoDto>,
    pub has_more: bool,
    /// 当前已加载窗口首行在 transcript 里的字节偏移：「加载更早」向上翻页的上界
    /// （作为 get_chat_history 的 before 参数带回）。只在整读（首读/reset）与翻页
    /// 响应里有意义，增量轮询响应恒为 0，前端不采信。
    #[cfg_attr(test, ts(type = "number"))]
    pub earliest: u64,
    /// hook 驱动的最近往来（UserPromptSubmit / Stop 落库），与 transcript 解析无关。
    /// items 为空（transcript 未落盘/未定位）或该 agent 不提供结构化 transcript 时，
    /// 前端用它们渲染临时时间线——「会话已在工作」不该显示成一片空白。
    pub last_user_text: Option<String>,
    pub last_ai_text: Option<String>,
    /// 跨 provider 接续链：本会话接替的上一段会话 id。Some 时对话页时间线头部
    /// 渲染「由上一段会话接续」的提示。
    #[cfg_attr(test, ts(type = "number | null"))]
    pub predecessor_id: Option<i64>,
    /// 本会话已被哪个后继接替。Some 时对话页渲染「已切换至…」横幅并禁发——
    /// 向被接替的会话续话会让接续链分叉。
    #[cfg_attr(test, ts(type = "number | null"))]
    pub superseded_by: Option<i64>,
    // 协调权限跟随整条会话，进程退出后仍不能分叉、改权限或切换终端。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub coordinator: Option<bool>,
    // 手动新建委派也要遵守协调会话创建时的写入上限。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub coordinator_write: Option<bool>,
}

/// `copy_session_to_provider` 的返回：新会话的临时负 id（前端拿它走既有的 binding
/// 轮询换真 id）+ 交接文件路径（注入 prompt 时引用；注入失败落回输入框当草稿）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct SwitchStartedDto {
    #[cfg_attr(test, ts(type = "number"))]
    pub temp_id: i64,
    pub handoff_path: String,
}

/// `managed_terminal_pending_launch` 的返回：临时负 id 认领前的 provider/cwd。对话页靠它
/// 在认领前就拿到该家的启动识别规则——claude 的目录信任页出现在 hook 认领之前(未信任
/// 目录不跑 hook),不提前拿,信任页永远认不出、对话页一直停在「会话正在启动…」。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct PendingLaunchDto {
    pub provider: String,
    pub cwd: Option<String>,
}

/// 接续链上的一段会话（`get_session_lineage` 的行，按时间升序）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct LineageEntryDto {
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    pub provider: String,
    #[cfg_attr(test, ts(type = "number"))]
    pub started_at: i64,
    #[cfg_attr(test, ts(type = "number | null"))]
    pub ended_at: Option<i64>,
    /// statusline 快照里的模型展示名；provider 不支持或首帧未到时缺失。
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct PendingApprovalDto {
    #[cfg_attr(test, ts(type = "number"))]
    pub session_id: i64,
    pub request_id: String,
    pub provider: String,
    pub tool_name: String,
    pub description: Option<String>,
    pub input: String,
    #[cfg_attr(test, ts(type = "unknown[]"))]
    pub permission_suggestions: Vec<serde_json::Value>,
    /// 题面卡可否在对话窗内直接作答：broker 仍在 approvals 表里持有该 request_id
    /// （PreToolUse 挂起中）时为 true。挂起结算/超时后轮询把它翻回 false，前端卡片
    /// 随之降级为纯展示。审批卡不使用该字段（恒 false）。
    #[serde(default)]
    pub answerable: bool,
}

/// 一次轮询同时取回审批与 AskUserQuestion 题面。此前是两条独立的 400ms 轮询——
/// 目标高度相关（都是「会话在等用户吗」），拆开只是白付一倍 IPC。push 事件仍是
/// 主路径，这条轮询是冷启动兜底（emit 不排队，对话窗晚开时只有轮询能补回题面）。
/// `runtime_requests` 是新前端的统一视图：审批与提问可同时存在；旧字段保留给旧前后端兼容。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct PendingInteractionDto {
    pub approval: Option<PendingApprovalDto>,
    pub question: Option<PendingApprovalDto>,
    #[serde(default)]
    pub runtime_request: Option<crate::runtime_request::RuntimeRequestDto>,
    #[serde(default)]
    pub runtime_requests: Vec<crate::runtime_request::RuntimeRequestDto>,
    /// 这个会话的托管进程被就地换过几次（切账号把会话重启到新账号、重启续接切模型）。前端看到它变了，
    /// 就把上一个进程留下的提示条与卡片清掉。桌面另有 `pty-restarted` 事件；手机页收不到宿主事件，
    /// 只能靠这条已有的轮询带回来（不为它新增远程桥命令）。旧宿主不带，前端按 0 处理。
    #[serde(default)]
    #[cfg_attr(test, ts(type = "number"))]
    pub pty_generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct PtyOutputEvent {
    #[cfg_attr(test, ts(type = "number"))]
    pub session_id: i64,
    /// 自 PTY 启动以来，本帧首字节的绝对偏移。
    #[cfg_attr(test, ts(type = "number"))]
    pub offset: u64,
    pub data: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct PtyExitEvent {
    #[cfg_attr(test, ts(type = "number"))]
    pub session_id: i64,
    pub code: Option<u32>,
    /// true = 升级链末档的强制收尾：kill 对卡死的进程静默无效、等不到真实退出，
    /// UI 先把会话摘除，进程本身可能仍躺在系统里（zombie）。前端据此区分文案，
    /// 不把「可能还活着」说成「已结束」。serde(default) 兼容旧事件源。
    #[serde(default)]
    pub forced: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ManagedTerminalSnapshotDto {
    #[cfg_attr(test, ts(type = "number"))]
    pub session_id: i64,
    pub active: bool,
    /// 画面来源是本 GUI 托管的 PTY（而非后台会话旁路）。前端拿它判「终端可写」：
    /// 旁路快照的 active 只代表旁观连接活着，不代表能输入——曾拿 active 当判据，
    /// 恢复会话被旁路活性短路，托管 PTY 根本没起。
    pub managed: bool,
    pub data: String,
    #[cfg_attr(test, ts(type = "number"))]
    pub start_offset: u64,
    #[cfg_attr(test, ts(type = "number"))]
    pub end_offset: u64,
    pub exited: bool,
    pub exit_code: Option<u32>,
    /// 已退出会话的输出尾部可读文本：CLI 拒绝启动时（resume 冲突、认证失败…）原因只
    /// 打在 PTY 输出里。秒退探测只盖启动后第 1 秒，那之后退出的失败靠它把原因带给
    /// 对话页（否则只有一句「退出码 X」，用户得自己去终端页翻）。仅 exited 时有值。
    #[serde(default)]
    pub exit_tail: Option<String>,
    /// PTY 当前生效的行列数（0 = 未知：无活跃 PTY / 尚未设置尺寸）。前端在终端视图
    /// **隐藏**时用它把 xterm 网格钉到 PTY 真实尺寸——隐藏态宿主是屏外停靠盒，按盒子
    /// fit 出来的网格与 PTY 脱节，隐藏期到达的帧会按错误宽度换行/错行叠画（实拍花屏）。
    pub cols: u16,
    pub rows: u16,
    /// PTY 输出流里**此刻处于开启态**的 DEC 私有模式（备用屏 1049、鼠标上报 1000-1006、
    /// 括号粘贴 2004 等，见 pty.rs `ModeTracker::TRACKED`）。前端 reset 后回放时先按它
    /// 补写 `CSI ? n h` 作为基线：这些开关只在 TUI 启动时发一次，1MiB backlog 很快把
    /// 它们淘汰，重开窗口/重对齐的回放起点在其后——不补的话 xterm 退回主屏、关掉鼠标
    /// 上报，而 TUI 仍按全屏 + 鼠标模式画（实拍：两条滚动条、滚轮滚的不是 TUI 的内容）。
    /// 空 = 无活跃 PTY / 旁路快照 / 已退出定格。
    #[serde(default)]
    pub modes: Vec<u16>,
    /// 此刻有外部同步终端（attach 客户端）在线。双视图同写同一 PTY 时对话页据此提示
    /// 「输入可能交错」（T-14）；实时增删另有 `pty-external-viewers` 事件推送，这里
    /// 承担的是重开窗口/重对齐时的初始值。
    #[serde(default)]
    pub external_viewers: bool,
    /// 已退出的 CLI 是意外退出（退出码非 0、不是用户结束、不在重启窗口内，判定见 app 的
    /// exit_report::is_unexpected_exit）。对话页据此把「会话已结束」换成「Agent 意外退出
    ///（退出码 N）」并附 exit_tail 的最后几行（二期 #7）。仅 exited 时可能为 true。
    #[serde(default)]
    pub exit_unexpected: bool,
}

/// 某会话的托管 PTY 被**就地换了一个新进程**（`pty-restarted`）。
///
/// 只在**不是由持有画面的那扇窗发起**的重启时发：切换账号后把运行中的会话重启到新账号，
/// 命令来自设置窗，而画面在对话窗/终端页——它们无从知道进程换了代。
/// 对话窗自己发起的重启（sendText / 切模式 / 接管 / 假死横幅的「结束并恢复」）在原地
/// 调 rearm，不走这条事件，免得同一次重启复位两遍、白闪一次。
///
/// 前端收到即把输出偏移归零并重拉快照：新 PTY 从 0 重新计数，沿用旧偏移会让所有新输出
/// 被判成「已写过」而丢弃——画面定格在旧进程的最后一帧，打字也没有回显（实拍症状）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct PtyRestartedEvent {
    #[cfg_attr(test, ts(type = "number"))]
    pub session_id: i64,
}

/// 外部同步终端（attach 客户端）在线状态变化事件（`pty-external-viewers`）。
/// 对话窗订阅它即时刷新「输入可能交错」提示——快照轮询在桌面端不是常开通道，
/// 订阅表增删的那一刻必须主动推（pty.rs handle_attach 的两处订阅表写点）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ExternalViewersEvent {
    #[cfg_attr(test, ts(type = "number"))]
    pub session_id: i64,
    pub online: bool,
}

/// screen_state「运行中 → 空闲/阻塞」降级转变的直达事件（`board-urgent`，T-15 高优通道）。
/// 「agent 停下来等人」是看板角标最该即时反映的转变，而后端合流（300ms）+ 前端节流
/// （400ms）叠在检测节拍与防抖之后，最坏拖到 ~1.7s。后端检测到降级时绕过 board-changed
/// 合流直发本事件，前端看板随之绕过刷新节流立即重拉。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct BoardUrgentEvent {
    #[cfg_attr(test, ts(type = "number"))]
    pub session_id: i64,
    /// 转变后的发布状态（`idle` / `blocked`）。
    pub state: String,
}

/// 灵动岛提醒（`island-alert`，只发给主窗口）。与系统通知同源：watch 的通知判定（指纹去重、
/// 启动首轮播种、「正看着就不打扰」）走完、决定要提醒时同时发它，但不受「系统通知」开关
/// 影响——关了系统通知的人照样要岛上弹一下。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct IslandAlertEvent {
    #[cfg_attr(test, ts(type = "number"))]
    pub session_id: i64,
    /// `waiting`（跑完等你）/ `approval` / `question` / `plan` / `blocked`（屏幕上挂着交互）/ `error`。
    pub kind: String,
    /// 会话展示标题。
    pub title: String,
    pub project: String,
    /// 补充说明：出错时是错误标签，其余为空。
    pub detail: Option<String>,
}

/// 持久队列保留附件路径；投递前仍可编辑或移除。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct QueueAttachmentDto {
    pub path: String,
    pub name: String,
    pub image: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(type = "number", optional))]
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct QueueDraftDto {
    pub prompt: String,
    pub attachments: Vec<QueueAttachmentDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct QueuedPromptDto {
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    pub session_id: i64,
    pub draft: QueueDraftDto,
    pub state: String,
    #[cfg_attr(test, ts(type = "number"))]
    pub created_at: i64,
    #[cfg_attr(test, ts(type = "number"))]
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct PromptQueueChangedDto {
    #[cfg_attr(test, ts(type = "number"))]
    pub session_id: i64,
}

/// 对话页 transcript 变更推送（`chat-transcript`，C-14）。后端 watch 到该会话的
/// transcript 文件写入时直发（不走 board 合流），对话窗据此提前拉增量——外部终端
/// 会话没有 pty-output，这条是它的实时通道；定时轮询降级为最终兜底。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ChatTranscriptEvent {
    #[cfg_attr(test, ts(type = "number"))]
    pub session_id: i64,
}

/// 工作区里有改动的一个文件（git status --porcelain 的一行归一化结果）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct GitChangedFileDto {
    /// 相对仓库根的路径（正斜杠形式，与 porcelain 输出一致）。
    pub path: String,
    /// 归一化状态字母：M/A/D/T 取自 porcelain 的 X 或 Y；未跟踪（??）记为 "U"。
    pub status: String,
    /// 相对 HEAD 的增删行数（`git diff --numstat`；未跟踪文件按行数全记为新增）。
    /// 二进制、仓库还没有提交、未跟踪文件过大或过多时数不出来，为 None，前端不显示。
    #[serde(default)]
    pub additions: Option<u32>,
    #[serde(default)]
    pub deletions: Option<u32>,
    /// 暂存区相对 HEAD 的状态字母（porcelain 的 X：M/A/D/T）；没暂存为 None。
    /// 「更改」面板按 VS Code 源代码管理分「暂存的更改」「更改」两组（用户要求 2026-11-09），
    /// `status` 合一的字母分不出来。「已提交未合并」清单里恒为 None。
    #[serde(default)]
    #[cfg_attr(test, ts(optional = nullable))]
    pub index_status: Option<String>,
    /// 工作区相对暂存区的状态字母（porcelain 的 Y：M/D/T；未跟踪记 "U"）；没有工作区改动为 None。
    /// 部分暂存（MM）的文件两个字段都有值，两组里都出现。
    /// 两个字段在 TS 里是可选的：手机页可能先于安装版更新，旧后端不下发，前端按「全是未暂存」处理。
    #[serde(default)]
    #[cfg_attr(test, ts(optional = nullable))]
    pub worktree_status: Option<String>,
    /// 折叠的未跟踪目录：`path` 以 `/` 结尾，这里是其中未跟踪文件的个数；普通文件为 None。
    /// 没进 .gitignore 的构建目录能有上万个文件（用户实测 15612 个），逐个下发会让面板卡死，
    /// 多于 50 个的目录只给一条，点开再按需列（见 git.rs UNTRACKED_FOLD_MIN）。
    /// TS 里可选：旧后端不下发，前端按普通文件处理。
    #[serde(default)]
    #[cfg_attr(test, ts(optional = nullable))]
    pub untracked_files: Option<u32>,
}

/// 对话页「Diff」按钮的可见性与弹层文件列表的数据源。
/// `git_available`/`is_repo` 任一为 false 时前端不显示入口，其余字段无意义。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct GitDiffSummaryDto {
    /// git 可执行文件能否启动（未安装/被杀软拦下时为 false）。
    pub git_available: bool,
    /// cwd 是否在某个 git 工作树内。
    pub is_repo: bool,
    /// 当前分支名；detached HEAD 或查询失败时为 None。
    pub branch: Option<String>,
    /// 相对上游分支领先 / 落后的提交数（对照 Kimi 改动面板的「领先远程 / 落后远程」：agent 提交
    /// 之后要不要推送，一眼可见）。按本地记录的远程分支算，不自动 fetch。没有上游时为 None。
    pub ahead: Option<u32>,
    pub behind: Option<u32>,
    pub files: Vec<GitChangedFileDto>,
    /// 上游分支（如 `origin/feat`、远端名带斜杠时 `team/fork/feat`），拉取来源，ahead/behind 按它算。远端与分支名
    /// 读 branch.<b>.remote / merge 配置原样拼，不从 `远端/分支` 字符串里拆。没设上游、上游已被删（gone）、上游
    /// 是远端默认分支而本地不是它（推送不会推到那里）时为 None。本地计数、不 fetch。旧后端不下发。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub upstream: Option<String>,
    /// 还没推上去的提交数：推送目标就是上游时等于 ahead；否则（没上游、pushDefault 指向别的远端）是推送远端上
    /// 还没有的提交数（新建的 worktree 分支第一次推之前也要看得到「有几个没推」）。没有远端、detached、没算
    /// （非选中的仓库且推送目标不是上游）时为 None，前端不显示推送按钮。旧后端不下发。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub unpushed: Option<u32>,
    /// 「推送」实际会推到哪（如 `origin/feat`），与 forge 的推送同一个判定（meowo-app git_target::resolve）：
    /// 远端按 branch.<b>.pushRemote → remote.pushDefault → 上游远端 → origin；上游是远端默认分支（典型：
    /// `git worktree add -b feat <路径> origin/main`）时改推同名分支并设上游，绝不推进默认分支；上游是别的功能
    /// 分支（fix 跟踪 origin/bugfix-123）时推到它。没有远端、detached 时为 None。旧后端不下发。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub push_target: Option<String>,
}

/// 「更改」面板里的一个仓库（用户要求 2026-11-09：会话开在父目录、或 agent 新开 worktree 去改、
/// 改完又提交时，面板都要看得到）。工作目录所在仓库排第一。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct RepoChangesDto {
    /// 仓库（或 worktree）根目录，正斜杠。单文件 diff 以它为 cwd。
    pub root: String,
    /// 根目录名，分组标题用。
    pub name: String,
    /// 是不是会话工作目录所在的仓库。
    pub is_cwd_repo: bool,
    /// 未提交的改动（与单仓库时的 git_diff_summary 同一份）。
    pub summary: GitDiffSummaryDto,
    /// 「已提交未合并」的基准提交（merge-base(HEAD, 默认分支) 的 SHA）。当前就在默认分支上、
    /// 或找不到默认分支时为 None，committed 为空。
    pub base: Option<String>,
    /// 默认分支名（如 `main`），展示用。
    pub base_label: Option<String>,
    /// 本分支相对基准已提交的改动（`git diff base HEAD`）。
    pub committed: Vec<GitChangedFileDto>,
    /// 这份是不是完整的：仓库多时只给选中的那个算增删行数和「本分支已提交」，其余只跑一次
    /// `git status`（文件清单有、行数为空、committed 为空），点到它时再拉（用户要求 2026-11-09：
    /// 先显示目录，具体内容点击后异步）。旧后端不下发，按完整处理。
    #[serde(default = "detailed_default")]
    #[cfg_attr(test, ts(as = "Option<bool>", optional))]
    pub detailed: bool,
}

fn detailed_default() -> bool {
    true
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// 当前分支的 Pull Request（对话页标题栏，对照 Kimi 的「打开 Pull Request」与状态标记）。
/// 经设置里的账号向平台查；没账号 / 令牌失效 / 分支没有 PR 时命令返回 None，前端不显示。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct PullRequestDto {
    pub number: u32,
    /// `open` / `draft` / `merged` / `closed`。
    pub state: String,
    pub url: String,
    pub title: String,
    /// 以下字段由 `git_forge_status` 填（「更改」面板的 PR 与检查区块）；标题栏的 `git_pull_request`
    /// 不填。serde default：旧后端不下发时前端按「不知道」处理。
    /// 目标分支（合并确认框写明合进哪）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub base_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub head_ref: Option<String>,
    /// PR 头提交。合并时原样带回给 `gh_pr_merge --match-head-commit`：确认框打开之后又有人推了新提交，
    /// 合并就会被拒，不会把用户没看过的提交合进去。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub head_oid: Option<String>,
    /// GitHub 的 `mergeable`：`MERGEABLE` / `CONFLICTING` / `UNKNOWN`（还在算，按进行中处理）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub mergeable: Option<String>,
    /// GitHub 的 `mergeStateStatus`：`CLEAN` / `BLOCKED` / `BEHIND` / `DIRTY` / `UNSTABLE` / `DRAFT` / `UNKNOWN` 等。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub merge_state: Option<String>,
    /// 每一项检查（CheckRun 与老式 StatusContext 都映射进来）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(as = "Option<Vec<PrCheckDto>>", optional))]
    pub checks: Vec<PrCheckDto>,
    /// 检查汇总：`none`（没有任何检查，允许合并）/ `pass` / `fail` / `pending`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub checks_summary: Option<String>,
    /// 已加入合并队列（本机发起合并时 GitHub 回的是入队而不是合并）。这时不能提示「已合并」。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(test, ts(type = "boolean", optional))]
    pub queued: bool,
    /// 代码托管平台：`gitlab` / `gitea` / `bitbucket`；GitHub（含企业版）不填。界面按它用平台的叫法
    /// （GitLab 是合并请求 MR、编号写 `!12`，检查叫流水线）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub forge: Option<String>,
}

/// PR 的一项检查。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct PrCheckDto {
    pub name: String,
    /// CheckRun 所属的 workflow 名（StatusContext 没有）。
    pub workflow: Option<String>,
    /// `pass` / `fail` / `pending` / `skipped`。
    pub state: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct PrCommentDto {
    pub id: String,
    pub author: String,
    pub body: String,
    pub created_at: String,
    pub url: Option<String>,
    pub state: Option<String>,
    pub path: Option<String>,
    #[cfg_attr(test, ts(type = "number | null"))]
    pub line: Option<i64>,
    pub side: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct PrFileDto {
    pub path: String,
    pub status: String,
    #[cfg_attr(test, ts(type = "number"))]
    pub additions: u32,
    #[cfg_attr(test, ts(type = "number"))]
    pub deletions: u32,
    pub patch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct PrMonitorEventDto {
    pub id: String,
    pub kind: String,
    pub summary: String,
    #[cfg_attr(test, ts(type = "number"))]
    pub created_at: i64,
    pub wake_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct PrMonitorDto {
    pub key: String,
    pub enabled: bool,
    pub last_error: Option<String>,
    pub events: Vec<PrMonitorEventDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct PrReviewDto {
    pub pr: PullRequestDto,
    pub comments: Vec<PrCommentDto>,
    pub reviews: Vec<PrCommentDto>,
    pub files: Vec<PrFileDto>,
    pub monitor: Option<PrMonitorDto>,
}

/// 「更改」面板的 PR / MR 区块（`git_forge_status`）：有没有账号、开 PR 的默认值、当前分支的 PR 与检查。
/// 没账号时只有 `compare_url`（前端开 PR 改为打开网页），不显示 CI、不能在应用里合并。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ForgeStatusDto {
    /// `ok` / `no_account`（认出了平台、没有这台主机的账号）/ `unauthenticated`（令牌失效，要重新登录）/
    /// `not_github`（远端认不出平台）/ `no_remote`。字段名沿用改版前的写法；Meowo 不调用本机 gh。
    pub gh: String,
    /// GitHub 仓库首页（`https://github.com/<owner>/<repo>`）。远端不是 GitHub 时为 None。
    pub repo_url: Option<String>,
    /// 当前分支对默认分支的 compare 网页（没有账号时「开 PR」打开它）。
    pub compare_url: Option<String>,
    /// 仓库允许的合并方式（`merge` / `squash` / `rebase`），向平台查，缓存 1 小时。
    pub merge_methods: Vec<String>,
    /// 这个仓库上次用的合并方式（按 owner/repo 记在本机）。
    pub last_merge_method: Option<String>,
    pub pr: Option<PullRequestDto>,
    /// 还没有 PR 时，开 PR 表单的默认值。
    pub pr_defaults: Option<PrDefaultsDto>,
    /// 多个认得出平台的远端时，PR 可以开在哪些远端的仓库（界面上让用户选，选择按仓库记在 `~/.meowo/forge.json`）。
    /// 只有一个时为空。
    pub repo_choices: Vec<ForgeRepoChoiceDto>,
    /// PR 现在按哪个远端的仓库算（用户选的、唯一的；没定时是暂按的 origin）。
    pub repo_remote: Option<String>,
    /// 多个远端还没定：查状态暂按 origin，开 PR / 合并返回 `gh/ambiguous_repo`，要先选。
    pub repo_needs_choice: bool,
    /// 仓库所在的代码托管平台：`github` / `gitlab` / `gitea` / `bitbucket` / `gitee`。远端认不出平台时为 None。
    /// `gh` 为 `no_account` 时表示认出了平台、但设置里还没有这台主机的账号（不发请求，界面引导去添加）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub forge: Option<String>,
    /// 平台所在主机（`github.com`、`gitlab.com`、自建主机名）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub forge_host: Option<String>,
}

/// github.com 账号（`GET /user` 的展示字段）。不含令牌。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct GithubAccountDto {
    pub login: String,
    pub name: Option<String>,
    pub avatar_url: Option<String>,
}

/// 设备码登录进行中：一次性代码与去哪里输入。`device_code` 是轮询凭据，留在后端，不在这里。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct GithubDeviceCodeDto {
    /// 用户在 GitHub 上输入的代码（形如 `ABCD-1234`）。
    pub user_code: String,
    /// 输入代码的网页（`https://github.com/login/device`）。
    pub verification_uri: String,
    /// 代码过期的时刻（毫秒时间戳）。
    #[cfg_attr(test, ts(type = "number"))]
    pub expires_at: i64,
}

/// 侧栏会话行的 PR / CI 与改动数（`sidebar_git_badges`，UI 优化 #54，对照 Conductor / Warp 的侧栏）。
/// 按工作目录一条；PR 走「更改」面板同一份 forge 缓存（每仓库 ≥60s 查一次 GitHub，窗口隐藏时只读缓存）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct SidebarGitBadgeDto {
    /// 请求里的原样写法（前端按它回填到会话行）。
    pub cwd: String,
    /// 未提交改动的增删行数与文件数（与标题栏分支胶囊同一口径）。不是仓库的目录整条不回。
    pub additions: u32,
    pub deletions: u32,
    pub files: u32,
    /// 当前分支的 PR。没账号、令牌失效、没有 PR、或窗口隐藏且缓存里没有时为 None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub pr: Option<SidebarPrBadgeDto>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct SidebarPrBadgeDto {
    pub number: u32,
    /// `open` / `draft` / `merged` / `closed`（同 PullRequestDto.state，配色同标题栏 `.tb-pr`）。
    pub state: String,
    /// 检查汇总 `none` / `pass` / `fail` / `pending`；拿不到时 None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub checks: Option<String>,
    pub url: String,
    pub title: String,
    /// 平台（同 PullRequestDto.forge；GitHub 不填）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub forge: Option<String>,
}

/// 代码托管账号（设置 › 代码托管 › 平台账号）：平台 + 主机 + 账号名。不含令牌（令牌只在系统凭据库里）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ForgeAccountDto {
    /// `github`（github.com 与企业版）/ `gitlab` / `gitea` / `bitbucket` / `gitee`。
    pub platform: String,
    /// 主机（可带端口），如 `gitlab.com`、`git.example.com`。
    pub host: String,
    pub login: String,
    pub name: Option<String>,
    /// 令牌被拒（撤销、过期、权限被收回）：要重新添加。
    pub needs_relogin: bool,
    /// 用设备码登录的（只有 github.com）；否则是个人访问令牌。
    pub oauth: bool,
}

/// 进行中的设备码登录（github.com）：一次性代码与去哪里输入。轮询凭据留在后端。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ForgeDeviceCodeDto {
    pub platform: String,
    pub host: String,
    pub user_code: String,
    pub verification_uri: String,
    /// 带好代码的网页（平台给了才有）；没有时用 verification_uri。
    pub verification_uri_complete: Option<String>,
    #[cfg_attr(test, ts(type = "number"))]
    pub expires_at: i64,
}

/// 设置 › 代码托管 › Git：Meowo 实际调用的 git 程序与全局提交身份（`git_tool_status`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct GitToolDto {
    /// 找到了能跑的 git（`git --version` 成功）。找不到时提交、推送、改动列表、PR 都用不了。
    pub found: bool,
    /// git 程序的完整路径（按 PATH 找到的第一个，与 Meowo 起 git 时一致）。
    pub path: Option<String>,
    /// 版本号，如 `2.47.1.windows.1`。
    pub version: Option<String>,
    /// `git config --global user.name`；没设为 None。
    pub user_name: Option<String>,
    /// `git config --global user.email`；没设为 None。
    pub user_email: Option<String>,
    /// 找不到或跑不起来时的原话（给用户看）。
    pub error: Option<String>,
}

/// 设置页「代码托管 › 平台账号」的状态（`forge_accounts`）。不含令牌。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ForgeAccountsDto {
    pub accounts: Vec<ForgeAccountDto>,
    /// 这个平台有系统凭据库可存令牌。
    pub credential_supported: bool,
    /// 进行中的设备码登录（设置窗重开时接着显示）。
    pub pending: Option<ForgeDeviceCodeDto>,
}

/// PR 可以开在的一个仓库：远端名 + GitHub 的 owner/repo。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ForgeRepoChoiceDto {
    pub remote: String,
    pub slug: String,
}

/// 开 PR 的默认标题、正文与目标分支（本地 git 算，不联网）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct PrDefaultsDto {
    /// 只有一个提交时取它的标题，否则用分支名。
    pub title: String,
    /// base..HEAD 的提交列表（每行 `- 标题`）。
    pub body: String,
    pub base: String,
}

/// 一次推送的结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct PushResultDto {
    pub remote: String,
    pub branch: String,
    /// 这次顺手设了上游（原来没有上游，走的 `push -u`）。
    pub set_upstream: bool,
    /// 推上去的提交数（推之前算的「没推的提交」）。
    pub pushed: u32,
}

/// 一次拉取的结果（推送被拒后的「拉取并重试」，walkthrough P-1 2026-11-12）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct PullResultDto {
    pub remote: String,
    pub branch: String,
    /// 拉下来的提交数（远端有、本地没有的）。
    pub pulled: u32,
    /// `none`（已是最新）/ `ff`（快进）/ `merge`（合并提交）/ `rebase`（按 pull.rebase 变基）。
    pub mode: String,
}

/// 后台 git 任务（手机端推送：手机 RPC 等不了 20–90 秒，先拿任务号再轮询）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct GitJobDto {
    /// `running` / `ok` / `failed`。
    pub state: String,
    pub push: Option<PushResultDto>,
    /// 拉取任务的结果（推送被拒后「拉取并重试」，walkthrough P-1）。推送任务恒为 None；旧后端不发这个键。
    #[serde(default)]
    pub pull: Option<PullResultDto>,
    /// 失败原因（`git/push_auth` 之类，前端走 formatBackendError）。
    pub error: Option<String>,
}

/// 应用内合并的结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct MergeResultDto {
    pub merged: bool,
    /// 进了合并队列（还没真正合并）。
    pub queued: bool,
}

/// 会话所在 worktree 能不能清理（归档后的「删除 worktree」入口用）。判定全在桌面端做，
/// 手机端经远程桥拿到的是同一份结论。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct WorktreeStatusDto {
    /// worktree 根目录（会话 cwd 可能是它的子目录）；不是 worktree 时为会话 cwd。
    pub path: Option<String>,
    pub branch: Option<String>,
    pub pr_number: Option<u32>,
    pub eligible: bool,
    /// 不能清理的原因码（`not_worktree` / `dir_missing` / `gh_unavailable` / `no_pr` / `not_merged_local` /
    /// `pr_open` / `pr_closed` / `dirty` / `untracked` / `unpushed` / `submodule_dirty` /
    /// `submodule_unpushed` / `shared_session` / `detached` / `locked` / `not_repo`）。可清理时为 None。
    pub reason: Option<String>,
    /// 原因附带的数量（如没提交的文件数、共用目录的会话数）。
    pub count: Option<u32>,
    /// 可清理时：被 git 忽略、又不是构建产物的文件（`.env`、`.lead/` 等），删除前列给用户看。
    pub ignored: Vec<String>,
    /// 没有 PR 但已合进另一个仍在远端的分支时，那个分支的名字（如 `origin/sprint/integrate`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub contained_in: Option<String>,
}

/// 占着 worktree 目录的进程（删除前列给用户确认）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct WorktreeProcessDto {
    pub pid: u32,
    pub name: String,
}

/// 一次删除的结果。`removed = false` 且 `blockers` 非空：有进程占用，什么都没动，
/// 等用户确认后带 `kill_processes = true` 再调。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct WorktreeRemovalDto {
    pub removed: bool,
    pub blockers: Vec<WorktreeProcessDto>,
    /// 本地分支是否一并删掉（worktree 删了但分支删失败时为 false，前端提示一句）。
    pub branch_deleted: bool,
}

/// 批量清理清单的一项：一个 worktree 目录，可能对应多条已归档会话。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct CleanableWorktreeDto {
    #[cfg_attr(test, ts(type = "number[]"))]
    pub session_ids: Vec<i64>,
    pub status: WorktreeStatusDto,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct CheckpointRepoDto {
    pub root: String,
    pub name: String,
    pub start_ref: String,
    pub end_ref: Option<String>,
    pub files: Vec<GitChangedFileDto>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct CheckpointTurnDto {
    #[cfg_attr(test, ts(type = "number"))]
    pub turn: i64,
    pub repos: Vec<CheckpointRepoDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct CheckpointRestoreResultDto {
    pub root: String,
    pub restored: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct CheckpointRestoreDto {
    #[cfg_attr(test, ts(type = "number"))]
    pub undo_id: i64,
    pub results: Vec<CheckpointRestoreResultDto>,
}

/// 单个文件的统一 diff 文本。未跟踪文件的 `diff` 是合成的伪 diff
/// （`--- /dev/null` / `+++ b/<path>` 头 + 每行加 `+` 前缀）；二进制文件只有
/// 一行占位 "(binary file)"。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct GitFileDiffDto {
    pub path: String,
    pub status: String,
    pub diff: String,
    /// diff 文本超过上限被截断时为 true（前端据此显示截断提示）。
    pub truncated: bool,
}

/// 本地提交历史，保留完整对象名，避免短哈希冲突或翻页时漂移。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct GitHistoryEntryDto {
    pub oid: String,
    pub subject: String,
    pub author: String,
    pub date: String,
}

/// 翻页使用同一版文件，不能拿第一行的来源提交当成整份文件的版本。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct GitBlamePageDto {
    pub revision: String,
    pub lines: Vec<GitBlameLineDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct GitBlameLineDto {
    pub oid: String,
    pub author: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct GitBranchDto {
    pub name: String,
    pub current: bool,
    pub upstream: String,
    pub remote: bool,
    pub occupied: bool,
}

/// 大文件分页只传每段的字节范围和校验值，不为每个打开的窗口常驻一份原文。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceTextPageDto {
    #[cfg_attr(test, ts(type = "number"))]
    pub start: u64,
    pub bytes: u32,
    pub digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceTextIndexDto {
    pub pages: Vec<WorkspaceTextPageDto>,
    pub text: String,
    pub gbk: bool,
    pub revision: String,
}

/// 「文件」页签目录树的一个条目（list_dir_entries 的返回元素）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct DirEntryDto {
    /// 条目名（不含路径）。
    pub name: String,
    /// 相对会话 cwd 的路径（正斜杠形式），展开/读取时回传给后端。
    pub rel_path: String,
    pub is_dir: bool,
}

/// Lead 工作流：会话所在项目当前任务的只读快照（lead_task_snapshot 的返回）。
///
/// 为什么不让前端直接 read_file_text：手机端远程桥刻意不放行任意文件读，这里由后端按约定
/// 只读 `.lead/active` 指向的任务目录（2026-11-09 用户在关卡 B 决定）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct LeadTaskDto {
    /// 任务目录名（`.lead/<slug>`）。
    pub slug: String,
    /// 阶段：interview / spec / design / implement / verify / done / blocked，解析不到为 unknown。
    pub phase: String,
    /// SPEC.md 原文（封顶，超出截断）。
    pub spec: String,
    pub checks: Vec<LeadCheckDto>,
    /// decisions.md 原文末尾。
    pub decisions: String,
    /// progress.md 原文末尾。
    pub progress: String,
    /// progress.md 里「接续摘要」一节的正文（不含标题行，封顶 1500 字）。`progress` 只取末尾，
    /// 写在文件开头的摘要在长任务里会被截掉，面板单独取它钉在进度页最上面。没有这一节为 None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub resume_summary: Option<String>,
    /// 正在挂起或已作答未消费的关卡；没有关卡或 gate.json 损坏为 None。
    pub gate: Option<LeadGateDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub delivery: Option<LeadDeliveryDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub issues: Option<Vec<String>>,
    /// 项目里被 git 跟踪、迁移时只复制没删的旧 `.lead` 目录（关卡 B-20261124-lead-migrate：交给用户决定
    /// 删不删）。面板据此提示一行；没有为 None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub legacy_kept: Option<String>,
    /// 任务目录 outputs.json 里的成果；没有文件为空。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(as = "Option<Vec<LeadOutputDto>>", optional))]
    pub outputs: Vec<LeadOutputDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct LeadDeliveryDto {
    #[cfg_attr(test, ts(type = "number"))]
    pub session_id: i64,
    pub cwd: String,
    pub delivery_id: String,
    pub state: String,
    pub reason: Option<String>,
    pub can_retry: bool,
}

/// 团队设置子页：个人层 config.json 里界面管的那几项（team_personal.rs）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct TeamPersonalConfigDto {
    pub personal_dir: String,
    pub config_path: String,
    /// config.json 在不在。不在时界面给「新建」，保存时才创建。
    pub exists: bool,
    /// 在却读不出时的原因（和守卫同一个判断）；这时界面只读、不能保存。
    pub error: Option<String>,
    /// 写坏时解析器报的行号（从 1 开始），以及这一行前 2 行到后 1 行的原文，界面照原样摆出来。
    pub error_line: Option<u32>,
    pub error_first_line: u32,
    pub error_lines: Vec<String>,
    /// authority 三档是不是用的模板默认值（文件不存在或没写 authority）。界面照常显示，第一次改动时写进文件。
    pub authority_defaulted: bool,
    /// 读到的文件内容指纹；保存时带回来，磁盘上被改过就拒绝覆盖。
    pub token: String,
    pub taste: Option<String>,
    /// taste 指向的文件现在读得到吗（网盘没挂载、文件被挪走时为 false）。
    pub taste_exists: bool,
    pub protected: Vec<String>,
    pub do_and_report: Vec<String>,
    pub ask_at_end: Vec<String>,
    /// 用户在底线五样之外追加的「动手前先问」。底线本身不存在这里，界面锁定展示。
    pub ask_first: Vec<String>,
    /// 认底线用的开头说法（小写）。界面按它实时判断：写在「直接做」「结尾一次问」里的标「不生效」，
    /// 写在「动手前先问」里的并到锁组下只读展示。只有一份清单，放在后端。
    pub floor_prefixes: Vec<String>,
    /// 额外拦截的命令条数（正则，只在文件里编辑）。
    pub blocked_command_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveTeamPersonalConfigArgs {
    pub token: String,
    pub taste: Option<String>,
    pub protected: Vec<String>,
    pub do_and_report: Vec<String>,
    pub ask_at_end: Vec<String>,
    pub ask_first: Vec<String>,
}

/// 设置页「团队」一行的状态（team.rs）。只支持 Claude Code，所以没有按 provider 分行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct TeamWorkflowStateDto {
    /// 默认 Claude 配置目录里装着团队。
    pub installed: bool,
    /// 团队是 Lead 的扩展：Lead 没开时开关不可用。
    pub lead_installed: bool,
    /// 本机另一份名叫 team 的插件目录（CLAUDE_CODE_PLUGIN_DIRS 加载的）；有它就不装，免得两套角色同名。
    pub conflict: Option<String>,
    /// 个人层目录（品味清单路径、受保护目录、三档权限放这里），设置页给「打开文件夹」。
    pub personal_dir: Option<String>,
    /// 个人层 config.json 在却读不出时的原因：守卫这时会拦团队角色的写入，设置页要说「需要修复」。
    pub personal_config_error: Option<String>,
    /// 各 Claude 配置目录里挡住安装的用户同名文件（那个角色或技能没装上）。
    pub blocked_files: Vec<String>,
}

/// 设置页按 CLI 与账号隔离展示；资产安装状态不代表已具备自动续跑能力。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct LeadProviderInstallationDto {
    pub provider: String,
    pub profile_id: Option<String>,
    pub profile_name: Option<String>,
    pub name: String,
    pub version: Option<String>,
    pub configured: bool,
    pub supported: bool,
    pub managed: bool,
    pub installed: bool,
    pub assets_installed: bool,
    pub hooks_installed: bool,
    pub automatic_continue: bool,
    /// 自动继续的已知副作用（双语映射键），插件声明（LeadCap::continue_notes），只在 automatic_continue 时给。
    pub notes: Vec<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetLeadProviderEnabledArgs {
    pub provider: String,
    pub profile_id: Option<String>,
    pub enabled: bool,
}

/// 验收清单的一条。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct LeadCheckDto {
    pub id: String,
    pub check: String,
    pub passes: bool,
    /// 豁免原因（leader 决定不做/不验）；有值时这一条不算未通过，面板单独显示。
    #[serde(default)]
    pub waived: Option<String>,
    /// 要 leader 亲自验收：只看条目上的 `by: "leader"` 字段，不看 check 文字；关卡 C 接受时自动勾上。
    #[serde(default)]
    pub leader: bool,
    /// 代码已完成、只差环境实测或 leader 授权（部署、真机、账号）：条目上 `blocked: "<原因>"`。面板单独标成
    /// 「待实测」，不和「还没做」混在一起（2026-11-12：某项目第三期 11 条只差 beta 实测，面板只显示 5/18）。
    #[serde(default)]
    pub blocked: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub evidence: Option<Vec<LeadEvidenceDto>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LeadEvidenceDto {
    pub command: String,
    pub result: String,
    pub revision: String,
    pub reference: String,
    pub limitations: String,
}

/// 关卡（`.lead/<task>/gate.json`）。状态 pending → answered（Meowo 写）→ consumed（agent 写）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct LeadGateDto {
    pub id: String,
    /// A（确认规格）/ B（单向门拍板）/ C（看证据验收）/ D（需要授权或亲手操作）/ Q（访谈提问）。
    pub kind: String,
    pub title: String,
    /// markdown 摘要。
    pub summary: String,
    /// B、Q 由 agent 写选项；A、C、D 的选项固定（前端按 kind 渲染），这里可为空。
    pub options: Vec<LeadGateOptionDto>,
    /// pending / answered / consumed。
    pub status: String,
    /// 已作答时的答复。
    pub answer: Option<LeadGateAnswerDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub review: Option<LeadReviewDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub version: Option<String>,
    /// B、Q 的多道题：一题一个决定，每题单独作答（照 Orca 的「One decision per --ask」）。有题时 options 为空，
    /// 答复的 choice 固定为 `answers`、逐题写在 answer.answers。旧卡没有这一项。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(as = "Option<Vec<LeadGateQuestionDto>>", optional))]
    pub questions: Vec<LeadGateQuestionDto>,
}

/// 多题关卡的一道题。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct LeadGateQuestionDto {
    pub id: String,
    /// 问题本身，一句话。
    pub prompt: String,
    /// 为什么问、推荐理由，可空。
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub options: Vec<LeadGateOptionDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LeadReviewDto {
    pub revision: String,
    pub checks: Vec<LeadCheckDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct LeadGateOptionDto {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub recommended: bool,
}

/// leader 的答复：选了哪个选项（A：confirm/revise；C：accept/reject；D：approve/done/deny；B、Q：选项 id），可附意见。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
#[derive(Default)]
pub struct LeadGateAnswerDto {
    pub choice: String,
    #[serde(default)]
    pub note: String,
    /// 多题关卡逐题的答复（choice 为 `answers`）。没写到的题即跳过。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(as = "Option<Vec<LeadQuestionAnswerDto>>", optional))]
    pub answers: Vec<LeadQuestionAnswerDto>,
    /// 验收卡驳回时逐项的意见（只认冻结范围里的验收项）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(as = "Option<Vec<LeadCheckNoteDto>>", optional))]
    pub check_notes: Vec<LeadCheckNoteDto>,
}

/// 一道题的答复：选了哪个选项（option id），或自己写的话；两者都空不出现。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct LeadQuestionAnswerDto {
    pub question: String,
    #[serde(default)]
    pub choice: String,
    #[serde(default)]
    pub text: String,
}

/// 验收卡驳回时某一项的意见。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct LeadCheckNoteDto {
    pub id: String,
    pub note: String,
}

/// 任务的成果（outputs.json 的一项）：PR、链接、文件、截图。面板做成可点的胶囊。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct LeadOutputDto {
    /// pr / url / file / image
    pub kind: String,
    pub label: String,
    /// 网址或本机绝对路径。
    pub target: String,
}

/// 「文件」页签单文件文本内容（read_file_text 的返回）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct FileTextDto {
    /// 相对会话 cwd 的路径（正斜杠形式），原样回显请求参数。
    pub rel_path: String,
    /// 文件文本；binary 为 true 时为空串（前端显示二进制占位）。
    pub text: String,
    /// 文本超过上限被截断时为 true（前端据此显示截断提示）。
    pub truncated: bool,
    /// 前 8KB 嗅探到 NUL 时为 true（按二进制处理，不返回文本）。
    pub binary: bool,
}

/// 「文件」页签搜索里一个文件内的单行内容命中。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct SearchLineHitDto {
    /// 行号（1 起）。
    pub line: u32,
    /// 命中行文本：窗口对准首个命中处（左侧截掉时带 … 前缀）、超长截断。
    pub preview: String,
}

/// 「文件」页签搜索的一个条目（按文件/目录分组，search_project_files 的返回元素）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct SearchFileHitDto {
    /// 相对会话 cwd 的路径（正斜杠形式）。
    pub rel_path: String,
    /// 目录条目为 true（目录只有名称命中，lines 恒空）。
    pub is_dir: bool,
    /// 文件/目录名本身命中了关键字。
    pub name_match: bool,
    /// 展示用的内容命中行（每文件封顶若干条）。
    pub lines: Vec<SearchLineHitDto>,
    /// 该文件内容命中的**总**行数（可大于 lines.len()，前端角标显示全量）。
    pub total_line_matches: u32,
}

/// 「文件」页签搜索结果（名称命中条目在前、内容命中在后，各按路径排序）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct SearchResultDto {
    pub files: Vec<SearchFileHitDto>,
    /// 命中数/扫描量到达上限提前收兵时为 true（前端提示细化关键词）。
    pub truncated: bool,
}

/// 「文件」页签的图片预览（read_image_preview 的返回）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct ImagePreviewDto {
    /// `data:<mime>;base64,…` 形式的图片数据；too_large 时为 None。
    pub data_url: Option<String>,
    /// 超出预览上限（base64 过大会卡 IPC/渲染），前端显示「过大」占位。
    pub too_large: bool,
}

/// 检测到的本地打开方式（文件面板「打开」按钮/菜单用，list_file_openers 的返回元素）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct FileOpenerDto {
    /// 回传 open_path_with 的标识：Windows 是系统关联处理器的名字（exe 路径），
    /// 其余平台是探测表里的编辑器 id（"vscode"/"cursor"…）。
    pub id: String,
    /// 菜单展示名（"Visual Studio Code"…）。
    pub name: String,
    /// 应用图标 PNG data URL；拿不到（UWP 资源图标/非 Windows 平台）为 None，前端用通用图标兜底。
    pub icon: Option<String>,
}

impl From<crate::broker::ApprovalRequest> for PendingApprovalDto {
    fn from(request: crate::broker::ApprovalRequest) -> Self {
        Self {
            session_id: request.session_id,
            request_id: request.request_id,
            provider: request.provider,
            tool_name: request.tool_name,
            description: request.description,
            input: request.input,
            permission_suggestions: request.permission_suggestions,
            // 可作答与否取决于 broker 是否还持有请求（approvals 表），不是请求本身的属性；
            // 由 emit/轮询处按持有状态覆写。
            answerable: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_snapshot_uses_the_frontend_camel_case_contract() {
        let value = serde_json::to_value(ManagedTerminalSnapshotDto {
            session_id: 7,
            active: true,
            managed: true,
            data: "QUJD".into(),
            start_offset: 10,
            end_offset: 13,
            exited: false,
            exit_code: None,
            exit_tail: None,
            cols: 120,
            rows: 40,
            modes: vec![1049, 1006],
            external_viewers: false,
            exit_unexpected: true,
        })
        .unwrap();
        assert_eq!(value["sessionId"], 7);
        assert_eq!(value["startOffset"], 10);
        assert_eq!(value["endOffset"], 13);
        assert!(value.get("start_offset").is_none());
        assert_eq!(value["exitUnexpected"], true);
    }

    /// GUI 边界必须走 DTO 的理由，钉成测试：原始 `broker::ApprovalRequest` 在
    /// `permission_suggestions` 为空时把字段整个 skip 掉（reporter 线路的减负），而前端类型
    /// （ts-rs 从 DTO 生成）承诺该字段**恒在**——app 曾直接把 ApprovalRequest emit 给前端，
    /// codex 的审批（从不带 suggestions）一弹就让 ChatWindow 在 `.map` 上崩掉。
    #[test]
    fn dto_always_carries_permission_suggestions_even_when_empty() {
        let request = crate::broker::ApprovalRequest {
            session_id: 7,
            request_id: "req-1".into(),
            provider: "codex".into(),
            tool_name: "Bash".into(),
            description: None,
            input: "{}".into(),
            permission_suggestions: vec![],
            pre_tool_use: false,
        };
        // 原始线路结构：空列表 → 字段消失（这正是不能拿它喂前端的原因）。
        let raw = serde_json::to_value(&request).unwrap();
        assert!(raw.get("permissionSuggestions").is_none());

        // DTO：字段恒在，空时是 `[]` 而不是缺席。
        let dto_value = serde_json::to_value(PendingApprovalDto::from(request)).unwrap();
        assert_eq!(dto_value["permissionSuggestions"], serde_json::json!([]));
        assert_eq!(dto_value["sessionId"], 7);
        assert_eq!(dto_value["requestId"], "req-1");
    }

    #[test]
    fn pending_interaction_defaults_runtime_collections_for_legacy_payloads() {
        let old: PendingInteractionDto = serde_json::from_value(serde_json::json!({
            "approval": null,
            "question": null,
        })).unwrap();
        assert!(old.runtime_request.is_none());
        assert!(old.runtime_requests.is_empty());
    }

    /// interjected 只在为真时下发；缺字段（旧后端/旧缓存）按 false 读回。
    #[test]
    fn user_text_interjected_is_omitted_when_false() {
        let plain = ChatItem::UserText {
            id: "u".into(),
            timestamp: None,
            text: "hi".into(),
            interjected: false,
            turn_id: None,
            to_agent: None,
        };
        assert!(serde_json::to_value(&plain)
            .unwrap()
            .get("interjected")
            .is_none());
        let steered = ChatItem::UserText {
            id: "u".into(),
            timestamp: None,
            text: "hi".into(),
            interjected: true,
            turn_id: None,
            to_agent: None,
        };
        assert_eq!(serde_json::to_value(&steered).unwrap()["interjected"], true);
        let old: ChatItem =
            serde_json::from_str(r#"{"type":"user_text","id":"u","timestamp":null,"text":"hi"}"#)
                .unwrap();
        assert_eq!(old, plain);
    }

    #[test]
    fn chat_contract_keeps_tagged_items_and_rejects_unknown_review_kinds() {
        let item = ChatItem::ToolResult {
            id: "result-1".into(),
            timestamp: None,
            tool_use_id: Some("tool-1".into()),
            text: "ok".into(),
            is_error: false,
            subagent: None,
            patch: None,
            exit_code: None,
            count: None,
            interrupted: false,
        };
        let value = serde_json::to_value(item).unwrap();
        assert_eq!(value["type"], "tool_result");
        assert_eq!(value["tool_use_id"], "tool-1");
        // 非子任务的回执不该带这个键——旧前端与快照比对都按「缺席」理解。
        assert!(value.get("subagent").is_none());
        assert_eq!(
            PendingReviewKind::from_stored("question"),
            Some(PendingReviewKind::Question)
        );
        assert_eq!(PendingReviewKind::from_stored("future"), None);
    }
}

/// 一个会话累计的 token 去向（见 `ChatHistoryDto::token_usage`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct TokenUsageDto {
    #[cfg_attr(test, ts(type = "number"))]
    pub input: u64,
    #[cfg_attr(test, ts(type = "number"))]
    pub cache_read: u64,
    #[cfg_attr(test, ts(type = "number"))]
    pub cache_write: u64,
    #[cfg_attr(test, ts(type = "number"))]
    pub output: u64,
    /// 最近一次调用送进去的整段上下文。
    #[cfg_attr(test, ts(type = "number"))]
    pub last_prompt: u64,
    /// 最近一次模型调用的时间（Unix 毫秒）。
    #[cfg_attr(test, ts(type = "number | null"))]
    pub last_call_ms: Option<i64>,
    /// 最近一次写缓存的保留时长（秒）；分不出时为 null，前端不显示缓存倒计时。
    pub cache_ttl_secs: Option<u32>,
}
