//! 每个 agent 一个模块：声明自己的变体表，别处不再有该 agent 的专属分支。
//!
//! # 接入一个新 agent
//!
//! 只动这个目录 + 注册表两行。宿主侧**任何**按 agent 身份分支的代码都是 bug，有两条
//! 守卫盯着（`meowo-app` 的 `host_code_does_not_branch_on_agent_identity` 与前端的
//! `architecture.test.ts`）——写不进去，只能改成能力槽。
//!
//! 1. 建 `plugins/<id>/mod.rs`，实现 [`crate::registry::AgentPlugin`]。**必填只有四项**：
//!    `id`、`display_name`、`variants`（变体表）、`process_names`（判活用的进程名）。
//! 2. 在 `plugins/mod.rs` 加 `pub mod <id>;`，在 `registry.rs` 的 `ALL` 数组加一项。
//! 3. 其余全是能力槽，**按取证到的程度逐个补**——不声明就整块降级，不会崩：
//!    - `resume_args`：能恢复会话
//!    - `telemetry`：解析 transcript（对话正文、模型、上下文占用）
//!    - `session_artifact_root`：当前会话的专属产物目录（手机端展示其中截图）
//!    - `screen_rules`：屏幕状态检测（见 [`crate::screen`]）
//!    - `attention_patterns`：可操作提示的识别（见 [`crate::chat_ui::AttentionPattern`]）
//!    - `permission_hook_decides`：hook 的审批决策会被该 agent 采纳
//!    - `broker_question` / `broker_approval`：提问 / 普通审批纳入 RuntimeRequest 统一契约
//!    - `cross_account_session`：会话可搬到另一账号继续（见 [`crate::profile`]）
//!    - `profile` / `account` / `proxy` / `relay`：多账号、登录态、代理、中转
//!
//! # 为什么默认值都是「不支持」
//!
//! 能力槽的默认实现一律是最保守的那个（`None` / 空表 / `false`），这不是「还没做」的
//! 占位，而是安全默认：
//!
//! - 屏幕规则空 = 不做检测，好过用没取证的规则误报「agent 在等你」；
//! - `permission_hook_decides` 为 false = 不接管审批，好过弹一张点了没用的卡；
//! - `cross_account_session` 为 None = 不搬会话，好过搬出一份 agent 自己读不了的副本。
//!
//! 共同的取舍是**宁可少一块功能，不给一条走不通的路**——后者用户会反复去点，并以为
//! 是自己的问题。声明任何一项之前请先有该 agent 的真机取证。
//!
//! # 规则类能力的取证
//!
//! `screen_rules` / `attention_patterns` 匹配的是各家 TUI 的界面文案，必然随对方改版
//! 腐坏。宿主提供了两个诊断命令：`screen_detect_explain`（对活会话）与
//! `screen_detect_explain_text`（对一段末屏文本，不需要复现现场）。**照着真实屏幕改，
//! 不要凭想象改**——已经因此栽过：手工枚举 spinner 字符集漏了六帧、把 `\s+` 写成单个
//! 空格、漏掉审批行必须以 `?` 结尾的约束，每一处都表现为状态悄悄判错而无人察觉。
//!
//! # 插件排版与惯例
//!
//! 新代码照做；存量里不合的，改到那一处时顺手改，不为排版单开大搬家。
//!
//! 1. **`<id>/mod.rs` 自上而下**：模块文档 → 子模块 → `use` → hook 接线（`EVENTS`、需要时
//!    `EVENT_WHITELIST`、`HOOKS`）→ 多账号（`PROFILE`、`SHARE`、`CROSS_ACCOUNT`、`RESUME_ELSEWHERE`）
//!    → `AUTH` → `LAUNCH` → `VARIANTS` → `pub struct <Agent>;` → `PROXY` → 中转 → 其余能力
//!    static（`BROKER_*`、`ACP`）→ `impl AgentPlugin` → 私有辅助函数 → `#[cfg(test)] mod tests`。
//! 2. **`impl AgentPlugin` 的方法按 trait 在 `registry.rs` 里的声明顺序排**；新增方法插到 trait
//!    顺序上的相邻方法旁。存量不整体重排：一次搬动上千行的 diff 没法审，也会和并行分支冲突。
//! 3. **中转**：`struct <Agent>Relay;` 私有（不加 `pub`），与 `RELAY*` static、`impl RelayCap`
//!    连成一块放在 `PROXY` 之后；外部只经 `AgentPlugin::relay()` 拿 `&dyn RelayCap`。
//! 4. **能力声明**：覆盖的每个方法上写一行取证来源（实测版本、官方文档或二进制字符串）；
//!    没取证就不覆盖，留 trait 的保守默认。
//! 5. **按变体门控**：只有变体之间 flag 或能力真的不同时才按 `variant_tag` 分支（例：kimi 的
//!    `launch_options` 只给 `modern`，Python 版 kimi-cli 没有那些权限 flag）；单变体插件不写门控。
//! 6. **事件白名单**：上游遇到一个不认识的事件名就整体停用 hooks（kimi），或只认一张固定
//!    事件表（antigravity）时，声明 `pub const EVENT_WHITELIST` 并加「`EVENTS` ⊆ 白名单」的测试；
//!    claude 由 `install-hooks.mjs` 同步测试守，opencode 由模板一致性测试守，codex 取证到同类行为再补。
//! 7. **hook timeout**：`HookEvent::with_timeout` 的数值原样写进 CLI 配置，单位是该 CLI 自己的
//!    单位——现役五家都是秒（opencode 不写 timeout）。逐条合并的格式（JSON、kimi TOML）里，已有
//!    我方条目只在声明值 ≠5 时迁移，默认 5 沿用用户已有值；antigravity 整块重写，总是写声明值。
//!    各家声明的值由本文件的测试钉住。
//! 8. **登录与登出**：登录入口写 `LoginEntry::Subcommand(&[..])` 或 `LoginEntry::BareLaunch`，没有
//!    入口写 `None`；登出声明了子命令就跑命令，否则删凭据文件，这个判定只在
//!    [`crate::variant::Installation::logout_plan`] 做。
//! 9. **共用逻辑**：两家以上逐字相同的实现抽成本文件的 `pub(crate)` 函数（例：
//!    [`mention_when_version_known`]）；插件之间不互相 `use`；宿主也要用的放 crate 级模块。
//! 10. **能力矩阵测试覆盖全部 agent**：断言「谁有某能力」时遍历 [`crate::registry::deep`] 与整张
//!     期望表比对（集合或逐行矩阵），不要只列几家——新加一家漏声明时测试必须变红。
//! 11. **测试位置**：插件私有行为测在 `<id>/mod.rs` 末尾的 `mod tests`（太长拆 `<id>/tests.rs`）；
//!     跨插件的能力矩阵放 `registry.rs` 或本文件的测试。

pub mod antigravity;
pub mod claude;
pub mod codex;
pub mod grok;
pub mod kimi;
pub mod opencode;
pub mod qwen_code;

/// `attachment_mention` 的共用取值：已实测支持 `@绝对路径` 提及的 agent，探测到已装版本才用，
/// 探测不到兜底 false——宁可多一段指令文本，不发对方可能不认的语法。各家的取证写在各自的方法上。
pub(crate) fn mention_when_version_known(version: Option<&str>) -> bool {
    version.is_some()
}

#[cfg(test)]
mod tests {
    use crate::auth::LoginEntry;
    use crate::registry::deep;

    /// 钉住各插件每个事件声明的 hook timeout（单位是各 CLI 自己的单位，现役全是秒），也就是新增
    /// 条目写进 CLI 配置的值。这里变了就是写给用户 CLI 的配置要变：确认是有意的、且单位没弄错，
    /// 再改期望值。
    #[test]
    fn declared_hook_timeouts_are_pinned() {
        let mut got = Vec::new();
        for p in deep() {
            for v in p.variants() {
                for e in v.hooks.events {
                    got.push(format!(
                        "{}/{} {}[{}]={}",
                        p.id(),
                        v.tag,
                        e.name,
                        e.matcher.unwrap_or(""),
                        e.timeout
                    ));
                }
            }
        }
        let expected = [
            "claude/stable SessionStart[*]=5",
            "claude/stable UserPromptSubmit[*]=5",
            "claude/stable PostToolUse[*]=5",
            "claude/stable Stop[*]=5",
            "claude/stable StopFailure[*]=5",
            "claude/stable SessionEnd[*]=5",
            "claude/stable PermissionRequest[*]=310",
            "claude/stable PreToolUse[AskUserQuestion]=604810",
            "claude/stable PreToolUse[ExitPlanMode]=5",
            "claude/stable PreCompact[*]=5",
            "claude/stable PostCompact[*]=5",
            "kimi/modern SessionStart[]=5",
            "kimi/modern PreToolUse[^ReadMediaFile$]=5",
            "kimi/modern UserPromptSubmit[]=5",
            "kimi/modern PostToolUse[]=5",
            "kimi/modern Stop[]=5",
            "kimi/modern StopFailure[]=5",
            "kimi/modern Interrupt[]=5",
            "kimi/modern SessionEnd[]=5",
            "kimi/modern PermissionRequest[]=5",
            "kimi/modern PermissionResult[]=5",
            "kimi/modern PreCompact[]=5",
            "kimi/modern PostCompact[]=5",
            "kimi/legacy SessionStart[]=5",
            "kimi/legacy UserPromptSubmit[]=5",
            "kimi/legacy PostToolUse[]=5",
            "kimi/legacy Stop[]=5",
            "kimi/legacy StopFailure[]=5",
            "kimi/legacy SessionEnd[]=5",
            "kimi/legacy PreCompact[]=5",
            "kimi/legacy PostCompact[]=5",
            "codex/stable SessionStart[]=5",
            "codex/stable UserPromptSubmit[]=5",
            "codex/stable PostToolUse[]=5",
            "codex/stable Stop[]=5",
            "codex/stable SessionEnd[]=3",
            "codex/stable Interrupt[]=3",
            "codex/stable PreCompact[]=5",
            "codex/stable PostCompact[]=5",
            "codex/stable PermissionRequest[]=310",
            "antigravity/stable SessionStart[]=10",
            "antigravity/stable PreInvocation[]=10",
            "antigravity/stable PostToolUse[*]=10",
            "antigravity/stable Stop[]=10",
            "opencode/stable SessionStart[]=5",
            "opencode/stable UserPromptSubmit[]=5",
            "opencode/stable PostToolUse[]=5",
            "opencode/stable Stop[]=5",
            "opencode/stable SessionEnd[]=5",
            "opencode/stable PermissionRequest[]=5",
            "opencode/stable PermissionResult[]=5",
            "opencode/stable StopFailure[]=5",
            "opencode/stable PreCompact[]=5",
            "opencode/stable PostCompact[]=5",
            "opencode/stable SessionTitle[]=5",
            // grok 不接 hook，没有行。qwen-code 沿用 Claude 兼容家族的事件表（family::QWEN_CODE_EVENTS），
            // 不写 timeout，取默认 5 秒。
            "qwen-code/stable SessionStart[]=5",
            "qwen-code/stable SessionEnd[]=5",
            "qwen-code/stable UserPromptSubmit[]=5",
            "qwen-code/stable PreToolUse[]=5",
            "qwen-code/stable PostToolUse[]=5",
            "qwen-code/stable PostToolUseFailure[]=5",
            "qwen-code/stable PermissionRequest[]=5",
            "qwen-code/stable Stop[]=5",
            "qwen-code/stable StopFailure[]=5",
            "qwen-code/stable Notification[]=5",
            "qwen-code/stable SubagentStart[]=5",
            "qwen-code/stable SubagentStop[]=5",
        ];
        assert_eq!(got, expected);
    }

    /// 钉住各插件的登录入口与登出子命令（深度档全表，每个变体一行）。登出子命令为空的，
    /// 宿主改为删凭据文件；没有鉴权声明的（antigravity）既不能登录也不能登出。
    #[test]
    fn login_and_logout_entries_are_pinned() {
        type Row = (&'static str, &'static str, Option<(Option<LoginEntry>, &'static [&'static str])>);
        let got: Vec<Row> = deep()
            .iter()
            .flat_map(|p| {
                p.variants()
                    .iter()
                    .map(move |v| (p.id().as_str(), v.tag, v.auth.map(|a| (a.login, a.logout_args))))
            })
            .collect();
        let sub = |args: &'static [&'static str]| Some(LoginEntry::Subcommand(args));
        let expected: Vec<Row> = vec![
            ("claude", "stable", Some((sub(&["auth", "login"]), &["auth", "logout"]))),
            ("kimi", "modern", Some((sub(&["login"]), &[]))),
            ("kimi", "legacy", Some((sub(&["login"]), &[]))),
            ("codex", "stable", Some((sub(&["login"]), &["logout"]))),
            ("antigravity", "stable", None),
            ("opencode", "stable", Some((sub(&["auth", "login"]), &[]))),
            // 本任务不接账号：grok 的登录在它自己的 TUI / `grok login`，qwen 0.29.1 的 `qwen auth` 已移除。
            ("grok", "stable", None),
            ("qwen-code", "stable", None),
        ];
        assert_eq!(got, expected);
    }
}
