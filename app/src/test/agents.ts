import type { ShareTopic } from "../generated/contracts/ShareTopic";
import approvalFrames from "./fixtures/approval-frames.json";
import composerFrames from "./fixtures/composer-frames.json";
import switchConfirm from "./fixtures/switch-confirm.json";
import type { AgentDescriptor, ChatUi, LaunchChoice, LaunchOption, SlashCommand } from "../api";

/** 与 plugins/claude 的 status_line_pattern 同一串（改一边必须同步另一边）。 */
export const CLAUDE_STATUS_LINE_PATTERN = String.raw`^\s*[✻✽✶✳✢·*✺✷✸✹]\s+([A-Z][A-Za-z'-]*(?: [A-Za-z'-]+){0,2}…)\s*(?:\((\d[^()]{0,160})\))?\s*$`;

/** 与 plugins/claude 的 retry_line_pattern 同一串（改一边必须同步另一边）。 */
export const CLAUDE_RETRY_LINE_PATTERN = String.raw`· (?:Retrying in|retrying, waiting up to|next try in) [^·]{1,60}· attempt (\d+)/(\d+)(?: · [^·]{0,40})?\s*$|Waiting for API response · will retry in ([^·]{1,20}?) · check your network\s*$`;

/** 测试里已知的五家产品名。真实值由后端 `list_agents()` 下发（须与注册表的 display_name 同值）。 */
const NAMES: Record<string, string> = {
  claude: "Claude Code",
  codex: "Codex",
  kimi: "Kimi Code",
  antigravity: "Antigravity CLI",
  opencode: "OpenCode",
};
/** 用量状态条上的名字（与各插件 usage_name 同值，照 Orca 叫服务名）。 */
const USAGE_NAMES: Record<string, string> = {
  claude: "Claude",
  codex: "Codex",
  kimi: "Kimi",
  antigravity: "Antigravity",
  opencode: "OpenCode Go",
};
const RELAYS: Record<string, AgentDescriptor["relay"]> = {
  claude: { protocols: [], auth_modes: [{ value: "bearer", label: "Bearer Token" }, { value: "api_key", label: "API Key (x-api-key)" }], default_protocol: "", default_auth: "bearer", suggestions: [{ protocol: "", models: ["claude-sonnet-5"] }], env_options: [] },
  codex: { protocols: [], auth_modes: [{ value: "bearer", label: "Bearer Token" }], default_protocol: "", default_auth: "bearer", suggestions: [{ protocol: "", models: ["gpt-5.4"] }], env_options: [] },
  kimi: { protocols: [{ value: "kimi", label: "Kimi" }, { value: "anthropic", label: "Anthropic Messages" }, { value: "openai", label: "OpenAI Chat Completions" }], auth_modes: [{ value: "bearer", label: "Bearer Token" }], default_protocol: "kimi", default_auth: "bearer", suggestions: [{ protocol: "kimi", models: ["kimi-for-coding"] }], env_options: [] },
  // antigravity：只有 API 账号（模型网关，plugins/antigravity/relay.rs），没有多个登录账号。
  antigravity: { protocols: [{ value: "openai", label: "OpenAI Chat Completions" }, { value: "genai", label: "Gemini" }], auth_modes: [{ value: "bearer", label: "Bearer Token" }], default_protocol: "openai", default_auth: "bearer", suggestions: [{ protocol: "genai", models: ["gemini-2.5-pro"] }], env_options: [] },
  // opencode：中转＝往它配置里注入自定义 provider（OpenAI 兼容 / Anthropic）。
  opencode: { protocols: [{ value: "openai", label: "OpenAI 兼容" }, { value: "anthropic", label: "Anthropic Messages" }], auth_modes: [{ value: "bearer", label: "Bearer Token" }], default_protocol: "openai", default_auth: "bearer", suggestions: [{ protocol: "openai", models: ["gpt-5.4"] }], env_options: [] },
};

/**
 * 能被套上代理的那些（＝插件声明了 ProxySpec）。当前**五家都有**（antigravity/opencode 也认标准代理
 * 环境变量，实测其二进制）。
 * 与后端 `AgentPlugin::proxy()` 的能力矩阵同源——那边加了代理能力，这里也要跟上。
 */
const SUPPORTS_PROXY = new Set(["claude", "codex", "kimi", "antigravity", "opencode"]);

/**
 * 代理能写进自己配置文件（＝不管由谁启动都生效）的那些。与后端 `ProxySpec.config_env`
 * 同源——**仅 claude**：codex/kimi/antigravity 只认进程环境变量，故只覆盖 Meowo 拉起的会话。
 */
const PROXY_COVERS_ALL_LAUNCHES = new Set(["claude"]);

/**
 * 支持 SOCKS 代理的那些。与后端 `ProxySpec.socks` 同源，逐个核对过插件声明：
 * claude 官方明确不支持、codex 未编译 reqwest 的 socks feature、opencode 亦为 false，
 * 只有 kimi 与 antigravity（Go 标准库从 HTTPS_PROXY 读 socks5 串）认 SOCKS。
 */
const PROXY_ACCEPTS_SOCKS = new Set(["kimi", "antigravity"]);

/**
 * 有账号概念的那些（＝插件声明了 account 能力槽）。**antigravity 没有**：凭据在系统钥匙串、
 * 没有 login/logout 子命令，插件不声明（plugins/antigravity/mod.rs）。
 *
 * 它仍然是个可选能力槽：为 false 的 agent 不显示登录态、也不给登录入口（它的 `login_argv()`
 * 会是 None，按钮点下去只会报「拉起登录失败」）。要测那条路径，在用例里手写一个
 * `supports_account: false` 的 descriptor——别改这里，这里必须与后端的真实矩阵同源。
 */
const SUPPORTS_ACCOUNT = new Set(["claude", "codex", "kimi", "opencode"]);

/**
 * 能用 API Key 登录的那些（＝插件声明了 ApiKeyLoginCap）。当前**没有**一家声明。
 * 与后端 `AgentPlugin::api_key_login()` 同源；要测这条路径，在用例里手写
 * `supports_api_key_login: true` 的 descriptor。
 */
const SUPPORTS_API_KEY_LOGIN = new Set<string>();

/**
 * 能有多个账号的那些（＝插件声明了 ProfileSpec）。**antigravity 不行**：它的数据目录没有可覆盖的
 * 环境变量，谎称支持会让两个「账号」静默共用同一份凭据。
 */
const SUPPORTS_PROFILES = new Set(["claude", "codex", "kimi", "opencode"]);

/**
 * meowo 能显示上下文占用的那些。**opencode 不行**：没声明 telemetry（token 在它自己库里）。
 * antigravity 每次模型调用都记了用量与窗口大小。与后端 `AgentPlugin::provides_context()` 同源。
 */
const SUPPORTS_CONTEXT = new Set(["claude", "codex", "kimi", "antigravity"]);

/**
 * 会话历史可导出交接（跨 provider 切换的**来源**门槛）的那些。与后端
 * `telemetry().transcript().supports_chat()` 同源——opencode 无结构化
 * transcript，只能当切换目标，不能当来源；antigravity 从 conversations/<id>.db 物化。
 */
const SUPPORTS_CHAT_EXPORT = new Set(["claude", "codex", "kimi", "antigravity"]);

/**
 * 与后端 `supports_cross_account_resume()` 同源。Antigravity 的中转和默认账号共用会话库。
 */
const MOVES_SESSIONS_ACROSS_ACCOUNTS = new Set(["claude", "codex", "kimi", "antigravity"]);

/** 与各插件 `ProfileSpec::topics` 同源：账号间和默认账号共用的东西。 */
const PROFILE_SHARES: Record<string, ShareTopic[]> = {
  claude: ["rules", "settings", "plugins", "skills", "commands", "mcp", "history"],
  codex: ["rules", "settings", "skills", "commands", "mcp"],
  kimi: ["skills", "mcp"],
  opencode: ["skills"],
};

/**
 * 对话页内置 `/` 补全候选。与后端 `AgentPlugin::slash_commands()` 同源——各家命令表是插件
 * 声明的事实（antigravity 是 `/usage` 不是 `/status`，opencode 是 `/models` 不是 `/model`）。
 */
const SLASH_COMMANDS: Record<string, string[]> = {
  // /btw：声明了侧问能力的命令由后端并进补全表（registry chat_ui）。
  claude: ["/btw", "/clear", "/compact", "/config", "/cost", "/help", "/init", "/mcp", "/memory", "/model", "/resume", "/review", "/status"],
  codex: ["/clear", "/compact", "/diff", "/help", "/model", "/new", "/review", "/status"],
  kimi: ["/clear", "/compact", "/help", "/model", "/status"],
  antigravity: ["/clear", "/compact", "/context", "/effort", "/help", "/model", "/resume", "/rewind", "/usage"],
  opencode: ["/compact", "/exit", "/help", "/init", "/models", "/new", "/undo"],
};

/**
 * 快速切模型预设。**只有 claude**：它的 `/model` 接受内联参数；其余四家是交互式菜单，
 * 声明了预设等于给出一个点了没反应的菜单。与后端 `AgentPlugin::model_presets()` 同源。
 */
const MODEL_PRESETS: Record<string, ChatUi["model_presets"]> = {
  claude: [
    { id: "fable", label: "Fable" },
    { id: "opus", label: "Opus" },
    { id: "sonnet", label: "Sonnet" },
    { id: "haiku", label: "Haiku" },
    { id: "opusplan", label: "Opus Plan" },
  ],
};

/**
 * 造一份 `agent_chat_ui()` 的返回：该 agent 的内置命令表 + 模型预设（无自定义命令）。
 * 要测自定义命令，在用例里 `custom` 传发现出来的条目。未知 provider 回 null——与后端同语义。
 */
/**
 * 整句可操作提示的识别规格：直接取共享样例 approval-frames.json 里的 `patterns`。那一份由 Rust 测试
 * （registry::tests::approval_frames_carry_declared_patterns_and_match_real_screens）逐字核对与各插件的
 * `attention_patterns()` 一致，不再手抄一遍：手抄的那份改了后端正则不会报错，前端测的就成了过期规则。
 */
const ATTENTION_PATTERNS = approvalFrames.patterns as unknown as Record<string, NonNullable<ChatUi["attention_patterns"]>>;

/**
 * 识别文法固件：带上该 provider 由插件声明的整句规则。
 *
 * 改造前测试可以只写 `{ provider: "kimi", selectorAnchors: [] }`，因为识别层按
 * `provider ===` 自带规则；现在规则由后端下发，**不传就等于该 agent 没声明规则**。
 * 用这个构造器而不是手写字面量，测试才与生产路径（chatUi 下发）走同一份数据。
 */
/** claude 插件 subagent_view() 的同值镜像(见 plugins/claude/mod.rs)。 */
export const SUBAGENT_VIEW: NonNullable<ChatUi["subagent_view"]> = {
  placeholder_prefix: "Message @",
  label_pattern: String.raw`^\s*─{3,}\s+(\S.*?)\s+─{1,3}\s*$`,
  panel_main_label: "main",
  panel_pointer: "❯",
  panel_viewed_marker: "●",
  down_input: "\u001b[B",
  up_input: "\u001b[A",
  open_input: "\r",
  leave_panel_input: "\u001b",
};

/** claude 插件 effort_control().reject_pattern 的同值镜像（2.1.322 取证，见 plugins/claude/mod.rs）。 */
export const CLAUDE_EFFORT_REJECT_PATTERN = String.raw`effort '[^']+' exceeds the cap(?:[^;]*; set to '(\w+)' instead)?|effort '[^']+' isn't|invalid argument: |(?:failed to|couldn't) set effort level: |not applied: claude_code_effort_level=|claude_code_effort_level=\S+ overrides this session|is session-scoped and won't reach the remote process`;
/** claude 插件 model_select_reply().reject_pattern 的同值镜像。 */
export const CLAUDE_MODEL_REJECT_PATTERN = String.raw`^\s*(?:⎿\s*)?(?:kept model as |model switch cancelled|model switch (?:to .+ was )?blocked by a premodelswitch hook|model switch failed: |couldn't switch model: |model '[^']+' is (?:restricted|not available|not currently available)|failed to validate model: |couldn't confirm model '|1m context is turned off|\S.* doesn['’]t have a 1m context window|'[^']+' isn['’]t available: the |(?:opus|sonnet) with 1m context is not available|\S.* isn['’]t available for your account yet)`;

export function grammar(
  provider: string,
  selectorAnchors: { marker: string; kind: "input" | "chat" }[] = [],
): { provider: string; selectorAnchors: typeof selectorAnchors; attentionPatterns: typeof ATTENTION_PATTERNS[string] } {
  return { provider, selectorAnchors, attentionPatterns: ATTENTION_PATTERNS[provider] ?? [] };
}

// 五家的输入框规格直接取共享样例里的那一份（Rust 测试逐字核对它与插件声明一致），不再手抄一遍。
// 版本是各家规格取证过的版本；未声明不表示终端可以直接写入。
const COMPOSER_VERSIONS: Record<string, string> = {
  "codex": "0.167.2",
  "kimi": "2.5.3",
  "antigravity": "1.5.18",
  "opencode": "1.19.3"
};
const COMPOSER_SPECS = composerFrames.specs as unknown as Record<string, NonNullable<ChatUi["composer"]>>;

export function chatUi(provider: string, custom: SlashCommand[] = []): ChatUi | null {
  const builtins = SLASH_COMMANDS[provider];
  if (!builtins) return null;
  const commands: SlashCommand[] = [
    ...builtins
      .filter((name) => !custom.some((c) => c.name === name))
      .map((name) => ({ name, description: null, source: "builtin" as const })),
    ...custom,
  ].sort((a, b) => a.name.localeCompare(b.name));
  return {
    slash_commands: commands,
    attention_patterns: ATTENTION_PATTERNS[provider] ?? [],
    model_presets: MODEL_PRESETS[provider] ?? [],
    model_select_command: provider === "claude" ? "/model" : null,
    // 与后端同源:五家插件都声明了 /compact。
    compact_command: "/compact",
    // 与后端同源:claude 插件 model_select_reply(2.1.322 包内模板取证)。
    model_select_reply: provider === "claude" ? { confirm_pattern: "set model to ", reject_pattern: CLAUDE_MODEL_REJECT_PATTERN } : null,
    // 对话中途切换的二次确认框：取共享样例里的规格（Rust 测试逐字核对与插件声明一致）。
    switch_confirm: (switchConfirm.spec as Record<string, NonNullable<ChatUi["switch_confirm"]>>)[provider] ?? null,
    queue_input: provider === "codex" ? "\t" : "\r",
    // 与后端插件声明同源：claude 边干边读，kimi 未取证，其余排到回合结束。
    queue_delivery: provider === "claude" ? "next_step" : provider === "kimi" ? null : "turn_end",
    // 与后端插件声明同源：kimi 的排队区提示行（2026-11-16 实拍）。
    queued_hint: provider === "kimi" ? "↑ to edit" : null,
    // 与后端插件声明同源：kimi 对话区用户消息的行首（2026-11-17 实拍）。
    user_line_marker: provider === "kimi" ? "❯ " : null,
    // 只有 claude 的 `/model` 接受内联参数；其余几家是交互式菜单，靠这条命令打开。
    // opencode 的命令是 /models(复数)——与后端插件声明同源。
    model_menu_command: (MODEL_PRESETS[provider] ?? []).length > 0 ? null : provider === "opencode" ? "/models" : "/model",
    // 切模型机制与后端插件声明同源（任务 20261114-tui-model-switch）。
    model_switch: provider === "codex" ? "server_settings" : provider === "kimi" || provider === "antigravity" ? "restart_resume" : provider === "opencode" ? "tui_dialog" : null,
    awaiting_first_message_markers: provider === "kimi" ? ["No session yet — one will be created on your first message."] : [],
    mode_controls: provider === "claude"
      ? [{
        dimension: "permission", menu_command: null, cycle_input: "\u001b[Z", options: [],
        // 与后端 claude 插件同源：官方文档承诺的状态栏指示文本 → transcript 的 permissionMode 值。
        screen_markers: [
          { marker: "bypass permissions on", value: "bypassPermissions" },
          { marker: "accept edits on", value: "acceptEdits" },
          { marker: "plan mode on", value: "plan" },
          { marker: "auto mode on", value: "auto" },
          { marker: "don't ask on", value: "dontAsk" },
          { marker: "manual mode on", value: "default" },
        ],
      }]
      : provider === "codex"
        ? [{ dimension: "collaboration", menu_command: null, cycle_input: "\u001b[Z", options: [], screen_markers: [] }]
        : provider === "opencode"
          ? [{
            dimension: "agent", menu_command: null, cycle_input: "\t", options: [],
            screen_markers: [{ marker: "build · ", value: "build" }, { marker: "plan · ", value: "plan" }],
          }]
          // 与后端 kimi 插件（modern 变体）同源：plan 用 /plan on|off 直达，权限档开 /permission 菜单。
          : provider === "kimi"
            ? [
              {
                dimension: "work", menu_command: null, cycle_input: "\u001b[Z", screen_markers: [],
                options: [
                  { value: "default", inputs: [{ data: "/plan off", submit: true }] },
                  { value: "plan", inputs: [{ data: "/plan on", submit: true }] },
                ],
              },
              { dimension: "permission", menu_command: "/permission", cycle_input: null, options: [], screen_markers: [] },
            ]
            // 与后端 antigravity 插件同源：只从状态栏右侧读出当前模式，不在会话里切（切档走带参重启）。
            : provider === "antigravity"
              ? [{
                dimension: "approval", menu_command: null, cycle_input: null, options: [],
                screen_markers: [
                  { marker: "auto · ", value: "auto" },
                  { marker: "accept-edits · ", value: "accept-edits" },
                  { marker: "plan · ", value: "plan" },
                ],
              }]
              : [],
    startup_attention_markers: provider === "claude"
      ? ["do you trust the files in this folder", "do you trust the contents of this directory", "trust this folder", "workspace not trusted", "workspace trust dialog"]
      : provider === "codex"
        // 与后端 codex 插件同源：0.166.0 标题改成 "Trust this folder? ..."（research-cli-drift X1）。
        ? ["do you trust the files in this folder", "do you trust the contents of this directory", "trust this folder?"]
        : ["do you trust the files in this folder", "do you trust the contents of this directory"],
    // 与后端总装同源：claude 声明的五个 + 交互式 /model 型 CLI 并入的 model_menu_command。
    menu_slash_commands: provider === "claude"
      ? ["/config", "/mcp", "/memory", "/model", "/resume"]
      : (MODEL_PRESETS[provider] ?? []).length > 0 ? [] : [provider === "opencode" ? "/models" : "/model"],
    // 与后端同源:选择器锚点是插件声明的识别文法。claude 两个；antigravity 提问表单末项的写入项
    // （run2/16_ask_form 的 `3. Write-in...`）。
    selector_anchors: provider === "claude"
      ? [{ marker: "type something", kind: "input" as const }, { marker: "chat about this", kind: "chat" as const }]
      : provider === "antigravity"
        ? [{ marker: "write-in", kind: "input" as const }]
        : [],
    // 与后端同源:五家都用 Esc 中断(claude/codex 确证,其余约定推断,见插件注释)。
    interrupt_input: "\x1b",
    // 与后端同源:opencode 首按 Esc 只提示 "esc again to interrupt",须分两次写。
    interrupt_presses: provider === "opencode" ? 2 : 1,
    // 与后端同源:换行注入序列 claude 与 codex 是 ESC+CR(codex 0.167.2 真机上裸 LF 已不换行),
    // 其余三家是 ctrl+j(裸 LF;agy 实测 ctrl+j 有效),见各插件的取证注释。
    newline_input: provider === "claude" || provider === "codex" ? "\u001b\r" : "\n",
    single_line_paste_pattern: null,
    runtime_commands_pending: false,
    // 与后端同源:claude(提交时原生附加)与 kimi/codex/opencode(@ 是文本级惯例,模型自行读取)
    // 声明 true;antigravity 未取证,不声明。测试桩模拟「已探测到版本」的常态,故不做 version 门控。
    attachment_mention: provider !== "antigravity",
    // 与后端同源:claude/kimi/codex/opencode 的 TUI 实测 Ctrl-V(kimi 是 Alt+V)读剪贴板原生附加
    // 图片,占位符各家不同;antigravity 未取证,不声明。
    clipboard_image_paste: provider === "claude" || provider === "codex" ? "\\[Image ?#\\d"
      : provider === "kimi" ? "\\[image[:# ]"
      : provider === "opencode" ? "\\[Image \\d" : null,
    // 与后端同源:粘贴键 kimi 在 Windows 上是 Alt+V(二进制里 win32 ? "alt+v" : ctrl("v")),
    // 其余是默认的 Ctrl-V(antigravity 没声明贴图能力,按默认值下发)。
    clipboard_paste_input: provider === "kimi" ? "\u001bv" : "\u0016",
    // 与后端同源:运行中状态行正则只有 claude 声明(plugins/claude status_line_pattern)。
    status_line_pattern: provider === "claude" ? CLAUDE_STATUS_LINE_PATTERN : null,
    retry_line_pattern: provider === "claude" ? CLAUDE_RETRY_LINE_PATTERN : null,
    // 与后端同源:思考程度切换 claude(2.1.314)与 kimi(2.4.0)都是 /effort <档位>。
    effort: provider === "claude"
      ? { command: "/effort", levels: ["low", "medium", "high", "xhigh", "max"], confirm_pattern: String.raw`set effort level to (\w+)`, reject_pattern: CLAUDE_EFFORT_REJECT_PATTERN }
      // kimi 档位随模型（模型目录的 support_efforts），静态表留空。
      : provider === "kimi"
        ? { command: "/effort", levels: [], confirm_pattern: String.raw`(?:thinking set to|with thinking) (\w+)`, reject_pattern: String.raw`unsupported thinking effort|cannot switch models while streaming|failed to switch model` }
        : null,
    // 与后端同源:思考档在会话里怎么切。claude/kimi 打 /effort,codex 随模型经会话服务下发,其余两家切不了。
    effort_switch: provider === "claude" || provider === "kimi" ? "command" : provider === "codex" ? "server_settings" : null,
    // 与后端同源:对话页的切换会不会顺带改用户 CLI 的默认配置。claude 的 /model 会存成新会话默认,kimi 的 /effort 改写 config.toml。
    model_select_saves_default: provider === "claude",
    effort_saves_default: provider === "kimi",
    // 与后端同源:原生分叉 claude/codex/opencode(启动参数)、kimi(fork 子命令后 -r 打开)。
    fork: ["claude", "codex", "opencode", "kimi"].includes(provider),
    // 同插件声明（chat_host_commands）：/plan 给 Claude、Codex、OpenCode，/default 和 /usage 只给 Codex。
    chat_host_commands: {
      modes: provider === "claude" ? [{ name: "plan", option: "work", choice: "plan" }]
        : provider === "codex" ? [{ name: "plan", option: "collaboration", choice: "plan" }, { name: "default", option: "collaboration", choice: "default" }]
          : provider === "opencode" ? [{ name: "plan", option: "agent", choice: "plan" }] : [],
      usage: provider === "codex",
    },
    // 与后端同源:claude `/btw` 侧问(2.1.314 探针实测)。
    side_question: provider === "claude"
      ? { command: "/btw", footer_marker: "esc to close", ready_marker: "c to copy", scroll_input: "\x1b[B", close_input: "\x1b" }
      : null,
    // 与后端同源:裸可执行名 + 各家 resume_args。
    resume_command: ({ claude: ["claude", "--resume"], codex: ["codex", "resume"], kimi: ["kimi", "-r"], opencode: ["opencode", "--session"], antigravity: ["agy", "--conversation"] } as Record<string, string[]>)[provider] ?? [],
    // 与后端同源:kimi `/undo N`(2.4.0 包内取证);opencode `/undo` 一次一轮、还原文件、
    // 原文放回它的输入框(1.19.3 probe_opencode_undo);claude `/rewind` 菜单(2.1.314 probe_claude_rewind)。
    undo: provider === "kimi"
      ? { command: "/undo", count_arg: true, restores_files: false, reject_pattern: String.raw`cannot undo while streaming|cannot undo \d+ prompts?;|nothing to undo|failed to undo|run /undo again|usage: /undo|no active session`, returns_input: false, menu: null }
      : provider === "opencode"
        ? { command: "/undo", count_arg: false, restores_files: true, reject_pattern: null, returns_input: true, menu: null }
        : provider === "claude"
          ? { command: "/rewind", count_arg: false, restores_files: false, reject_pattern: null, returns_input: true, menu: { title: "Rewind", ready_marker: "❯ (current)", step_input: "\u001b[A", selected_prefix: "❯", enter_input: "\r", quote_prefix: "│", option_label: "Restore conversation", cancel_input: "\u001b" } }
          : null,
    // 与后端同源:子代理视图只有 claude 有(2.1.322 真机取证)。
    subagent_view: provider === "claude" ? SUBAGENT_VIEW : null,
    // 与后端同源:仅 claude 取证过「TUI 权限框与 PermissionRequest hook 并行竞速」。
    permission_prompt_races_hook: provider === "claude",
    // 与后端同源:每家一份输入框规格（认框、暂存、清空、特殊输入模式）。
    composer: COMPOSER_SPECS[provider] ?? null,
    version: COMPOSER_VERSIONS[provider] ?? null,
  };
}

/**
 * 启动选项。与后端 `AgentPlugin::launch_options()` 同源：claude 有模型+权限两栏，
 * codex/antigravity 各一栏审批，kimi 权限+工作两栏，opencode 一栏 agent。
 */
type Traits = NonNullable<LaunchChoice["traits"]>;
const tr = (edits: Traits["edits"], commands: Traits["commands"], plan_only = false): Traits => ({ edits, commands, plan_only });
/** 夹具档位：不写的新字段（统一说法、说明键、服务端片段）按「无」补齐。 */
const ch = (id: string, label: string, args: string[], risk = false, extra: Partial<LaunchChoice> = {}): LaunchChoice =>
  ({ id, label, args, risk, traits: null, desc: null, server: null, ...extra });
const opt = (id: string, def: string, choices: LaunchChoice[], extra: Partial<LaunchOption> = {}): LaunchOption =>
  ({ id, default: def, choices, switch: "launch_only", resume_upgrade_only: false, in_session_only: false, ...extra });
const LAUNCH_OPTIONS: Record<string, LaunchOption[]> = {
  claude: [
    opt("model", "default", [
      ch("default", "Default", []),
      ch("fable", "Fable", ["--model", "fable"]),
      ch("opus", "Opus", ["--model", "opus"]),
      ch("sonnet", "Sonnet", ["--model", "sonnet"]),
      ch("haiku", "Haiku", ["--model", "haiku"]),
      ch("opusplan", "Opus Plan", ["--model", "opusplan"]),
    ]),
    opt("permission", "own", [
      ch("default", "Default", ["--permission-mode", "default"], false, { traits: tr("always", "always"), desc: "claude.permission.default" }),
      ch("acceptEdits", "Accept Edits", ["--permission-mode", "acceptEdits"], false, { traits: tr("never", "always"), desc: "claude.permission.acceptEdits" }),
      ch("auto", "Auto", ["--permission-mode", "auto"], false, { traits: tr("risky", "risky"), desc: "claude.permission.auto" }),
      ch("bypassPermissions", "Bypass Permissions", ["--permission-mode", "bypassPermissions"], true, { traits: tr("never", "never"), desc: "claude.permission.bypassPermissions" }),
      ch("own", "Claude settings", [], false, { desc: "claude.permission.own" }),
    ], { switch: "control" }),
    opt("work", "default", [
      ch("default", "Default", [], false, { desc: "claude.work.default" }),
      ch("plan", "Plan", ["--permission-mode", "plan"], false, { traits: tr("blocked", "inherit", true), desc: "claude.work.plan" }),
    ], { resume_upgrade_only: true }),
  ],
  codex: [
    opt("approval", "default", [
      ch("ask", "Ask for approval", ["--sandbox", "workspace-write", "--ask-for-approval", "on-request"], false, { traits: tr("risky", "risky"), desc: "codex.approval.ask", server: '{"approval":"on-request","approvalsReviewer":"user","sandbox":"workspace-write"}' }),
      ch("approveForMe", "Approve for me", ["--sandbox", "workspace-write", "--ask-for-approval", "on-request", "-c", "approvals_reviewer=auto_review"], false, { traits: tr("risky", "risky"), desc: "codex.approval.approveForMe", server: '{"approval":"on-request","approvalsReviewer":"auto_review","sandbox":"workspace-write"}' }),
      ch("yolo", "Full Access", ["--sandbox", "danger-full-access", "--ask-for-approval", "never"], true, { traits: tr("never", "never"), desc: "codex.approval.yolo", server: '{"approval":"never","approvalsReviewer":"user","sandbox":"danger-full-access"}' }),
      ch("readOnly", "Read Only", ["--sandbox", "read-only"], false, { traits: tr("always", "risky"), desc: "codex.approval.readOnly", server: '{"approval":"on-request","approvalsReviewer":"user","sandbox":"read-only"}' }),
      ch("default", "Default", [], false, { desc: "codex.approval.default" }),
    ], { switch: "server" }),
    opt("collaboration", "default", [
      ch("default", "Default", [], false, { traits: tr("inherit", "inherit"), desc: "codex.collaboration.default", server: '{"collaboration":"default"}' }),
      ch("plan", "Plan", [], false, { traits: tr("blocked", "inherit", true), desc: "codex.collaboration.plan", server: '{"collaboration":"plan"}' }),
    ], { switch: "server", in_session_only: true }),
  ],
  // 与后端 antigravity 插件同源：`--mode` 只收这三档，不传时 agy 用 auto；「每步都问」的 default 档
  // 没有启动参数，不列。
  antigravity: [
    opt("approval", "auto", [
      ch("accept-edits", "accept-edits", ["--mode", "accept-edits"], false, { traits: tr("never", "always"), desc: "antigravity.approval.acceptEdits" }),
      ch("auto", "auto", ["--mode", "auto"], false, { traits: tr("never", "risky"), desc: "antigravity.approval.auto" }),
      ch("fullAccess", "dangerously-skip-permissions", ["--dangerously-skip-permissions"], true, { traits: tr("never", "never"), desc: "antigravity.approval.fullAccess" }),
    ], { switch: "restart" }),
    opt("work", "default", [
      ch("default", "Default", [], false, { desc: "antigravity.work.default" }),
      ch("plan", "plan", ["--mode", "plan"], false, { traits: tr("blocked", "inherit", true), desc: "antigravity.work.plan" }),
    ], { switch: "restart" }),
  ],
  kimi: [
    opt("permission", "manual", [
      ch("manual", "Always Ask", [], false, { traits: tr("always", "always"), desc: "kimi.permission.manual" }),
      ch("yolo", "Ask When Needed", ["--yolo"], false, { traits: tr("risky", "risky"), desc: "kimi.permission.yolo" }),
      ch("auto", "Never Ask", ["--auto"], true, { traits: tr("never", "never"), desc: "kimi.permission.auto" }),
    ], { switch: "restart", resume_upgrade_only: true }),
    opt("work", "default", [
      ch("default", "Default", [], false, { desc: "kimi.work.default" }),
      ch("plan", "Plan", ["--plan"], false, { traits: tr("blocked", "inherit", true), desc: "kimi.work.plan" }),
    ], { switch: "control", resume_upgrade_only: true }),
  ],
  opencode: [
    opt("agent", "build", [
      ch("build", "build", [], false, { traits: tr("risky", "risky"), desc: "opencode.agent.build" }),
      ch("plan", "plan", ["--agent", "plan"], false, { traits: tr("blocked", "risky", true), desc: "opencode.agent.plan" }),
    ], { switch: "dialog" }),
  ],
};

/**
 * 造一份 `list_agents()` 的返回：列出全部已知 agent，其中 `installed` 里的标记为已装。
 *
 * 各测试此前各自 mock `availableAgents()` 的 id 数组；descriptor 多了展示名与安装态两个字段，
 * 抽到一处免得三个测试文件各写一遍。
 */
export function descriptors(installed: string[]): AgentDescriptor[] {
  return Object.keys(NAMES).map((id) => ({
    id,
    display_name: NAMES[id],
    usage_name: USAGE_NAMES[id],
    installed: installed.includes(id),
    supports_proxy: SUPPORTS_PROXY.has(id),
    proxy_covers_all_launches: PROXY_COVERS_ALL_LAUNCHES.has(id),
    proxy_accepts_socks: PROXY_ACCEPTS_SOCKS.has(id),
    supports_account: SUPPORTS_ACCOUNT.has(id),
    // 与后端同源：声明了对话协议的几家（ACP：kimi、opencode、antigravity；claude stream-json；codex app-server）。
    supports_chat_ui: ["kimi", "opencode", "antigravity", "claude", "codex"].includes(id),
    // 与后端插件声明同源（ACP 各家的 min_version、Codex 0.136.0；Claude 没有下限）。
    chat_ui_min_version: ({ kimi: "2.5.0", opencode: "1.18.31", antigravity: "1.5.5", codex: "0.136.0" } as Record<string, string>)[id] ?? null,
    hook_toggle: false,
    supports_api_key_login: SUPPORTS_API_KEY_LOGIN.has(id),
    // 现役有账号能力的几家都声明了登录入口、也能登出；antigravity 在测试环境不注册账号能力。
    supports_login: SUPPORTS_ACCOUNT.has(id),
    supports_logout: SUPPORTS_ACCOUNT.has(id),
    supports_profiles: SUPPORTS_PROFILES.has(id),
    // 与后端同源：有中转能力的家都声明了账号级 API 接入（RelayCap::api_profiles），antigravity
    // 没有多个登录账号也能加 API 账号；只有 Claude 的模型可以留空。
    supports_api_profiles: RELAYS[id] != null,
    api_model_optional: id === "claude",
    supports_context: SUPPORTS_CONTEXT.has(id),
    supports_token_usage: ["claude", "codex", "kimi"].includes(id),
    supports_idle_compact: id === "claude",
    supports_auto_compact: id === "claude" || id === "codex",
    supports_chat_export: SUPPORTS_CHAT_EXPORT.has(id),
    // 旧用例明确覆盖原生CLI路径；协议托管用例需单独开启能力并给真实结构化历史。
    // 与后端事实对齐:claude/codex/kimi 声明了 CrossAccountSession(会话能搬去另一个账号);
    // opencode 的会话存储没取证过,antigravity 压根不支持多账号。
    moves_sessions_across_accounts: MOVES_SESSIONS_ACROSS_ACCOUNTS.has(id),
    profile_shares: PROFILE_SHARES[id] ?? [],
    // 与后端事实对齐:目前只有 claude 声明了附加目录 flag(--add-dir)。
    launch_options: LAUNCH_OPTIONS[id] ?? [],
    relay: RELAYS[id],
    // 夹具里都是深度档：与后端一致走 Meowo 后台安装。
    homepage: null,
    install_mode: "app" as const,
  }));
}
