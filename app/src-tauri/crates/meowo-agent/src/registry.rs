//! 注册表：全项目唯一的 agent 分支中枢。加/改 agent 只动 `plugins/`，不动这里的调用方。

use crate::{
    caps::TelemetryCap,
    id::AgentId,
    variant::{Installation, Variant},
};
use std::path::Path;

/// 进程是否只承载一个会话；未知命令行不能成为结束进程的依据。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessScope {
    Exclusive,
    Shared,
    Unknown,
}

/// 对话页快速切模型的一个预设项：前端点选后向 PTY 发送 `/model <id>`。
/// `label` 是展示名；描述文案是翻译资产，留在前端 i18n（按 `id` 取）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct ModelPreset {
    pub id: &'static str,
    pub label: &'static str,
}

/// 怎么把 Meowo 的 stdio MCP 服务器（面板浏览器工具 + 发图工具 `send_image`）交给这个 agent，
/// 以及怎么让发图工具免逐次审批（宿主 browser_agent.rs 用）。
/// 放在插件里声明：宿主不按 agent 身份分支（见宿主 lib.rs 的 host_code_does_not_branch_on_agent_identity）。
///
/// 免审批只给 `send_image`（把一张图显示给用户，不改用户的任何东西）；浏览器工具保持各家原本
/// 的审批语义，其中能在已登录网站上跑任意脚本的 `browser_evaluate` 一律要审批。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpAttach {
    /// 启动参数指向一份 `{"mcpServers": {…}}` JSON 文件：`<file_flag> <文件>`。`allow_flag` 有值时
    /// 再跟 `<allow_flag> <工具全名…>` 放行工具，全名 = `allow_prefix` + 服务器名 + `__` + 工具名
    /// （claude 的 `--mcp-config` / `--allowedTools mcp__<server>__<tool>`）。配置写成文件而不是
    /// 内联 JSON：Windows 上 agent 常是 `.cmd` 包装，命令行里的双引号会被 cmd 拆坏。
    ConfigFileArg {
        file_flag: &'static str,
        allow_flag: Option<&'static str>,
        allow_prefix: &'static str,
    },
    /// 配置覆盖参数：`<flag> mcp_servers.<名>.command='<路径>'` 与 `<flag> mcp_servers.<名>.args=[…]`，
    /// 值是 TOML 单引号字符串，同样避开双引号（codex 的 `-c`）。免审批的工具另加
    /// `<flag> mcp_servers.<名>.tools.<工具>.approval_mode='approve'`（codex 0.169 逐工具审批配置，
    /// 默认 `auto`：没有只读注解的 MCP 工具要审批）。
    TomlOverride { flag: &'static str },
    /// 没有临时挂 MCP 的启动参数，只能写进数据目录下的 JSON 文件（`mcpServers` 键）。
    /// 多账号时每个账号的数据目录各写一份（kimi 2.x 的 `mcp.json`；antigravity 的 `mcp_config.json` 是全局的，只有一份）。
    DataDirJson {
        rel: &'static str,
        /// agent 不把 `MEOWO_PTY_*` 原样传给 MCP 子进程时为 true：服务器项里显式写
        /// `"env": {"MEOWO_PTY_TOKEN": "${MEOWO_PTY_TOKEN:-}", …}`，由 agent 读配置时按自己的
        /// 进程环境展开（最初为已移除的 gemini 插件引入：0.68 会从继承环境里删掉名字含 TOKEN 的变量，
        /// 而 settings 支持 `${VAR:-默认}` 展开；现役插件都不需要）。令牌因此不落盘；不在 Meowo 里跑时展开成空串，工具列表为空。
        expand_env: bool,
        /// 发图工具免审批写在哪（None = 这家默认就不审批 MCP 工具）。
        approval: Option<McpApproval>,
    },
    /// 环境变量里放一段内联 JSON 配置，与 agent 磁盘上的配置深合并（opencode 的
    /// `OPENCODE_CONFIG_CONTENT`）：`mcp.<名> = {type:"local", command:[…], enabled:true}`，
    /// 审批写 `permission.<名>_<工具> = "allow" | "ask"`（后写的规则胜出）。中转若也用同一个
    /// 变量，宿主把两段合并成一段。MCP 子进程继承 agent 环境，令牌不进配置。
    InlineConfigEnv { env: &'static str },
}

/// 发图工具的免审批规则写在 agent 数据目录的哪个文件里（[`McpAttach::DataDirJson`] 用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpApproval {
    /// TOML 配置里的 `[[permission.rules]]` 一条（`decision="allow"`、`pattern=<prefix><名>__<工具>`），
    /// 其余规则原样保留（kimi 2.x 的 `config.toml`）。
    PermissionRules { rel: &'static str, prefix: &'static str },
    /// 整个文件归 Meowo 管的策略 TOML：`[[rule]] mcpName=<名> toolName=<工具> decision="allow"`
    /// （用户级策略目录自动加载的那种；通用能力，目前没有插件声明，最初为已移除的 gemini 插件的
    /// `policies/*.toml` 引入）。
    PolicyFile { rel: &'static str },
}

/// 分叉会话的方式（对照 Kimi 桌面版会话菜单的「分叉会话」：从这里另开一条线试别的方向，
/// 原会话原样保留）。各家 CLI 都有原生分叉，带着完整上下文（工具结果、思考），比渲染出来的
/// 交接摘要保真，故不走 handoff。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForkMode {
    /// 启动参数直接分叉：`<before> <会话id> <after>` 接在启动 argv（含回放的启动选项）之后。
    Args {
        before: &'static [&'static str],
        after: &'static [&'static str],
    },
    /// 先跑一条非交互命令复制出新会话（`<启动 argv> <args> [<cwd_flag> <目录>] <会话id>`），
    /// 从输出里按 `new_id_pattern`（捕获组 1）取新会话 id，再按 resume_args 打开它。
    Command {
        args: &'static [&'static str],
        cwd_flag: Option<&'static str>,
        new_id_pattern: &'static str,
    },
}

/// 用户本机配置里的一个模型（对照 Kimi 桌面版的模型菜单：直接读 CLI 的配置文件列出，
/// 不必先让 CLI 弹一次菜单）。与 [`ModelPreset`] 不同：这是用户自己增删的，宿主不维护。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct ModelCatalogEntry {
    /// CLI 认的模型别名（kimi `[models."<别名>"]`）。
    pub id: String,
    /// 展示名（kimi `display_name`；缺省回退别名）。CLI 自己的菜单也显示它，自动选中按它对。
    pub label: String,
    /// 分组（kimi 的 `provider`，如 `managed:kimi-code`）；菜单按它分段。
    pub group: Option<String>,
    /// 该模型支持的思考档位（kimi `support_efforts`）；空 = 未声明。
    pub efforts: Vec<String>,
    /// 选中该模型时 CLI 默认用的思考档（kimi `default_effort`、codex `defaultReasoningEffort`）。
    pub default_effort: Option<String>,
    /// CLI 配置里的默认模型（kimi `default_model`、codex `isDefault`）。新建页据此预选。
    pub is_default: bool,
    /// 这个模型能不能用要看服务端（如个人账号的预览模型取决于配额与实验开关，离线算不准；
    /// 出处是已移除的 gemini 插件，research-kimi-gemini §3.1），菜单如实标出。
    pub uncertain: bool,
    /// 来自 API 账号所接中转站的 `/models`：中转站支持哪些模型以它为准，菜单只列这些，
    /// 不再拼插件内置的官方别名（那是官方账号的清单，中转站未必认）。
    pub relay: bool,
}

impl ModelCatalogEntry {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            group: None,
            efforts: Vec::new(),
            default_effort: None,
            is_default: false,
            uncertain: false,
            relay: false,
        }
    }
}

/// 一个 agent 插件。**必填的只有身份、变体表与进程名**；其余都是能力槽，不声明即由框架降级。
/// [`AgentPlugin::normalize_hook_payload`] 的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookPayload {
    /// 原样交给 reporter 解析。
    Keep,
    /// 换成这段规范形状的 JSON。
    Rewrite(String),
    /// 不归 Meowo 管（别的产品里的会话、不对应任何规范事件的中间事件）：reporter 什么都不写、
    /// 不输出，以 0 退出。
    Ignore,
}

pub trait AgentPlugin: Sync {
    fn profile_model_id(&self, model: &str) -> String {
        model.to_owned()
    }

    fn id(&self) -> AgentId;
    /// 默认读启动声明表（[`crate::catalog`]）。表里没有这一家时退回 id。
    fn display_name(&self) -> &'static str {
        crate::catalog::config(self.id()).map_or(self.id().as_str(), |c| c.display_name)
    }
    /// 用量状态条与面板上的名字。照 Orca（shared/agent-usage/display/usage-provider-windows.ts）叫服务
    /// 名而不是 CLI 名：额度是账号的，不是哪个命令行的（主人对照 Orca 截图要求，2026-11-30）。
    fn usage_name(&self) -> &'static str {
        self.display_name()
    }

    /// 变体表，**按优先级排列**（新版在前）。首个变体同时充当「全新安装该装到哪」的默认。
    fn variants(&self) -> &'static [Variant];

    fn lead(&self) -> Option<&'static dyn crate::lead_install::LeadCap> {
        None
    }

    /// 会话本体的进程名白名单（basename，小写）。owner_pid 上溯 + meowo-app 判活共用。
    fn process_names(&self) -> &'static [&'static str] {
        crate::catalog::config(self.id()).map_or(&[], |c| c.process_names)
    }

    /// 共享服务可同时运行多个主会话，不能沿用 Claude 的 PID 独占与整进程重启。
    /// 插件必须按已核实的启动形态声明；命令行不可读时宿主保持 Unknown。
    fn process_scope(&self, _argv: &[String]) -> ProcessScope {
        ProcessScope::Unknown
    }

    /// 会话是否靠 hook 落库认领。基础档（[`crate::catalog::CatalogPlugin`]）不接 hook，由宿主在拉起
    /// 托管终端后自己建会话行（照 Orca：终端里的 agent 不依赖 hook 也是一行）。
    fn reports_via_hooks(&self) -> bool {
        self.variants()
            .first()
            .is_some_and(|v| !v.hooks.events.is_empty())
    }

    /// 某进程名是否是**本 agent** 的会话本体。与全局的 [`is_agent_process`] 刻意不同：那个问的是
    /// 「这是不是某个 agent」，这个问的是「这是不是**我**」。
    ///
    /// 上溯抓 PID 必须用这一个。前科：已移除的 gemini 插件把 `node` 收进了自己的进程名（它没有别的可执行），于是全局
    /// 判定下 `is_agent_process("node.exe")` 恒为真——若 reporter 拿它去上溯，任何 agent 的 hook 都
    /// 可能在父链上撞见一个**无关的** node 祖先（VS Code 的集成终端就是一个），把它误认成自己的
    /// 会话本体。更糟的是两个不同 agent 的会话会因此认领到**同一个** pid，而 `set_session_pid` 的
    /// pid 独占语义会让后来者把前者直接收尾成 `ended`——两个活着的会话互相抹杀。
    ///
    /// 这不是假想：实测中 gemini 与 opencode 的会话正是这样抢到了同一个 node 祖先并互相顶掉的。
    fn owns_process(&self, name: &str) -> bool {
        let base = basename_lower(name);
        self.process_names().contains(&base.as_str())
    }

    // ═══ 声明式能力 ═══

    /// 追加在启动 argv 之后的 resume 子命令（claude `--resume`、kimi `-r`、codex `resume`），
    /// 其后再接 session_id。空 = 该 agent 不支持恢复会话。
    fn resume_args(&self) -> &'static [&'static str] {
        crate::catalog::config(self.id()).map_or(&[], |c| c.resume_args)
    }

    /// 找不到会话文件时代替 [`resume_args`](Self::resume_args) 的参数，其后接同一个 session id
    /// （claude `--session-id`）。空 = 没有会话文件就没法恢复。见 catalog 的同名字段。
    fn fresh_session_args(&self) -> &'static [&'static str] {
        crate::catalog::config(self.id()).map_or(&[], |c| c.fresh_session_args)
    }

    /// 最新版本的权威来源。None = 不参与更新检查。见 catalog 的同名字段。
    fn latest_version(&self) -> Option<crate::catalog::LatestVersionSource> {
        crate::catalog::config(self.id()).and_then(|c| c.latest_version)
    }

    /// ACP 启动声明（见 [`crate::acp`]）。None = 这家没有「对话界面」，只有终端。
    fn acp(&self) -> Option<&'static crate::acp::AcpLaunchSpec> {
        None
    }

    /// 对话界面走哪种结构化协议（见 [`crate::acp::ChatProtocol`]）。默认：声明了 ACP 就走 ACP；
    /// Claude、Codex 各有自己的协议，在插件里覆盖。None = 只有终端。
    fn chat_protocol(&self) -> Option<crate::acp::ChatProtocol> {
        self.acp().map(crate::acp::ChatProtocol::Acp)
    }

    /// 分叉会话的方式（见 [`ForkMode`]）。None = 不支持，前端不给入口。
    fn fork_mode(&self) -> Option<ForkMode> {
        None
    }

    /// 怎么把 MCP 服务器交给它（见 [`McpAttach`]）。None = 不支持，面板浏览器的工具给不了它。
    fn mcp_attach(&self) -> Option<McpAttach> {
        None
    }

    /// 官方安装引导脚本的地址（None = 无一键方案）。`windows` 决定取 `.ps1` 还是 `.sh`。
    ///
    /// 返回的是**地址**而非 `irm <url> | iex` 这类命令串：宿主取回内容、判定它确实是脚本
    /// （[`install::is_runnable_script`]）之后才落盘执行。`claude.ai` 与 `chatgpt.com` 都在
    /// Cloudflare 后面，其人机校验页以 **HTTP 200** 返回，裸管道会把那坨 HTML 喂给解释器。
    ///
    /// 声明了 [`direct_install`](Self::direct_install) 的 agent 会优先走直下，此项仅作回退。
    fn install_script(&self, _windows: bool) -> Option<crate::install::InstallScript> {
        None
    }

    /// 直下安装能力：绕开引导脚本（及其身后的人机校验），从发布物地址直取二进制并校验 SHA-256。
    /// None = 该 agent 只能走引导脚本。
    fn direct_install(&self) -> Option<&'static dyn crate::install::InstallCap> {
        None
    }

    /// 该 agent 是否把任务标题写进终端标签页标题。true → meowo-app 可按标题精确切到对应标签；
    /// false → 按任务标题找标签会错抓同名无关标签，应改走窗口级定位。
    fn sets_terminal_tab_title(&self) -> bool {
        crate::catalog::config(self.id()).is_some_and(|c| c.sets_terminal_tab_title)
    }

    /// meowo-reporter 是否应在 hook 时往本标签 ConPTY 写 session_id token，让 meowo-app 能按 token
    /// 精确切到该标签（解决同窗口同目录两会话标签同名分不清）。agent 后续可能覆盖 token，
    /// 因此声明此能力不排斥同时声明 `sets_terminal_tab_title`，app 会以 token 为最高优先级。
    fn writes_tab_token(&self) -> bool {
        crate::catalog::config(self.id()).is_some_and(|c| c.writes_tab_token)
    }

    /// 对话页输入框 `/` 前缀的补全候选。这些命令由该 agent 的 TUI 自己执行，meowo 只把文本
    /// 原样送进 PTY——所以**宁缺毋滥**：只列常用且跨版本稳定的。空 = 前端不提供补全。
    ///
    /// 此前这张表硬编码在前端（按 provider 的 `Record`，未知 agent 落一份通用 fallback）。
    /// fallback 恰恰是谎言：当时的 gemini 没有 `/status`（是 `/stats`）、opencode 没有 `/model`
    /// （是 `/models`），补出来的命令发进去只会报 unknown command。命令表是 agent 的事实，
    /// 归插件声明。
    fn slash_commands(&self) -> &'static [&'static str] {
        &[]
    }

    /// 设置 › 扩展页：该 agent **用户级**装了哪些技能、MCP、命令、钩子、插件（只读）。
    /// `inst` 是默认账号的实况，数据目录随 `CLAUDE_CONFIG_DIR` 这类变量走。
    /// 位置是各家自己的事，归插件声明；扫描助手在 [`crate::extensions`]。空 = 不支持列出。
    fn extensions(&self, _inst: &Installation) -> Vec<crate::extensions::ExtensionGroupDto> {
        Vec::new()
    }

    /// 对话页快速切模型的预设（前端发送 `/model <id>`）。只有 `/model` 接受**内联参数**的
    /// agent 才该声明——交互式菜单型的 `/model` 在对话页发出去用户什么也看不见。
    /// 空 = 不提供快捷切换（前端只展示当前模型，不给菜单）。
    fn model_presets(&self) -> &'static [ModelPreset] {
        &[]
    }

    fn model_select_command(&self) -> Option<&'static str> {
        None
    }

    /// 按会话调压缩时机的启动开关（见 [`CompactionKnobs`]）。默认全空 = 这家只能改它自己的全局配置，
    /// Meowo 的「闲置时提前压缩」「自动压缩点」对它不生效，设置页标「不支持」。
    fn compaction_knobs(&self) -> CompactionKnobs {
        CompactionKnobs::default()
    }

    /// 会话日志里读得到按次的拆分用量（读缓存 / 写缓存 / 输入 / 输出），见 `TranscriptInfo::tokens`。
    /// false = 对话页「本会话用量」写「不支持」。
    fn reports_token_usage(&self) -> bool {
        false
    }

    /// 压缩当前对话上下文的命令（如 `/compact`）。对话页「压缩」按钮把它写进托管会话。
    /// None = 这家没有可从外部触发的压缩命令，前端不出按钮。
    fn compact_command(&self) -> Option<&'static str> {
        None
    }

    /// `model_select_command` 之后 CLI 回的确认/拒绝行（见 [`crate::chat_ui::CommandReply`]）。
    fn model_select_reply(&self) -> Option<crate::chat_ui::CommandReply> {
        None
    }

    /// 带参切换命令在对话中途弹的二次确认框（见 [`crate::chat_ui::SwitchConfirm`]）。
    fn switch_confirm(&self) -> Option<crate::chat_ui::SwitchConfirm> {
        None
    }

    /// 本插件依赖的 CLI 输出文案中，需要手工声明的部分（见 [`crate::cli_text`]）：正则规则的
    /// 真实样例，以及运行时拼接、在程序文件里搜不到原样的字面量。插件里的字面量规则
    /// （信任页、模式回显、屏幕规则的子串）由 `cli_text` 自动抽取，不必在这里重复。
    fn cli_text_deps(&self) -> &'static [crate::cli_text::CliTextDep] {
        &[]
    }

    fn queue_input(&self) -> Option<&'static str> {
        crate::catalog::config(self.id()).and_then(|c| c.queue_input)
    }

    /// 见 [`crate::chat_ui::QueueDelivery`]。只在取证过的插件里声明。
    fn queue_delivery(&self) -> Option<crate::chat_ui::QueueDelivery> {
        None
    }

    /// 见 [`crate::chat_ui::ChatUi::queued_hint`]。只在取证过的插件里声明。
    fn queued_hint(&self) -> Option<&'static str> {
        None
    }

    /// 见 [`crate::chat_ui::ChatUi::user_line_marker`]。只在取证过的插件里声明。
    fn user_line_marker(&self) -> Option<&'static str> {
        None
    }

    /// 会话内可交互的模式维度。空 = 没有稳定且经过验证的切换方式。
    fn mode_controls(&self) -> &'static [crate::chat_ui::ModeControl] {
        &[]
    }

    /// 内置命令里**裸发送会弹出交互界面**（选择器/面板）的那部分。ChatWindow 把它们
    /// 路由到菜单识别通道（发出后开屏幕识别窗口，把 CLI 弹出的选择器转成 GUI 按钮），
    /// 而不是裸发——裸发的话用户在对话页什么都看不见，后续输入还会打进那个看不见的
    /// 菜单里。只声明经过验证的；`model_menu_command` 会在总装时自动并入，不必重复。
    fn menu_slash_commands(&self) -> &'static [&'static str] {
        &[]
    }

    /// 启动/恢复时可能抢占 composer 的交互式提示。只声明经过验证、必须由用户亲自处理的
    /// 文本标记；ChatWindow 命中后会展示终端并停止自动发送。
    fn startup_attention_markers(&self) -> &'static [&'static str] {
        crate::chat_ui::COMMON_STARTUP_ATTENTION_MARKERS
    }

    /// 数字选择器锚点(见 [`crate::chat_ui::SelectorAnchor`])。默认空:未经真机取证的
    /// provider 不做纯编号菜单卡片化,识别层宁可不弹卡(发送侧有软拦兜底)。
    fn selector_anchors(&self) -> &'static [crate::chat_ui::SelectorAnchor] {
        &[]
    }

    /// 屏幕上可操作提示的识别规格（见 [`crate::chat_ui::AttentionPattern`]）。默认空：
    /// 未取证的 provider 不做整句识别——误报会凭空弹卡并锁住输入框，比不弹更糟。
    fn attention_patterns(&self) -> &'static [crate::chat_ui::AttentionPattern] {
        &[]
    }

    /// 中断当前回合的按键序列。默认 None:未取证的 provider 不出中断按钮。现状是五家
    /// 都覆写成了 Esc,但证据分级不同——claude(官方文档)、codex(状态行自述 "esc to
    /// interrupt",真机 capture 在档,见 docs/research/tui-menu-captures-2026-07.md)、
    /// kimi(2026-07 真机人工确认)、antigravity(research-screen.md §3)为确证;opencode 是约定推断,
    /// 插件里写明了存疑点。声明它的代价低(误发 Esc 至多是多停一个回合),但**发出去的消息撤不回**,
    /// 这个键是 GUI 上唯一能叫停当前回合的手段,故不取证也宁可给。
    fn interrupt_input(&self) -> Option<&'static str> {
        crate::catalog::config(self.id()).and_then(|c| c.interrupt_input)
    }

    /// 中断键连按次数(见 ChatUi 字段注释)。默认一次。
    fn interrupt_presses(&self) -> u8 {
        crate::catalog::config(self.id()).map_or(1, |c| c.interrupt_presses)
    }

    /// 终端输入框的规格（见 [`crate::chat_ui::ComposerSpec`]）：认框、发送前收草稿、撤回后清原文、
    /// 切模型前搬草稿共用这一份，**每个插件只声明这一处**。默认 None:未经真机取证不声明。
    fn composer(&self, _version: Option<&str>) -> Option<crate::chat_ui::ComposerSpec> {
        None
    }

    /// 子代理视图的识别与切回键(见 chat_ui::SubagentView)。默认 None:未经取证不声明。
    fn subagent_view(&self) -> Option<crate::chat_ui::SubagentView> {
        None
    }

    /// Ctrl/Shift+Enter 在 composer 里「插入换行」的注入序列(取证见 claude 插件)。
    /// 终端传统编码把带修饰的 Enter 与裸 Enter 同编成 `\r`(修饰信息不存在),用户按
    /// 「换行」CLI 收到的却是「提交」——声明此序列后 GUI 终端替用户注入。None = 未经
    /// 取证不注入:ESC 前缀在 crossterm 系 TUI 可能被拆成裸 Esc(= 中断回合),宁缺勿滥。
    fn newline_input(&self) -> Option<&'static str> {
        crate::catalog::config(self.id()).and_then(|c| c.newline_input)
    }

    /// 单行正文命中时也包成 bracketed paste 的正则（见 [`crate::chat_ui::ChatUi::single_line_paste_pattern`]）。
    /// None = 单行直接写。只在真机取证到「直接写会丢字」的家声明。
    fn single_line_paste_pattern(&self) -> Option<&'static str> {
        None
    }

    /// 自定义斜杠命令的发现规格（用户/项目目录里放了什么命令文件，补全就出什么）。
    /// None = 该 agent 无自定义命令机制，或其机制未经调研——**没验证过的不声明**。
    fn custom_commands(&self) -> Option<&'static crate::chat_ui::CustomCommandSpec> {
        None
    }

    /// 新建会话的启动选项（选择 → CLI flag 的映射表，见 [`crate::launch_options`]）。
    /// 空 = 面板不给该 agent 任何选项栏。宿主用 [`crate::resolve_launch_args`] 把前端的选择
    /// 翻译成 argv——用户输入永远不直接进命令行。
    fn launch_options(&self) -> &'static [crate::LaunchOption] {
        &[]
    }

    fn launch_reasoning_levels(&self) -> &'static [&'static str] {
        &[]
    }

    /// 宿主独占的启动参数（权限档、工具名单、系统提示，见 [`crate::owned_flags`]）。用户填的启动参数里出现它们时，
    /// 对话会话剥掉，终端会话以用户为准、Meowo 不再追加自己的权限参数。没声明的家不处理。
    fn owned_flags(&self) -> &'static crate::owned_flags::OwnedFlags {
        &crate::owned_flags::OwnedFlags::NONE
    }

    /// 对话页能力总装：内置表（插件按变体声明）∪ 从安装实况发现的自定义命令 + 模型预设。
    /// GUI 每次打开会话问一次——装了新命令/换了版本，下一次询问就反映，无需重启。
    fn chat_ui(&self, ctx: &crate::chat_ui::ChatUiContext) -> crate::chat_ui::ChatUi {
        let mut custom = match (self.custom_commands(), self.resolve()) {
            (Some(spec), Some(inst)) => spec.discover(&inst.data_dir, ctx.cwd),
            _ => Vec::new(),
        };
        let mut runtime_commands_pending = false;
        if let (Some(session_id), Some(transcript)) = (
            ctx.session_id,
            self.telemetry()
                .and_then(|telemetry| telemetry.transcript()),
        ) {
            if transcript.supports_runtime_slash_commands() {
                runtime_commands_pending = true;
                if let Some(path) = transcript.resolve_transcript_path(
                    None,
                    ctx.cwd.and_then(Path::to_str),
                    session_id,
                ) {
                    if let Some(commands) = transcript.runtime_slash_commands(&path) {
                        custom.extend(commands);
                        runtime_commands_pending = false;
                    }
                }
            }
        }
        // 模型菜单命令天然属于「会弹交互界面」的一类：用户在补全里点它/手敲它时，
        // 应得到与「切换模型」按钮一致的菜单识别待遇，插件不必在两处重复声明。
        let mut menu_slash_commands = self.menu_slash_commands().to_vec();
        if let Some(command) = self.model_menu_command() {
            if !menu_slash_commands.contains(&command) {
                menu_slash_commands.push(command);
            }
        }
        for control in self.mode_controls() {
            if let Some(command) = control.menu_command {
                if !menu_slash_commands.contains(&command) {
                    menu_slash_commands.push(command);
                }
            }
        }
        // 侧问命令声明了能力就进补全：此前只能手敲，补全里没有、界面上也没有入口（走查输入 C4）。
        let mut builtin_commands = self.slash_commands().to_vec();
        if let Some(side) = self.side_question() {
            if !builtin_commands.contains(&side.command) {
                builtin_commands.push(side.command);
            }
        }
        crate::chat_ui::ChatUi {
            slash_commands: crate::chat_ui::merge_commands(&builtin_commands, custom),
            model_presets: self.model_presets().to_vec(),
            model_select_command: self.model_select_command(),
            compact_command: self.compact_command(),
            model_select_reply: self.model_select_reply(),
            switch_confirm: self.switch_confirm(),
            model_menu_command: self.model_menu_command(),
            mode_controls: self.mode_controls().to_vec(),
            menu_slash_commands,
            startup_attention_markers: self.startup_attention_markers().to_vec(),
            selector_anchors: self.selector_anchors().to_vec(),
            attention_patterns: self.attention_patterns().to_vec(),
            permission_prompt_races_hook: self.permission_prompt_races_hook(),
            interrupt_input: self.interrupt_input(),
            interrupt_presses: self.interrupt_presses(),
            queue_input: self.queue_input(),
            queue_delivery: self.queue_delivery(),
            queued_hint: self.queued_hint(),
            user_line_marker: self.user_line_marker(),
            newline_input: self.newline_input(),
            single_line_paste_pattern: self.single_line_paste_pattern(),
            runtime_commands_pending,
            attachment_mention: self.attachment_mention(ctx.version),
            clipboard_image_paste: self.clipboard_image_paste(ctx.version),
            clipboard_paste_input: self.clipboard_paste_input(ctx.version),
            status_line_pattern: self.status_line_pattern(),
            retry_line_pattern: self.retry_line_pattern(),
            effort: self.effort_control(),
            effort_switch: self.effort_switch(),
            model_select_saves_default: self.model_select_saves_default(),
            effort_saves_default: self.effort_saves_default(),
            undo: self.undo_control(),
            side_question: self.side_question(),
            fork: self.fork_mode().is_some(),
            chat_host_commands: self.chat_host_commands(),
            resume_command: if self.resume_args().is_empty() {
                Vec::new()
            } else {
                std::iter::once(self.launch_stem())
                    .chain(self.resume_args().iter().copied())
                    .map(str::to_string)
                    .collect()
            },
            composer: self.composer(ctx.version),
            subagent_view: self.subagent_view(),
            model_switch: self.model_switch().map(crate::ModelSwitch::kind),
            awaiting_first_message_markers: self.awaiting_first_message_markers().to_vec(),
            version: ctx.version.map(str::to_string),
        }
    }

    /// TUI 支持 Ctrl-V 原生粘贴剪贴板图片时,返回 composer 占位符的验证正则;None = 不支持。
    ///
    /// 只有官方文档/实测确认「TUI 收到 Ctrl-V 会自己读系统剪贴板并把图片作为图像块附加」
    /// 的 agent 才该声明(claude 与 kimi 的文档都明确此行为)。版本探测不到时应返回 None
    /// 兜底——发一个对方不认的 Ctrl-V 只会往 composer 里塞脏字节。
    fn clipboard_image_paste(&self, _version: Option<&str>) -> Option<&'static str> {
        None
    }

    /// 触发原生图片粘贴的按键序列。只在 `clipboard_image_paste` 已声明时有意义。
    /// 默认 Ctrl-V（`\x16`，claude 及多数 TUI 的约定）；不按此约定的 agent 必须覆盖——
    /// kimi 在 Windows 上的贴图键实测是 **Alt+V**（`\x1bv`，kimi 0.29 二进制里
    /// `matchesKey(..., win32 ? "alt+v" : ctrl("v"))`，当前版与上一版 .bak 同），
    /// 发 Ctrl-V 会被 composer 整个无视（真机探针 tests/probe_clipboard_image.rs）。
    fn clipboard_paste_input(&self, _version: Option<&str>) -> Option<&'static str> {
        Some("\x16")
    }

    /// 终端界面运行中状态行的匹配正则（见 [`ChatUi::status_line_pattern`]）。默认不声明：
    /// 没取证过的 CLI 不猜它的状态行长什么样。
    fn status_line_pattern(&self) -> Option<&'static str> {
        None
    }

    /// 自动重试行的匹配正则（见 [`ChatUi::retry_line_pattern`]）。默认不声明。
    fn retry_line_pattern(&self) -> Option<&'static str> {
        None
    }

    /// 对话页选模型会不会改写用户 CLI 的默认模型（见 [`ChatUi::model_select_saves_default`]）。
    /// 默认 false：没取证到会改的不声明。
    fn model_select_saves_default(&self) -> bool {
        false
    }

    /// 对话页切思考档会不会改写用户 CLI 的默认配置（见 [`ChatUi::effort_saves_default`]）。
    fn effort_saves_default(&self) -> bool {
        false
    }

    /// 思考档在会话里怎么切：声明了 `/effort` 命令的走命令；否则切模型的通路能带 effort 的
    /// （会话服务）随模型下发；两者都没有 = 会话里切不了。由已有的两项声明推出，插件不必再写一遍。
    fn effort_switch(&self) -> Option<crate::EffortSwitchKind> {
        if self.effort_control().is_some() {
            Some(crate::EffortSwitchKind::Command)
        } else if self
            .model_switch()
            .is_some_and(crate::ModelSwitch::carries_effort)
        {
            Some(crate::EffortSwitchKind::ServerSettings)
        } else {
            None
        }
    }

    /// 思考程度切换（见 [`ChatUi::effort`]）。默认不声明。
    fn effort_control(&self) -> Option<crate::chat_ui::EffortControl> {
        None
    }

    /// 撤回最近几轮（见 [`ChatUi::undo`]）。默认不声明。
    fn undo_control(&self) -> Option<crate::chat_ui::UndoControl> {
        None
    }

    /// 侧问（见 [`ChatUi::side_question`]）。默认不声明。
    fn side_question(&self) -> Option<crate::chat_ui::SideQuestion> {
        None
    }

    /// 对话界面会话里各家不同的宿主命令（见 [`ChatUi::chat_host_commands`]）。默认没有。
    fn chat_host_commands(&self) -> crate::chat_ui::ChatHostCommands {
        crate::chat_ui::ChatHostCommands::default()
    }

    /// 附件是否可用该 CLI 的 `@路径` 提及注入。
    ///
    /// 只有**实测**过该家把 @提及当自己的惯例处理的 agent 才该返回 true:claude
    /// 是提交时原生附加(禁用读文件工具仍能答出内容);kimi 的 @ 是文本级一等语法
    /// (wire.jsonl 实测原样入 prompt、模型自行读取,与用户手敲等价);codex/opencode
    /// 同属文本级(@绝对路径 实测模型自行读取)。version 是宿主探测到的已装 CLI 版本——探测不到时应返回 false
    /// 兜底:宁可多一段指令文本,不可发出对方不认的语法。
    fn attachment_mention(&self, _version: Option<&str>) -> bool {
        false
    }

    /// 多账号（profile）的隔离规格。`None` = 该 agent **不支持**多账号。
    ///
    /// 目前只有 antigravity 是 None：它的数据目录没有可覆盖的环境变量（1.5.17 二进制里没有
    /// GEMINI_CLI_HOME 一类的串），凭据又在系统钥匙串。谎称支持的后果不是报错，而是**两个 profile 静默共用同一份凭据**
    /// ——切了账号却毫无效果，且没有任何迹象。宁可如实说不支持。
    fn profile(&self) -> Option<&'static crate::profile::ProfileSpec> {
        None
    }

    /// 某个 profile 在本机的安装实况：数据目录、hooks 规格、凭据位置全部落在 profile 根底下。
    /// 接线（给这个 profile 挂 hooks）与读它的登录态都走它。
    ///
    /// 与 [`resolve`](Self::resolve) 的区别：那个给的是**默认账号**（agent 自己的目录）的实况。
    fn installation_for_profile(&self, root: &std::path::Path) -> Option<Installation> {
        let spec = self.profile()?;
        let v = self.variants().first()?;
        let home = crate::home_dir();
        let mut inst = v.installation_at(self.id(), spec.data_dir(root), home.as_deref());
        inst.profile = Some((root.to_path_buf(), spec));
        Some(inst)
    }

    /// 该 agent 的 hook 事件名 → **meowo 规范事件名**（`SessionStart` / `UserPromptSubmit` /
    /// `PostToolUse` / `Stop` / `SessionEnd` / `PermissionRequest` / `PreToolUse`，即 dispatch 的消化面）。
    ///
    /// 默认原样透传——claude/codex/kimi/opencode 的事件名本就是规范名。目前没有插件覆盖它（最初为已移除的
    /// gemini 插件引入：它把「用户提交」「回合结束」叫成 `BeforeAgent` / `AfterAgent`）。antigravity 的
    /// 事件名翻译连同负载改写一起放在 [`normalize_hook_payload`](Self::normalize_hook_payload)。
    ///
    /// 翻译放在这里而不是 dispatch 里，是为了守住「加 agent 只动 `plugins/`」——否则 dispatch 的
    /// match 上迟早会长出一排 `if provider == "..."`。
    fn canonical_event<'a>(&self, raw: &'a str) -> &'a str {
        raw
    }

    /// hook 负载在 reporter 解析之前的改写（见 [`HookPayload`]）。默认原样。
    ///
    /// 负载形状与 Meowo 规范（claude 同款 `hook_event_name` / `session_id` / `cwd` …）不同、
    /// 只靠事件名翻译接不上的 agent 才需要：antigravity 的负载是 camelCase，路径与工具调用是
    /// JSON 编码后的字符串，还会把 App/IDE 里的会话也送进同一个 hook。放在插件里与
    /// [`canonical_event`](Self::canonical_event) 同理：reporter 不按 agent 身份分支。
    fn normalize_hook_payload(&self, _raw: &str) -> HookPayload {
        HookPayload::Keep
    }

    // ═══ 能力槽 ═══

    /// 哪些工具的调用参数里带着**整份待办快照**（`tool_input.todos`）。
    ///
    /// 工具名是各家自己的事，且会随版本改：kimi 叫 `TodoList`，claude 早期叫 `TodoWrite`
    /// （现版本改成了增量的 `TaskCreate`/`TaskUpdate`，不是快照，故不在此列）。
    /// 此前 dispatch 里写死 `"TodoWrite"`，两家都对不上——待办表一直是空的。
    ///
    /// 只声明**快照式**的工具：整份列表覆盖写，语义与 `sync_todos` 一致。
    fn todo_snapshot_tools(&self) -> &'static [&'static str] {
        &[]
    }

    /// 哪些工具是**增量式**待办操作（单条创建/改状态，非整份快照）。
    ///
    /// claude 现版本的 `TaskCreate`/`TaskUpdate` 属于此类：新建的编号只出现在工具结果文本
    /// 里（`Task #N created successfully: …`），更新靠 `taskId` 引用那个编号——必须逐条
    /// 累积才能还原列表（`apply_todo_delta`），与快照槽的覆盖写语义互斥，故独立成槽。
    /// 具体字段解析在 reporter 侧（`HookEvent::todo_delta`），这里只声明工具名。
    fn todo_delta_tools(&self) -> &'static [&'static str] {
        &[]
    }

    /// 打开「选模型」交互菜单的斜杠命令。
    ///
    /// 与 [`Self::model_presets`] 互补而非重复：声明了预设的 agent（只有 claude，它的
    /// `/model <id>` 接受内联参数）直接按预设发命令；其余四家的 `/model` 是交互式菜单，
    /// 内联参数无效——对它们只能「发出这条命令，再把 CLI 弹出的菜单渲染成 GUI 按钮」。
    /// 菜单内容由 CLI 自己给，宿主不必维护一份会过时的模型清单。
    fn model_menu_command(&self) -> Option<&'static str> {
        None
    }

    /// **非交互**列举模型清单的子命令（如 opencode 的 `opencode models`，每行一个模型 id）。
    ///
    /// 优先级高于 [`Self::model_menu_command`]：能直接问出来就不必往会话的 PTY 里发命令、
    /// 弹 TUI 菜单、再靠屏幕识别把它读回来——那条路要求菜单形态经过取证（codex 被自更新器
    /// 拦住、opencode 的选择器形态未取证，两家至今取不到，见
    /// docs/research/tui-menu-captures-2026-07.md），而这条只要 CLI 有这个子命令就成立，
    /// 且完全不打扰正在跑的会话。
    ///
    /// 返回的是**追加在启动 argv 之后**的参数（不含可执行本身）。输出按行解析，空行忽略。
    fn model_list_command(&self) -> Option<&'static [&'static str]> {
        None
    }

    /// 直接读 CLI 配置文件得到的模型目录（见 [`ModelCatalogEntry`]）。`env` 是该会话的
    /// 启动环境（多账号时数据目录由环境变量指向别处）。默认没有：配置格式未取证的 CLI 不猜。
    fn model_catalog(&self, _env: &[(String, String)]) -> Vec<ModelCatalogEntry> {
        Vec::new()
    }

    /// 配置文件读不出清单时，问 CLI 自己要完整目录的**离线**子命令（opencode `models --verbose`、
    /// codex `debug models --bundled`）。输出交给 [`Self::parse_model_catalog_output`]。
    fn model_catalog_command(&self) -> Option<&'static [&'static str]> {
        None
    }

    fn parse_model_catalog_output(&self, _output: &str) -> Vec<ModelCatalogEntry> {
        Vec::new()
    }

    /// [`Self::model_catalog_command`] 要从 stdin 读的请求（claude `-p --input-format stream-json` 的
    /// `list_models` 控制请求）。有它时先问 CLI，问不出再读 [`Self::model_catalog`]：CLI 现列的清单
    /// 跟着账号和版本走，读文件拿到的只是兜底。
    fn model_catalog_stdin(&self) -> Option<&'static str> {
        None
    }

    /// [`Self::model_catalog_command`] 列出的清单会不会随工作目录变（opencode 读项目里的 opencode.json）。
    /// 宿主按这个决定清单缓存要不要分目录存：不随目录变的，新建页打开时问到的清单发送时直接复用。
    fn model_catalog_reads_project(&self) -> bool {
        false
    }

    /// 会话里切模型的机制（见 [`crate::ModelSwitch`]）。None = 没有确定的方式（退回终端菜单兜底）。
    fn model_switch(&self) -> Option<crate::ModelSwitch> {
        None
    }

    /// 新建会话时指定模型的启动参数（`-m`）。值只认清单里的 id（[`crate::model_id_allowed`]）。
    /// 已在 [`Self::launch_options`] 里静态声明了 `model` 栏的 agent（claude）不必再声明。
    fn model_launch_flag(&self) -> Option<&'static str> {
        None
    }

    /// 声明表表达不了的额外启动参数：要按 CLI 当前配置现算的（Codex workspace-write 的档在没配 Windows
    /// 沙箱时补 `windows.sandbox`，见 codex 插件）。新建与接回都调，按存档的选择算。
    fn extra_launch_args(
        &self,
        _selections: &std::collections::HashMap<String, String>,
        _env: &[(String, String)],
        _cwd: Option<&Path>,
    ) -> Vec<String> {
        Vec::new()
    }

    /// 让这家 CLI 能访问 cwd 之外一组目录的办法（见 [`crate::lead_paths::LeadDirGrant`]）：本项目的 Lead 目录
    /// （这家装了 Lead 时）和虚拟工作区的实体目录（任务 20261205-virtual-workspace）一起交进来，一次给全：
    /// codex 的可写根是一个 `-c` 覆盖，分开调用后一个会盖掉前一个。None = 这家不需要或没有办法。
    /// `env` 是这次启动的环境（多账号的数据目录变量在里面）。`dirs` 非空。
    fn dir_grant(&self, _dirs: &[&Path], _env: &[(String, String)]) -> Option<crate::lead_paths::LeadDirGrant> {
        None
    }

    /// 交了附加目录时一并设的环境变量。claude 的 `--add-dir` 默认不读那些目录里的 CLAUDE.md，
    /// 设 `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD=1` 才读（官方 memory 文档；2.1.337 实测读到了附加目录的规则）。
    fn dir_grant_env(&self) -> &'static [(&'static str, &'static str)] {
        &[]
    }

    /// [`Self::dir_grant`] 的参数只在这个版本起实测过时返回下限：更老的 CLI 不认这个参数会直接退出
    /// （redteam-1 问题 1 同类风险），宿主读不出版本或版本不到就不加。None = 不看版本。
    fn dir_grant_floor(&self) -> Option<(u32, u32, u32)> {
        None
    }

    /// 这家 CLI 给「项目根是 `project_root`」的会话存自动记忆的目录（统一记忆第 1 阶段）。`env` 是这次
    /// 启动的环境（多账号的数据目录变量在里面）。None = 这家没有按项目存的自动记忆，或算不准（宁可不动）。
    fn memory_dir(&self, _project_root: &Path, _env: &[(String, String)]) -> Option<std::path::PathBuf> {
        None
    }

    /// 让这次启动把自动记忆读写到 `dir` 的启动参数。None = 不支持，或用户自己指定过记忆目录、或已有的启动
    /// 参数 `argv`（用户填的启动参数等，不含可执行文件）里有会被它顶掉的同名参数（尊重用户，不覆盖）。
    /// 宿主只在单仓库工作区的托管会话上调（见宿主 memory_scope 模块）。
    fn memory_redirect_args(&self, _dir: &Path, _env: &[(String, String)], _argv: &[String]) -> Option<Vec<String>> {
        None
    }

    /// 新建页默认值：读 CLI 自己的配置（打开新建页时现读，不缓存）。`cwd` 用于项目级配置。
    fn launch_defaults(
        &self,
        _env: &[(String, String)],
        _cwd: Option<&Path>,
    ) -> crate::LaunchDefaults {
        crate::LaunchDefaults::default()
    }

    /// 运行时才知道的模式选项（opencode 用户自定义 agent）：`(启动选项 id, 离线子命令, 启动参数)`。
    fn dynamic_mode_choices(
        &self,
    ) -> Option<(&'static str, &'static [&'static str], &'static str)> {
        None
    }

    fn parse_dynamic_mode_choices(&self, _output: &str) -> Vec<crate::DynamicModeChoice> {
        Vec::new()
    }

    /// 带参重启接回前判断这个会话是不是「还没发过消息」（见 [`crate::ModelSwitch::RestartResume`] 的
    /// `unsent_resume_args`）：Some(true) = 是（必要时把没有可恢复内容的会话文件挪进 Meowo 备份目录），
    /// Some(false) = 已有消息或认不准、照常 resume，None = 找不到会话文件（由调用方按 Meowo 自己的记录判断，
    /// 真机低 3）。看的是 CLI 自己的会话文件，不是 Meowo 的缓存副本。
    fn prepare_unsent_resume(&self, _session_id: &str) -> Option<bool> {
        None
    }

    /// 屏幕上出现这些原文 = CLI 已起好、只是在等第一条消息才建会话（Kimi 2.6：首条消息前不建
    /// 会话、不触发 SessionStart，research-kimi-gemini §2.6）。对话页据此不再显示「启动被卡住」。
    fn awaiting_first_message_markers(&self) -> &'static [&'static str] {
        &[]
    }

    /// leader 在托管终端里打字回车能否直接答 Lead 关卡（宿主 typed_input）。前提是这一家装了 Meowo 的
    /// UserPromptSubmit `lead prompt` hook，把记下的答复随那句话交给 agent；目前只有 Claude Code 装
    /// （任务 20261205-lead-terminal-answer）。宿主按这个能力判，不按 provider 身份分支。
    fn lead_terminal_answer(&self) -> bool {
        false
    }

    /// 恢复已退出的终端时，启动 hook 能否主动唤醒模型读取已答关卡。
    /// 与在运行中的终端输入答复、向已连接的服务投递各自独立。默认不替用户启动终端。
    fn lead_wake_on_resume(&self) -> bool {
        false
    }

    /// PermissionRequest hook 的决策输出会被该 agent **采纳**（阻塞式审批，如 claude/codex 的
    /// 310s hook）。GUI 审批桥只对声明它的 agent 生效：observation-only 的 PermissionRequest
    /// （kimi，5s 超时、忽略 hookSpecificOutput）若也弹 GUI 审批卡，卡片既控制不了真实审批，
    /// 用户点「允许」还会错误清掉 pending_review——真实提示仍在终端里等人。
    /// kimi 的 GUI 审批改走屏幕识别兜底（terminalAttention 的 `kimi:command-approval`，
    /// 形态与按键语义为官方源码取证，见 docs/research/tui-menu-captures-2026-07.md）。
    fn permission_hook_decides(&self) -> bool {
        false
    }

    /// TUI 在 PermissionRequest hook 阻塞期间是否**并行**显示自家权限选择框（与 GUI 审批
    /// 竞速，用户先在终端作答则 hook 结果被丢弃）。声明前须有官方文档或真机取证：claude
    /// 已确认（hooks 文档明载“对话框与 hook 并行显示”，实测同现）。false 错了的代价只是
    /// 终端视图多一条引导横幅；true 错了则横幅不挂、用户对着空终端等满 300s——保守默认 false。
    fn permission_prompt_races_hook(&self) -> bool {
        false
    }

    /// 切换账号后能否用当前账号接回旧会话。默认要求能同步会话文件；
    /// 已确认各账号共用同一份会话库的插件可以直接声明支持。
    fn supports_cross_account_resume(&self) -> bool {
        self.cross_account_session().is_some()
    }

    /// 只有需要跨目录同步会话文件的插件才提供复制规格。
    fn cross_account_session(&self) -> Option<&'static crate::profile::CrossAccountSession> {
        None
    }

    /// 目录已删的会话能否在原项目主目录里用原会话 id 续接（见 [`crate::relocate`] 的实测表）。
    /// `None` = 不支持：对话页只给「在原项目新开会话」，不给一个点了注定续不上的按钮。
    fn resume_elsewhere(&self) -> Option<&'static crate::relocate::ResumeElsewhere> {
        None
    }

    /// 该 agent TUI 的屏幕状态规则（见 [`crate::screen`]）。空 = 不做屏幕检测，
    /// 宿主连终端仿真都不会为它建（reader 热路径零开销）。
    ///
    /// 规则是**数据**：加 agent 只在自己的插件里声明一张表，不必碰宿主的检测引擎——
    /// 与 `canonical_event` 同一条纪律（守住「加 agent 只动 `plugins/`」）。
    ///
    /// 照 Orca 改为数据文件（[`crate::rules`]）：默认读 `rules/<id>.json` 与在线更新/用户覆盖的规则集，
    /// 插件不再在 Rust 里声明。改规则就改 JSON，每条写清 `why`。
    fn screen_rules(&self) -> &'static [crate::screen::ScreenRule] {
        crate::rules::for_agent(self.id().as_str()).screen
    }

    /// CLI 经 OSC 7501 自报 working、屏幕却说明**主回合已经停了**时用的规则（只认 Idle）。
    /// 有的 CLI 把「只剩后台任务在跑」也报成 working（claude 2.1.332：后台子代理、后台
    /// shell），而 Meowo 的主回合口径（对话窗发送、排队、运行条）要的是主回合本身；后台
    /// 忙另有 busy_subagents 链路。空 = 自报 working 一律照收。只在有自报时求值，不影响
    /// 没有自报时的 [`Self::screen_rules`]。
    fn reported_working_idle_rules(&self) -> &'static [crate::screen::ScreenRule] {
        crate::rules::for_agent(self.id().as_str()).reported_working_idle
    }

    /// 当前会话在工作目录之外的产物根（手机桥展示其中的截图）。None = 该 agent 没有
    /// 已取证的会话产物目录；实现必须按会话 id 收口，不能返回整个数据目录。
    fn session_artifact_root(&self, _session_id: &str) -> Option<std::path::PathBuf> {
        None
    }

    /// 会话遥测（Stop 正文/模型、上下文占用、transcript、重命名回写）。None = 全部降级。
    fn telemetry(&self) -> Option<&'static dyn TelemetryCap> {
        None
    }

    /// 会话运行形态（哪些会话由 agent 自己的后台守护进程托管）。None = 该 agent 没有后台会话
    /// 这回事，宿主把所有会话一视同仁。
    fn runtime(&self) -> Option<&'static dyn crate::caps::RuntimeCap> {
        None
    }

    /// 账号与用量。None = 该 agent 无账号概念，卡片不显示登录态与用量。
    fn account(&self) -> Option<&'static dyn crate::account::AccountCap> {
        None
    }

    /// API Key 登录。None = 该 agent 不支持（或不需要——它的交互式登录足够）。
    /// 声明它的 agent，前端在未登录时额外给出「填 API Key」入口，登出时顺带清除 key。
    fn api_key_login(&self) -> Option<&'static dyn crate::account::ApiKeyLoginCap> {
        None
    }

    /// 接线副作用（写前改写 / 落盘后处理）。None = 纯 hooks 合并即可（kimi）。
    fn wiring(&self) -> Option<&'static dyn crate::wiring::WiringCap> {
        None
    }

    /// AskUserQuestion 是否纳入 RuntimeRequest；broker 是否仍持有请求另由实时状态决定。
    fn broker_question(&self) -> Option<&'static crate::caps::BrokerQuestionCap> {
        None
    }

    /// 普通审批是否纳入 RuntimeRequest；只读 hook 不属于这项能力。
    fn broker_approval(&self) -> Option<&'static crate::caps::BrokerApprovalCap> {
        None
    }

    /// 该 agent 怎么才能被套上代理（支不支持 SOCKS、写哪些环境变量、能否写进自己的配置文件）。
    /// None = 无从配置代理。差异见 [`crate::proxy`]。
    fn proxy(&self) -> Option<&'static crate::proxy::ProxySpec> {
        None
    }

    /// API 中转。None = 不支持，宿主和前端都不得提供中转入口。
    fn relay(&self) -> Option<&'static dyn crate::relay::RelayCap> {
        None
    }

    /// meowo 能否显示该 agent 的**上下文占用**（贴纸上那个百分比液柱）。
    ///
    /// 默认 `true`：claude（statusLine）、codex/kimi（会话日志的 token_count）都拿得到。
    /// 返回 `false` 的 agent 前端会显式标注「上下文占用：不支持」，而不是留一片空白让用户以为是
    /// bug——是官方不给数据 / 我们没在插件里实现，两种都如实告知。opencode 见其插件的说明。
    fn provides_context(&self) -> bool {
        true
    }

    /// 幂等接线：把 meowo-reporter 的 hooks 挂到该 agent 的配置里。全程 best-effort，绝不 panic。
    /// 返回 `None` = 成功/已是目标状态；`Some(reason)` = 无法接线（供「修复连接」回传前端）。
    ///
    /// 数据目录不存在＝该 agent 没装过：绝不凭空创建它的配置目录。
    fn wire(&self, ctx: &crate::wiring::WiringContext) -> Option<crate::config::RepairReason> {
        let id = self.id();
        let Some(inst) = self.resolve() else {
            eprintln!("Meowo repair[{id}]: 解析不到安装实况，跳过");
            return Some(crate::config::RepairReason::NotDetected);
        };
        if !inst.is_configured() {
            eprintln!(
                "Meowo repair[{id}]: {} 不存在（未安装），跳过",
                inst.data_dir.display()
            );
            return Some(crate::config::RepairReason::NotDetected);
        }
        crate::wiring::wire_hooks(&inst, id.as_str(), self.wiring(), ctx)
    }

    /// 该 agent 是否已在本机配置过（数据目录存在）——接线前的门槛。
    fn is_configured(&self) -> bool {
        self.resolve().is_some_and(|i| i.is_configured())
    }

    // ═══ 以下由变体表派生，通常不必覆写 ═══

    /// 本机实况：逐变体 probe，命中即返回；都不中 → None（＝未安装）。
    fn detect(&self) -> Option<Installation> {
        let home = crate::home_dir()?;
        self.variants()
            .iter()
            .find_map(|v| v.probe(self.id(), &home))
    }

    /// 起进程前把 `cwd` 预写进**默认账号**实况的工作区信任名册（见
    /// [`Installation::pretrust_workspace`]）。未声明该机制的 agent 直接 no-op（false）。
    /// profile 账号走 [`installation_for_profile`](Self::installation_for_profile) 拿实况再调
    /// 同名方法——数据目录随账号走，不能按默认目录写。
    fn pretrust_workspace(&self, cwd: &str) -> bool {
        if let Some(inst) = self.detect() {
            return inst.pretrust_workspace(cwd);
        }
        // 没有数据目录可探的（基础档）：预设自己认主目录下的位置（cursor 的 `~/.cursor`）。
        let preset = crate::catalog::config(self.id()).and_then(|c| c.preflight_trust);
        let (Some(preset), Some(home)) = (preset, crate::home_dir()) else {
            return false;
        };
        preset.pretrust(None, &home, cwd).unwrap_or_else(|e| {
            eprintln!("Meowo trust[{}]: 预写工作区信任失败（{cwd}）: {e}", self.id().as_str());
            false
        })
    }

    /// 虚拟工作区（Meowo 建的中枢目录、worktree 层，以及用户挂进工作区的文件夹）起进程前预写信任。
    /// 与 [`pretrust_workspace`](Self::pretrust_workspace) 分开：那条是各家通用的「cwd 信任」机制，
    /// 这条只覆盖用户在 Meowo 里亲手建的工作区——有些 agent 对普通目录不预写、对这里要写
    /// （claude 对中枢目录和每个 --add-dir 都会问一次，默认选项是退出）。`inst` 是本次生效账号的实况，
    /// None = 默认账号。默认不做。
    fn pretrust_meowo_workspace(&self, _inst: Option<&Installation>, _dirs: &[String]) {}

    /// 未安装时的默认落点（首选变体的默认目录）。不保证目录存在。
    fn default_installation(&self) -> Option<Installation> {
        let home = crate::home_dir()?;
        let v = self.variants().first()?;
        let dir = v.data_dir.default_dir(&home)?;
        Some(v.installation_at(self.id(), dir, Some(&home)))
    }

    /// 探测到就用实况，否则退回默认落点。**路径解析的唯一入口**：读配置、找凭据、拼可执行都走它，
    /// 于是「kimi 的目录到底是哪个」只在此处回答一次。
    fn resolve(&self) -> Option<Installation> {
        self.detect().or_else(|| self.default_installation())
    }

    /// 裸启动一个全新会话的 argv。绝对路径优先——meowo-app 拉起的终端继承 app 启动那一刻的 PATH
    /// 快照，未必含刚装好的 agent（native installer 只改持久 PATH），裸名会让 wt/powershell 报
    /// 0x80070002。候选全不中时回退裸名交给 PATH 兜底。
    fn launch_argv(&self) -> Vec<String> {
        if let Some(head) = crate::command_override::launch_head(self.id().as_str()) {
            return vec![head];
        }
        if let Some(i) = self.resolve() {
            return i.launch_argv();
        }
        // 连默认落点都推不出（home 缺失）：回退首选变体声明的裸名。
        vec![self.launch_stem().to_string()]
    }

    /// 首选变体声明的裸可执行名（`claude` / `kimi` …），用户在自己终端里敲的那个。
    fn launch_stem(&self) -> &'static str {
        self.variants()
            .first()
            .map_or(self.id().as_str(), |v| v.launch.stem)
    }

    /// 恢复断开会话的完整 argv = 启动 argv + resume 子命令 + session_id。
    /// 该 agent 未声明 resume 子命令 → None。
    fn resume_argv(&self, session_id: &str) -> Option<Vec<String>> {
        let sub = self.resume_args();
        if sub.is_empty() {
            return None;
        }
        let mut argv = self.launch_argv();
        argv.extend(sub.iter().map(|s| s.to_string()));
        argv.push(session_id.to_string());
        Some(argv)
    }

    /// 该 agent 的可执行是否装在本机——**与 `launch_argv` 同源**，杜绝「检测说已安装、启动却找不到
    /// 文件」。
    ///
    /// 「在 PATH 上」也算已装：claude 的变体表把它写成了末位 `OnPath` 候选，kimi/codex 没有该候选
    /// （给它们加上会让「候选全不中即回退裸名」的单测随跑测机器的 PATH 漂移），故在此统一兜底一次。
    /// 两条路径都命中不了才算未装，此时 `launch_argv` 回退的裸名确实解析不出可执行。
    fn is_installed(&self) -> bool {
        // 自定义命令找不到时仍算「已装」：这家要留在已装列表里，用户才能在展开行看到报错、改回来。
        crate::command_override::get(self.id().as_str()).is_some()
            || self.resolve().is_some_and(|i| i.is_launchable())
            || self
                .variants()
                .first()
                .is_some_and(|v| crate::launch::exe_on_path(&v.launch.file_name()))
    }
}

static CLAUDE: crate::plugins::claude::Claude = crate::plugins::claude::Claude;
static KIMI: crate::plugins::kimi::Kimi = crate::plugins::kimi::Kimi;
static CODEX: crate::plugins::codex::Codex = crate::plugins::codex::Codex;
static ANTIGRAVITY: crate::plugins::antigravity::Antigravity = crate::plugins::antigravity::Antigravity;
static OPENCODE: crate::plugins::opencode::Opencode = crate::plugins::opencode::Opencode;
static GROK: crate::plugins::grok::Grok = crate::plugins::grok::Grok;
static QWEN_CODE: crate::plugins::qwen_code::QwenCode = crate::plugins::qwen_code::QwenCode;

/// 深度档：有完整插件的几家。加深度插件写 `plugins/<new>/` 再在此补一行。
static DEEP: &[&dyn AgentPlugin] = &[&CLAUDE, &KIMI, &CODEX, &ANTIGRAVITY, &OPENCODE, &GROK, &QWEN_CODE];

/// 全部 agent：深度档在前，其后是启动声明表里的基础档（[`crate::catalog::BASIC`]）。
static ALL: std::sync::LazyLock<Vec<&'static dyn AgentPlugin>> = std::sync::LazyLock::new(|| {
    DEEP.iter()
        .copied()
        .chain(crate::catalog::BASIC.iter().map(|p| *p as &dyn AgentPlugin))
        .collect()
});

pub fn all() -> &'static [&'static dyn AgentPlugin] {
    ALL.as_slice()
}

/// 只含深度档（有完整插件的几家）。对话页能力、审批样本这类「每家都得声明」的守卫只对它们成立：
/// 基础档按定义不声明这些。
pub fn deep() -> &'static [&'static dyn AgentPlugin] {
    DEEP
}

/// 历史默认 agent。DB 里 `sessions.provider` 为 NULL/空的老会话即它，与 `meowo_store::DEFAULT_PROVIDER`
/// 及建表 SQL 的 `DEFAULT 'claude'` 同值（配对断言见 `meowo_reporter::agent` 的测试——那里同时依赖两个 crate）。
pub const DEFAULT_ID: AgentId = crate::id::CLAUDE;

/// 按身份串取插件（`"claude"` / `"kimi"` / `"codex"`，与 DB / 前端 provider key 同值）。
///
/// 与 [`resolve`] 的分工：**前端/设置来的精确 id 用本函数**——未知即应失败，不该有默认；
/// **任何可能来自 DB 的 provider 值一律走 [`resolve`]**。store 的读取路径虽已把 NULL/空串
/// 回退成默认 provider（`session_header` / `session_provider` / `get_live_sessions` 三处，
/// 有测试钉住），但新增读取路径未必记得补这层——`resolve` 在其上再兜一层，语义也更诚实：
/// 「空 = 老会话没写过 provider 列」是 resolve 的知识，不该指望每个调用点自己知道。
pub fn by_id(id: &str) -> Option<&'static dyn AgentPlugin> {
    ALL.iter().copied().find(|p| p.id().as_str() == id)
}

/// DB 列 / 命令行 `--provider` 的字符串 → 已注册插件。**身份解析的唯一入口。**
///
/// - `None` / 空串 → 默认插件（老会话没写过 provider 列）。
/// - 已注册的 id → 该插件。
/// - **未知 id → `None`**，绝不降级成默认。
///
/// 最后一条是刻意的：旧的 `ProviderKey::from_str` 把未知串静默解析成 `Claude`，于是一个由更新版
/// meowo 写入、本版本尚不认识的 provider，其会话会被当成 claude 来 resume / 读 transcript / 查用量
/// ——全都指向错误的 CLI。宁可让调用方拿到 `None` 后降级为「不提供 agent 专属能力」，也不冒名顶替。
pub fn resolve(provider: Option<&str>) -> Option<&'static dyn AgentPlugin> {
    match provider.map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => by_id(id),
        None => by_id(DEFAULT_ID.as_str()),
    }
}

/// 便捷：按身份取该 agent 在本机的实况（路径 / hooks 规格 / 凭据 / 启动 argv）。
pub fn installation(id: AgentId) -> Option<Installation> {
    by_id(id.as_str())?.resolve()
}

/// 进程名 → 小写 basename（可含路径）。精确比对的公共前置，杜绝子串误匹配。
fn basename_lower(name: &str) -> String {
    name.rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .to_ascii_lowercase()
}

/// 进程名（可含路径、大小写不敏感）是否属于**任一**已知 agent 本体——取 basename 精确比对。
///
/// 供 meowo-app 的判活/清理使用（它问的是「这个 pid 还是个 agent 吗」）。
///
/// **上溯抓 PID 不要用它**，用 [`AgentPlugin::owns_process`]：已移除的 gemini 插件收过 `node`，
/// 那时这里对 `node.exe` 恒为真，拿它上溯会让任意 agent 撞上无关的 node 祖先。原委见 `owns_process` 的文档。
pub fn is_agent_process(name: &str) -> bool {
    let base = basename_lower(name);
    // 只认会记 pid 的 agent（经 hook 上报：深度档与 Claude 兼容家族）。基础档的会话行不记 pid
    // （见 meowo-app `pty.rs` 的 `adopt_hookless`），不参与按 pid 判活；而它们的进程名多是 `pi`、`cn`、
    // `amp` 这类泛名，放进来只会让被同名无关进程复用的 pid 把已结束的会话判成在跑（redteam-1 D10）。
    ALL.iter()
        .filter(|p| p.reports_via_hooks())
        .any(|p| p.process_names().contains(&base.as_str()))
}

/// 新建 / 恢复时由选择 map 拼启动参数：静态声明表（[`crate::resolve_launch_args`]）之外，
/// 再按插件声明补上**动态**的两类——清单里的模型（`model_launch_flag`）与运行时才知道的模式选项
/// （opencode 自定义 agent）。二者的值都只认传入的清单（防注入）。
///
/// `resuming`：恢复已有会话时，只有切模型机制是「带参重启」的 agent 才回放模型参数——
/// codex 带 `-m` 恢复会弹新模型推荐框（选 1 改写用户默认模型）、多跑一次压缩、丢掉补设的权限
/// （research-codex-opencode §3 exp3/exp4）；opencode `--session` 会用最后一条消息的模型盖掉 `-m`。
pub fn resolve_session_args(
    plugin: &dyn AgentPlugin,
    selections: &std::collections::HashMap<String, String>,
    catalog: &[ModelCatalogEntry],
    dynamic: &[crate::DynamicModeChoice],
    resuming: bool,
) -> Vec<String> {
    let options = plugin.launch_options();
    let mut out = crate::resolve_launch_args(options, selections);
    let static_model = options.iter().any(|option| option.id == "model");
    // 静态模型栏（claude）恢复时一直回放 --model（声明表就是这么做的）；CLI 现列、声明表里没有的
    // 型号（claude-opus-4-8）走下面这条，恢复时也要回放，否则恢复后掉回默认模型。
    let replay_model = static_model
        || !resuming
        || matches!(plugin.model_switch(), Some(crate::ModelSwitch::RestartResume { .. }));
    if let (true, Some(flag), Some(model)) = (
        replay_model,
        plugin.model_launch_flag(),
        selections.get("model"),
    ) {
        // 中转清单里的默认项就是 API 账号自己的模型，启动环境已经把它设成默认：不再传参数。
        // Kimi 只认环境变量模型的别名 `__kimi_env_model__`，带真名 `-m` 会报「没有配置这个模型」。
        let variant = plugin.relay().and_then(|cap| {
            let offered: Vec<_> = catalog.iter().filter(|m| m.relay).map(|m| m.id.as_str()).collect();
            cap.profile_variant(model, selections.get("effort").map(String::as_str), &offered)
        });
        let model = variant.unwrap_or(model);
        let account_default = variant.is_none() && catalog.iter().any(|entry| entry.relay && entry.is_default && entry.id == model);
        if !account_default && !declared_model(plugin, model) && crate::model_id_allowed(model, catalog) {
            out.push(flag.to_string());
            out.push(model.to_owned());
        }
    }
    if let Some((option_id, _, flag)) = plugin.dynamic_mode_choices() {
        if let Some(picked) = selections.get(option_id) {
            let declared = options
                .iter()
                .find(|option| option.id == option_id)
                .is_some_and(|option| option.choices.iter().any(|c| c.id == picked));
            let known = dynamic
                .iter()
                .any(|choice| choice.option == option_id && &choice.id == picked);
            // 静态档已由声明表处理；动态档要在 CLI 现列的清单里，且形态是普通名字。
            if !declared
                && known
                && picked
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                && !picked.starts_with('-')
            {
                out.push(flag.to_string());
                out.push(picked.clone());
            }
        }
    }
    out
}

/// 选的模型是不是插件静态模型栏里声明过的档（那些档的参数由声明表给，不再查清单）。
pub fn declared_model(plugin: &dyn AgentPlugin, model: &str) -> bool {
    plugin
        .launch_options()
        .iter()
        .find(|option| option.id == "model")
        .is_some_and(|option| option.choices.iter().any(|choice| choice.id == model))
}

/// 从基础档升上来、只接了对话界面（ACP）的深度档。终端那一侧（屏幕状态规则、斜杠命令表、代理、审批屏幕
/// 识别）仍和基础档时一样不声明：没有取证。「每家深度档都得声明 X」的守卫对它们改为钉死「不声明」，
/// 新加一家时仍要么声明、要么显式列进这里。只给守卫测试用（含宿主 crate 的测试），产品代码不该按它分支。
pub const CHAT_ONLY_DEEP: &[&str] = &["grok", "qwen-code"];

#[cfg(test)]
mod tests {
    /// 压缩时机：只在用户定了值、这家声明了通道时才出参数；claude 走环境变量、codex 走 `-c`。
    #[test]
    fn compaction_knobs_only_emit_declared_channels() {
        let prefs = CompactionPrefs { idle_min: Some(100_000), auto_at: Some(200_000) };
        let claude = by_id("claude").unwrap().compaction_knobs();
        assert_eq!(
            claude.env(prefs),
            vec![
                ("CLAUDE_CODE_IDLE_COMPACT_MIN_TOKENS".to_string(), "100000".to_string()),
                ("CLAUDE_CODE_AUTO_COMPACT_WINDOW".to_string(), "200000".to_string()),
            ]
        );
        assert!(claude.args(prefs).is_empty());
        let codex = by_id("codex").unwrap().compaction_knobs();
        assert!(codex.env(prefs).is_empty());
        assert_eq!(codex.args(prefs), vec!["-c".to_string(), "model_auto_compact_token_limit=200000".to_string()]);
        assert!(codex.args(CompactionPrefs::default()).is_empty());
        let kimi = by_id("kimi").unwrap().compaction_knobs();
        assert!(!kimi.supports_idle() && !kimi.supports_auto());
    }

    use super::*;

    #[test]
    fn relay_review_gateway_resume_uses_offered_variant() {
        let agy = by_id("antigravity").unwrap();
        let mut catalog: Vec<_> = ["gemini-4-neon-high", "gemini-4-neon-low"].into_iter().map(|id| {
            let mut entry = ModelCatalogEntry::new(id, id);
            entry.relay = true;
            entry
        }).collect();
        let picked = std::collections::HashMap::from([
            ("model".into(), "gemini-4-neon".into()), ("effort".into(), "low".into())
        ]);
        let args = resolve_session_args(agy, &picked, &catalog, &[], true);
        assert!(args.windows(2).any(|w| w == ["--model", "gemini-4-neon-low"]));
        catalog.pop();
        let args = resolve_session_args(agy, &picked, &catalog, &[], true);
        assert!(!args.iter().any(|arg| arg == "--model"));
    }

    /// API 账号自己的模型（中转清单里的默认项）由启动环境设成默认：切回它不传 `-m`（Kimi 不认真名），
    /// 换到中转的其他模型照常传。
    #[test]
    fn account_default_model_needs_no_model_flag() {
        let kimi = by_id("kimi").unwrap();
        let entry = |id: &str, is_default: bool| {
            let mut e = ModelCatalogEntry::new(id.to_string(), id.to_string());
            e.relay = true;
            e.is_default = is_default;
            e
        };
        let catalog = vec![entry("m1", true), entry("m2", false)];
        let pick = |model: &str| std::collections::HashMap::from([("model".to_string(), model.to_string())]);
        assert!(!resolve_session_args(kimi, &pick("m1"), &catalog, &[], true).contains(&"m1".to_string()));
        let other = resolve_session_args(kimi, &pick("m2"), &catalog, &[], true);
        assert!(other.windows(2).any(|w| w == ["-m".to_string(), "m2".to_string()]), "{other:?}");
    }

    /// 计划栏与权限栏共用一个参数（Claude `--permission-mode`、Antigravity `--mode`）：选了计划时只传计划，
    /// 没选计划时照旧传权限档（2026-12-01 计划模式从权限里拆出来）。
    #[test]
    fn plan_column_overrides_permission_flag() {
        let claude = by_id("claude").unwrap();
        let pick = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect::<std::collections::HashMap<_, _>>()
        };
        let args = resolve_session_args(claude, &pick(&[("permission", "acceptEdits"), ("work", "plan")]), &[], &[], false);
        assert_eq!(args.iter().filter(|a| *a == "--permission-mode").count(), 1);
        assert!(args.windows(2).any(|w| w[0] == "--permission-mode" && w[1] == "plan"));
        let args = resolve_session_args(claude, &pick(&[("permission", "acceptEdits")]), &[], &[], false);
        assert!(args.windows(2).any(|w| w[0] == "--permission-mode" && w[1] == "acceptEdits"));
        let agy = by_id("antigravity").unwrap();
        let args = resolve_session_args(agy, &pick(&[("approval", "accept-edits"), ("work", "plan")]), &[], &[], false);
        assert_eq!(args, vec!["--mode".to_string(), "plan".to_string()]);
    }

    #[test]
    fn by_id_matches_declared_id() {
        for id in ["claude", "kimi", "codex", "antigravity", "opencode", "grok", "qwen-code"] {
            assert_eq!(by_id(id).map(|p| p.id().as_str()), Some(id));
        }
        assert!(by_id("nope").is_none());
    }

    /// 注册表与前端/DB 的 provider key 集合必须逐一对应——漏注册会让该 agent 的所有链路静默退化。
    #[test]
    fn registry_covers_every_provider_key() {
        let mut ids: Vec<&str> = deep().iter().map(|p| p.id().as_str()).collect();
        ids.sort_unstable();
        assert_eq!(ids, vec!["antigravity", "claude", "codex", "grok", "kimi", "opencode", "qwen-code"]);
        // 全表 = 深度档 + 声明表里的每一行基础档，一个不漏、不重复。
        let mut expected: Vec<&str> = ids.clone();
        expected.extend(crate::catalog::BASIC.iter().map(|p| p.config.id.as_str()));
        expected.sort_unstable();
        let mut got: Vec<&str> = all().iter().map(|p| p.id().as_str()).collect();
        got.sort_unstable();
        assert_eq!(got, expected);
    }

    /// 未知 provider 串**绝不**降级成默认插件——旧 `ProviderKey::from_str` 正是这么把未知 agent
    /// 的会话冒名成 claude 的。None/空串则走默认（老会话没写过 provider 列）。
    #[test]
    fn resolve_maps_unknown_to_none_and_empty_to_default() {
        assert_eq!(resolve(Some("kimi")).map(|p| p.id().as_str()), Some("kimi"));
        assert_eq!(resolve(None).map(|p| p.id().as_str()), Some("claude"));
        assert_eq!(resolve(Some("")).map(|p| p.id().as_str()), Some("claude"));
        assert_eq!(resolve(Some("  ")).map(|p| p.id().as_str()), Some("claude"));
        // 退役的 agent（gemini，2026-11 换成 antigravity）同样是未知串：库里的旧会话不能被冒名。
        assert!(resolve(Some("gemini")).is_none());
        assert!(resolve(Some("nonsense")).is_none());
        assert!(resolve(Some("not-an-agent")).is_none());
    }

    #[test]
    fn default_id_is_registered() {
        assert!(by_id(DEFAULT_ID.as_str()).is_some());
    }

    /// 覆盖面按深度档全表算（不是挑几家断言），新加一家不声明也会在这里被问到。
    #[test]
    fn relay_is_an_explicit_plugin_capability_and_kimi_legacy_is_rejected() {
        let with: Vec<&str> = deep()
            .iter()
            .filter(|p| p.relay().is_some())
            .map(|p| p.id().as_str())
            .collect();
        // antigravity 走模型网关变量（AGY_LLM_GATEWAY_*，取证见 plugins/antigravity/relay.rs）。
        assert_eq!(
            with,
            ["claude", "kimi", "codex", "antigravity", "opencode", "grok"],
            "中转覆盖面变了——新加的那家取证记录写进插件注释了吗？"
        );
        let kimi = by_id("kimi").unwrap().relay().unwrap();
        assert!(kimi.supports_variant("modern"));
        assert!(!kimi.supports_variant("legacy"));
    }

    #[test]
    fn every_plugin_declares_at_least_one_variant() {
        for p in all() {
            assert!(!p.variants().is_empty(), "{} 无变体", p.id());
        }
    }

    /// 进程名白名单是判活/上溯的依据，任一 agent 漏声明会让它的会话被当成死进程 reap。
    #[test]
    fn every_plugin_declares_process_names() {
        for p in all() {
            assert!(!p.process_names().is_empty(), "{} 无进程名", p.id());
            assert!(
                p.process_names()
                    .iter()
                    .all(|n| n == &n.to_ascii_lowercase()),
                "{} 的进程名须为小写（is_agent_process 按小写 basename 精确比对）",
                p.id()
            );
        }
    }

    #[test]
    fn is_agent_process_exact_basename_not_substring() {
        // 精确命中（含路径、大小写）。
        assert!(is_agent_process("claude.exe"));
        assert!(is_agent_process("kimi.exe"));
        assert!(is_agent_process("codex.exe"));
        assert!(is_agent_process("opencode.exe"));
        assert!(is_agent_process("C:/x/Kimi.EXE"));
        assert!(is_agent_process("/usr/bin/claude"));
        // 子串不应误匹配（这正是修复点）。
        assert!(!is_agent_process("kimi-desktop"));
        assert!(!is_agent_process("kimichat.exe"));
        assert!(!is_agent_process("claude-helper.exe"));
        assert!(!is_agent_process("opencode-helper.exe"));
        assert!(!is_agent_process(""));
        // 基础档不记 pid、不参与判活，泛名不进白名单（redteam-1 D10）；家族成员记 pid，要在。
        for generic in ["pi.exe", "cn.exe", "amp.exe", "goose.exe", "grok.exe", "aider.exe"] {
            assert!(!is_agent_process(generic), "{generic}");
        }
        assert!(is_agent_process("qwen.exe"));
    }

    /// `node` **不算** agent 进程。gemini（纯 JS，会话本体是 node）在时曾不得不收它，判活因此变宽、
    /// 上溯时还和 opencode 抢过同一个 node 祖先；gemini 换成原生的 agy 之后不再有人收 node。
    #[test]
    fn node_is_not_an_agent_process() {
        assert!(!is_agent_process("node"));
        assert!(!is_agent_process("node.exe"));
        assert!(!is_agent_process("C:/Program Files/nodejs/node.exe"));
        assert!(is_agent_process("agy.exe"));
        assert!(is_agent_process(r"C:\Users\u\AppData\Local\agy\bin\agy.exe"));
        assert!(!is_agent_process("agy-helper.exe"));
    }

    /// 上溯抓 PID 只认**自己**的进程名——这是 `owns_process` 与全局 `is_agent_process` 的分野：
    /// 若 reporter 拿全局判定去上溯，某个 agent 的 hook 会在父链上认领别家的进程（已移除的 gemini 插件收 node 时
    /// 与 opencode 互抹过）。
    #[test]
    fn owns_process_is_per_agent_not_global() {
        let antigravity = by_id("antigravity").unwrap();
        let claude = by_id("claude").unwrap();
        let opencode = by_id("opencode").unwrap();
        assert!(antigravity.owns_process("agy.exe"));
        assert!(antigravity.owns_process("/home/u/.local/bin/agy"));
        assert!(!antigravity.owns_process("node.exe"));
        assert!(!antigravity.owns_process("claude.exe"));
        assert!(claude.owns_process("claude.exe"));
        assert!(opencode.owns_process("/usr/local/bin/opencode"));
        assert!(!claude.owns_process("opencode.exe"));
        assert!(!opencode.owns_process("agy.exe"));
        // 仍是精确 basename 比对，不做子串匹配。
        assert!(!antigravity.owns_process("agy-helper"));
    }

    /// 「复制恢复命令」的前缀用裸可执行名：用户在自己终端里敲的是 `claude`，不是安装路径。
    /// 前端测试夹具（src/test/agents.ts 的 resume_command）与此同源。
    #[test]
    fn resume_command_prefix_uses_bare_stem() {
        let cases = [
            (crate::id::CLAUDE, "claude"),
            (crate::id::KIMI, "kimi"),
            (crate::id::CODEX, "codex"),
            (crate::id::ANTIGRAVITY, "agy"),
            (crate::id::OPENCODE, "opencode"),
        ];
        for (id, stem) in cases {
            assert_eq!(by_id(id.as_str()).unwrap().launch_stem(), stem, "{id}");
        }
    }

    /// resume argv = 启动 argv + 该 agent 声明的 resume 子命令 + session_id。
    /// 写错子命令会让「恢复会话」拉起一个报 unknown command 的终端。
    #[test]
    fn resume_argv_appends_declared_subcommand_and_session_id() {
        // launch_argv 读真实的 USERPROFILE；别的测试会临时改它。见 `crate::env_guard`。
        let _env = crate::env_guard();
        let cases = [
            (crate::id::CLAUDE, vec!["--resume"]),
            (crate::id::KIMI, vec!["-r"]),
            (crate::id::CODEX, vec!["resume"]),
            (crate::id::ANTIGRAVITY, vec!["--conversation"]),
            // `--continue` 只会续「最近一个」，恢复不了点开的那个——必须是接 id 的 `--session`。
            (crate::id::OPENCODE, vec!["--session"]),
        ];
        for (id, sub) in cases {
            let p = by_id(id.as_str()).unwrap();
            let argv = p.resume_argv("ID").expect("三家均声明了 resume 子命令");
            let n = argv.len();
            assert_eq!(argv[n - 1], "ID", "{id} 的末位应是 session_id");
            assert_eq!(
                &argv[n - 1 - sub.len()..n - 1],
                sub.as_slice(),
                "{id} 的 resume 子命令不符"
            );
            // 前缀即启动 argv：同源，杜绝「能启动却恢复不了」。
            assert_eq!(&argv[..n - 1 - sub.len()], p.launch_argv().as_slice());
        }
    }

    /// 启动 argv 非空，且首元素（绝对路径或回退裸名）指向该 agent 自己。
    /// 真机抓的审批样本（`tests/probe_approval.rs`，前端 `views/chat/approvalFrames.test.ts` 也读）：
    /// - 样例里的 `patterns` 与各插件声明逐字一致，前端回放用的才是生产规则而不是手抄的一份；
    /// - 屏幕通道的每一帧，声明的那条规则在真机屏幕上确实命中（规则是 JS 正则，`im` 标志；
    ///   这里按同样的标志用 Rust 编译，用到的语法两边通用）。
    ///
    /// 规则改了之后更新样例：`MEOWO_DUMP_ATTENTION_PATTERNS=<文件> cargo test -p meowo-agent --lib
    /// approval_frames`，把写出来的 JSON 填进样例的 `patterns`。
    #[test]
    fn approval_frames_carry_declared_patterns_and_match_real_screens() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../src/test/fixtures/approval-frames.json"
        ))
        .unwrap();
        let declared: serde_json::Map<String, serde_json::Value> = deep()
            .iter()
            .map(|plugin| {
                (
                    plugin.id().as_str().to_string(),
                    serde_json::to_value(plugin.attention_patterns()).unwrap(),
                )
            })
            .collect();
        let declared = serde_json::Value::Object(declared);
        if let Ok(path) = std::env::var("MEOWO_DUMP_ATTENTION_PATTERNS") {
            std::fs::write(path, serde_json::to_string_pretty(&declared).unwrap()).unwrap();
        }
        assert_eq!(
            fixture["patterns"], declared,
            "approval-frames.json 的 patterns 与插件声明不一致，按本测试的注释更新"
        );
        let mut screen_frames = 0;
        for (agent, frame) in fixture["frames"].as_object().unwrap() {
            let plugin = by_id(agent).unwrap_or_else(|| panic!("样例里的 {agent} 不是已注册的 agent"));
            let channel = frame["channel"].as_str().unwrap();
            // 通道与插件声明对得上：hook 说了算的家走 broker，其余走屏幕。
            assert_eq!(
                channel == "broker",
                plugin.permission_hook_decides(),
                "{agent} 的样本通道与 permission_hook_decides 不符"
            );
            let Some(rule) = frame["rule"].as_str() else {
                // 没有屏幕规则命中：只能是终端不画权限框的 broker 家。
                assert!(
                    channel == "broker" && !plugin.permission_prompt_races_hook(),
                    "{agent} 的屏幕样本没有命中任何规则"
                );
                continue;
            };
            let screen: Vec<&str> = frame["screen"]
                .as_array()
                .unwrap()
                .iter()
                .map(|line| line.as_str().unwrap())
                .collect();
            let screen = screen.join("
");
            let pattern = plugin
                .attention_patterns()
                .iter()
                .find(|pattern| pattern.id == rule)
                .unwrap_or_else(|| panic!("{agent} 没有规则 {rule}"));
            assert_eq!(pattern.kind, crate::chat_ui::AttentionKind::Approval);
            assert!(
                pattern.patterns.iter().any(|source| {
                    regex::Regex::new(&format!("(?im){source}"))
                        .unwrap()
                        .is_match(&screen)
                }),
                "{agent} {} 的真机屏幕没有被 {rule} 认出来",
                frame["version"]
            );
            screen_frames += 1;
        }
        assert!(screen_frames >= 3, "至少要有 claude、kimi、opencode 三家的屏幕样本");
    }

    /// 切换确认框的共享样例（前端 chat/switchConfirm.test.ts 也读）：样例里的规格与插件声明逐字
    /// 一致；按同一套判据（最后一个标题行之后，带焦点的确认项里含所选目标）过每一帧，结论与样例
    /// 写的一致。真机帧来自 tests/probe_claude_model.rs。
    #[test]
    fn switch_confirm_frames_agree_with_declared_spec() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../src/test/fixtures/switch-confirm.json"
        ))
        .unwrap();
        for plugin in all() {
            let declared = plugin
                .switch_confirm()
                .map(|spec| serde_json::to_value(spec).unwrap())
                .unwrap_or(serde_json::Value::Null);
            let listed = fixture["spec"]
                .get(plugin.id().as_str())
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            assert_eq!(listed, declared, "{} 的 switch_confirm 与样例不一致", plugin.id());
        }
        let squash = |text: &str| -> String {
            text.to_lowercase()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect()
        };
        let mut real = 0;
        for frame in fixture["frames"].as_array().unwrap() {
            let name = frame["name"].as_str().unwrap();
            let spec = by_id(frame["provider"].as_str().unwrap())
                .unwrap()
                .switch_confirm()
                .unwrap();
            let title = regex::Regex::new(&format!("(?i){}", spec.title_pattern)).unwrap();
            let accept = regex::Regex::new(&format!("(?i){}", spec.accept_pattern)).unwrap();
            let auto = regex::Regex::new(&format!("(?i){}", spec.auto_pattern)).unwrap();
            let manual = spec
                .manual_pattern
                .map(|pattern| regex::Regex::new(&format!("(?i){pattern}")).unwrap());
            let lines: Vec<&str> = frame["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|line| line.as_str().unwrap())
                .collect();
            let target = squash(frame["target"].as_str().unwrap());
            let input = lines
                .iter()
                .rposition(|line| title.is_match(line))
                .and_then(|at| {
                    let body = &lines[at + 1..];
                    let accept_at = body.iter().position(|line| accept.is_match(line))?;
                    // 标题与确认项之间：要有可代按的理由行，不能有 hook 要求确认的那一行。
                    let between = &body[..accept_at];
                    if !between.iter().any(|line| auto.is_match(line))
                        || manual.as_ref().is_some_and(|m| between.iter().any(|line| m.is_match(line)))
                    {
                        return None;
                    }
                    accept.captures(body[accept_at]).map(|caps| squash(&caps[1]))
                })
                .filter(|shown| shown.contains(&target))
                .map(|_| spec.accept_input);
            assert_eq!(input, frame["expect"].as_str(), "{name}");
            if frame["source"].as_str().unwrap().starts_with("probe") {
                real += 1;
            }
        }
        assert!(real >= 1, "至少要有一帧真机抓的确认框");
    }

    #[test]
    fn launch_argv_is_nonempty_and_points_at_the_agent() {
        let _env = crate::env_guard();
        for p in all() {
            let argv = p.launch_argv();
            assert!(!argv.is_empty(), "{} 启动 argv 为空", p.id());
            // codex 的 npm 形态是 ["node", "<...>/codex.js"]，故查「某个元素含可执行名」而非首元素；
            // 可执行名不一定等于 id（antigravity 的可执行是 agy）。
            assert!(
                argv.iter()
                    .any(|a| a.to_ascii_lowercase().contains(p.launch_stem())),
                "{} 的启动 argv 未指向自己：{argv:?}",
                p.id()
            );
        }
    }

    /// 已安装 ⇒ 启动 argv 的首元素真能启动。「能启动」不等于「是绝对路径」：`OnPath` 命中或
    /// PATH 兜底时 argv 是裸名（刻意不固化 shim 路径），那它就必须真的在 PATH 上。
    #[test]
    fn installed_implies_launch_argv_is_runnable() {
        let _env = crate::env_guard();
        for p in all() {
            if !p.is_installed() {
                continue; // 本机没装（CI 上常见）
            }
            let argv = p.launch_argv();
            let head = &argv[0];
            // 裸名（无路径分隔）：基础档的命令名不等于 id（qwen-code → qwen），按形状判断。
            if std::path::Path::new(head).components().count() == 1 {
                assert!(
                    crate::launch::command_on_path(head),
                    "{} 回退裸名时应在 PATH 上",
                    p.id()
                );
            } else {
                assert!(
                    std::path::Path::new(head).is_file(),
                    "{} 启动 argv 指向的文件应存在：{head}",
                    p.id()
                );
            }
        }
    }

    /// 代理能力表钉死调研结论。这些值一旦写错，后果是**静默连不上**：给 claude 配了 socks，
    /// 它既不报错也不走代理，用户完全无从排查。故在此逐条固定。
    #[test]
    fn proxy_spec_pins_researched_capabilities() {
        let spec = |id: &str| {
            *by_id(id)
                .unwrap()
                .proxy()
                .unwrap_or_else(|| panic!("{id} 应声明代理能力"))
        };

        // 只有 claude 能写进自己的配置文件（settings.json 的 env 块）——这决定了「用户自己在终端
        // 敲命令也走代理」只对 claude 成立，是整个功能的覆盖面所在。
        assert!(
            spec("claude").config_env,
            "claude 的 settings.json env 块可写代理"
        );
        assert!(
            !spec("codex").config_env,
            "codex 无此配置键（issue #6060 未合）"
        );
        assert!(!spec("kimi").config_env, "kimi 的 config.toml 无 proxy 键");

        // SOCKS：claude 官方明确不支持；codex 未编译 reqwest 的 socks feature；kimi 支持。
        assert!(!spec("claude").socks);
        assert!(!spec("codex").socks);
        assert!(spec("kimi").socks);

        // 全表钉死：深度档每一家都得在这张表里有一行（新加一家没补行就失败），
        // antigravity（Go 标准库从 HTTPS_PROXY 读 socks5）与 opencode（socks 未接到主请求）也在内。
        let matrix = [
            ("claude", true, false),
            ("kimi", false, true),
            ("codex", false, false),
            ("antigravity", false, true),
            ("opencode", false, false),
        ];
        assert_eq!(
            deep()
                .iter()
                .map(|p| p.id().as_str())
                .filter(|id| !super::CHAT_ONLY_DEEP.contains(id))
                .collect::<Vec<_>>(),
            matrix.iter().map(|(id, ..)| *id).collect::<Vec<_>>(),
            "代理能力表要覆盖深度档全部 agent"
        );
        // 只接了对话界面的两家没有代理取证，不声明（设置页不给它们代理开关）。
        for id in super::CHAT_ONLY_DEEP {
            assert!(by_id(id).unwrap().proxy().is_none(), "{id}");
        }
        for (id, config_env, socks) in matrix {
            assert_eq!((spec(id).config_env, spec(id).socks), (config_env, socks), "{id}");
        }

        // 不支持 socks 的两家：给它们一个 socks 串必须当场拒绝，且一个键都不写。
        for id in ["claude", "codex"] {
            assert!(
                spec(id).accepts("socks5://127.0.0.1:1080").is_err(),
                "{id} 应拒绝 socks"
            );
            assert!(
                spec(id).env_for("socks5://127.0.0.1:1080").is_empty(),
                "{id} 不该写任何 socks 键"
            );
            assert!(spec(id).accepts("http://127.0.0.1:7890").is_ok());
        }
        // kimi 的 socks 走 ALL_PROXY（写进 HTTPS_PROXY 未必被识别）。
        assert_eq!(
            spec("kimi").env_for("socks5://127.0.0.1:1080"),
            vec![("ALL_PROXY", "socks5://127.0.0.1:1080".to_string())]
        );
    }

    /// 对话页能力表钉死调研结论。斜杠命令由各 CLI 的 TUI 自己执行，写错的后果是补全出一条
    /// 发进去报 unknown command 的命令；模型预设写错的后果更隐蔽——`/model <id>` 对交互式
    /// 菜单型的 CLI 发出去**什么也不发生**。故逐条固定。
    #[test]
    fn chat_ui_caps_pin_researched_capabilities() {
        // 五家都声明了命令表：/help 人人都有；每条都以 "/" 开头且不含空格（补全项是整命令，
        // 参数由用户自己接）。基础档不声明命令表（按定义），只查深度档。
        for p in deep() {
            let cmds = p.slash_commands();
            // 只接了对话界面的两家：对话里的命令来自 ACP 的 available_commands，终端补全表没取证，不声明。
            if super::CHAT_ONLY_DEEP.contains(&p.id().as_str()) {
                assert!(cmds.is_empty(), "{}", p.id());
                continue;
            }
            assert!(!cmds.is_empty(), "{} 应声明斜杠命令表", p.id());
            assert!(cmds.contains(&"/help"), "{} 缺 /help", p.id());
            for c in cmds {
                assert!(
                    c.starts_with('/') && !c.contains(' '),
                    "{} 的命令 {c:?} 不合形",
                    p.id()
                );
            }
        }

        // 思考档在会话里怎么切：Claude / Kimi 打 `/effort`，Codex 随模型经会话服务下发
        // （tms_probe_codex 实测 reasoning.effort 生效）；Antigravity 的 effort 编码在模型 id 里
        // （每档一个 id，随切模型走），OpenCode 的模型变体只能在它自己的对话框里选、上游没有可调的接口，
        // 两家不出入口。
        use crate::EffortSwitchKind;
        for (id, want) in [
            ("claude", Some(EffortSwitchKind::Command)),
            ("kimi", Some(EffortSwitchKind::Command)),
            ("codex", Some(EffortSwitchKind::ServerSettings)),
            ("antigravity", None),
            ("opencode", None),
        ] {
            assert_eq!(by_id(id).unwrap().effort_switch(), want, "{id}");
        }

        // 对话页的切换会不会顺带改用户 CLI 的默认配置（走查输入 C1）：Claude `/model X` 的确认行
        // 原文「saved as your default for new sessions」；Kimi `/effort` 走 persistModelSelection
        // 改写 config.toml。其余通路（会话服务、带参重启、TUI 对话框）特意选了不改配置的路线。
        for id in ["claude", "codex", "kimi", "antigravity", "opencode"] {
            let p = by_id(id).unwrap();
            assert_eq!(p.model_select_saves_default(), id == "claude", "{id}");
            assert_eq!(p.effort_saves_default(), id == "kimi", "{id}");
        }
        // 侧问命令进补全：只有声明了侧问能力的 Claude 有 /btw。
        for id in ["claude", "codex", "kimi", "antigravity", "opencode"] {
            let ui = by_id(id)
                .unwrap()
                .chat_ui(&crate::chat_ui::ChatUiContext::default());
            assert_eq!(
                ui.slash_commands.iter().any(|c| c.name == "/btw"),
                id == "claude",
                "{id}"
            );
        }

        // 只有 claude 的 `/model` 接受内联参数——其余四家是交互式菜单，声明预设＝给出一个
        // 点了没反应的菜单。
        let presets = by_id("claude").unwrap().model_presets();
        assert!(!presets.is_empty());
        assert!(presets.iter().any(|m| m.id == "sonnet"));
        for id in ["codex", "kimi", "antigravity", "opencode"] {
            assert!(
                by_id(id).unwrap().model_presets().is_empty(),
                "{id} 的 /model 是交互式菜单，不该声明预设"
            );
        }

        // @提及注入:只有实测过的 claude(提交时原生附加)、kimi(@ 是它自己的
        // 文本级一等语法,模型自行读取)与 codex/opencode(@绝对路径 实测可读)声明,且版本
        // 探测不到时必须兜底 false(宁可多一段指令文本,不可发出对方不认的语法)。antigravity 没有取证,
        // 不声明。
        assert!(!by_id("antigravity").unwrap().attachment_mention(Some("1.5.18")));
        for id in ["claude", "codex", "kimi", "opencode"] {
            assert!(by_id(id).unwrap().attachment_mention(Some("1.0.0")), "{id}");
            assert!(
                !by_id(id).unwrap().attachment_mention(None),
                "{id} 版本未知须兜底"
            );
        }
        // Ctrl-V 原生图片粘贴:只有实测确认 TUI 会读系统剪贴板的 claude/kimi/codex/opencode
        // 声明,占位符正则非空。claude 版本未知时兜底 None;kimi 相反——探测不到就不声明会让前端
        // 静默退回文本通道、把注入指令原文整段打进 TUI(实拍),能力已真机实测,故版本未知
        // 也照声明(理由见 plugins/kimi/mod.rs 的 clipboard_image_paste)。
        for id in ["claude", "kimi", "codex", "opencode"] {
            let marker = by_id(id).unwrap().clipboard_image_paste(Some("1.0.0"));
            assert!(marker.is_some_and(|m| !m.is_empty()), "{id}");
        }
        assert!(
            by_id("claude")
                .unwrap()
                .clipboard_image_paste(None)
                .is_none(),
            "claude 版本未知须兜底"
        );
        assert!(
            by_id("kimi").unwrap().clipboard_image_paste(None).is_some(),
            "kimi 版本未知仍声明(探测失败不等于能力缺失)"
        );
        // antigravity 的贴图没有取证,不声明。
        assert!(by_id("antigravity")
            .unwrap()
            .clipboard_image_paste(Some("1.0.0"))
            .is_none());
        // 换行注入:claude 与 codex 是 ESC+CR(Alt+Enter)。codex 原来也是裸 LF,0.167.2 真机上
        // 裸 LF 已不换行(两段字连成一行),Alt+Enter 在 0.162.1 与 0.167.2 都成立,见插件注释。
        // 其余三家是 ctrl+j(裸 LF,不带会被拆成 Esc 的前缀)。
        for id in ["claude", "codex"] {
            assert_eq!(by_id(id).unwrap().newline_input(), Some("\x1b\r"), "{id}");
        }
        for id in ["antigravity", "kimi", "opencode"] {
            assert_eq!(by_id(id).unwrap().newline_input(), Some("\n"), "{id}");
        }

        // TUI 权限框与 PermissionRequest hook 并行竞速:仅 claude 经官方文档+实测取证。
        // codex 的 hook 同为阻塞式,但 TUI 行为未取证——错声明 true 的代价是横幅不挂、
        // 用户对着空终端等满 300s,故保守 false。
        assert!(by_id("claude").unwrap().permission_prompt_races_hook());
        for id in ["codex", "kimi", "antigravity", "opencode"] {
            assert!(
                !by_id(id).unwrap().permission_prompt_races_hook(),
                "{id} 的 TUI 权限框并行行为未经取证,不该声明"
            );
        }

        assert_eq!(
            by_id("claude").unwrap().mode_controls()[0].dimension,
            "permission"
        );
        assert_eq!(
            by_id("codex").unwrap().mode_controls()[0].dimension,
            "collaboration"
        );
        assert_eq!(
            by_id("antigravity").unwrap().mode_controls()[0].dimension,
            "approval"
        );
        // opencode 的 Tab 轮换 primary agent;回显标记带 ` · ` 分隔,防止单词撞正文。
        let opencode_mode = &by_id("opencode").unwrap().mode_controls()[0];
        assert_eq!(
            (opencode_mode.dimension, opencode_mode.cycle_input),
            ("agent", Some("\t"))
        );
        assert!(opencode_mode
            .screen_markers
            .iter()
            .all(|m| m.marker.ends_with(" · ")));

        // claude 的 cycle 是盲切且空闲期 transcript 不写模式记录，屏幕回显标记是唯一的
        // 即时反馈通道：六个文档承诺的模式都要在表里，value 与 transcript 的
        // permissionMode 取值一致，marker 全小写（前端按小写子串匹配屏幕）。
        let echo = by_id("claude").unwrap().mode_controls()[0].screen_markers;
        assert_eq!(
            echo.iter().map(|m| m.value).collect::<Vec<_>>(),
            vec![
                "bypassPermissions",
                "acceptEdits",
                "plan",
                "auto",
                "dontAsk",
                "default"
            ]
        );
        assert!(echo.iter().all(|m| m.marker == m.marker.to_lowercase()));

        // 交互式命令路由：声明的每一条必须真在内置表里（否则前端对着不存在的命令空转），
        // 交互式 `/model` 型 CLI 的 model_menu_command 要在总装时自动并入。
        let ctx = crate::ChatUiContext::default();
        let claude_ui = by_id("claude").unwrap().chat_ui(&ctx);
        assert_eq!(
            claude_ui.menu_slash_commands,
            vec!["/config", "/mcp", "/memory", "/model", "/resume"]
        );
        for command in &claude_ui.menu_slash_commands {
            assert!(
                claude_ui.slash_commands.iter().any(|c| c.name == *command),
                "{command} 不在 claude 的命令表里"
            );
        }
        assert!(by_id("kimi")
            .unwrap()
            .chat_ui(&ctx)
            .menu_slash_commands
            .contains(&"/model"));
        // opencode 的切模型命令是 /models(复数):此前声明成 /model,发出去是 unknown
        // command,模型按钮的 20 秒识别窗白等——菜单命令必须与命令表事实一致。
        let opencode_menu = by_id("opencode").unwrap().chat_ui(&ctx).menu_slash_commands;
        assert!(opencode_menu.contains(&"/models") && !opencode_menu.contains(&"/model"));

        // 选择器锚点是插件声明的识别文法:claude 有真机取证的两个锚点项;其余 provider
        // 未取证必须为空——空锚点 = 纯编号菜单不卡片化,宁可软拦也不误把正文变按钮。
        let claude_anchors = by_id("claude").unwrap().selector_anchors();
        use crate::chat_ui::SelectorAnchorKind;
        assert_eq!(
            claude_anchors
                .iter()
                .map(|anchor| (anchor.marker, anchor.kind))
                .collect::<Vec<_>>(),
            vec![
                ("type something", SelectorAnchorKind::Input),
                ("chat about this", SelectorAnchorKind::Chat)
            ]
        );
        for id in ["codex", "kimi", "opencode"] {
            assert!(by_id(id).unwrap().selector_anchors().is_empty());
        }
        // antigravity 的提问表单末项是要现场打字的写入项（run2/16_ask_form 的 `3. Write-in...`）。
        assert_eq!(
            by_id("antigravity").unwrap().selector_anchors().iter().map(|a| (a.marker, a.kind)).collect::<Vec<_>>(),
            vec![("write-in", SelectorAnchorKind::Input)]
        );

        // 中断键:五家都用 Esc。确证——claude(官方文档)/codex(状态行实测)/
        // kimi(用户真机确认)/opencode(probe_tui_script 实测)/antigravity(research-screen.md §3)。
        // opencode 首按只提示 "esc again to interrupt",须连按两下;其余一下即停。
        for id in ["claude", "codex", "kimi", "antigravity", "opencode"] {
            assert_eq!(by_id(id).unwrap().interrupt_input(), Some("\x1b"));
            let presses = if id == "opencode" { 2 } else { 1 };
            assert_eq!(by_id(id).unwrap().interrupt_presses(), presses, "{id}");
        }
        // 审批框的规则 id 沿用 `<agent>:command-approval`，但卡片形态只看 kind 与 details。
        // antigravity 的审批面板是「问句 + `> 1. Yes…` 编号选项」，与 claude 的确认框同一种文法；
        // opencode 是横排选项文法。
        for (id, details) in [
            ("antigravity", crate::chat_ui::AttentionDetails::ProceedBox),
            ("opencode", crate::chat_ui::AttentionDetails::OptionRow),
        ] {
            let pattern = by_id(id).unwrap().attention_patterns()[0];
            assert_eq!(pattern.id, format!("{id}:command-approval"));
            assert!(pattern.last, "{id} 审批框会残留在缓冲上方,必须取最后一次");
            assert_eq!(pattern.details, details);
            assert_eq!(pattern.kind, crate::chat_ui::AttentionKind::Approval);
        }
        // 每条规则都声明了种类：四家的审批框是 approval，提问表单是 question，
        // 计划批准是 plan，额度耗尽与长会话确认是 choice（不是审批，也不是启动步骤）。
        let kind_of = |agent: &str, rule: &str| {
            by_id(agent)
                .unwrap()
                .attention_patterns()
                .iter()
                .find(|pattern| pattern.id == rule)
                .unwrap_or_else(|| panic!("{agent} 缺规则 {rule}"))
                .kind
        };
        use crate::chat_ui::AttentionKind as Kind;
        assert_eq!(kind_of("claude", "claude:command-approval"), Kind::Approval);
        assert_eq!(kind_of("claude", "claude:plan-approval"), Kind::Plan);
        assert_eq!(
            kind_of("claude", "claude:long-session-resume"),
            Kind::Choice
        );
        assert_eq!(kind_of("kimi", "kimi:command-approval"), Kind::Approval);
        assert_eq!(kind_of("kimi", "kimi:question"), Kind::Question);
        assert_eq!(kind_of("antigravity", "antigravity:command-approval"), Kind::Approval);
        assert_eq!(kind_of("antigravity", "antigravity:question"), Kind::Question);
        assert_eq!(kind_of("antigravity", "antigravity:trust"), Kind::Choice);
        // opencode 选 Allow always 后的确认页：单列一条规则，指明它确认的是权限框。
        let confirm = by_id("opencode").unwrap().attention_patterns()[1];
        assert_eq!(confirm.id, "opencode:always-allow-confirm");
        assert_eq!(confirm.confirms, Some("opencode:command-approval"));
        assert_eq!(confirm.kind, Kind::Choice);
        assert_eq!(confirm.details, crate::chat_ui::AttentionDetails::OptionRow);
        // antigravity 的提问表单（`Question 1/1:`，run2/16_ask_form）走提问卡，不是审批卡；没有可复用的
        // 表单文法，详情整段展示。
        let question = by_id("antigravity").unwrap().attention_patterns()[1];
        assert_eq!(question.id, "antigravity:question");
        assert!(question.last);
        assert_eq!(question.details, crate::chat_ui::AttentionDetails::None);
        // 运行中排队:opencode 的 Enter 即排队(QUEUED 标记)。
        assert_eq!(by_id("opencode").unwrap().queue_input(), Some("\r"));
        // antigravity 运行中输入框仍可用，回车即排队（research-screen.md §2）。
        assert_eq!(by_id("antigravity").unwrap().queue_input(), Some("\r"));

        // 草稿暂存键只有 claude 经真机取证(issue #72);别家没有这种键，用各自取证过的清空键。
        assert_eq!(
            by_id("claude")
                .unwrap()
                .composer(None)
                .and_then(|c| c.stash)
                .map(|s| s.input),
            Some("\x13")
        );
        for (id, version) in [("codex", "0.167.2"), ("opencode", "1.19.5")] {
            let composer = by_id(id).unwrap().composer(Some(version)).unwrap();
            assert!(composer.stash.is_none());
            assert!(!composer.clear_inputs.is_empty(), "{id} 要有取证过的清空键");
        }
        // antigravity：草稿能否原样读回没有取证（fidelity 为 None，任何草稿都按读不全处理），清空键
        // 不会被用到，不声明；有草稿时对话页不替用户清，给出由人选择的出路。
        let agy = by_id("antigravity").unwrap().composer(Some("1.5.18")).unwrap();
        assert!(agy.stash.is_none() && agy.clear_inputs.is_empty() && agy.fidelity.is_none());

        // 目录信任不是 Claude 私有概念：Codex 使用 directory 版本，Antigravity 是 project 版本
        // （由自己的提示规则认）；Kimi/OpenCode 即便当前没有，也继承精确的通用标题以兼容后续版本。
        for id in ["claude", "codex", "kimi", "antigravity", "opencode"] {
            let markers = by_id(id).unwrap().startup_attention_markers();
            assert!(markers.iter().any(|marker| marker.contains("folder")));
            assert!(markers.iter().any(|marker| marker.contains("directory")));
        }

        // 命令表如实反映各家差异（这正是硬编码 fallback 撒过谎的地方）。
        let has = |id: &str, c: &str| by_id(id).unwrap().slash_commands().contains(&c);
        assert!(has("antigravity", "/context") && !has("antigravity", "/stats"));
        assert!(has("opencode", "/models") && !has("opencode", "/model"));
        assert!(has("codex", "/model") && has("kimi", "/model"));
        assert!(
            !has("claude", "/code-review"),
            "Claude skills 必须来自会话的 skill_listing，不能再写死进基础表"
        );

        // 自定义命令的发现规格：调研过的四家各按自己的目录/格式声明；kimi 未验证有此机制，
        // 如实不声明——瞎猜一个目录的后果是永远扫不出东西还装作支持。
        let spec = |id: &str| by_id(id).unwrap().custom_commands();
        assert!(spec("kimi").is_none());
        // agy 没有单独的自定义命令文件：技能自动变成同名斜杠命令（skills.md），技能另有扩展页一栏。
        assert!(spec("antigravity").is_none());
        for (id, ext, project) in [
            ("claude", "md", true),
            ("codex", "md", false),
            ("opencode", "md", true),
        ] {
            let s = spec(id).unwrap_or_else(|| panic!("{id} 应声明自定义命令规格"));
            assert_eq!(s.ext, ext, "{id} 的命令文件格式");
            assert_eq!(s.project_dir.is_some(), project, "{id} 的项目级目录声明");
            assert!(s.user_dir.is_some(), "{id} 应有用户级目录");
        }
    }

    /// 启动选项表钉死调研结论 + 结构不变量。写错 flag 的后果是新会话直接启动失败或
    /// **静默不生效**（CLI 把未知 flag 当参数吞掉），故逐条固定。
    #[test]
    fn launch_options_pin_researched_flags_and_invariants() {
        // 结构不变量：default 指向存在的 choice，且 default 项不传任何 flag——
        // 「默认」的诚实含义是「行为由 CLI 自己决定」。choice id 不重复。
        for p in all() {
            for opt in p.launch_options() {
                let def = opt
                    .choices
                    .iter()
                    .find(|c| c.id == opt.default)
                    .unwrap_or_else(|| panic!("{}::{} 的 default 不在 choices 里", p.id(), opt.id));
                // 例外：带统一说法的默认档是一个明确的模式（Antigravity `--mode auto`），不是「交给
                // CLI 配置」——不传参数时 CLI 会用配置里的默认档，与界面说法相反（做空审查 M1）。
                assert!(
                    def.args.is_empty() || def.traits.is_some(),
                    "{}::{} 的默认项不该传 flag",
                    p.id(),
                    opt.id
                );
                let mut ids: Vec<_> = opt.choices.iter().map(|c| c.id).collect();
                ids.sort_unstable();
                ids.dedup();
                assert_eq!(
                    ids.len(),
                    opt.choices.len(),
                    "{}::{} choice id 重复",
                    p.id(),
                    opt.id
                );
            }
        }

        // 矩阵：claude 有模型 + 权限两栏；codex/antigravity 各一栏审批；kimi 有权限 + 计划两栏
        // （`--auto` / `--yolo` / `--plan`，见 `kimi --help`），但**没有 model**——它的模型
        // 别名来自用户 config.toml，不是产品固定值。opencode 仍未调研到稳定 flag。
        let opts = |id: &str| by_id(id).unwrap().launch_options();
        assert_eq!(
            opts("claude").iter().map(|o| o.id).collect::<Vec<_>>(),
            vec!["model", "permission", "work"]
        );
        // codex 按 0.167.2 `/permissions` 四档 + 只在会话里切的协作模式；opencode 是 `--agent`
        // （research-codex-opencode §9）。
        assert_eq!(
            opts("codex").iter().map(|o| o.id).collect::<Vec<_>>(),
            vec!["approval", "collaboration"]
        );
        assert_eq!(
            opts("antigravity").iter().map(|o| o.id).collect::<Vec<_>>(),
            vec!["approval", "work"]
        );
        assert_eq!(
            opts("opencode").iter().map(|o| o.id).collect::<Vec<_>>(),
            vec!["agent"]
        );
        // kimi 的表随变体而定（旧 Python kimi-cli 的 flag 不同），本机未装 modern 时为空。
        let kimi = opts("kimi");
        if !kimi.is_empty() {
            assert_eq!(
                kimi.iter().map(|o| o.id).collect::<Vec<_>>(),
                vec!["permission", "work"]
            );
            assert!(kimi.iter().all(|o| o.choices.iter().all(|c| c
                .args
                .iter()
                .all(|arg| matches!(*arg, "--auto" | "--yolo" | "--plan")))));
        }

        // flag 字面量抽查（与 `--help` 实测对齐）。
        let arg_of = |id: &str, opt: &str, choice: &str| {
            opts(id)
                .iter()
                .find(|o| o.id == opt)
                .and_then(|o| o.choices.iter().find(|c| c.id == choice))
                .map(|c| c.args.to_vec())
                .unwrap()
        };
        assert_eq!(
            arg_of("claude", "model", "opusplan"),
            vec!["--model", "opusplan"]
        );
        assert_eq!(
            arg_of("claude", "work", "plan"),
            vec!["--permission-mode", "plan"]
        );
        assert_eq!(
            arg_of("codex", "approval", "yolo"),
            vec!["--sandbox", "danger-full-access", "--ask-for-approval", "never"]
        );
        assert_eq!(
            arg_of("codex", "approval", "approveForMe"),
            vec!["--sandbox", "workspace-write", "--ask-for-approval", "on-request", "-c", "approvals_reviewer=auto_review"]
        );
        // agy 的 `--mode` 只收 accept-edits / auto / plan（`agy --help`）。
        assert_eq!(arg_of("antigravity", "approval", "auto"), vec!["--mode", "auto"]);
        assert_eq!(arg_of("antigravity", "approval", "accept-edits"), vec!["--mode", "accept-edits"]);
        assert_eq!(arg_of("antigravity", "work", "plan"), vec!["--mode", "plan"]);
        assert_eq!(arg_of("opencode", "agent", "plan"), vec!["--agent", "plan"]);
    }

    /// 统一说法的不变量：会话里经服务切换的档必须带服务端片段（且是合法 JSON 对象）；
    /// 有说明键的档说明键按 provider 起名；Kimi 的 yolo 不是「都不问」（research-kimi-gemini §5）。
    #[test]
    fn mode_traits_and_switch_declarations_are_consistent() {
        for p in all() {
            for opt in p.launch_options() {
                for choice in opt.choices {
                    if opt.switch == crate::ModeSwitch::Server && choice.traits.is_some() {
                        let patch = choice.server.unwrap_or_else(|| {
                            panic!("{}::{}::{} 缺服务端片段", p.id(), opt.id, choice.id)
                        });
                        let value: serde_json::Value = serde_json::from_str(patch).unwrap();
                        assert!(value.is_object());
                    }
                    if let Some(desc) = choice.desc {
                        assert!(
                            desc.starts_with(&format!("{}.{}.", p.id(), opt.id)),
                            "{desc}"
                        );
                    }
                }
            }
        }
        let traits = |id: &str, opt: &str, choice: &str| {
            by_id(id)
                .unwrap()
                .launch_options()
                .iter()
                .find(|o| o.id == opt)
                .and_then(|o| o.choices.iter().find(|c| c.id == choice))
                .and_then(|c| c.traits)
        };
        if let Some(kimi_yolo) = traits("kimi", "permission", "yolo") {
            assert_eq!(kimi_yolo.commands, crate::Ask::Risky, "Kimi yolo 危险仍问");
            assert_eq!(traits("kimi", "permission", "auto").unwrap().commands, crate::Ask::Never);
        }
        assert_eq!(traits("antigravity", "approval", "auto").unwrap().commands, crate::Ask::Risky);
        assert!(traits("antigravity", "work", "plan").unwrap().plan_only);
        assert!(traits("claude", "work", "plan").unwrap().plan_only);
    }

    /// claude 有静态模型栏：声明过的档照声明表出一次 --model；CLI 清单里才有的型号（Opus 4.8）
    /// 按清单补 --model，恢复时也回放（静态栏一直回放，不能因为换成了清单里的型号就掉回默认）。
    #[test]
    fn claude_listed_models_beyond_static_choices() {
        let claude = by_id("claude").unwrap();
        let catalog = vec![
            ModelCatalogEntry::new("opus", "Opus 5.5"),
            ModelCatalogEntry::new("claude-opus-4-8", "Opus 4.8"),
        ];
        let pick = |model: &str| {
            let mut sel = std::collections::HashMap::new();
            sel.insert("model".to_string(), model.to_string());
            sel
        };
        for resuming in [false, true] {
            assert_eq!(
                resolve_session_args(claude, &pick("claude-opus-4-8"), &catalog, &[], resuming),
                vec!["--model", "claude-opus-4-8"]
            );
            assert_eq!(resolve_session_args(claude, &pick("opus"), &catalog, &[], resuming), vec!["--model", "opus"]);
        }
        // 清单里没有的不进参数（按默认模型启动；新建时 check_model_selection 会先报错）。
        assert!(resolve_session_args(claude, &pick("claude-opus-9"), &catalog, &[], false).is_empty());
        assert!(declared_model(claude, "opusplan"));
        assert!(!declared_model(claude, "claude-opus-4-8"));
    }

    /// 动态模型参数只认清单里的 id；恢复时只有「带参重启」机制的 agent 回放模型参数。
    #[test]
    fn session_args_whitelist_models_and_skip_model_on_server_resume() {
        let catalog = vec![ModelCatalogEntry::new("gemini-4-neon-high", "Gemini 4 Neon (High)")];
        let mut sel = std::collections::HashMap::new();
        sel.insert("model".to_string(), "gemini-4-neon-high".to_string());
        sel.insert("work".to_string(), "plan".to_string());
        let antigravity = by_id("antigravity").unwrap();
        assert_eq!(
            resolve_session_args(antigravity, &sel, &catalog, &[], true),
            vec!["--mode", "plan", "--model", "gemini-4-neon-high"]
        );
        sel.insert("model".to_string(), "gemini-4-neon-high; calc".to_string());
        assert_eq!(
            resolve_session_args(antigravity, &sel, &catalog, &[], false),
            vec!["--mode", "plan"]
        );
        let codex = by_id("codex").unwrap();
        let codex_catalog = vec![ModelCatalogEntry::new("gpt-5.5", "GPT-5.5")];
        let mut codex_sel = std::collections::HashMap::new();
        codex_sel.insert("model".to_string(), "gpt-5.5".to_string());
        assert_eq!(
            resolve_session_args(codex, &codex_sel, &codex_catalog, &[], false),
            vec!["-m", "gpt-5.5"]
        );
        assert!(resolve_session_args(codex, &codex_sel, &codex_catalog, &[], true).is_empty());
        let opencode = by_id("opencode").unwrap();
        let dynamic = vec![crate::DynamicModeChoice {
            option: "agent".into(),
            id: "reviewer".into(),
            label: "reviewer".into(),
        }];
        let mut oc_sel = std::collections::HashMap::new();
        oc_sel.insert("agent".to_string(), "reviewer".to_string());
        assert_eq!(
            resolve_session_args(opencode, &oc_sel, &[], &dynamic, false),
            vec!["--agent", "reviewer"]
        );
        oc_sel.insert("agent".to_string(), "hacker".to_string());
        assert!(resolve_session_args(opencode, &oc_sel, &[], &dynamic, false).is_empty());
    }

    /// 能力槽的降级语义：不声明 telemetry 的 agent，调用方拿到 None 而不是一个空实现。
    /// 标题：claude 读 ai-title/custom-title（不受 Meowo 改名锁限制）；kimi/codex/opencode
    /// 读它们自己起的标题，属于「生成的」，用户在 Meowo 改过名就不覆盖（2026-11 用户定）。
    #[test]
    fn telemetry_slot_reflects_declared_capabilities() {
        // 深度档五家都声明了遥测：缺一家＝对话页、标题、上下文占用整块降级。
        for p in deep() {
            assert!(p.telemetry().is_some(), "{} 应声明遥测", p.id());
        }
        let claude = by_id("claude").unwrap().telemetry().expect("claude 有遥测");
        assert!(claude.transcript().is_some());
        assert!(claude.resolves_transcript_title());
        assert!(!claude.transcript_title_generated());

        for id in ["kimi", "codex", "opencode"] {
            let t = by_id(id)
                .unwrap()
                .telemetry()
                .unwrap_or_else(|| panic!("{id} 有遥测"));
            assert!(t.transcript().is_some(), "{id} 提供结构化对话 transcript");
            assert!(t.resolves_transcript_title(), "{id} 读它自己起的标题");
            assert!(
                t.transcript_title_generated(),
                "{id} 的标题是生成的，受改名锁约束"
            );
        }

        // codex 不支持重命名回写（走 app-server JSON-RPC，成本高）→ 默认实现返回 false。
        assert!(!by_id("codex")
            .unwrap()
            .telemetry()
            .unwrap()
            .write_rename("s", None, "t"));
    }

    /// 只有 claude 有「agent 自己拉起后台会话」这回事（FleetView）。其余 agent 不声明
    /// runtime，宿主据此把它们的会话一视同仁，而不是去猜一个空索引的含义。
    #[test]
    fn runtime_slot_is_declared_only_where_background_sessions_exist() {
        assert!(by_id("claude").unwrap().runtime().is_some());
        for id in ["kimi", "codex", "antigravity", "opencode"] {
            assert!(by_id(id).unwrap().runtime().is_none(), "{id} 没有后台会话");
        }
    }

    #[test]
    fn broker_question_slot_is_explicit() {
        // 都有提问通道：Claude 走 hook，Kimi、Antigravity、OpenCode、Grok、Qwen Code 走 ACP 提问卡，
        // Codex 走 app-server。漏声明时对话里的提问卡能看不能答（「这个请求不能在这里回答」）。
        for id in ["claude", "kimi", "codex", "antigravity", "opencode", "grok", "qwen-code"] {
            assert!(by_id(id).unwrap().broker_question().is_some(), "{id}");
        }
    }

    #[test]
    fn broker_approval_slot_excludes_observation_only_hooks() {
        for id in ["claude", "codex"] {
            assert!(by_id(id).unwrap().broker_approval().is_some(), "{id}");
        }
        for id in ["kimi", "antigravity", "opencode"] {
            assert!(by_id(id).unwrap().broker_approval().is_none(), "{id}");
        }
    }
}

/// 按会话调压缩时机的启动开关。只放「这一次启动有效、不写用户配置文件」的通道。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CompactionKnobs {
    /// 闲置压缩的上下文门槛（token 数）走的环境变量：上下文到这么大、会话闲置到缓存快过期时，
    /// CLI 自己先压缩，回来时不用整段重写缓存。
    pub idle_min_env: Option<&'static str>,
    /// 自动压缩点（token 数）走的环境变量。
    pub auto_at_env: Option<&'static str>,
    /// 自动压缩点走的 `-c key=value` 配置键。
    pub auto_at_config_key: Option<&'static str>,
}

/// 用户在 Meowo 里定的压缩时机（token 数）。None = 跟随 CLI 自己的设置。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CompactionPrefs {
    pub idle_min: Option<u64>,
    pub auto_at: Option<u64>,
}

impl CompactionKnobs {
    /// 这次启动要加的环境变量。
    pub fn env(&self, prefs: CompactionPrefs) -> Vec<(String, String)> {
        let mut env = Vec::new();
        if let (Some(key), Some(n)) = (self.idle_min_env, prefs.idle_min) {
            env.push((key.to_string(), n.to_string()));
        }
        if let (Some(key), Some(n)) = (self.auto_at_env, prefs.auto_at) {
            env.push((key.to_string(), n.to_string()));
        }
        env
    }

    /// 这次启动要加的命令行参数。
    pub fn args(&self, prefs: CompactionPrefs) -> Vec<String> {
        match (self.auto_at_config_key, prefs.auto_at) {
            (Some(key), Some(n)) => vec!["-c".to_string(), format!("{key}={n}")],
            _ => Vec::new(),
        }
    }

    pub fn supports_idle(&self) -> bool {
        self.idle_min_env.is_some()
    }

    pub fn supports_auto(&self) -> bool {
        self.auto_at_env.is_some() || self.auto_at_config_key.is_some()
    }
}

