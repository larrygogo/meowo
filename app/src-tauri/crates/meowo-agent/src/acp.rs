//! 每家 agent 的 ACP（Agent Client Protocol）启动声明，照 Orca `src/main/acp/launch/acp-launch-contract.ts`
//! 的 `AcpLaunchSpec`。
//!
//! ACP 在 Meowo 里是「对话界面」的后端（decisions D5，照 Orca）：默认仍是终端，用户在设置里把某家
//! 切到对话界面后，新会话由宿主拉起 `<cli> <args>` 子进程，在 stdio 上说 ACP，不起终端。
//! 声明了这个能力槽的 agent 才出现「对话界面」选项。

/// 界面上的权限档位到这家 agent 的 mode 值（`session/set_mode`）。照 Orca 的 `permissionModeConfig`。
#[derive(Debug, Clone, Copy)]
pub struct AcpModes {
    /// 需要时询问：权限请求弹卡片让人选。
    pub ask: &'static str,
    /// 自动放行编辑类操作。
    pub auto: &'static str,
    /// 完全放行。
    pub full_access: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct AcpLaunchSpec {
    /// 跟在可执行后面的参数（kimi：`acp`）。可执行沿用该 agent 的 LaunchSpec 解析结果。
    pub args: &'static [&'static str],
    /// 额外环境变量。
    pub env: &'static [(&'static str, &'static str)],
    /// 支持 ACP 的最低版本（低于它不给「对话界面」选项）。
    pub min_version: &'static str,
    pub modes: AcpModes,
    /// `initialize` 时附加声明的客户端能力（JSON 对象文本，合并进 `clientCapabilities`）。
    pub extra_client_capabilities: &'static str,
}

// 「在终端继续」不单独声明：ACP 会话与终端会话共用 CLI 自己的会话存储，直接走现有的恢复会话
// （AgentPlugin::resume_args，kimi 是 `-r <id>`）。
