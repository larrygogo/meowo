//! 启动声明表：照 Orca 的 `src/shared/agent-launch/catalog/tui-agent-config.ts`，**每家 agent 一行**。
//!
//! 这张表回答「这是谁、怎么认出它、怎么拉起它、终端里的按键怪癖是什么」。表里每一个怪癖都要在
//! 行旁注释写清**为什么**（Orca 的约定是 `// Why:`），照真机或上游取证写，不凭印象。
//!
//! 两档接入（对照 Orca）：
//!
//! - **深度档**：`plugins/<id>/` 里有完整插件（对话页、账号、用量、审批……）。表里的行只管这几项
//!   基础身份与按键，插件不再重复声明，`AgentPlugin` 的同名能力槽默认就读这张表。
//! - **基础档**：只在 [`BASIC`] 里加一行，不写插件。由 [`CatalogPlugin`] 承载：能在新建会话里选、
//!   能在托管终端里跑、按键可用；状态靠 CLI 自报（OSC 7501，见 [`crate::program_status`]）。
//!   没有 hook、没有对话记录，所以没有对话页和恢复。行是从 Orca 的声明表照搬的（`// Orca:` 注释
//!   保留其原始理由），只在本机检测到可执行时才出现在新建页。
//!
//! 接一家新 agent 的最短路径：在 [`BASIC`] 里加一行。要进一步做 hook、对话页，再升到深度档。

use crate::config::{CommandSpec, ConfigFormat, HookSpec, MissingConfig};
use crate::id::AgentId;
use crate::launch::{LaunchCandidate, LaunchSpec};
use crate::registry::AgentPlugin;
use crate::variant::{DataDirSpec, Variant};

/// Esc+CR（meta+return）：ink 系 TUI 的「插入换行」，Windows Terminal 给 Shift+Enter 配的就是它。
/// Orca 对没有特别声明的 agent 一律用这条（`windowsShiftEnterEncoding` 缺省 = legacy Esc+CR）。
pub const NEWLINE_ESC_CR: &str = "\x1b\r";
/// CSI-u 编码的 Shift+Enter：会解码 CSI-u 的 TUI（Pi 系、Droid）收到 Esc+CR 会当成「提交」。
pub const NEWLINE_CSI_U: &str = "\x1b[13;2u";
/// 裸 LF（Ctrl+J）：crossterm / opentui 系把它当换行、不提交。
pub const NEWLINE_LF: &str = "\n";

/// 最新版本的权威来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LatestVersionSource {
    /// npm registry：`https://registry.npmjs.org/<pkg>/latest` 的 JSON `.version`。
    Npm(&'static str),
    /// 纯文本版本号 URL：发布物不走 npm，或 npm 滞后。
    PlainText(&'static str),
}

/// 一家 agent 的启动声明。字段对照 Orca 的 `TuiAgentConfig`，只收 Meowo 真正读到的那些。
#[derive(Debug, Clone, Copy)]
pub struct TuiAgentConfig {
    pub id: AgentId,
    pub display_name: &'static str,
    /// PATH 上的可执行名（无扩展名）。基础档据此判断是否安装、拉起哪个文件。
    pub detect_cmd: &'static str,
    /// 同一 agent 的其它可执行名（Orca `detectCmdAliases`）。
    pub detect_cmd_aliases: &'static [&'static str],
    /// 跟在可执行后面的固定参数（Orca `launchCmd` 去掉可执行名的部分）。只有基础档读：深度档的参数随
    /// 模型、模式、恢复变化，由插件的 `extra_launch_args` 算，深度行这里留空。
    pub launch_args: &'static [&'static str],
    /// 会话本体的进程名（basename，小写）。判活、上溯 PID 都用它。
    pub process_names: &'static [&'static str],
    /// 恢复会话的子命令，其后接 session id。空 = 不支持恢复。
    pub resume_args: &'static [&'static str],
    /// 找不到会话文件时换用的参数，其后接**同一个** session id，按这个 id 新开会话。空 = 不支持：
    /// 没有会话文件就没法在终端接着。只有能由调用方预先指定会话 id 的 CLI 才能声明。
    pub fresh_session_args: &'static [&'static str],
    /// 查最新版本的权威来源（设置 › Agent 的更新提示）。None = 不参与更新检查。
    pub latest_version: Option<LatestVersionSource>,
    /// Shift/Ctrl+Enter 在输入框里「换行」要注入的序列。None = 不注入。
    pub newline_input: Option<&'static str>,
    /// 中断当前回合的按键。
    pub interrupt_input: Option<&'static str>,
    /// 中断键要连按几次。
    pub interrupt_presses: u8,
    /// 运行中把一句话排进队列的按键。
    pub queue_input: Option<&'static str>,
    /// CLI 会把任务标题写进终端标签页标题。
    pub sets_terminal_tab_title: bool,
    /// reporter 在 hook 时往终端写会话 token（供按 token 精确找标签）。
    pub writes_tab_token: bool,
    /// 起进程前预写工作区信任用哪个预设（Orca `preflightTrust`）。None = 不预写。写法在
    /// [`crate::trust::TrustPreset`]；同一家某个版本不适用时由变体关掉。
    pub preflight_trust: Option<crate::trust::TrustPreset>,
}

impl TuiAgentConfig {
    /// 基础档的默认值：Esc 中断、回车排队，换行用 Orca 的缺省 Esc+CR，其余都不声明。
    pub const fn basic(
        id: &'static str,
        display_name: &'static str,
        detect_cmd: &'static str,
    ) -> Self {
        Self {
            id: AgentId::new(id),
            display_name,
            detect_cmd,
            detect_cmd_aliases: &[],
            launch_args: &[],
            process_names: &[],
            resume_args: &[],
            fresh_session_args: &[],
            latest_version: None,
            newline_input: Some(NEWLINE_ESC_CR),
            interrupt_input: Some("\x1b"),
            interrupt_presses: 1,
            queue_input: Some("\r"),
            sets_terminal_tab_title: false,
            writes_tab_token: false,
            preflight_trust: None,
        }
    }
}

// ═══ 深度档的行 ═══
//
// 用 `const` 而不是 `static`：插件变体的 `LaunchSpec.stem` 要在编译期直接取 `detect_cmd`
// （`static` 不能在另一个静态量的初始化里读），这样深度档的可执行名只有表里这一处。

pub const CLAUDE: TuiAgentConfig = TuiAgentConfig {
    process_names: &["claude", "claude.exe"],
    resume_args: &["--resume"],
    // Why: 没发过消息就结束的会话 CLI 从没写过 transcript，`--resume <id>` 必败；`--session-id` 只收
    // 调用方给的 UUID，用同一个 id 新开，左侧仍是同一行（对话界面本来就用它预定会话 id，见 acp/claude.rs）。
    // 反过来 `--session-id` 撞上已有文件也会失败，所以只在找不到文件时换。
    fresh_session_args: &["--session-id"],
    // Why: 安装通道是 downloads.claude.ai 直下二进制（plugins/claude 的 direct_install），latest 也取同一
    // 渠道的纯文本版本号——若走 npm registry，npm 发布滞后时更新提示就跟着滞后。
    latest_version: Some(LatestVersionSource::PlainText(
        "https://downloads.claude.ai/claude-code-releases/latest",
    )),
    // Why: ESC+CR（meta+return）= composer 插入换行，ink 官方识别；WT 的 /terminal-setup 给 Shift+Enter
    // 配置的正是这条序列，xterm 默认的 Alt+Enter 有效亦同理（实拍确认）。
    newline_input: Some(NEWLINE_ESC_CR),
    // Why: Esc 中断当前回合（官方文档行为）：已完成的工作保留，排队消息随即被处理。
    interrupt_input: Some("\x1b"),
    // Why: 排队消息在下一个工具边界插进当前回合，不等回合结束（2.1.304 实拍：注入后以
    // queued_command 落盘，入队到落盘约 30s）。
    queue_input: Some("\r"),
    // Why: claude 会把自动生成的会话标题写进标签页——但只有自然语言首条消息才触发；斜杠命令开头的
    // 会话标签停在 "Claude Code"，按标题匹配落空，故同时写 token 兜底。spinner 刷新标题会盖掉 token，
    // 空闲/等输入期间 token 存活，「点卡片定位」主要发生在这个阶段。
    sets_terminal_tab_title: true,
    writes_tab_token: true,
    ..TuiAgentConfig::basic("claude", "Claude Code", "claude")
};

pub const CODEX: TuiAgentConfig = TuiAgentConfig {
    // Why: 会话本体是原生 codex 二进制；npm 包装时它由 node 启动但 hook 由 codex 自身触发，上溯命中
    // codex(.exe) 即可。不收 node.exe（过宽，会把任意 node 进程误判为 agent）。
    process_names: &["codex", "codex.exe"],
    resume_args: &["resume"],
    latest_version: Some(LatestVersionSource::Npm("@openai/codex")),
    // Why: 0.167.2 起 Ctrl+J 不再换行（tests/probe_tui_script.rs，2026-11-14）；Alt+Enter 与 CSI-u
    // Shift+Enter 都换行，取 Alt+Enter（0.162.1 上同样可用）。回合中途发也不会被拆成 Esc 中断
    // （0.167.2 实拍：输入框两行、回合照常、无 interrupted）。序列一次写入，不拆开发。
    newline_input: Some(NEWLINE_ESC_CR),
    // Why: Tab 是「排到本回合结束后」；插进当前回合的是 Enter（官方键盘文档）。
    queue_input: Some("\t"),
    writes_tab_token: true,
    ..TuiAgentConfig::basic("codex", "Codex", "codex")
};

pub const KIMI: TuiAgentConfig = TuiAgentConfig {
    // Why: Orca 给 kimi 声明了别名 `kimi-code`，这里不收：新版只认安装目录里的 kimi（PATH 上的
    // 可能是旧 Python 版，见 plugins/kimi 的 LAUNCH_MODERN），别名在 PATH 上找不会被用到。本机 2.x
    // 安装目录里也只有 kimi.exe（2026-11-30）。
    process_names: &["kimi", "kimi.exe"],
    resume_args: &["-r"],
    // Why: 发布物不走 npm，官方给纯文本版本号地址。
    latest_version: Some(LatestVersionSource::PlainText("https://code.kimi.com/kimi-code/latest")),
    // Why: Ctrl+J（裸 LF）在输入框里换行、不提交（tests/probe_tui_script.rs，2.2.0，2026-10-16）。
    newline_input: Some(NEWLINE_LF),
    // Why: Kimi Code 0.23 会把当前任务标题写进终端标签。仍保留 reporter token：较早版本不写标题，新版
    // 也可能在 hook 后才覆盖 token；app 始终优先匹配 token，再匹配任务标题。
    sets_terminal_tab_title: true,
    writes_tab_token: true,
    // Why: 0.40 起首次进入目录先弹「是否信任此目录」，弹窗期间不触发任何 hook，新会话不落库，对话页
    // 也看不到这道提示（docs/research/kimi-workspace-trust-2026-09.md）。预写记录让它直接进输入框。
    preflight_trust: Some(crate::trust::TrustPreset::Kimi),
    ..TuiAgentConfig::basic("kimi", "Kimi Code", "kimi")
};

pub const OPENCODE: TuiAgentConfig = TuiAgentConfig {
    process_names: &["opencode", "opencode.exe"],
    resume_args: &["--session"],
    latest_version: Some(LatestVersionSource::Npm("opencode-ai")),
    // Why: 默认 keybind `input_newline` 含 ctrl+j：裸 LF 在输入框里插入换行、不提交（实测 1.19.2）。
    // 不用 ESC+CR——ESC 前缀若被单独解析成 Esc，运行中就是半个中断。
    newline_input: Some(NEWLINE_LF),
    // Why: Esc = 默认 keybind `session_interrupt`。运行中首按只把状态行改成 "esc again to interrupt"，
    // 第二下才停；两个 Esc 合成一次写入会被当成 Alt+Esc，一下都不算，宿主分两次写（间隔 40ms 与
    // 120ms 均停下，tests/probe_tui_script.rs，1.19.2，2026-10-16）。
    interrupt_presses: 2,
    ..TuiAgentConfig::basic("opencode", "OpenCode", "opencode")
};

pub const ANTIGRAVITY: TuiAgentConfig = TuiAgentConfig {
    process_names: &["agy", "agy.exe"],
    // Why: `agy --conversation <id>`（-r / --resume 是 1.5.16 起的别名，changelog）。
    resume_args: &["--conversation"],
    // Why: latest_version 不声明。agy 自己在后台升级（2026-11-26 本机实测 1.5.17 → 1.5.18 发生在两次
    // 启动之间），也没有公开的纯文本版本号地址，Meowo 再提示一遍只会和它的自动更新打架。
    // Why: Ctrl+J（裸 LF）插入换行（research-screen.md §7 实测）。Alt+Enter 也行，但 ESC CR 一旦被拆开
    // 写入就成了「Esc 中断 + 回车提交」；`\` + 回车的兜底同批写入会被当成提交，不用。
    newline_input: Some(NEWLINE_LF),
    // Why: 运行中输入框仍可用，回车是排队（research-screen.md §2）；Esc 中断整个回合（§3）。
    ..TuiAgentConfig::basic("antigravity", "Antigravity CLI", "agy")
};

/// Grok（xAI 的 `grok`）。对话界面走 `grok agent stdio`（ACP），见 plugins/grok。
pub const GROK: TuiAgentConfig = TuiAgentConfig {
    process_names: &["grok", "grok.exe"],
    // Why: resume_args 不声明。终端会话不接 hook，会话行的 id 是 Meowo 起的 `meowo-<token>`
    // （meowo-pty `adopt_hookless`），`grok --resume <它>` 必败；对话会话的续接走 ACP `session/resume`，不用它。
    // Why: 换行沿用基础档时的 Esc+CR（原基础档行，未另行取证）。
    ..TuiAgentConfig::basic("grok", "Grok", "grok")
};

/// Qwen Code（`qwen`，npm 包 `@qwen-code/qwen-code`）。对话界面走 `qwen --acp`，见 plugins/qwen_code。
pub const QWEN_CODE: TuiAgentConfig = TuiAgentConfig {
    // Why: 会话本体是 node，Windows 上 PATH 里只有 npm 生成的 qwen.cmd；按名判活只认这两个名字，
    // 与原基础档行一致（不收 node.exe，见 registry `owns_process` 的前科）。
    process_names: &["qwen", "qwen.exe"],
    // Why: `-r, --resume <id>`、`--session-id <id>`（0.29.1 `qwen --help`）。终端会话的 id 来自 hook 的
    // SessionStart，与 ACP 会话同一套 uuid、同一处存储（~/.qwen/projects/<cwd>/chats/<id>.jsonl，
    // headless.md「Session data is project-scoped JSONL」）。没发过消息的会话不落 jsonl，resume 会失败，
    // 这时用 --session-id 按同一个 id 新开。
    resume_args: &["--resume"],
    fresh_session_args: &["--session-id"],
    // Orca: Qwen 0.24.7 drops Enter for 500ms after paste on Windows/Node <20; delayed retry is harmless if the first submit landed.
    ..TuiAgentConfig::basic("qwen-code", "Qwen Code", "qwen")
};

/// 深度档的行，按 id 查。
static DEEP: &[&TuiAgentConfig] = &[&CLAUDE, &CODEX, &KIMI, &OPENCODE, &ANTIGRAVITY, &GROK, &QWEN_CODE];

// ═══ 基础档 ═══

/// 基础档承载者：一行声明 + 一个只认 PATH 的变体。没有数据目录、不接 hook。
pub struct CatalogPlugin {
    pub config: &'static TuiAgentConfig,
    variants: &'static [Variant],
}

/// 基础档不接 hook：事件表为空，`wire` 时解析不到数据目录直接跳过。深度档里同样不接 hook 的（grok）也用它。
pub(crate) static NO_HOOKS: HookSpec = HookSpec {
    config_rel: "",
    format: ConfigFormat::ClaudeJson,
    missing: MissingConfig::Fail(crate::config::RepairReason::NotDetected),
    events: &[],
    command: CommandSpec {
        quote_exe: true,
        with_provider: true,
        ps_call_operator: false,
    },
};

/// 行上写了 `family:` 就用家族的数据目录与 hook（见 [`crate::family`]），否则是不接 hook 的基础档。
macro_rules! family_data_dir {
    () => {
        DataDirSpec { env: None, env_suffix: "", candidates: &[] }
    };
    ($fam:path) => {
        $fam.data_dir
    };
}
macro_rules! family_hooks {
    () => {
        &NO_HOOKS
    };
    ($fam:path) => {
        &$fam.hooks
    };
}

macro_rules! basic_agents {
    ($( $name:ident = basic {
        id: $id:literal,
        display_name: $dn:literal,
        detect_cmd: $cmd:literal,
        detect_cmd_aliases: $aliases:expr,
        launch_args: $args:expr,
        process_names: $procs:expr,
        newline_input: $nl:expr,
        $( preflight_trust: $pt:expr, )?
        $( family: $fam:path, )?
    }, )*) => {
        mod basic_rows {
            use super::*;
            $(
                pub static $name: TuiAgentConfig = TuiAgentConfig {
                    detect_cmd_aliases: $aliases,
                    launch_args: $args,
                    process_names: $procs,
                    newline_input: $nl,
                    $( preflight_trust: $pt, )?
                    ..TuiAgentConfig::basic($id, $dn, $cmd)
                };
            )*
        }
        mod basic_launch {
            use super::*;
            $(
                pub static $name: LaunchSpec = LaunchSpec {
                    stem: $cmd,
                    candidates: &[LaunchCandidate::OnPath],
                };
            )*
        }
        mod basic_variants {
            use super::*;
            $(
                pub static $name: [Variant; 1] = [Variant {
                    tag: "path",
                    data_dir: family_data_dir!($($fam)?),
                    hooks: family_hooks!($($fam)?),
                    auth: None,
                    launch: &basic_launch::$name,
                    preflight_trust: true,
                }];
            )*
        }
        mod basic_plugins {
            use super::*;
            $(
                pub static $name: CatalogPlugin = CatalogPlugin {
                    config: &basic_rows::$name,
                    variants: &basic_variants::$name,
                };
            )*
        }
        /// 基础档全部行（照 Orca 声明表，去掉 Meowo 已有深度插件的几家）。
        pub static BASIC: &[&CatalogPlugin] = &[$( &basic_plugins::$name ),*];
    };
}

basic_agents! {
    CODEBUDDY = basic {
        id: "codebuddy",
        display_name: "CodeBuddy",
        detect_cmd: "codebuddy",
        detect_cmd_aliases: &["cbc"],
        launch_args: &[],
        process_names: &["codebuddy", "codebuddy.exe", "cbc", "cbc.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
        family: crate::family::CODEBUDDY,
    },
    OPENCLAUDE = basic {
        id: "openclaude",
        display_name: "OpenClaude",
        detect_cmd: "openclaude",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["openclaude", "openclaude.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
        family: crate::family::OPENCLAUDE,
    },
    AUTOHAND = basic {
        id: "autohand",
        display_name: "Autohand Code",
        detect_cmd: "autohand",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["autohand", "autohand.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    // Orca: Why: `ante --prompt` is headless (runs once and exits), so launch the bare TUI and inject after startup.
    ANTE = basic {
        id: "ante",
        display_name: "Ante",
        detect_cmd: "ante",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["ante", "ante.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    // Orca: Use TRAE CN’s unique traecli alias; unrelated bytedance/trae-agent also installs trae-cli.
    // Orca: Cobra’s -- stops subcommands and flags from consuming prompt text such as help/config/-….
    TRAE = basic {
        id: "trae",
        display_name: "Trae",
        detect_cmd: "traecli",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["traecli", "traecli.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    // Orca: The private server inherits this pane's hook endpoint and identity.
    OPENCODE2 = basic {
        id: "opencode2",
        display_name: "OpenCode 2",
        detect_cmd: "opencode2",
        detect_cmd_aliases: &[],
        launch_args: &["--standalone"],
        process_names: &["opencode2", "opencode2.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    // Orca: Mirror OpenCode’s cursor gate by parity; MiMo startup has not been separately validated.
    MIMO_CODE = basic {
        id: "mimo-code",
        display_name: "MiMo Code",
        detect_cmd: "mimo",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["mimo", "mimo.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    // Orca: Pi has no prefill flag; the managed extension seeds env to avoid its long startup paste race.
    // Orca: Why: Pi decodes CSI-u; Esc+CR submits after tool subprocesses reset live KKP state (#9703).
    PI = basic {
        id: "pi",
        display_name: "Pi",
        detect_cmd: "pi",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["pi", "pi.exe"],
        newline_input: Some(NEWLINE_CSI_U),
    },
    // Orca: OMP embeds Pi’s CSI-u reader; preserve newline encoding after live Kitty state resets.
    OMP = basic {
        id: "omp",
        display_name: "OMP",
        detect_cmd: "omp",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["omp", "omp.exe"],
        newline_input: Some(NEWLINE_CSI_U),
    },
    // Orca: -- forces all later arguments to be messages instead of Prime Agent subcommands/flags.
    // Orca: Prime Agent embeds Pi’s CSI-u reader.
    PRIME_AGENT = basic {
        id: "prime-agent",
        display_name: "Prime Agent",
        detect_cmd: "prime-agent",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["prime-agent", "prime-agent.exe"],
        newline_input: Some(NEWLINE_CSI_U),
    },
    // Orca: The documented `qoder` dispatcher still launches the legacy CLI binary.
    QODER = basic {
        id: "qoder",
        display_name: "Qoder CLI",
        detect_cmd: "qodercli",
        detect_cmd_aliases: &["qoder"],
        launch_args: &[],
        process_names: &["qodercli", "qodercli.exe", "qoder", "qoder.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
        family: crate::family::QODER,
    },
    QODER_CN = basic {
        id: "qoder-cn",
        display_name: "Qoder CLI China",
        detect_cmd: "qoderclicn",
        detect_cmd_aliases: &["qodercn"],
        launch_args: &[],
        process_names: &["qoderclicn", "qoderclicn.exe", "qodercn", "qodercn.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
        family: crate::family::QODER_CN,
    },
    AIDER = basic {
        id: "aider",
        display_name: "Aider",
        detect_cmd: "aider",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["aider", "aider.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    GOOSE = basic {
        id: "goose",
        display_name: "Goose",
        detect_cmd: "goose",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["goose", "goose.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    AMP = basic {
        id: "amp",
        display_name: "Amp",
        detect_cmd: "amp",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["amp", "amp.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    KILO = basic {
        id: "kilo",
        display_name: "Kilocode",
        detect_cmd: "kilo",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["kilo", "kilo.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    // Orca: The installer ships kiro-cli; preserve kiro as the stored preference ID.
    // Orca: Kiro trust flags belong to chat, not the top-level command.
    KIRO = basic {
        id: "kiro",
        display_name: "Kiro",
        detect_cmd: "kiro-cli",
        detect_cmd_aliases: &[],
        launch_args: &["chat", "--tui"],
        process_names: &["kiro-cli", "kiro-cli.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    CRUSH = basic {
        id: "crush",
        display_name: "Charm",
        detect_cmd: "crush",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["crush", "crush.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    // Orca: The package installs auggie; preserve aug as the stored preference ID.
    AUG = basic {
        id: "aug",
        display_name: "Auggie",
        detect_cmd: "auggie",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["auggie", "auggie.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    CLINE = basic {
        id: "cline",
        display_name: "Cline",
        detect_cmd: "cline",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["cline", "cline.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    FREEBUFF = basic {
        id: "freebuff",
        display_name: "Freebuff",
        detect_cmd: "freebuff",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["freebuff", "freebuff.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    CODEBUFF = basic {
        id: "codebuff",
        display_name: "Codebuff",
        detect_cmd: "codebuff",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["codebuff", "codebuff.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    // Orca: Avoid cmd alias detection colliding with Windows cmd.exe.
    // Orca: Why: `--trust` skips the first-run trust prompt so it doesn't consume the task text.
    COMMAND_CODE = basic {
        id: "command-code",
        display_name: "Command Code",
        detect_cmd: "command-code",
        detect_cmd_aliases: &[],
        launch_args: &["--trust"],
        process_names: &["command-code", "command-code.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    // Orca: Use the actual cn binary; continue resolves to a shell keyword.
    CONTINUE = basic {
        id: "continue",
        display_name: "Continue",
        detect_cmd: "cn",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["cn", "cn.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    // Orca: Why: first-launch trust menu swallows the bracketed paste; pre-write the .workspace-trusted marker so it skips (agent-trust-presets.ts).
    CURSOR = basic {
        id: "cursor",
        display_name: "Cursor",
        detect_cmd: "cursor-agent",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["cursor-agent", "cursor-agent.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
        preflight_trust: Some(crate::trust::TrustPreset::Cursor),
    },
    // Orca: Why: Droid decodes CSI-u on Windows; the legacy Esc+CR fallback reads as Enter and submits instead of newline.
    DROID = basic {
        id: "droid",
        display_name: "Droid",
        detect_cmd: "droid",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["droid", "droid.exe"],
        newline_input: Some(NEWLINE_CSI_U),
    },
    // Orca: Installers expose vibe; keep mistral-vibe for wrapped installs.
    MISTRAL_VIBE = basic {
        id: "mistral-vibe",
        display_name: "Mistral Vibe",
        detect_cmd: "vibe",
        detect_cmd_aliases: &["mistral-vibe"],
        launch_args: &[],
        process_names: &["vibe", "vibe.exe", "mistral-vibe", "mistral-vibe.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    // Orca: Rovo is an acli subcommand; passing an instruction there would run one-shot.
    ROVO = basic {
        id: "rovo",
        display_name: "Rovo Dev",
        detect_cmd: "acli",
        detect_cmd_aliases: &[],
        launch_args: &["rovodev", "run"],
        process_names: &["acli", "acli.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    // Orca: Bare hermes opens the classic REPL; --tui selects the hosted full-screen interface.
    // Orca: Why: Hermes delivers the prompt via its startup-query contract, submitting only after the composer is ready.
    HERMES = basic {
        id: "hermes",
        display_name: "Hermes",
        detect_cmd: "hermes",
        detect_cmd_aliases: &[],
        launch_args: &["--tui"],
        process_names: &["hermes", "hermes.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    OPENCLAW = basic {
        id: "openclaw",
        display_name: "OpenClaw",
        detect_cmd: "openclaw",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["openclaw", "openclaw.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    // Orca: Why: `--prompt` exits on completion (kills the hosted session); `-i/--interactive` keeps it interactive.
    // Orca: Why: first-launch trust menu swallows the bracketed paste; pre-write trust so it skips (see agent-trust-presets.ts).
    // Meowo: 这条 Orca 的信任预写还没搬（写的是 ~/.copilot/config.json，含登录 token，改前要取证），
    // 所以这一行没有 preflight_trust，首次启动要在终端里自己答信任菜单。
    COPILOT = basic {
        id: "copilot",
        display_name: "GitHub Copilot",
        detect_cmd: "copilot",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["copilot", "copilot.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    // Orca: Muse 1.3 treats subcommand-shaped prompts as commands even after `--`.
    // Orca: Why: Windows Muse reads console input records (crossterm), so an Enter landing mid-paste stays in its draft (#43126).
    MUSE = basic {
        id: "muse",
        display_name: "Muse",
        detect_cmd: "muse",
        detect_cmd_aliases: &[],
        launch_args: &["--trust-workspace"],
        process_names: &["muse", "muse.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    // Orca: A first bare launch opens the session browser instead of the composer.
    // Orca: The whale intro keeps repainting behind the ready composer.
    // Orca: Why: dsh-tui 0.17's launchpad refuses Enter, keeping the draft, until its session opens (1-24 s).
    DSH = basic {
        id: "dsh",
        display_name: "DeepSeek Harness",
        detect_cmd: "dsh-tui",
        detect_cmd_aliases: &["dst"],
        launch_args: &["."],
        process_names: &["dsh", "dsh.exe", "dsh-tui", "dsh-tui.exe", "dst", "dst.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    // Orca: ZCode sets process.title to zcode-cli; matching only its zcode launch name would reject dispatch as no_agent_detected.
    // Orca: ZCode treats positional text as subcommands and -p is headless; inject into the running TUI.
    // Orca: Its banner animates indefinitely; wait for the input box corner instead of render quiet.
    ZCODE = basic {
        id: "zcode",
        display_name: "ZCode",
        detect_cmd: "zcode",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["zcode-cli", "zcode-cli.exe", "zcode", "zcode.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    // Orca: Why: stdin-after-start's follow-up wrote before Devin's input loop existed (#26302); `devin -- <prompt>` submits reliably.
    DEVIN = basic {
        id: "devin",
        display_name: "Devin",
        detect_cmd: "devin",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["devin", "devin.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
    JCODE = basic {
        id: "jcode",
        display_name: "Jcode",
        detect_cmd: "jcode",
        detect_cmd_aliases: &[],
        launch_args: &[],
        process_names: &["jcode", "jcode.exe"],
        newline_input: Some(NEWLINE_ESC_CR),
    },
}

/// 按 id 查一行：深度档优先，其次基础档。
pub fn config(id: AgentId) -> Option<&'static TuiAgentConfig> {
    DEEP.iter()
        .copied()
        .find(|c| c.id == id)
        .or_else(|| BASIC.iter().map(|p| p.config).find(|c| c.id == id))
}

impl CatalogPlugin {
    /// 主名或别名里第一个能从 PATH 拉起的，返回 argv 首元素（见 [`crate::launch::resolve_on_path`]）。
    fn first_on_path(&self) -> Option<String> {
        std::iter::once(self.config.detect_cmd)
            .chain(self.config.detect_cmd_aliases.iter().copied())
            .find_map(crate::launch::resolve_on_path)
    }
}

impl AgentPlugin for CatalogPlugin {
    fn id(&self) -> AgentId {
        self.config.id
    }

    fn variants(&self) -> &'static [Variant] {
        self.variants
    }

    /// 基础档的可执行可能叫别名（Orca `detectCmdAliases`）：主名不在 PATH 上时试别名。
    fn launch_argv(&self) -> Vec<String> {
        if let Some(head) = crate::command_override::launch_head(self.config.id.as_str()) {
            return vec![head];
        }
        vec![self
            .first_on_path()
            .unwrap_or_else(|| self.config.detect_cmd.to_string())]
    }

    fn is_installed(&self) -> bool {
        crate::command_override::get(self.config.id.as_str()).is_some() || self.first_on_path().is_some()
    }

    fn extra_launch_args(
        &self,
        _selections: &std::collections::HashMap<String, String>,
        _env: &[(String, String)],
        _cwd: Option<&std::path::Path>,
    ) -> Vec<String> {
        self.config.launch_args.iter().map(|s| s.to_string()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_rows() -> impl Iterator<Item = &'static TuiAgentConfig> {
        DEEP.iter().copied().chain(BASIC.iter().map(|p| p.config))
    }

    #[test]
    fn ids_are_unique_across_tiers() {
        let mut seen = std::collections::HashSet::new();
        for c in all_rows() {
            assert!(seen.insert(c.id.as_str()), "重复的 agent id：{}", c.id);
        }
    }

    #[test]
    fn every_row_names_its_process_in_lowercase() {
        for c in all_rows() {
            assert!(!c.process_names.is_empty(), "{} 没有进程名", c.id);
            assert!(
                c.process_names.iter().all(|n| *n == n.to_lowercase()),
                "{} 的进程名必须小写",
                c.id
            );
        }
    }

    /// 深度档的可执行名以表为准：插件变体里的启动名必须等于表里的 detect_cmd（PATH 兜底按表找，
    /// 两边不一致就会出现「插件找 A、表找 B」）。
    #[test]
    fn deep_plugins_launch_the_catalog_command() {
        for row in DEEP {
            let plugin = crate::registry::by_id(row.id.as_str()).expect("深度档行要有插件");
            for v in plugin.variants() {
                assert_eq!(v.launch.stem, row.detect_cmd, "{} 的 {} 变体", row.id, v.tag);
            }
        }
    }

    /// 信任预设由表声明；kimi 新版用、旧 Python 版不用，cursor 基础档用。
    #[test]
    fn trust_presets_come_from_the_catalog() {
        use crate::trust::TrustPreset;
        assert_eq!(KIMI.preflight_trust, Some(TrustPreset::Kimi));
        let kimi = crate::registry::by_id("kimi").unwrap();
        let on: Vec<_> = kimi.variants().iter().map(|v| (v.tag, v.preflight_trust)).collect();
        assert_eq!(on, [("modern", true), ("legacy", false)]);
        let cursor = BASIC.iter().find(|p| p.config.id.as_str() == "cursor").unwrap();
        assert_eq!(cursor.config.preflight_trust, Some(TrustPreset::Cursor));
        for row in [&CLAUDE, &CODEX, &OPENCODE, &ANTIGRAVITY] {
            assert_eq!(row.preflight_trust, None, "{} 目前不预写", row.id);
        }
    }

    #[test]
    fn basic_rows_launch_their_detect_command() {
        for p in BASIC {
            assert_eq!(p.variants()[0].launch.stem, p.config.detect_cmd);
            assert_eq!(p.launch_stem(), p.config.detect_cmd);
            assert!(p.resume_args().is_empty(), "{} 基础档没有恢复", p.config.id);
        }
    }

    /// 宿主按位置把恢复参数原地换成新开参数（terminal/restart.rs `replace_resume_args`），长度不等就换不上、
    /// 静默照旧 resume 然后失败；没有恢复参数时也无从替换。
    #[test]
    fn fresh_session_args_swap_in_place_of_resume_args() {
        for row in all_rows() {
            if row.fresh_session_args.is_empty() {
                continue;
            }
            assert!(!row.resume_args.is_empty(), "{} 声明了新开参数却不能恢复", row.id);
            assert_eq!(row.fresh_session_args.len(), row.resume_args.len(), "{} 新开参数要和恢复参数等长", row.id);
        }
        assert_eq!(CLAUDE.fresh_session_args, ["--session-id"]);
    }
}
