//! opencode 插件。它与另四家的根本差别只有一条：**opencode 没有 command hook**。
//!
//! 它的扩展面只有 TS 插件——启动时扫 `<配置目录>/{plugin,plugins}/*.ts`（源码 `config/plugin.ts` 的
//! glob，单复数都收，只扫一层）。所以 meowo 的「接线」在这里落成一份由我们生成的桥接插件：它订阅
//! opencode 的事件，把负载 spawn 给 meowo-reporter。生成与认领见 [`ConfigFormat::OpencodeTs`]。
//!
//! 这条路看着绕，实则**是五家里 reporter 侧最干净的一个**：负载由我们自己构造，直接吐成 claude
//! 同款的 `{hook_event_name, session_id, cwd}`，dispatch 一行都不用改（对比 antigravity 还得把负载改写成规范形状、译事件名）。
//!
//! 事件映射（左：opencode 的事件/hook；右：我们构造的规范名）：
//!
//! | opencode | 规范名 | 备注 |
//! |---|---|---|
//! | `event: session.created` | `SessionStart` | `properties.info` 里同时有 id 与 directory |
//! | hook `chat.message` | `UserPromptSubmit` | 顺带把 parts 里的文本拼成 `prompt`（标题靠它） |
//! | hook `tool.execute.after` | `PostToolUse` | |
//! | `event: session.idle` | `Stop` | 每个回合跑完发一次，正是 Stop 语义 |
//! | `event: session.deleted` | `SessionEnd` | opencode 没有「会话结束」，删除是唯一确定的终结 |
//! | hook `experimental.session.compacting` | `PreCompact` | /compact 开始（session id 字段名类推未验证） |
//! | `event: session.compacted` | `PostCompact` | 压缩完成（同上） |
//! | `event: session.updated` | `SessionTitle` | 只在标题定下来、且和上次报的不同时发（标题常比 idle 晚到） |
//!
//! 因此 opencode 的会话收尾与 codex 一样靠 Stop + 判活，而不是一条可靠的 SessionEnd。

pub mod account;
mod cli_text;
mod lead;
mod models;
mod store;
mod subagents;
#[cfg(test)]
mod subagent_tests;
mod telemetry;
pub use telemetry::native_tool;

/// OpenCode 的 Esc 中断以工具错误事件回传，数据库和 SSE 共用同一原生判据。
pub fn tool_aborted(error: &str) -> bool {
    error == "Tool execution aborted"
}

/// 1.19.6 实测非零退出也报 completed。历史库瘦身、回放与实时事件共用同一取值顺序。
pub fn tool_exit_code(state: &serde_json::Value) -> Option<i64> {
    let meta = &state["metadata"];
    meta["exit"].as_i64().or_else(|| meta["exitCode"].as_i64())
}

/// 回放测试用：库里一条 part 走导出器的瘦身（附件里的图落进图片目录、只留路径），与对话页读的导出行同一份。
#[cfg(test)]
pub(crate) fn export_part_for_test(part: serde_json::Value) -> serde_json::Value {
    store::slim_part_for_test(part)
}

use crate::{
    auth::{AuthScheme, CredentialSource},
    config::{CommandSpec, ConfigFormat, HookEvent, HookSpec, MissingConfig},
    id::{self, AgentId},
    launch::{LaunchCandidate, LaunchSpec, Root},
    registry::AgentPlugin,
    variant::{DataDirSpec, Variant},
};

/// 多账号：**必须隔离两个目录**——这是 opencode 独有的坑。
///
/// 它把配置与数据分了家：插件读**配置**目录（`OPENCODE_CONFIG_DIR`），凭据写**数据**目录
/// （`~/.local/share/opencode/auth.json`）。只设 `OPENCODE_CONFIG_DIR` 的话，几个 profile 的插件
/// 是分开了，凭据却仍然共用同一份 auth.json——账号看起来切了，其实压根没切。这种「看起来隔离了、
/// 实际没有」是最坏的一种失败：没有任何报错，你只会莫名其妙地在用另一个账号。
///
/// 数据目录的覆盖变量是 **`XDG_DATA_HOME`**（实测：`OPENCODE_DATA_DIR` 无效，而设了 XDG_DATA_HOME
/// 后 `opencode db path` 确实跟着搬家）。opencode 在它下面再拼一层 `opencode/`，故凭据落在
/// `<root>/data/opencode/auth.json`。
use crate::profile::ShareTopic;
static PROFILE: crate::profile::ProfileSpec = crate::profile::ProfileSpec {
    envs: &[
        // 首条必须是 data_dir（hooks/插件落这儿）——profile.rs 有绊线测试盯着。
        ("OPENCODE_CONFIG_DIR", "config"),
        ("XDG_DATA_HOME", "data"),
    ],
    data_rel: "config",
    creds_rel: "data/opencode/auth.json",
    // 不共享：opencode 的配置（opencode.json）里混着 provider 凭据，未取证前不碰。
    share: &[],
    topics: &[ShareTopic::Skills],
};

/// 凭据是 `~/.local/share/opencode/auth.json`——**不在 data_dir 底下**。
///
/// opencode 把配置与数据分了家：插件必须落在**配置**目录（`~/.config/opencode`，即我们的 data_dir），
/// 凭据却写在**数据**目录。另四家两者同处一地，`CredentialSource::File`（相对 data_dir）一直够用；
/// 这一家逼出了 [`CredentialSource::HomeFile`]（相对 home）。实测依据：`opencode auth list` 的输出
/// 直接打印了这个路径。
///
/// 登录入口是 `opencode auth login`（交互式选 provider，再走 OAuth 或粘 API key）。
static AUTH: AuthScheme = AuthScheme {
    credentials: CredentialSource::HomeFile(".local/share/opencode/auth.json"),
    // token 由 opencode 自己维护，Meowo 只读不刷。
    refresh: None,
    default_base_url: "",
    login: Some(crate::auth::LoginEntry::Subcommand(&["auth", "login"])),
    // `opencode auth logout` **是交互式的**（不带参数时让你从列表里选一个 provider），拿它去做
    // 非交互执行只会卡住。故声明为空，由宿主直接删 auth.json——那恰好就是「登出全部 provider」，
    // 正是这个按钮该有的语义。
    logout_args: &[],
};

/// 桥接插件转发的事件集，**写的已经是规范名**（负载由我们构造，无需再译）。
///
/// 这张表不驱动生成——模板里那几个 `hook_event_name` 是手写的实在代码。它的作用是让
/// `has_reporter`（只看 `SessionStart`）等通用逻辑有据可依，并由下方绊线测试保证「表里声明的」
/// 与「模板里真发的」永远是同一批。
static EVENTS: [HookEvent; 11] = [
    HookEvent::plain("SessionStart"),
    HookEvent::plain("UserPromptSubmit"),
    HookEvent::plain("PostToolUse"),
    HookEvent::plain("Stop"),
    HookEvent::plain("SessionEnd"),
    HookEvent::plain("PermissionRequest"),
    HookEvent::plain("PermissionResult"),
    HookEvent::plain("StopFailure"),
    HookEvent::plain("PreCompact"),
    HookEvent::plain("PostCompact"),
    HookEvent::plain("SessionTitle"),
];

/// 落点是数据目录下的 `plugin/` 子目录——该子目录**未必存在**（用户没装过插件就没有它），
/// 故 `write_atomic` 会按需建出父目录。
///
/// `MissingConfig::CreateFrom("")`：文件不存在＝还没接线，从空文本起生成即可。这与 kimi 的
/// 「配置缺失＝没登录，拒绝创建」不同——那是**用户的**文件，而这个文件从来只有 meowo 会写。
static HOOKS: HookSpec = HookSpec {
    config_rel: "plugin/meowo-reporter.ts",
    format: ConfigFormat::OpencodeTs,
    missing: MissingConfig::CreateFrom(""),
    events: &EVENTS,
    // 这两项在 OpencodeTs 下不参与「渲染命令行」（插件里 spawn 的是 argv 数组，不拼字符串），
    // 但仍是认领语义的一部分：`--provider opencode` 与模板里的 argv 一致。
    command: CommandSpec {
        quote_exe: false,
        with_provider: true,
        ps_call_operator: false,
    },
};

/// opencode 是 **bun 编译出的原生二进制**（实测 1.17.20：npm 包的 `bin` 直指 `bin/opencode.exe`，
/// 184 MB，postinstall 拉平台包）。所以不要 node 包装，也因此有个干净的进程名可查。
static LAUNCH: LaunchSpec = LaunchSpec {
    stem: crate::catalog::OPENCODE.detect_cmd,
    candidates: &[
        // npm 全局（实测 Windows）：%APPDATA%\npm\node_modules\opencode-ai\bin\opencode.exe
        LaunchCandidate::Exe {
            root: Root::Env("APPDATA"),
            sub: "npm/node_modules/opencode-ai/bin",
        },
        LaunchCandidate::Exe {
            root: Root::Env("USERPROFILE"),
            sub: "AppData/Roaming/npm/node_modules/opencode-ai/bin",
        },
        // 官方 `curl -fsSL https://opencode.ai/install | bash` 的落点。
        LaunchCandidate::Exe {
            root: Root::Home,
            sub: ".opencode/bin",
        },
        // brew / scoop / AUR 等：交给 PATH。
        LaunchCandidate::OnPath,
    ],
};

/// 数据目录＝**配置目录**（插件往这里放），不是 `~/.local/share/opencode`（那里只有 SQLite 库）。
///
/// Windows 上同样是 `~/.config/opencode`——opencode 用 `xdg-basedir`，而那个包没有 Windows 特判，
/// 于是 `%APPDATA%` 完全不参与。这一条**已实测**（1.17.20 首次运行即建出 `C:\Users\<u>\.config\opencode`），
/// 别想当然地改成 AppData。
/// opencode（Bun 编译）的代理支持，实测二进制：Bun 运行时的 fetch 认 `HTTP_PROXY`/`HTTPS_PROXY`/
/// `NO_PROXY`（大小写都在）。
///
/// **SOCKS 不声明**：二进制里 `SocksProxyAgent` 仅 3 处、未见接到主 API 请求上——宁可只认稳的 HTTP
/// 代理，也不给一个可能静默失效的 socks（填错的代价就是「设了却连不上」，那正是最该避免的）。
/// 只认环境变量（`config_env=false`）。
static PROXY: crate::proxy::ProxySpec = crate::proxy::ProxySpec {
    socks: false,
    config_env: false,
    http_keys: &["HTTPS_PROXY", "HTTP_PROXY"],
    socks_keys: &[],
};

static VARIANTS: [Variant; 1] = [Variant {
    tag: "stable",
    data_dir: DataDirSpec {
        env: Some("OPENCODE_CONFIG_DIR"),
        env_suffix: "",
        // `~/.opencode` 也在 opencode 的配置目录搜索链上（`config/paths.ts`），作次选。
        candidates: &[".config/opencode", ".opencode"],
    },
    hooks: &HOOKS,
    auth: Some(&AUTH),
    launch: &LAUNCH,
    preflight_trust: true,
}];

pub struct Opencode;

// ═══ API 中转 ═══
//
// opencode 天生就是「自带 provider」的：中转＝往它的配置里加一个自定义 provider。它没有 kimi 那种
// 单一 base_url 环境变量，但认 **`OPENCODE_CONFIG_CONTENT`**——一段内联 JSON 配置，与磁盘上的配置
// （及 `plugin/` 下自动加载的 reporter 插件）**合并**，不是替换（实测：设了它跑 `opencode models`，
// 自定义 provider 的模型如实列出，reporter 插件照常在）。
//
// 于是 launch_env 只回一个环境变量：一段声明了自定义 provider（baseURL + apiKey + 模型）并把默认
// `model` 指向它的 JSON。协议决定用哪个 ai-sdk 适配包：OpenAI 兼容端点用 `@ai-sdk/openai-compatible`，
// Anthropic 格式用 `@ai-sdk/anthropic`（二进制里这两个包名各出现 200+ / 90+ 次，是它内置支持的）。
// key 走 `options.apiKey`，ai-sdk 按包各自加正确的鉴权头（openai→Bearer、anthropic→x-api-key），
// 不必我们操心。

struct OpencodeRelay;
static RELAY: OpencodeRelay = OpencodeRelay;
static RELAY_PROTOCOLS: [crate::RelayOption; 2] = [
    crate::RelayOption {
        value: "openai",
        label: "OpenAI 兼容",
    },
    crate::RelayOption {
        value: "anthropic",
        label: "Anthropic Messages",
    },
];
static RELAY_AUTH: [crate::RelayOption; 1] = [crate::RelayOption {
    value: "bearer",
    label: "Bearer Token",
}];
static RELAY_SUGGESTIONS: [crate::RelaySuggestionGroup; 2] = [
    crate::RelaySuggestionGroup {
        protocol: "openai",
        models: &["gpt-5.4", "gpt-5.3-codex"],
    },
    crate::RelaySuggestionGroup {
        protocol: "anthropic",
        models: &["claude-sonnet-5", "claude-opus-4-8"],
    },
];

impl crate::RelayCap for OpencodeRelay {
    fn ui(&self) -> crate::RelayUi {
        crate::RelayUi {
            protocols: &RELAY_PROTOCOLS,
            auth_modes: &RELAY_AUTH,
            default_protocol: "openai",
            default_auth: "bearer",
            suggestions: &RELAY_SUGGESTIONS,
            env_options: &[],
        }
    }
    fn launch_env(&self, config: crate::RelayConfig<'_>, key: &str) -> Vec<(String, String)> {
        let npm = if config.protocol == "anthropic" {
            "@ai-sdk/anthropic"
        } else {
            "@ai-sdk/openai-compatible"
        };
        let model = config.model.trim();
        let base = config.base_url.trim().trim_end_matches('/');
        // 账号选定的模型是默认，中转报出来的其余模型一并声明，会话里才能切换。
        let mut models = serde_json::Map::new();
        for name in crate::profile_model_list(config) {
            let row = config.models.iter().find(|row| row.id == name);
            let label = row.map(|row| row.label.as_str()).filter(|s| !s.is_empty()).unwrap_or(&name);
            let mut info = serde_json::json!({ "name": label });
            // OpenCode 的 OpenAI 适配器按 variants.<档位>.reasoningEffort 取值，见 opencode_http 真机探针。
            if let Some(row) = row.filter(|row| config.protocol == "openai" && !row.efforts.is_empty()) {
                for level in &row.efforts {
                    info["variants"][level] = serde_json::json!({ "reasoningEffort": level });
                }
            }
            models.insert(name, info);
        }
        if models.is_empty() {
            models.insert(model.to_string(), serde_json::json!({ "name": model }));
        }
        // 用 serde_json 组装，base_url/model/key 里的特殊字符自动转义（都可能来自用户输入）。
        let content = serde_json::json!({
            "$schema": "https://opencode.ai/config.json",
            "provider": {
                "meowo-relay": {
                    "npm": npm,
                    "name": "Meowo Relay",
                    "options": { "baseURL": base, "apiKey": key },
                    "models": models
                }
            },
            "model": format!("meowo-relay/{model}")
        });
        vec![("OPENCODE_CONFIG_CONTENT".into(), content.to_string())]
    }
    fn augment_argv(
        &self,
        _config: crate::RelayConfig<'_>,
        _has_secret: bool,
        argv: Vec<String>,
    ) -> Vec<String> {
        argv // 模型经配置内容的默认 model 指定，不改 argv
    }
    fn api_profiles(&self) -> bool {
        true
    }
    fn model_request(&self, config: crate::RelayConfig<'_>) -> crate::RelayModelRequest {
        crate::RelayModelRequest {
            base_omits_v1: false,
            auth: if config.protocol == "anthropic" {
                crate::RelayModelAuth::ApiKey
            } else {
                crate::RelayModelAuth::Bearer
            },
            anthropic_version: config.protocol == "anthropic",
        }
    }
}

/// 对话界面：`opencode acp`，ACP sessionId 就是
/// opencode.db 里的会话 id，对话页照旧读物化后的记录，恢复用 `--session`。
/// - `OPENCODE_CLIENT=acp`；`OPENCODE_ENABLE_QUESTION_TOOL=false`：1.x 的提问工具在 ACP 下答不了（Orca 注释）。
/// - 最低 1.18.31（Orca `acp-minimum-versions.ts`）。
/// - 没有权限 mode：请求批准 = 每个权限请求弹卡；完全访问 = 宿主逐条直接允许（Orca 注释「No bypass flag;
///   full access approves permission requests individually」）。
static ACP: crate::acp::AcpLaunchSpec = crate::acp::AcpLaunchSpec {
    args: &["acp"],
    env: &[("OPENCODE_CLIENT", "acp"), ("OPENCODE_ENABLE_QUESTION_TOOL", "false")],
    min_version: "1.18.31",
    modes: crate::acp::AcpModes {
        ask: None,
        accept_edits: None,
        auto: None,
        full_access: None,
    },
    full_access_args: &[],
    full_access_answers_requests: true,
    extra_client_capabilities: r#"{"elicitation":{"form":{}}}"#,
    withheld_commands: &[],
    // OpenCode 1.19.5 的 session/new 报 mode 配置项 build / plan（agents/probes/acp-opencode.txt），
    // 和 agent 栏的档 id 一致。
    plan_option: Some("agent"),
    dialect: crate::acp::AcpDialect::Opencode,
};

impl AgentPlugin for Opencode {
    fn profile_model_id(&self, model: &str) -> String {
        format!("meowo-relay/{model}")
    }

    /// 对话里 `/plan` 切到 plan agent（ACP mode 配置项，见 `AcpLaunchSpec::plan_option`）。
    fn chat_host_commands(&self) -> crate::chat_ui::ChatHostCommands {
        use crate::chat_ui::{ChatHostCommands, ChatModeCommand};
        ChatHostCommands {
            modes: &[ChatModeCommand { name: "plan", option: "agent", choice: "plan" }],
            usage: false,
        }
    }

    fn acp(&self) -> Option<&'static crate::acp::AcpLaunchSpec> {
        Some(&ACP)
    }

    /// 对话界面改走 OpenCode 原生 HTTP + SSE 服务（`opencode serve`），解锁回合中直发
    /// `prompt_async`、原生 `question.asked` 交互、图片多模态附件与 `/revert` 撤回。
    fn chat_protocol(&self) -> Option<crate::acp::ChatProtocol> {
        Some(crate::acp::ChatProtocol::OpencodeHttp)
    }

    /// 对话界面里 agent 的提问（ACP `elicitation/create` 表单、Antigravity 的 `interaction_` 请求）由宿主
    /// 做成提问卡（acp/session.rs），走 broker 的提问通道作答。终端会话不经这条路。
    fn broker_question(&self) -> Option<&'static crate::caps::BrokerQuestionCap> {
        Some(&crate::caps::BrokerQuestionCap)
    }

    /// 工作目录外的路径由 `permission.external_directory` 管，默认询问；按 glob 放行 Lead 目录和工作区目录。
    fn dir_grant(&self, dirs: &[&std::path::Path], _env: &[(String, String)]) -> Option<crate::lead_paths::LeadDirGrant> {
        let rules: serde_json::Map<String, serde_json::Value> = dirs
            .iter()
            .map(|dir| (format!("{}/**", dir.to_string_lossy().replace('\\', "/")), serde_json::json!("allow")))
            .collect();
        Some(crate::lead_paths::LeadDirGrant::InlineConfig(
            serde_json::json!({ "permission": { "external_directory": rules } }),
        ))
    }


    fn id(&self) -> AgentId {
        id::OPENCODE
    }
    /// 用量只查 OpenCode Go 的额度（见 account.rs），Orca 也这么叫。
    fn usage_name(&self) -> &'static str {
        "OpenCode Go"
    }
    fn lead(&self) -> Option<&'static dyn crate::lead_install::LeadCap> {
        Some(&lead::CAP)
    }
    fn variants(&self) -> &'static [Variant] {
        &VARIANTS
    }
    /// Meowo 的 MCP 服务器（发图 + 面板浏览器）怎么交给它（见 [`crate::McpAttach`]）。
    /// 1.19.5 源码取证（opencode.exe 内嵌 JS，2026-11-20）：`OPENCODE_CONFIG_CONTENT` 与磁盘配置深合并、
    /// 优先级高于全局与项目配置；MCP 子进程环境 = `{...process.env, ...environment}`（令牌随继承环境走）；
    /// MCP 工具名 `<服务器>_<工具>`；权限规则后写的胜出，默认 `"*": "allow"`——所以只需显式写
    /// `meowo_send_image: allow`（用户若全局改成 ask 也照样免审批）和 `meowo_browser_evaluate: ask`。
    fn mcp_attach(&self) -> Option<crate::McpAttach> {
        Some(crate::McpAttach::InlineConfigEnv {
            env: "OPENCODE_CONFIG_CONTENT",
        })
    }
    /// `opencode --session <id>`（`--continue` 是「续最近一个」，不接 id，表达不了「恢复指定会话」）。
    /// 原生 TUI 同进程也启动 HTTP server，attach/API 可让多个 session 并行；
    /// 不能仅因命令行没有 serve 就推断此进程只属于当前卡片（opencode 1.19.3 server/attach 设计）。
    fn process_scope(&self, argv: &[String]) -> crate::registry::ProcessScope {
        if !argv
            .first()
            .is_some_and(|executable| self.owns_process(executable))
        {
            crate::registry::ProcessScope::Unknown
        } else {
            crate::registry::ProcessScope::Shared
        }
    }
    /// `--session <id> --fork`：继续时分叉（`opencode --help`，1.19.3）。
    fn fork_mode(&self) -> Option<crate::ForkMode> {
        Some(crate::ForkMode::Args {
            before: &["--session"],
            after: &["--fork"],
        })
    }
    /// opencode 的切模型命令是 **`/models`**(复数,弹选择器;没有 `/model`——下方
    /// slash_commands 的注释与 registry 测试都钉着这一事实,此前这里却声明成 `/model`,
    /// 发出去是 unknown command,模型按钮 20 秒识别窗白等)。菜单不接受内联参数,故无
    /// model_presets;其全屏选择器的形态未经真机取证,识别不到时 GUI 会给「去终端」横幅。
    fn model_menu_command(&self) -> Option<&'static str> {
        Some("/models")
    }
    /// `opencode models` 直接把完整清单打到 stdout（每行一个 `provider/model`，实测
    /// 2026-08-06 / 1.18.14）。不经 TUI 菜单、一问就有，还不打扰正在跑的会话。
    fn model_list_command(&self) -> Option<&'static [&'static str]> {
        Some(&["models"])
    }
    /// 带 `--verbose` 才有显示名与思考档（variants），离线可用（设了
    /// OPENCODE_DISABLE_MODELS_FETCH=1 也能跑，research-codex-opencode §1）。
    fn model_catalog_command(&self) -> Option<&'static [&'static str]> {
        Some(&["models", "--verbose"])
    }
    /// 项目里的 opencode.json 可以另配 provider，清单按目录分开缓存。
    fn model_catalog_reads_project(&self) -> bool {
        true
    }
    fn parse_model_catalog_output(&self, output: &str) -> Vec<crate::ModelCatalogEntry> {
        models::parse_models_verbose(output)
    }
    /// 1.19.5 没有「设 TUI 当前模型」的服务端接口：`/api/session/:id/model` 返回 204 但 TUI 底栏
    /// 不变、下一条仍用旧模型（oc2/oc3 实测）。唯一确定的路是 `POST /tui/open-models` 打开 TUI 自己的
    /// 模型对话框，再输入显示名回车（oc4 实测选中、底栏变、草稿保留）。恢复时 `--session` 会用最后一条
    /// 用户消息的模型盖掉 `-m`，所以 `-m` 只用于新会话。
    fn model_switch(&self) -> Option<crate::ModelSwitch> {
        Some(crate::ModelSwitch::TuiDialog)
    }
    fn model_launch_flag(&self) -> Option<&'static str> {
        Some("-m")
    }
    fn launch_defaults(
        &self,
        env: &[(String, String)],
        cwd: Option<&std::path::Path>,
    ) -> crate::LaunchDefaults {
        models::launch_defaults(env, cwd)
    }
    /// 用户自定义的 primary agent（`opencode agent list`），新建时以 `--agent <名>` 启动。
    fn dynamic_mode_choices(
        &self,
    ) -> Option<(&'static str, &'static [&'static str], &'static str)> {
        Some(("agent", &["agent", "list"], "--agent"))
    }
    fn parse_dynamic_mode_choices(&self, output: &str) -> Vec<crate::DynamicModeChoice> {
        models::parse_agent_list(output)
    }
    /// 新建会话的 agent（`--agent`，`opencode --help` 1.19.5）。会话里经 TUI 端口打开「Select agent」对话框
    /// 选中（oc5/oc6 实测底栏 `Build →  Plan`、草稿保留）；没有服务时退回 Tab 轮换（mode_controls）。
    /// 统一说法按 `GET /agent` 的权限规则（oc1 ev.json）与官方 agents 文档：build 规则 `* allow`，
    /// 只有越出工作区与读 .env 才问；plan 规则 `edit * deny`（只放行 .opencode/plans/*.md），
    /// 命令照样能跑。规则可被用户配置改写，这里说的是内置默认。
    fn launch_options(&self) -> &'static [crate::LaunchOption] {
        use crate::{Ask, LaunchChoice, LaunchOption, ModeSwitch, ModeTraits};
        static OPTIONS: [LaunchOption; 1] = [LaunchOption {
            id: "agent",
            default: "build",
            choices: &[
                LaunchChoice {
                    id: "build",
                    label: "build",
                    // 不传 --agent = 配置的 default_agent，缺省就是 build；配了别的时新建页按
                    // launch_defaults 预选那一档。
                    args: &[],
                    risk: false,
                    // 「The default agent. Executes tools based on configured permissions.」
                    traits: Some(ModeTraits::new(Ask::Risky, Ask::Risky, false)),
                    desc: Some("opencode.agent.build"),
                    server: None,
                },
                LaunchChoice {
                    id: "plan",
                    label: "plan",
                    args: &["--agent", "plan"],
                    risk: false,
                    // 「Plan mode. Disallows all edit tools.」
                    traits: Some(ModeTraits::new(Ask::Blocked, Ask::Risky, true)),
                    desc: Some("opencode.agent.plan"),
                    server: None,
                },
            ],
            switch: ModeSwitch::Dialog,
            resume_upgrade_only: false,
            in_session_only: false,
        }];
        &OPTIONS
    }
    /// 权限框（1.19.2 真机）：`△ Permission required` 标题 + 说明 + 横排选项
    /// `Allow once   Allow always   Reject`（⇆ 切换、Enter 确认）。插件桥上报的 permission.asked
    /// 只是观察事件，GUI 代为决定只能走屏幕。Enter = 默认焦点 Allow once、Esc = Reject 并停下
    /// 当前回合（两键均经 probe_tui_script 实测）。
    ///
    /// 横排选项按 `OptionRow` 文法拆成按钮（1.19.5 程序文件内嵌 JS 取证，2026-11-14）：
    /// 初始焦点在第一项，`right` 下一项、`return` 选中、`escape` = `reject`。此前横排选项不拆，
    /// 对话页只有「确认 / 取消」两颗钮，「Allow always」没有入口。
    ///
    /// 选 Allow always 不直接生效，先进「△ Always allow」确认页（正文 `This will allow … until
    /// OpenCode is restarted`，选项 `Confirm   Cancel`，Esc = Cancel 回到上一页）。1.19.5 真机
    /// 走了一遍：`→ 回车` 进确认页、Esc 回权限框（焦点回到第一项）、再 Esc 拒绝
    /// （tests/probe_tui_script.rs，2026-11-14）。确认页单列一条规则并标 `confirms`。
    fn attention_patterns(&self) -> &'static [crate::chat_ui::AttentionPattern] {
        &[
            crate::chat_ui::AttentionPattern {
                id: "opencode:command-approval",
                patterns: &[r"△ permission required"],
                last: true,
                details: crate::chat_ui::AttentionDetails::OptionRow,
                kind: crate::chat_ui::AttentionKind::Approval,
                confirms: None,
                // 选项角色（1.19.5 程序文件 `options:{once:"Allow once",always:"Allow always",reject:"Reject"}`）。
                // `Allow always` 只到 OpenCode 重启前有效（确认页原文 `until OpenCode is restarted`），
                // 一个会话就是一个进程，范围按本会话说。
                // 没有「说明并拒绝」：主会话里选 Reject 直接拒绝；带说明的 `Reject permission` 页只有
                // 子代理会话才进（同一段代码 `if(parentID) stage = "reject"`），没有真机走过，不声明。
                //
                // unparsed_keys：选项行还没画出来时，框一出现焦点恒在第一项（程序文件 `selected: 第一项`），
                // 回车就是 Allow once；Esc 是 `escapeKey: "reject"`，与焦点无关。两键都真机走过
                // （probe_tui_script、probe_approval，1.19.5）。
                options: &[
                    crate::chat_ui::AttentionOptionRule {
                        pattern: r"^allow once$",
                        role: crate::chat_ui::OptionRole::AllowOnce,
                        scope: None,
                        typed: None,
                    },
                    crate::chat_ui::AttentionOptionRule {
                        pattern: r"^allow always$",
                        role: crate::chat_ui::OptionRole::AllowPersistent,
                        scope: Some(crate::chat_ui::PersistScope::Session),
                        typed: None,
                    },
                    crate::chat_ui::AttentionOptionRule {
                        pattern: r"^reject$",
                        role: crate::chat_ui::OptionRole::Deny,
                        scope: None,
                        typed: None,
                    },
                ],
                // 只留拒绝：Esc 与焦点无关。回车选的是焦点项，而焦点只用底色表示、文本里看不出，用户在终端里
                // 动过方向键之后回车可能落到 Allow always 或 Reject 上（第二轮审查 2026-11-15），所以不给。
                unparsed_keys: &[crate::chat_ui::RoleKey {
                    role: crate::chat_ui::OptionRole::Deny,
                    input: "\x1b",
                }],
                notice: None,
                anchors: &[],
                tail_lines: None,
            },
            crate::chat_ui::AttentionPattern {
                id: "opencode:always-allow-confirm",
                patterns: &[r"△ always allow"],
                last: true,
                details: crate::chat_ui::AttentionDetails::OptionRow,
                kind: crate::chat_ui::AttentionKind::Choice,
                confirms: Some("opencode:command-approval"),
                options: &[],
                unparsed_keys: &[],
                notice: None,
                anchors: &[],
                tail_lines: None,
            },
        ]
    }
    /// 运行中按 Enter 即排队：消息带 QUEUED 标记挂在输入区上方，当前回合结束后自动执行
    /// （probe_tui_script 实测，1.19.2）。
    /// 输入框规格（这一家唯一的一份，见 chat_ui::ComposerSpec）。
    /// - 框体：2026-11-12 隔离无模型 PTY 实拍（target/lead-provider-probes/composer）。
    /// - 占位 `Ask anything… "…"` 是灰色，光标停在输入起点；真打出来的字光标在文末（1.19.5，
    ///   2026-11-14 probe_tui_script `cells`）。
    /// - 清空：默认 keybind `input_clear`（Ctrl-C，多行整段清；Ctrl-U 只清当前行且在行首不并行，
    ///   实测清不净）。回合进行中按，草稿清掉、回合照常继续（同日实拍，`--model opencode/big-pickle`
    ///   数到 900）。Ctrl-C 在空输入框上是退出，所以只在认出有字时按。
    fn composer(&self, version: Option<&str>) -> Option<crate::chat_ui::ComposerSpec> {
        if !crate::lead_install::version_at_least(version, (1, 19, 3)) {
            return None;
        }
        Some(crate::chat_ui::ComposerSpec {
            prompt_footer: false,
            // 一轮之后、`--session` 打开后的空输入框只剩 `  ┃`（不带占位，去尾空格后是 `┃`；真机高 1，
            // evidence/round3/opencode o1-idle-after-turn、N6opencode-1-opened）。这种行的捕获不是真实输入列，
            // 严格确认（confirmComposerEmpty 比光标列）会按认不出处理，只用于判空。
            input_start_pattern: r"^(\s*┃  |\s*┃$)",
            top_pattern: r"^\s*┃\s*$",
            bottom_pattern: r"^\s*╹▀+\s*$",
            row_pattern: r"^\s*┃(.*)$",
            prompt_prefix: "",
            tail_rows: 2,
            tail_pattern: Some(r"^\s*┃\s+\S.* · .+$"),
            // 窄窗里占位文字自己会折行：60 列时 `Ask anything… "What is the tech stack of this` /
            // `project?"` 占两行（1.19.5，tests/probe_draft_fidelity.rs，2026-11-15）。只认单行的话空输入框
            // 被当成有草稿，发送被拦下。所以词与词之间按任意空白认，引号里允许换行。
            empty_pattern: r#"^(?:Ask\s+anything…(?:\s+"[^"]*")?)?$"#,
            suggestion_placeholder: false,
            send_requires_recognition: true,
            stash: None,
            clear_inputs: &["\x03"],
            clear_rounds: 1,
            clear_while_running: true,
            alt_modes: &[],
            // 草稿保真（1.19.5 真机，tests/probe_draft_fidelity.rs，2026-11-14）：
            // - 粘贴占位 `[Pasted ~3 lines]`：3 行的小粘贴就折，5120 字单行是 `[Pasted ~1 lines]`
            //   （程序文件里的模板 `[Pasted ~${n} lines]`）。图片占位没有实拍，按宽的认。
            // - 超出可视高度不画任何标记：45 行草稿在 40 行的终端里只画最后 13 行。上限是
            //   `max(6, floor(终端行数 / 3))`（程序文件原文 `prompt?.max_height??Math.max(6,Math.floor(F().height/3))`），
            //   取下限 6。用户在配置里把 `prompt.max_height` 调到 6 以下时这条规则不成立。
            // - 首页布局实拍：底边右端在第 98 列，正文最多 70 格（从第 26 列起），离底边右端 2 格，按词折行。
            //   会话内的布局（框靠左、变宽）没有实拍，多留 2 格。
            fidelity: Some(crate::chat_ui::ComposerFidelity {
                paste_pattern: r"\[Pasted ~\d+ lines\]|\[[Ii]mage[^\]\r\n]*\]",
                overflow_pattern: None,
                overflow_rows: Some(6),
                overflow_height: None,
                wrap_edge: crate::chat_ui::ComposerWrapEdge::Border,
                wrap_inset: 4,
            }),
        })
    }

    /// QUEUED 标记挂在输入区上方，当前回合结束后自动执行（probe_tui_script，1.19.2）。
    fn queue_delivery(&self) -> Option<crate::chat_ui::QueueDelivery> {
        Some(crate::chat_ui::QueueDelivery::TurnEnd)
    }
    /// 1.19.3 真机取证（tests/probe_opencode_undo.rs）：`/undo` 不收参数、一次撤最近一轮；
    /// 库里只在 session.revert 记回退点（导出按它截断，见 store.rs），下次发言才真删；工作区
    /// 文件按快照一并回滚（连 agent 没碰过的文件也回到当时的样子）；原文放回它自己的输入框，
    /// 清它用输入框规格里的清空键（见 composer）。
    fn undo_control(&self) -> Option<crate::chat_ui::UndoControl> {
        Some(crate::chat_ui::UndoControl {
            command: "/undo",
            count_arg: false,
            restores_files: true,
            reject_pattern: None,
            returns_input: true,
            menu: None,
        })
    }
    /// Tab = 默认 keybind `agent_cycle`，在 primary agent（build ⇄ plan）间轮换，输入框下方
    /// 「Build · <模型>」行随之重绘（增量流去掉光标定位后连成 "Plan · Claude…"）。标记带上
    /// ` · ` 分隔：单认 build/plan 太容易撞正文。用户自定义的 primary agent 也会进轮换，
    /// 派生菜单只列内置两档，绕一圈切不到时前端会说明。
    fn mode_controls(&self) -> &'static [crate::ModeControl] {
        static MARKERS: [crate::ModeScreenMarker; 2] = [
            crate::ModeScreenMarker {
                marker: "build · ",
                value: "build",
            },
            crate::ModeScreenMarker {
                marker: "plan · ",
                value: "plan",
            },
        ];
        static MODES: [crate::ModeControl; 1] = [crate::ModeControl {
            dimension: "agent",
            menu_command: None,
            cycle_input: Some("\t"),
            options: &[],
            screen_markers: &MARKERS,
        }];
        &MODES
    }
    /// `@绝对路径 正文` 提交后模型读得到该文件（实测 1.19.2）。只有提及、没有正文时回车会被
    /// @ 补全框（"No matching items"）吃掉，补空格也不收——这一形态由前端统一退回指令文本。
    fn attachment_mention(&self, version: Option<&str>) -> bool {
        super::mention_when_version_known(version)
    }
    /// Ctrl-V 读系统剪贴板原生附加图片，输入框落出 `[Image N]`（没有 #）；提交后模型答对了
    /// 测试图的颜色（probe_tui_script 实测 1.19.2）。粘贴键用默认的 Ctrl-V。
    fn clipboard_image_paste(&self, version: Option<&str>) -> Option<&'static str> {
        version.map(|_| r"\[Image \d")
    }
    /// CLI 漂移检查的手工声明部分（正则规则的样例、旧版兼容与运行时拼接的字面量），见 cli_text.rs。
    fn cli_text_deps(&self) -> &'static [crate::cli_text::CliTextDep] {
        cli_text::DEPS
    }
    /// opencode 的切模型命令是 `/models`（复数，弹选择器），没有 `/model`/`/status`/`/clear`
    /// ——清上下文对应 `/new`。此前前端的通用 fallback 把这三个都补给它了。
    /// opencode：配置目录下 `{skill,skills}/`、`{command,commands}/`、`{agent,agents}/`、
    /// `{plugin,plugins}/`（取自其二进制里的 glob），共享的 `~/.agents/skills`，
    /// 以及 `opencode.json(c)` 的 `mcp`。
    fn extensions(
        &self,
        inst: &crate::variant::Installation,
    ) -> Vec<crate::extensions::ExtensionGroupDto> {
        use crate::extensions::{self as ext, ExtensionKind};
        let dir = &inst.data_dir;
        let config = ["opencode.jsonc", "opencode.json"]
            .iter()
            .map(|name| dir.join(name))
            .find(|path| path.is_file());
        let parsed = config.as_deref().and_then(ext::read_json);
        [
            ext::first_dir(dir, &["skill", "skills"]).and_then(|d| ext::skills_group(&d, false)),
            ext::shared_agent_skills(),
            config.as_deref().and_then(|path| {
                ext::mcp_group_from_json(path, parsed.as_ref().and_then(|c| c.get("mcp")))
            }),
            ext::first_dir(dir, &["command", "commands"])
                .and_then(|d| ext::markdown_group(&d, ExtensionKind::Command)),
            ext::first_dir(dir, &["agent", "agents"])
                .and_then(|d| ext::markdown_group(&d, ExtensionKind::Agent)),
            ext::first_dir(dir, &["plugin", "plugins"])
                .and_then(|d| ext::opencode_plugins_group(&d)),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// 1.19.3 起 TUI 命令表里没有 `/share` 了（opencode.exe 内嵌 JS 的 slashName / slash 全表
    /// 无 share，只剩 `command.session.share` 的翻译串；research-cli-drift O2，2026-11-12），
    /// 补全给出它就是一条发出去没反应的命令。`/init` 来自服务端默认命令（`INIT:"init"`），仍在。
    fn compact_command(&self) -> Option<&'static str> {
        Some("/compact")
    }

    fn slash_commands(&self) -> &'static [&'static str] {
        &[
            "/compact", "/exit", "/help", "/init", "/models", "/new", "/undo",
        ]
    }
    /// 自定义命令：`<配置目录>/command/*.md`（我们的 data_dir 正是它的配置目录）+ 项目级
    /// `.opencode/command/`。嵌套目录的命名语义未验证过 → 只收顶层，宁可少收也不编造名字。
    fn custom_commands(&self) -> Option<&'static crate::CustomCommandSpec> {
        static SPEC: crate::CustomCommandSpec = crate::CustomCommandSpec {
            user_dir: Some("command"),
            project_dir: Some(".opencode/command"),
            ext: "md",
            namespace_sep: None,
        };
        Some(&SPEC)
    }
    /// 一键安装：
    /// - **Unix**：官方引导脚本 `https://opencode.ai/install`（bash；它自己按平台拉预编译二进制）。
    /// - **Windows**：官方脚本是 bash，装不了；走 npm（`opencode-ai` 的 postinstall 拉平台包）。
    fn install_script(&self, windows: bool) -> Option<crate::install::InstallScript> {
        Some(if windows {
            crate::install::InstallScript::Command {
                body: "npm install -g opencode-ai",
                unix_shell: "bash",
            }
        } else {
            crate::install::InstallScript::Fetch {
                url: "https://opencode.ai/install",
                unix_shell: "bash",
            }
        })
    }
    fn telemetry(&self) -> Option<&'static dyn crate::caps::TelemetryCap> {
        Some(&telemetry::TELEMETRY)
    }

    fn account(&self) -> Option<&'static dyn crate::account::AccountCap> {
        Some(&account::ACCOUNT)
    }
    fn profile(&self) -> Option<&'static crate::profile::ProfileSpec> {
        Some(&PROFILE)
    }
    fn proxy(&self) -> Option<&'static crate::proxy::ProxySpec> {
        Some(&PROXY)
    }
    fn relay(&self) -> Option<&'static dyn crate::RelayCap> {
        Some(&RELAY)
    }
    /// **上下文占用不支持**：opencode 没声明 telemetry（其会话 token 在它自己的 SQLite 库里，
    /// 不经 hook 负载给出），meowo 这侧拿不到——如实标注「不支持」，不留空白。
    fn provides_context(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::EnsureOutcome;
    use crate::RelayCap;

    /// 代理：认 HTTP 代理（HTTPS_PROXY/HTTP_PROXY）；**不支持 SOCKS**——给 socks 串时 env_for
    /// 返回空，绝不写一个它不认识的代理让请求静默连不上。
    #[test]
    fn proxy_accepts_http_but_rejects_socks() {
        let http = PROXY.env_for("http://127.0.0.1:7890");
        assert!(http.iter().any(|(k, _)| *k == "HTTPS_PROXY"));
        assert!(PROXY.accepts("socks5://h:1").is_err());
        assert!(PROXY.env_for("socks5://127.0.0.1:1080").is_empty());
    }

    /// 中转：只回一个 `OPENCODE_CONFIG_CONTENT`，内容是一段声明自定义 provider 并把默认 model
    /// 指向它的 JSON。协议决定 ai-sdk 适配包。
    #[test]
    fn relay_injects_custom_provider_config() {
        let cfg = crate::RelayConfig {
            base_url: "https://relay.example/v1/",
            model: " gpt-5.4 ",
            protocol: "openai",
            auth: "bearer",
            env_options: &[],
            models: &[],
        };
        let env = RELAY.launch_env(cfg, "sk-key");
        assert_eq!(env.len(), 1);
        assert_eq!(env[0].0, "OPENCODE_CONFIG_CONTENT");
        let v: serde_json::Value = serde_json::from_str(&env[0].1).expect("合法 JSON");
        let p = &v["provider"]["meowo-relay"];
        assert_eq!(p["npm"], "@ai-sdk/openai-compatible");
        assert_eq!(p["options"]["baseURL"], "https://relay.example/v1"); // 尾斜杠去掉
        assert_eq!(p["options"]["apiKey"], "sk-key");
        assert_eq!(p["models"]["gpt-5.4"]["name"], "gpt-5.4"); // model 已 trim
        assert_eq!(v["model"], "meowo-relay/gpt-5.4");
    }

    /// API 账号：中转的其余模型一并声明，默认仍是账号选定的那个。
    #[test]
    fn relay_declares_every_account_model() {
        let mut other = crate::RelayModel::new("a", "Alpha");
        other.efforts = vec!["low".into(), "high".into()];
        let models = vec![other, crate::RelayModel::new("b", "b")];
        let cfg = crate::RelayConfig {
            base_url: "https://r",
            model: "b",
            protocol: "openai",
            auth: "bearer",
            env_options: &[],
            models: &models,
        };
        let env = RELAY.launch_env(cfg, "k");
        let v: serde_json::Value = serde_json::from_str(&env[0].1).unwrap();
        let declared = v["provider"]["meowo-relay"]["models"].as_object().unwrap();
        assert_eq!(declared.len(), 2);
        assert_eq!(declared["a"]["name"], "Alpha");
        assert_eq!(declared["a"]["variants"]["high"]["reasoningEffort"], "high");
        assert!(declared["b"].get("variants").is_none());
        assert_eq!(v["model"], "meowo-relay/b");
    }

    /// anthropic 协议换适配包（openai-compatible → anthropic）。
    #[test]
    fn relay_switches_sdk_package_by_protocol() {
        let cfg = crate::RelayConfig {
            base_url: "https://r",
            model: "claude-sonnet-5",
            protocol: "anthropic",
            auth: "bearer",
            env_options: &[],
            models: &[],
        };
        let env = RELAY.launch_env(cfg, "k");
        let v: serde_json::Value = serde_json::from_str(&env[0].1).unwrap();
        assert_eq!(v["provider"]["meowo-relay"]["npm"], "@ai-sdk/anthropic");
    }

    /// 生成的插件里真正 `hook_event_name` 的那几个，必须与 [`EVENTS`] 声明的完全一致。
    ///
    /// 这条绊线守的是一个静默故障：模板里加了个事件却忘了写进 EVENTS，`has_reporter` 之类按表
    /// 判断的逻辑就会与实际行为脱节；反过来（表里有、模板不发）则是声明了一个永远不会到来的事件。
    #[test]
    fn template_emits_exactly_the_declared_events() {
        let plugin_src = match HOOKS.ensure_hooks("", "C:/x/meowo-reporter.exe", "opencode") {
            EnsureOutcome::Changed(s) => s,
            other => panic!("空文本应生成插件，实得 {other:?}"),
        };
        for ev in EVENTS {
            assert!(
                plugin_src.contains(&format!("hook_event_name: \"{}\"", ev.name)),
                "模板没发 {}，但 EVENTS 声明了它",
                ev.name
            );
        }
        // 反向：模板里出现的 hook_event_name 不能多于 EVENTS。
        let emitted = plugin_src.matches("hook_event_name: \"").count();
        assert_eq!(emitted, EVENTS.len(), "模板发的事件数与 EVENTS 不符");
    }

    /// 接线产物落在 `plugin/` 子目录里，且认领能把 reporter 路径读回来（换路径即重写）。
    #[test]
    fn plugin_lands_under_plugin_subdir_and_roundtrips() {
        // lead_install 的测试会设 OPENCODE_CONFIG_DIR，不拿锁会串进来（红队 redteam-1 F9，3 次全量 1 次失败）。
        let _env = crate::env_guard();
        let home = std::env::temp_dir().join(format!("meowo-opencode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(crate::join_rel(&home, ".config/opencode")).unwrap();

        let inst = VARIANTS[0]
            .probe(id::OPENCODE, &home)
            .expect("配置目录在 → 应命中");
        assert_eq!(
            inst.config_path(),
            crate::join_rel(&home, ".config/opencode")
                .join("plugin")
                .join("meowo-reporter.ts")
        );
        assert!(inst.is_configured());

        // 生成 → 已接入；SessionStart 是 has_reporter 的判据。
        let reporter = "C:/x/meowo-reporter.exe";
        let src = match HOOKS.ensure_hooks("", reporter, "opencode") {
            EnsureOutcome::Changed(s) => s,
            other => panic!("期望 Changed，实得 {other:?}"),
        };
        assert!(HOOKS.has_reporter(&src, "opencode"));
        assert_eq!(
            HOOKS.claimed_reporter(&src, "opencode").as_deref(),
            Some(reporter)
        );
        assert_eq!(
            HOOKS.ensure_hooks(&src, reporter, "opencode"),
            EnsureOutcome::Unchanged
        );

        let _ = std::fs::remove_dir_all(&home);
    }

    /// 配置目录优先 `~/.config/opencode`，`~/.opencode` 作次选（两者都在 opencode 的搜索链上）。
    #[test]
    fn prefers_xdg_config_dir_over_dot_opencode() {
        // lead_install 的测试会设 OPENCODE_CONFIG_DIR，不拿锁会串进来（红队 redteam-1 F9，3 次全量 1 次失败）。
        let _env = crate::env_guard();
        let home = std::env::temp_dir().join(format!("meowo-opencode-dirs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);

        // 只有 ~/.opencode → 用它。
        std::fs::create_dir_all(home.join(".opencode")).unwrap();
        assert_eq!(
            VARIANTS[0].probe(id::OPENCODE, &home).unwrap().data_dir,
            home.join(".opencode")
        );

        // ~/.config/opencode 出现 → 抢先。
        let xdg = crate::join_rel(&home, ".config/opencode");
        std::fs::create_dir_all(&xdg).unwrap();
        assert_eq!(
            VARIANTS[0].probe(id::OPENCODE, &home).unwrap().data_dir,
            xdg
        );

        let _ = std::fs::remove_dir_all(&home);
    }

    /// npm 全局装的是**原生 exe**（不是 js），故 argv 就是它本身——不该混进 `node`。
    #[test]
    fn npm_global_yields_native_exe_not_node() {
        let home = std::env::temp_dir().join(format!("meowo-opencode-npm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let bin = crate::join_rel(&home, "AppData/Roaming/npm/node_modules/opencode-ai/bin");
        std::fs::create_dir_all(&bin).unwrap();
        let exe = bin.join(crate::exe_file_name("opencode"));
        std::fs::write(&exe, b"").unwrap();

        let _env = crate::env_guard();
        std::env::remove_var("APPDATA");
        std::env::set_var("USERPROFILE", &home);

        let argv = LAUNCH.probe(None, Some(&home)).expect("exe 在 → 应命中");
        assert_eq!(argv, vec![exe.to_string_lossy().into_owned()]);
        assert_ne!(argv[0], "node");

        let _ = std::fs::remove_dir_all(&home);
    }

    /// 凭据**不在 data_dir 底下**：插件落配置目录（`~/.config/opencode`），凭据在数据目录
    /// （`~/.local/share/opencode/auth.json`）。若按「相对 data_dir」解析，就会去
    /// `~/.config/opencode/auth.json` 找一个永远不存在的文件——登录态于是恒为「未登录」，
    /// 登录按钮永远不消失。
    #[test]
    fn credentials_live_in_the_data_dir_not_the_config_dir() {
        let _env = crate::env_guard();
        let home = std::env::temp_dir().join(format!("meowo-oc-cred-{}", std::process::id()));
        std::env::set_var("USERPROFILE", &home);
        std::env::set_var("HOME", &home);
        // OPENCODE_CONFIG_DIR 若被真实环境设过，会改写 data_dir，干扰断言。
        std::env::remove_var("OPENCODE_CONFIG_DIR");

        let inst = VARIANTS[0].installation_at(
            id::OPENCODE,
            crate::join_rel(&home, ".config/opencode"),
            Some(&home),
        );
        assert_eq!(
            inst.credentials_path(),
            Some(crate::join_rel(&home, ".local/share/opencode/auth.json")),
            "凭据该相对 home 解析，而不是拼到配置目录下"
        );
        // 登录入口：`opencode auth login`。
        let login = inst.login_argv().expect("opencode 有登录入口");
        assert_eq!(
            &login[login.len() - 2..],
            &["auth".to_string(), "login".to_string()]
        );
    }

    /// resume 是 `--session <id>`——写成 `--continue` 会拉起「最近一个会话」而不是点开的那个。
    #[test]
    fn resume_targets_the_given_session() {
        let _env = crate::env_guard();
        let argv = Opencode
            .resume_argv("ses_abc")
            .expect("声明了 resume 子命令");
        let n = argv.len();
        assert_eq!(
            &argv[n - 2..],
            &["--session".to_string(), "ses_abc".to_string()]
        );
    }
}
