//! claude 的多账号隔离：数据目录怎么分、默认账号里哪些东西共享给各账号、会话怎么跨账号继续。

/// 多账号：`CLAUDE_CONFIG_DIR` 一个变量就把整个数据目录搬走（凭据、settings.json、历史全在里面）。
///
/// macOS 上 claude 的凭据默认在 Keychain 而非文件——但**设了 `CLAUDE_CONFIG_DIR` 之后不影响隔离**：
/// 各 profile 的 hooks / settings / 历史都各自独立，而 Keychain 那份凭据是全局的，等于所有 profile
/// 共享同一个登录身份。**这一条尚未解决**（见 `creds_rel` 指向的文件回退路径），macOS 上要真正切换
/// 账号还需要额外轮换 Keychain 条目。Windows / Linux 无此问题。
use crate::profile::ShareTopic;
pub(super) static PROFILE: crate::profile::ProfileSpec = crate::profile::ProfileSpec {
    envs: &[("CLAUDE_CONFIG_DIR", "")],
    data_rel: "",
    creds_rel: ".credentials.json",
    share: &SHARE,
    topics: &[
        ShareTopic::Rules,
        ShareTopic::Settings,
        ShareTopic::Plugins,
        ShareTopic::Skills,
        ShareTopic::Commands,
        ShareTopic::Mcp,
        ShareTopic::History,
    ],
};

/// 默认账号里带进每个 Claude 账号的东西：完全照 Orca（stablyai/orca c1bd89d
/// `claude-profile-provisioning.ts` / `-history.ts` / `-prompt-history.ts` / `-state.ts` /
/// `-settings.ts`），2026-11-27 leader 决定。
///
/// - 默认目录的条目全部共享（目录链接、文件复制、CLAUDE.md 引用），排除表照 Orca 的
///   `CLAUDE_RUNTIME_STATE_ENTRIES`：凭据、账号身份、守护进程、缓存、遥测等运行时状态；
/// - settings.json 按顶层键同步（默认改了哪个键就同步哪个键）；
/// - `.claude.json` 只合并 Orca 白名单里的用户配置键，MCP 按服务器合并；
/// - 会话历史目录与输入历史并进默认目录，所有账号共用。`sessions` 是各目录守护进程的进程
///   登记表，保持私有。
static SHARE: [crate::profile::ShareSurface; 5] = {
    use crate::profile::{ShareFormat::Json, SharePick, ShareSurface as S};
    [
        S::AllEntries {
            exclude: &[
                // Orca CLAUDE_RUNTIME_STATE_ENTRIES
                ".claude.json",
                ".claude.json.backup",
                ".credentials.json",
                ".session_ingress_token",
                "active-time.json",
                "antproto.json",
                "api-dumps",
                "backups",
                "bridge-spawn",
                "cache",
                "ccr",
                "ccr-home-seed.json",
                "chrome",
                "computer-use.lock",
                "daemon",
                "debug",
                "downloads",
                "dump-prompts",
                "feedback",
                "feedback-bundles",
                "file-history",
                "file-transfers",
                "gh-pr-status-cache.json",
                "hfi-auth.json",
                "history.jsonl",
                "ide",
                "image-cache",
                "jobs",
                "local",
                "local-settings",
                "logs",
                "loop.md",
                "mcp-discovery-cache",
                "mcp-needs-auth-cache.json",
                "mcp-skill-archives",
                "paste-cache",
                "plans",
                "policy-limits.json",
                "project-settings",
                "projects",
                "remote",
                "remote-control",
                "remote-settings.json",
                "scratch",
                "seed-admin",
                "server-sessions.json",
                "server.lock",
                "session-env",
                "sessions",
                "shares",
                "shell-snapshots",
                "startup-perf",
                "state",
                "stats-cache.json",
                "statsig",
                "storage-v2",
                "systemd",
                "tasks",
                "teams",
                "telemetry",
                "todos",
                "traces",
                "uploads",
                "usage-data",
                // 走专门路径的（Orca 的 UNSHARED_ENTRIES 另加的：settings 与会话历史目录）
                "settings.json",
                "transcripts",
            ],
            exclude_prefixes: &["daemon", "agent-memory"],
            import: &["CLAUDE.md"],
        },
        S::Keys {
            file: "settings.json",
            format: Json,
            at: &[],
            pick: SharePick::All,
            exact_first: true,
        },
        // Orca SHARED_CONFIG_KEYS / SHARED_PROJECT_KEYS。
        S::ClaudeState {
            file: ".claude.json",
            default_from_home: ".claude.json",
            keys: &[
                "apiKeyHelper",
                "installMethod",
                "autoUpdates",
                "autoUpdatesProtectedForNative",
                "theme",
                "verbose",
                "preferredNotifChannel",
                "shiftEnterKeyBindingInstalled",
                "editorMode",
                "hasUsedBackslashReturn",
                "autoCompactEnabled",
                "autoScrollEnabled",
                "showTurnDuration",
                "externalEditorContext",
                "showMessageTimestamps",
                "diffTool",
                "env",
                "todoFeatureEnabled",
                "showExpandedTodos",
                "briefTranscript",
                "diffSidebarOpen",
                "messageIdleNotifThresholdMs",
                "autoConnectIde",
                "autoInstallIdeExtension",
                "fileCheckpointingEnabled",
                "terminalProgressBarEnabled",
                "showStatusInTerminalTab",
                "taskCompleteNotifEnabled",
                "inputNeededNotifEnabled",
                "agentPushNotifEnabled",
                "respectGitignore",
                "claudeInChromeDefaultEnabled",
                "hasCompletedClaudeInChromeOnboarding",
                "lspRecommendationDisabled",
                "lspRecommendationNeverPlugins",
                "copyFullResponse",
                "copyOnSelect",
                "leftArrowOpensAgents",
                "defaultToAgentsView",
                "prStatusFooterEnabled",
                "remoteControlAtStartup",
                "autoUploadSessions",
                "autoAddRemoteControlDaemonWorker",
                "remoteDialogSeen",
                "workflowSizeGuideline",
                "favoritePlugins",
                "preferTmuxOverIterm2",
                "codeReviewLastEffort",
                "codeReviewLastMaxFindings",
                "bypassPermissionsModeAccepted",
                "mcpServers",
            ],
            project_keys: &[
                "allowedTools",
                "mcpContextUris",
                "mcpServers",
                "enabledMcpjsonServers",
                "disabledMcpjsonServers",
                "hasClaudeMdExternalIncludesApproved",
                "hasTrustDialogAccepted",
            ],
        },
        // Orca CLAUDE_PROFILE_HISTORY_DIRS。
        S::HistoryDirs {
            dirs: &[
                "projects",
                "session-env",
                "file-history",
                "shell-snapshots",
                "todos",
                "paste-cache",
                "tasks",
                "plans",
                "transcripts",
            ],
        },
        S::PromptHistory { file: "history.jsonl" },
    ]
};

/// Claude 的会话可跨账号继续：`claude --resume <id>` 只认 `CLAUDE_CONFIG_DIR` 下的
/// 会话数据，把这几处 session 级数据复制到目标账号目录后即可在新账号下接着跑。
///
/// 只列 session 级数据——credentials / settings / plugins 一概不搬（那是账号本身，
/// 搬过去等于把两个账号合并）。
pub(super) static CROSS_ACCOUNT: crate::profile::CrossAccountSession = crate::profile::CrossAccountSession {
    // `<root>/projects/<项目>/<session-id>.jsonl`
    transcript_depth: 3,
    session_dir_up: 0,
    append_only_history: false,
    session_buckets: &["file-history", "session-env", "tasks"],
    subagents_beside_transcript: true,
};
