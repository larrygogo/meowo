//! Agent 描述符：`list_agents()` 下发前端的每-agent 能力总览。
//!
//! 全部字段由插件声明推导（能力槽是否声明、`ProxySpec` 的形状），组装因此住在插件层——
//! 宿主只负责把它经 Tauri command 透传。图标与品牌色**不在此**：那是前端资产不是数据
//! （kimi 的 logo 是位图、claude 品牌橙分明暗两值，见 docs/architecture/agent-plugin.md）。

use crate::registry::AgentPlugin;

#[derive(Debug, Clone, serde::Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
pub struct AgentDescriptor {
    pub id: String,
    /// 产品名（"Claude Code" / "Kimi Code" / "Codex"）。**不翻译**——产品名没有译名。
    pub display_name: String,
    /// 用量状态条与面板上的名字（"Claude" / "Kimi" / "Antigravity"），照 Orca 叫服务名。不翻译。
    pub usage_name: String,
    /// 可执行是否装在本机（决定各处是否列出/可选它）。
    pub installed: bool,
    /// 这个 agent **能不能被套上代理**（＝插件是否声明了 `ProxySpec`）。
    ///
    /// 为 false 的 agent，设置页不给它代理行。没有这个字段时，前端只能给每个 agent 都画一行——
    /// 于是用户会给一个根本读不到代理配置的 agent 认真填上代理，然后对着「连不上」毫无线索地瞎试。
    /// 这正是网络分区最忌讳的失败模式：**静默不生效**。宁可不给入口，也不给一个假的。
    pub supports_proxy: bool,
    /// 代理能写进它**自己的配置文件**吗（＝`ProxySpec.config_env`）——从而不管由谁启动
    /// 都生效；false 则只覆盖 Meowo 拉起的会话，用户自己在终端敲命令时不走代理。
    pub proxy_covers_all_launches: bool,
    /// 支持 SOCKS 代理吗（＝`ProxySpec.socks`）。填错的后果是静默连不上，故设置页要
    /// 按它当场拒绝非法代理串，而不是等用户去猜。
    pub proxy_accepts_socks: bool,
    /// 这个 agent 有没有**账号概念**（＝插件是否声明了 account 能力槽）。
    ///
    /// 为 false 时，设置页与新建会话面板都不得显示登录态、也不得给出登录入口——它的
    /// `login_argv()` 是 `None`，按钮点下去只会得到一句「拉起登录失败」。
    ///
    /// 没有这个字段时，前端只能靠「账号查不出来」推断，而那与「真的没登录」长得一模一样：
    /// 当时没有账号概念的 agent（已移除的 gemini、早期的 opencode）因此被判成「未登录」，亮出一个必然失败的按钮。**给出走不通的入口，
    /// 比不给入口更糟**——用户会以为是自己的问题，反复去点。
    pub supports_account: bool,
    /// 有没有「对话界面」（＝插件声明了对话协议：ACP、Claude stream-json 或 Codex app-server，见
    /// [`crate::acp::ChatProtocol`]）。为 true 时设置页给出
    /// 「新会话用终端 / 对话界面」的选择；默认终端。
    #[serde(default)]
    pub supports_chat_ui: bool,
    /// 对话界面要求的最低 CLI 版本（见 [`crate::acp::ChatProtocol::min_version`]）。设置页拿已装版本
    /// 比：不够时不给切换，写「仅终端」并说要几版以上。
    #[serde(default)]
    pub chat_ui_min_version: Option<String>,
    /// Claude 兼容家族成员（见 [`crate::family`]）：设置页给「状态上报」开关，关掉即摘 hook、启动不再接
    /// （照 Orca 停用 agent 时 removeManagedAgentHooks）。深度档的 hook 是功能必需，不给开关。
    #[serde(default)]
    pub hook_toggle: bool,
    /// 这个 agent 能不能**用 API Key 登录**（＝插件声明了 `ApiKeyLoginCap`）。
    ///
    /// 通用能力，目前没有插件声明。给交互式登录走不通、又没有「输入 key」登录子命令的 CLI 用，
    /// 必须由 meowo 提供入口。最初为已移除的 gemini 插件引入（Google 停掉了个人版 Code Assist 的 OAuth）。
    /// 为 true 时，前端在未登录状态额外给出「填 API Key」输入。
    pub supports_api_key_login: bool,
    /// 有没有**交互式登录入口**（默认实况的 `login_argv()` 有值）。
    ///
    /// 与 `supports_account` 分开：antigravity 能读出账号和用量（凭据在系统凭据库），但 agy 没有登录
    /// 子命令，Meowo 拉不起登录——这时只显示账号，不给「登录」按钮。
    pub supports_login: bool,
    /// 有没有**登出办法**（登出命令，或可删的凭据文件）。antigravity 两样都没有，不给「退出登录」。
    pub supports_logout: bool,
    /// 这个 agent 能不能有**多个账号**（＝插件声明了 `ProfileSpec`）。
    ///
    /// false（antigravity：数据目录没有可覆盖的环境变量）→ 前端不给「添加账号」入口。「只有一个默认账号」
    /// 与「压根不支持多账号」在账号列表上长得一模一样（都只有一条），必须由后端如实说清，
    /// 否则会给一个点了必然报错的按钮。
    pub supports_profiles: bool,
    /// meowo 能否显示这个 agent 的**上下文占用**（贴纸上的百分比液柱）。
    ///
    /// 为 false（opencode：会话 token 在它自己库里，不经 hook）时，
    /// 前端显式标注「上下文占用：不支持」——不留空白让用户以为是 bug。
    pub supports_context: bool,
    /// 对话页能显示本会话的拆分用量。
    pub supports_token_usage: bool,
    /// 能按会话设「闲置时提前压缩」的门槛（见 [`crate::CompactionKnobs`]）。
    pub supports_idle_compact: bool,
    /// 能按会话设「自动压缩点」。
    pub supports_auto_compact: bool,
    /// 这个 agent 的会话历史能不能**导出交接**（＝transcript 能力槽 + `supports_chat()`）。
    ///
    /// 决定「切换引擎」入口的可见性：为 false（无结构化 transcript；现役五家都有）的
    /// 会话没有可交接的历史，跨 provider 切换只能以它为**目标**、不能以它为来源。
    /// 前端不得按 id 判断——这正是守卫测试盯着的那类分支。
    pub supports_chat_export: bool,
    /// 切换账号时，这个 agent 的**会话能不能跟着搬过去**（＝插件声明了 `CrossAccountSession`）。
    ///
    /// 为 true 时，恢复会把会话资料复制进目标账号目录，于是「切账号」对正在跑的会话也讲得
    /// 通——设置页据此在切换后问一句「要不要连运行中的会话一起重启」。为 false 的 agent
    /// 恢复时仍回到会话原本的账号，重启只会白杀一次进程、丢掉正在生成的回答，UI 因此连问
    /// 都不该问，覆盖面文案也照实说「仅对之后新建或恢复的会话生效」。
    ///
    /// 覆盖面是**插件声明的事实**、会随取证进展变（谁声明了看各插件的 `CROSS_ACCOUNT`，
    /// 有绊线测试钉着矩阵），前端不得按 id 反推。
    pub moves_sessions_across_accounts: bool,
    /// 账号间和默认账号共用的东西（插件 `ProfileSpec::topics`）。不支持多账号时为空。
    pub profile_shares: Vec<crate::profile::ShareTopic>,
    /// 新建会话的启动选项（选择 → CLI flag 映射，由插件声明）。空 = 面板不给选项栏。
    /// 前端只回传 choice id，翻译成 argv 在后端按这张表进行——用户输入进不了命令行。
    pub launch_options: &'static [crate::LaunchOption],
    /// 插件显式声明才存在；None 时前端不显示中转入口。
    pub relay: Option<crate::relay::RelayUi>,
    /// 账号列表能添加「API 账号」（插件 `RelayCap::api_profiles`）。为 true 时前端不再给全局
    /// 「接入方式」，API Key 只在账号列表里配。不要求支持多个登录账号：没有账号目录的家
    /// （antigravity）的 API 账号与默认账号共用数据目录，只多注入接入变量。
    pub supports_api_profiles: bool,
    /// API 账号的模型能否留空（插件 `RelayCap::api_model_optional`）。不能留空时账号的模型钉死会话模型。
    pub api_model_optional: bool,
    /// Meowo 发图工具（与面板浏览器）要登记进这个 agent 自己的配置文件，但那份文件 Meowo 读不懂
    /// （如用户手写坏了、或带注释的 JSONC，不能安全改写）时，这里是那份文件的路径；
    /// 设置页据此提示「没能接上发图工具」。接上了、或这家不靠配置文件接线时不出现。
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub mcp_config_unreadable: Option<String>,
    /// 官网或安装说明页。没装时设置页给「安装说明」链接。
    pub homepage: Option<String>,
    /// 本机这个平台上怎么装，见 [`InstallMode`]。
    pub install_mode: InstallMode,
}

/// 设置页「安装」按钮走哪条路。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "snake_case")]
pub enum InstallMode {
    /// Meowo 在后台装（深度档：直下或官方脚本，有进度、日志、取消）。
    App,
    /// 在看得见的终端里跑官方安装命令（见 [`crate::install_guide`]）。
    Terminal,
    /// 本平台没有官方命令，只给官网。
    Link,
}

impl InstallMode {
    /// `plugin` 在 `windows`（否则 POSIX）平台上的安装方式。
    pub fn of(plugin: &dyn AgentPlugin, windows: bool) -> Self {
        if plugin.direct_install().is_some() || plugin.install_script(windows).is_some() {
            Self::App
        } else if crate::install_guide::guide_for(plugin.id())
            .is_some_and(|guide| guide.command(windows).is_some())
        {
            Self::Terminal
        } else {
            Self::Link
        }
    }
}

impl AgentDescriptor {
    /// 由插件声明组装描述符。relay 需按已装变体门控（未装/变体不支持则不下发入口）。
    pub fn of(plugin: &'static dyn AgentPlugin) -> Self {
        let relay = plugin.relay().and_then(|cap| {
            let installation = plugin.resolve()?;
            cap.supports_variant(installation.variant_tag)
                .then(|| cap.ui())
        });
        Self {
            id: plugin.id().as_str().to_string(),
            display_name: plugin.display_name().to_string(),
            usage_name: plugin.usage_name().to_string(),
            installed: plugin.is_installed(),
            supports_proxy: plugin.proxy().is_some(),
            supports_chat_ui: plugin.chat_protocol().is_some(),
            chat_ui_min_version: plugin.chat_protocol().and_then(|p| p.min_version()).map(str::to_string),
            hook_toggle: crate::family::is_member(plugin.id().as_str()),
            // 没声明 ProxySpec 的 agent 这两项无意义（前端也不会给它代理行）。
            proxy_covers_all_launches: plugin.proxy().is_some_and(|spec| spec.config_env),
            proxy_accepts_socks: plugin.proxy().is_some_and(|spec| spec.socks),
            supports_account: plugin.account().is_some(),
            supports_api_key_login: plugin.api_key_login().is_some(),
            supports_login: plugin.resolve().is_some_and(|inst| inst.login_argv().is_some()),
            supports_logout: plugin
                .resolve()
                .is_some_and(|inst| inst.logout_plan().is_some()),
            supports_profiles: plugin.profile().is_some(),
            supports_context: plugin.provides_context(),
            supports_token_usage: plugin.reports_token_usage(),
            supports_idle_compact: plugin.compaction_knobs().supports_idle(),
            supports_auto_compact: plugin.compaction_knobs().supports_auto(),
            supports_chat_export: plugin
                .telemetry()
                .and_then(|telemetry| telemetry.transcript())
                .is_some_and(|spec| spec.supports_chat()),
            moves_sessions_across_accounts: plugin.cross_account_session().is_some(),
            profile_shares: plugin.profile().map(|p| p.topics.to_vec()).unwrap_or_default(),
            launch_options: plugin.launch_options(),
            supports_api_profiles: plugin.relay().is_some_and(|cap| cap.api_profiles()),
            api_model_optional: plugin.relay().is_some_and(|cap| cap.api_model_optional()),
            relay,
            mcp_config_unreadable: crate::mcp_config::unreadable(plugin.id().as_str()),
            homepage: crate::install_guide::guide_for(plugin.id()).map(|g| g.homepage.to_string()),
            install_mode: InstallMode::of(plugin, cfg!(windows)),
        }
    }
}
