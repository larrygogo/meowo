//! 手机桥 `/rpc/<command>` 各臂的参数结构体（remote.rs dispatch 逐臂解析）。
//!
//! 为什么搬到这里：原先定义在 meowo-app 的 remote.rs，前端 api.ts 的 invoke 传参只能靠人肉
//! 对齐，样例 payload 测试也是手抄的——api.ts 加了键、没人改样例时测试照样绿，手机端每次
//! 调用都被 deny_unknown_fields 打成 400（2026-08-31 newSession 加 extraDirs 事故）。放进
//! protocol 后 ts-rs 从同一份定义导出 `generated/contracts/bridge/*.ts`，api.ts 用
//! `satisfies XxxArgs` 校验实参：多一个键、少一个必填键 tsc 当场报错；导出走 CI 的
//! 「生成并校验前后端 IPC 契约」快速步骤（cargo test -p meowo-protocol + git diff）。
//!
//! 字段约定：
//! - JSON 键 = camelCase（宏统一加 `rename_all`），TS 键与之一致。
//! - `Option` 字段在 TS 里是 `k?: T | null`：serde 对缺键和显式 null 都认 None，api.ts 两种都发。
//! - i64/u64 逐字段覆盖成 `number`（ts-rs 默认 bigint；JSON 里就是数字，和 ipc.rs 同一做法）。
//! - 数组字段导出成 `readonly T[]`：后端只读，api.ts 的签名多是 `readonly string[]`，可变数组也能赋过去。

/// camelCase + deny_unknown_fields 由宏统一强制：新臂手写漏了 deny_unknown_fields 会退化成
/// 静默丢键，不许再有这个自由度。字段一律 pub，remote.rs 跨 crate 取值。
macro_rules! bridged_args {
    ($name:ident { $( $(#[$attr:meta])* $field:ident : $ty:ty ),* $(,)? }) => {
        #[derive(Debug, serde::Deserialize)]
        #[cfg_attr(test, derive(ts_rs::TS))]
        #[cfg_attr(
            test,
            ts(export, export_to = "../../../../src/generated/contracts/bridge/", optional_fields = nullable)
        )]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        pub struct $name {
            $( $(#[$attr])* pub $field : $ty, )*
        }
    };
}

// sessionId 单参臂共用。
bridged_args!(SessionArg {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64
});

bridged_args!(GetLiveSessionsPageArgs {
    filter: String,
    #[serde(default)]
    search: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    #[cfg_attr(test, ts(type = "number | null", optional))]
    before_last_event_at: Option<i64>,
    #[serde(default)]
    #[cfg_attr(test, ts(type = "number | null", optional))]
    before_id: Option<i64>,
    limit: usize,
    #[serde(default)]
    include_foreign: Option<bool>,
    #[serde(default)]
    include_pending: Option<bool>,
    // 对话侧栏按创建时间排时才发（api.ts 只在 "created" 时带这个键）。
    #[serde(default)]
    order: Option<String>,
    // 不管设置「显示外部会话」，外部会话照样给（灵动岛折叠条：它归「外部终端的会话也提醒」管）。
    #[serde(default)]
    include_external: Option<bool>
});

bridged_args!(GetSessionAdminPageArgs {
    #[cfg_attr(test, ts(type = "readonly string[]"))]
    workspaces: Vec<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    updated_before_days: Option<u32>,
    page: usize,
    page_size: usize
});

bridged_args!(SearchChatTranscriptsArgs { query: String, filter: Option<String> });

// 正文 Markdown 图片（chat_images.rs resolve_chat_image）：src 是 Markdown 里的原样地址。
// 手机桥只认 session_id：桌面端按它查会话目录，本地路径只在该目录或 Meowo 图片目录内解析
// （contract.md 2026-11-21 修订）；cwd 是桌面版的参数，桥接时不用（不信手机传来的目录），
// 留着是为了前端两端共用同一份 invoke 参数。没有会话（README 预览等）传 null，只认图片目录。
bridged_args!(ResolveChatImageArgs {
    src: String,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    #[cfg_attr(test, ts(type = "number | null", optional))]
    session_id: Option<i64>
});

bridged_args!(RecentCwdsArgs {
    limit: usize,
    #[serde(default)]
    include_hidden: Option<bool>
});

bridged_args!(HideWorkspaceArgs {
    cwd: String,
    /// true = 撤销刚才的移除（侧栏 5 秒撤销条，UI 调研 shell #15）；缺省 = 移除。
    #[serde(default)]
    restore: Option<bool>
});

// 固定常用工作区（侧栏工作区菜单「固定」）：固定的排在工作区清单最前，久不用也不掉出去。
bridged_args!(PinWorkspaceArgs {
    cwd: String,
    pinned: bool
});

bridged_args!(GitDiffSummaryArgs { cwd: String });

// 侧栏会话行的 PR / CI 与改动数（UI 优化 #54）：一次带上可见会话的全部工作目录（去重后）。
bridged_args!(SidebarGitBadgesArgs {
    #[cfg_attr(test, ts(type = "readonly string[]"))]
    cwds: Vec<String>
});

bridged_args!(FileMentionCandidatesArgs {
    cwd: String,
    query: String
});

// 工作区文件浏览：sessionCwd 用于远程端授权挂载目录；桌面命令忽略它。
bridged_args!(FilePathArgs {
    cwd: String,
    rel: String,
    #[serde(default)]
    session_cwd: Option<String>
});

bridged_args!(FileSearchArgs {
    cwd: String,
    query: String,
    #[serde(default)]
    session_cwd: Option<String>
});

// 手机预览（app remote_preview.rs）：手机上点了对话里的本机链接。sessionId 用来认「这个端口
// 是不是这个会话起的」。
bridged_args!(PreviewOpenArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    url: String
});

bridged_args!(LeadTaskSnapshotArgs {
    cwd: String,
    #[serde(default)]
    session: Option<String>
});

bridged_args!(AnswerLeadGateArgs {
    cwd: String,
    gate_id: String,
    choice: String,
    note: String,
    #[serde(default)]
    version: Option<String>,
    /// 多题关卡逐题的答复（choice 为 answers 时）。旧版前端不发。
    #[serde(default)]
    answers: Option<Vec<crate::ipc::LeadQuestionAnswerDto>>,
    /// 验收卡驳回时逐项的意见。
    #[serde(default)]
    check_notes: Option<Vec<crate::ipc::LeadCheckNoteDto>>
});

bridged_args!(RetryLeadGateDeliveryArgs {
    cwd: String,
    gate_id: String
});

bridged_args!(ForkSessionArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    cols: u16,
    rows: u16
});

// 对话会话「在终端中继续」：手机上没有真实终端尺寸，前端按默认网格发，打开终端画面后再按手机宽度重排。
bridged_args!(ContinueInTerminalArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    cols: u16,
    rows: u16
});

bridged_args!(GitFileDiffArgs {
    cwd: String,
    path: String,
    untracked: bool,
    #[serde(default)]
    staged: Option<bool>,
    #[serde(default)]
    base: Option<String>,
    #[serde(default)]
    session_cwd: Option<String>
});

bridged_args!(GitChangesOverviewArgs {
    cwd: String,
    #[cfg_attr(test, ts(type = "readonly string[]"))]
    touched: Vec<String>,
    #[serde(default)]
    #[cfg_attr(test, ts(type = "readonly string[] | null", optional))]
    commands: Option<Vec<String>>,
    #[serde(default)]
    detail: Option<String>
});

bridged_args!(GitPathsArgs {
    cwd: String,
    #[cfg_attr(test, ts(type = "readonly string[]"))]
    paths: Vec<String>,
    #[serde(default)]
    session_cwd: Option<String>
});

bridged_args!(GitDirArgs {
    cwd: String,
    path: String,
    #[serde(default)]
    session_cwd: Option<String>
});

bridged_args!(GitCommitArgs {
    cwd: String,
    message: String,
    all: bool,
    #[serde(default)]
    #[cfg_attr(test, ts(type = "readonly string[] | null", optional))]
    paths: Option<Vec<String>>,
    #[serde(default)]
    session_cwd: Option<String>
});

bridged_args!(GitRepoArgs {
    cwd: String,
    #[serde(default)]
    session_cwd: Option<String>
});

bridged_args!(CheckpointTurnArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    turn: i64
});

bridged_args!(CheckpointFileArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    turn: i64,
    repo_root: String,
    path: String
});

bridged_args!(CheckpointRestoreArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    turn: i64,
    phase: String
});

bridged_args!(CheckpointUndoArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    id: i64
});

bridged_args!(PrReviewArgs {
    cwd: String,
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[serde(default)]
    session_cwd: Option<String>
});
bridged_args!(PrCommentArgs {
    cwd: String,
    #[cfg_attr(test, ts(type = "number"))]
    number: u32,
    body: String,
    review: bool,
    #[serde(default)]
    session_cwd: Option<String>
});
bridged_args!(PrLineCommentArgs {
    cwd: String,
    #[cfg_attr(test, ts(type = "number"))]
    number: u32,
    path: String,
    #[cfg_attr(test, ts(type = "number"))]
    line: i64,
    side: String,
    body: String,
    #[serde(default)]
    session_cwd: Option<String>
});
bridged_args!(PrMonitorSetArgs {
    cwd: String,
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    enabled: bool,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    session_cwd: Option<String>
});
bridged_args!(PrMonitorWakeArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    monitor_key: String,
    event_id: String
});

bridged_args!(GitJobStatusArgs { job_id: String });

// 撤销一次放弃（walkthrough P-5）：undoId 是 git_discard 的返回值，只在桌面端进程内有效。
bridged_args!(GitDiscardUndoArgs {
    cwd: String,
    undo_id: String,
    #[serde(default)]
    session_cwd: Option<String>
});

// 提交 / 合并报 git/identity 时就地填名字和邮箱（walkthrough P-1），写全局 git 配置。
bridged_args!(GitSetIdentityArgs {
    cwd: String,
    name: String,
    email: String,
    #[serde(default)]
    session_cwd: Option<String>
});

bridged_args!(GitForgeStatusArgs {
    cwd: String,
    #[serde(default)]
    force: Option<bool>,
    #[serde(default)]
    session_cwd: Option<String>
});

bridged_args!(GhPrCreateArgs {
    cwd: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    base: Option<String>,
    #[serde(default)]
    draft: Option<bool>,
    #[serde(default)]
    session_cwd: Option<String>
});

bridged_args!(GhPrMergeArgs {
    cwd: String,
    number: u32,
    method: String,
    expected_head_oid: String,
    #[serde(default)]
    session_cwd: Option<String>
});

// 多个 GitHub 远端时选 PR 开在哪个远端的仓库（forge_choose_repo）。
bridged_args!(ForgeChooseRepoArgs {
    cwd: String,
    remote: String,
    #[serde(default)]
    session_cwd: Option<String>
});

bridged_args!(RenameSessionArgs {
    #[serde(default)]
    cwd: Option<String>,
    session_id: String,
    title: String,
    #[serde(default)]
    provider: Option<String>
});

bridged_args!(SetArchivedArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    archived: bool
});

bridged_args!(WorktreeStatusArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64
});

bridged_args!(RemoveSessionWorktreeArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    expected_path: String,
    #[cfg_attr(test, ts(type = "readonly number[]"))]
    confirmed_pids: Vec<u32>
});

bridged_args!(RemoveWorktreePathArgs {
    path: String,
    #[cfg_attr(test, ts(type = "readonly number[]"))]
    confirmed_pids: Vec<u32>
});

bridged_args!(MoveSessionRankArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[serde(default)]
    #[cfg_attr(test, ts(type = "number | null", optional))]
    above_id: Option<i64>,
    #[serde(default)]
    #[cfg_attr(test, ts(type = "number | null", optional))]
    below_id: Option<i64>
});

bridged_args!(SetWorkspaceOrderArgs {
    #[cfg_attr(test, ts(type = "readonly string[]"))]
    order: Vec<String>
});

bridged_args!(SetKeepAwakeArgs { enabled: bool });

bridged_args!(SetPushPausedArgs { paused: bool });

bridged_args!(StopManagedTerminalArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64
});

bridged_args!(GetChatHistoryArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    offset: u64,
    #[serde(default)]
    full: Option<bool>,
    #[serde(default)]
    #[cfg_attr(test, ts(type = "number | null", optional))]
    before: Option<u64>
});

// 对话日志：手机页没有推送通道，靠兜底轮询带回的游标发现落后，再用 since 补（与桌面同一套时间线）。
bridged_args!(ChatJournalSnapshotArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[serde(default)]
    #[cfg_attr(test, ts(type = "number | null"))]
    before: Option<i64>
});

bridged_args!(ChatJournalSinceArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    cursor: i64
});

bridged_args!(GetSubagentTranscriptArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    tool_use_id: String
});

bridged_args!(ProbeSubagentStatesArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    tool_use_ids: Vec<String>
});

bridged_args!(ManagedTerminalSnapshotArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[serde(default)]
    #[cfg_attr(test, ts(type = "number | null", optional))]
    since: Option<u64>
});

bridged_args!(WriteManagedTerminalArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    data: String
});

bridged_args!(ResizeManagedTerminalArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    cols: u16,
    rows: u16
});

bridged_args!(StartManagedTerminalArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    cols: u16,
    rows: u16,
    #[serde(default)]
    options: Option<std::collections::HashMap<String, String>>
});

bridged_args!(TakeoverManagedTerminalArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    cols: u16,
    rows: u16,
    #[serde(default)]
    options: Option<std::collections::HashMap<String, String>>
});

bridged_args!(SendAcpPromptArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    text: String,
    #[serde(default)]
    attachments: Option<Vec<String>>
});

bridged_args!(StopChatTaskArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    item_id: String
});

bridged_args!(UndoChatTurnArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[serde(default)]
    turn_id: Option<String>
});

bridged_args!(DelegationActArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    action: crate::delegation::DelegationAction
});

bridged_args!(StopAcpSessionArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[serde(default)]
    for_terminal: Option<bool>
});

bridged_args!(SendBackgroundPromptArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    text: String
});

bridged_args!(SetSessionLaunchSelectionArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    option: String,
    choice: String
});

bridged_args!(RegisterApprovalConsumerArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    consumer_id: String
});

bridged_args!(UnregisterApprovalConsumerArgs {
    consumer_id: String
});

bridged_args!(ResolvePendingApprovalArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    request_id: String,
    choice: String
});

bridged_args!(RespondRuntimeRequestArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    request_id: String,
    choice: String
});

bridged_args!(PromptQueueEnqueueArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    draft: crate::ipc::QueueDraftDto
});

bridged_args!(PromptQueueEditArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    id: i64,
    draft: crate::ipc::QueueDraftDto
});

bridged_args!(PromptQueueEntryArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    id: i64
});

bridged_args!(PromptQueueDispatchChatArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[cfg_attr(test, ts(type = "number | null"))]
    id: Option<i64>,
    // 缺少消息编号不能默认为放行整批，调用方必须明确是中断后续发。
    after_interrupt: bool
});

bridged_args!(PromptQueueReorderArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[cfg_attr(test, ts(type = "Array<number>"))]
    ids: Vec<i64>
});

bridged_args!(PromptQueueFinishArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    id: i64,
    delivered: bool,
    #[serde(default)]
    #[cfg_attr(test, ts(type = "number | null", optional))]
    claimed_at: Option<i64>
});

bridged_args!(SavePastedAttachmentArgs {
    file_name: String,
    data_base64: String
});

bridged_args!(AgentChatUiArgs {
    provider: String,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    #[cfg_attr(test, ts(type = "number | null", optional))]
    session_id: Option<i64>
});

bridged_args!(AgentModelsArgs {
    provider: String,
    #[cfg_attr(test, ts(type = "number | null", optional))]
    session_id: Option<i64>
});

bridged_args!(AgentModelCatalogArgs {
    provider: String,
    #[cfg_attr(test, ts(type = "number | null", optional))]
    session_id: Option<i64>,
    #[serde(default)]
    #[cfg_attr(test, ts(type = "string | null", optional))]
    cwd: Option<String>
});

bridged_args!(AgentLaunchDefaultsArgs {
    provider: String,
    #[serde(default)]
    cwd: Option<String>
});

bridged_args!(AgentDynamicModeChoicesArgs {
    provider: String,
    #[serde(default)]
    cwd: Option<String>
});

/// 切换前对话页如实告知的会话状态（OpenCode 对话框路线的调用约定，宿主经服务端另做复核）。
#[derive(Debug, Clone, Copy, Default, serde::Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(
    test,
    ts(export, export_to = "../../../../src/generated/contracts/bridge/")
)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionTuiState {
    pub idle: bool,
    pub composer_empty: bool,
    pub approval_pending: bool,
}

bridged_args!(ApplySessionSettingsArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    effort: Option<String>,
    #[serde(default)]
    modes: Option<std::collections::HashMap<String, String>>,
    #[serde(default)]
    current: Option<std::collections::HashMap<String, String>>,
    #[serde(default)]
    tui: Option<SessionTuiState>
});

bridged_args!(RecordSessionSettingsArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    modes: Option<std::collections::HashMap<String, String>>
});

bridged_args!(QueueSessionSettingsArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[cfg_attr(test, ts(type = "unknown"))]
    request: serde_json::Value
});

/// 不传 source 跟随全局账号。传了 source 且 id 为 null 时明确使用系统默认登录。
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/bridge/"))]
#[serde(deny_unknown_fields)]
pub struct ModelSource {
    pub id: Option<String>,
    pub relay: bool,
}

bridged_args!(SwitchSessionSourceArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    provider: String,
    from: ModelSource,
    source: ModelSource,
    model: String
});

bridged_args!(SwitchSessionEngineArgs {
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    from: String,
    provider: String,
    source: Option<ModelSource>,
    model: Option<String>,
    #[serde(default)]
    permission: Option<String>
});

bridged_args!(NewSessionArgs {
    cwd: String,
    provider: String,
    /// 旧前端兼容参数，桌面命令同样忽略。TS 侧不导出：新代码不该再发它。
    #[serde(default)]
    #[cfg_attr(test, ts(skip))]
    terminal: Option<String>,
    #[serde(default)]
    options: Option<std::collections::HashMap<String, String>>,
    #[serde(default)]
    source: Option<ModelSource>,
    // 附加目录已按用户要求去掉，新页面不再发它。字段仍收下并忽略：手机上没刷新的旧页面
    // 还会带 extraDirs，deny_unknown_fields 会把它们的每次新建都打成 400。TS 侧同样不导出。
    #[serde(default)]
    #[cfg_attr(test, ts(skip))]
    extra_dirs: Option<Vec<String>>
});

bridged_args!(RefreshUsageArgs { provider: String });

// 手机设置「账号与用量」：列账号、按账号看用量、切换活跃账号并把运行中的会话重启过去。
// list_profiles / sessions_off_active_profile_count / apply_active_profile_to_sessions 共用。
bridged_args!(ProviderArg { provider: String });

bridged_args!(SetActiveProfileArgs {
    provider: String,
    #[serde(default)]
    id: Option<String>
});

bridged_args!(RefreshProfileUsageArgs {
    provider: String,
    #[serde(default)]
    profile: Option<String>
});

// 账号的 token 用量（API 账号的用量卡）：账号 id 必填，默认账号不统计。
bridged_args!(ProfileTokenUsageArgs { provider: String, profile: String });

bridged_args!(CheckProviderHooksArgs { provider: String });

bridged_args!(RepairProviderHooksArgs { provider: String });

// 手机上新建、编辑虚拟工作区（2026-12-06 用户在手机上找不到新建入口）。目录照样走后端 dir_rule 校验。
bridged_args!(WorkspaceCreateArgs { name: String, dirs: Vec<String> });

bridged_args!(WorkspaceUpdateArgs { hub: String, name: String, dirs: Vec<String> });

bridged_args!(ListSubdirectoriesArgs {
    #[serde(default)]
    path: Option<String>
});

// ── 工作区「事项」（主线）命令参数（桌面与手机远程页共用） ──

bridged_args!(ItemListArgs {
    #[serde(default)]
    workspace_cwd: Option<String>,
    #[serde(default)]
    include_done: Option<bool>
});

bridged_args!(ItemIdArgs {
    #[cfg_attr(test, ts(type = "number"))]
    id: i64
});

bridged_args!(ItemCreateArgs {
    workspace_cwd: String,
    title: String,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    attachments: Option<Vec<crate::item::ItemAttachmentDto>>
});

bridged_args!(ItemUpdateArgs {
    #[cfg_attr(test, ts(type = "number"))]
    id: i64,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    plan: Option<String>,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    attachments: Option<Vec<crate::item::ItemAttachmentDto>>
});

bridged_args!(ItemSetDoneArgs {
    #[cfg_attr(test, ts(type = "number"))]
    id: i64,
    done: bool,
    #[serde(default)]
    conclusion: Option<String>
});

bridged_args!(ItemLinkSessionArgs {
    #[cfg_attr(test, ts(type = "number"))]
    item_id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    session_id: i64,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    summary: Option<String>
});

bridged_args!(ItemLedgerStatusArgs {
    #[cfg_attr(test, ts(type = "number"))]
    item_id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    entry_id: i64,
    status: String,
    #[serde(default)]
    note: Option<String>
});

bridged_args!(ItemSplitLedgerArgs {
    #[cfg_attr(test, ts(type = "number"))]
    item_id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    entry_id: i64
});

bridged_args!(ItemMergeArgs {
    #[cfg_attr(test, ts(type = "number"))]
    target_id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    source_id: i64
});

bridged_args!(ItemSaveImageArgs {
    name: String,
    base64: String
});
