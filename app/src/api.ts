import { Channel, invoke } from "@tauri-apps/api/core";
import { activityTone } from "./activity";
import { appConfirm } from "./confirm";
import type { AgentDescriptor as AgentDescriptorDto } from "./generated/contracts/AgentDescriptor";
import type { ChatUi as ChatUiDto } from "./generated/contracts/ChatUi";
import type { ChatHistoryDto } from "./generated/contracts/ChatHistoryDto";
import type { Delegation } from "./generated/contracts/Delegation";
import type { DelegationAction } from "./generated/contracts/DelegationAction";
import type { DelegationSettingsUpdate } from "./generated/contracts/DelegationSettingsUpdate";
import type { DelegationSessionLink } from "./generated/contracts/DelegationSessionLink";
import type { JournalBatch } from "./generated/contracts/JournalBatch";
import type { AgentExtensionsDto } from "./generated/contracts/AgentExtensionsDto";
import type { LaunchChoice } from "./generated/contracts/LaunchChoice";
import type { LaunchOption } from "./generated/contracts/LaunchOption";
import type { LiveSession as LiveSessionDto } from "./generated/contracts/LiveSession";
import type { LiveSessionCounts } from "./generated/contracts/LiveSessionCounts";
import type { WorktreeStatusDto } from "./generated/contracts/WorktreeStatusDto";
import type { WorktreeRemovalDto } from "./generated/contracts/WorktreeRemovalDto";
import type { CleanableWorktreeDto } from "./generated/contracts/CleanableWorktreeDto";
import type { LeadTaskDto } from "./generated/contracts/LeadTaskDto";
import type { Session as SessionDto } from "./generated/contracts/Session";
import type { Todo as TodoRowDto } from "./generated/contracts/Todo";
import type { ModelPreset } from "./generated/contracts/ModelPreset";
import type { ModelCatalogEntry } from "./generated/contracts/ModelCatalogEntry";
import type { ModeControl } from "./generated/contracts/ModeControl";
import type { ModeInput } from "./generated/contracts/ModeInput";
import type { ModeOption } from "./generated/contracts/ModeOption";
import type { ModeScreenMarker } from "./generated/contracts/ModeScreenMarker";
import type { RelayUi } from "./generated/contracts/RelayUi";
import type { SlashCommand } from "./generated/contracts/SlashCommand";
import type { ChatItem as GeneratedChatItem } from "./generated/contracts/ChatItem";
import type { SubagentRun as GeneratedSubagentRun } from "./generated/contracts/SubagentRun";
import type { AgentChatUiArgs } from "./generated/contracts/bridge/AgentChatUiArgs";
import type { AgentModelCatalogArgs } from "./generated/contracts/bridge/AgentModelCatalogArgs";
import type { AgentModelsArgs } from "./generated/contracts/bridge/AgentModelsArgs";
import type { AgentLaunchDefaultsArgs } from "./generated/contracts/bridge/AgentLaunchDefaultsArgs";
import type { AgentDynamicModeChoicesArgs } from "./generated/contracts/bridge/AgentDynamicModeChoicesArgs";
import type { ApplySessionSettingsArgs } from "./generated/contracts/bridge/ApplySessionSettingsArgs";
import type { SessionTuiState } from "./generated/contracts/bridge/SessionTuiState";
import type { RecordSessionSettingsArgs } from "./generated/contracts/bridge/RecordSessionSettingsArgs";
import type { QueueSessionSettingsArgs } from "./generated/contracts/bridge/QueueSessionSettingsArgs";
import type { LaunchDefaults } from "./generated/contracts/LaunchDefaults";
import type { DynamicModeChoice } from "./generated/contracts/DynamicModeChoice";
import type { ModeTraits } from "./generated/contracts/ModeTraits";
import type { Ask } from "./generated/contracts/Ask";
import type { AnswerLeadGateArgs } from "./generated/contracts/bridge/AnswerLeadGateArgs";
import type { RetryLeadGateDeliveryArgs } from "./generated/contracts/bridge/RetryLeadGateDeliveryArgs";
import type { CheckProviderHooksArgs } from "./generated/contracts/bridge/CheckProviderHooksArgs";
import type { RepairProviderHooksArgs } from "./generated/contracts/bridge/RepairProviderHooksArgs";
import type { RefreshUsageArgs } from "./generated/contracts/bridge/RefreshUsageArgs";
import type { ProviderArg } from "./generated/contracts/bridge/ProviderArg";
import type { SetActiveProfileArgs } from "./generated/contracts/bridge/SetActiveProfileArgs";
import type { RefreshProfileUsageArgs } from "./generated/contracts/bridge/RefreshProfileUsageArgs";
import type { ProfileTokenUsageArgs } from "./generated/contracts/bridge/ProfileTokenUsageArgs";
import type { FileMentionCandidatesArgs } from "./generated/contracts/bridge/FileMentionCandidatesArgs";
import type { FilePathArgs } from "./generated/contracts/bridge/FilePathArgs";
import type { FileSearchArgs } from "./generated/contracts/bridge/FileSearchArgs";
import type { ForkSessionArgs } from "./generated/contracts/bridge/ForkSessionArgs";
import type { ContinueInTerminalArgs } from "./generated/contracts/bridge/ContinueInTerminalArgs";
import type { GetChatHistoryArgs } from "./generated/contracts/bridge/GetChatHistoryArgs";
import type { GetLiveSessionsPageArgs } from "./generated/contracts/bridge/GetLiveSessionsPageArgs";
import type { GetSessionAdminPageArgs } from "./generated/contracts/bridge/GetSessionAdminPageArgs";
import type { GetSubagentTranscriptArgs } from "./generated/contracts/bridge/GetSubagentTranscriptArgs";
import type { ChatJournalSnapshotArgs } from "./generated/contracts/bridge/ChatJournalSnapshotArgs";
import type { ChatJournalSinceArgs } from "./generated/contracts/bridge/ChatJournalSinceArgs";
import type { ProbeSubagentStatesArgs } from "./generated/contracts/bridge/ProbeSubagentStatesArgs";
import type { GhPrCreateArgs } from "./generated/contracts/bridge/GhPrCreateArgs";
import type { GhPrMergeArgs } from "./generated/contracts/bridge/GhPrMergeArgs";
import type { ForgeChooseRepoArgs } from "./generated/contracts/bridge/ForgeChooseRepoArgs";
import type { GitChangesOverviewArgs } from "./generated/contracts/bridge/GitChangesOverviewArgs";
import type { GitCommitArgs } from "./generated/contracts/bridge/GitCommitArgs";
import type { GitDiffSummaryArgs } from "./generated/contracts/bridge/GitDiffSummaryArgs";
import type { SidebarGitBadgesArgs } from "./generated/contracts/bridge/SidebarGitBadgesArgs";
import type { SidebarGitBadgeDto } from "./generated/contracts/SidebarGitBadgeDto";
import type { GitDirArgs } from "./generated/contracts/bridge/GitDirArgs";
import type { GitFileDiffArgs } from "./generated/contracts/bridge/GitFileDiffArgs";
import type { GitForgeStatusArgs } from "./generated/contracts/bridge/GitForgeStatusArgs";
import type { GitJobStatusArgs } from "./generated/contracts/bridge/GitJobStatusArgs";
import type { GitPathsArgs } from "./generated/contracts/bridge/GitPathsArgs";
import type { GitRepoArgs } from "./generated/contracts/bridge/GitRepoArgs";
import type { GitDiscardUndoArgs } from "./generated/contracts/bridge/GitDiscardUndoArgs";
import type { GitSetIdentityArgs } from "./generated/contracts/bridge/GitSetIdentityArgs";
import type { HideWorkspaceArgs } from "./generated/contracts/bridge/HideWorkspaceArgs";
import type { PinWorkspaceArgs } from "./generated/contracts/bridge/PinWorkspaceArgs";
import type { LeadTaskSnapshotArgs } from "./generated/contracts/bridge/LeadTaskSnapshotArgs";
import type { ListSubdirectoriesArgs } from "./generated/contracts/bridge/ListSubdirectoriesArgs";
import type { ManagedTerminalSnapshotArgs } from "./generated/contracts/bridge/ManagedTerminalSnapshotArgs";
import type { MoveSessionRankArgs } from "./generated/contracts/bridge/MoveSessionRankArgs";
import type { NewSessionArgs } from "./generated/contracts/bridge/NewSessionArgs";
import type { SwitchSessionEngineArgs } from "./generated/contracts/bridge/SwitchSessionEngineArgs";
import type { SwitchSessionSourceArgs } from "./generated/contracts/bridge/SwitchSessionSourceArgs";
import type { RecentCwdsArgs } from "./generated/contracts/bridge/RecentCwdsArgs";
import type { RegisterApprovalConsumerArgs } from "./generated/contracts/bridge/RegisterApprovalConsumerArgs";
import type { RemoveSessionWorktreeArgs } from "./generated/contracts/bridge/RemoveSessionWorktreeArgs";
import type { RemoveWorktreePathArgs } from "./generated/contracts/bridge/RemoveWorktreePathArgs";
import type { RenameSessionArgs } from "./generated/contracts/bridge/RenameSessionArgs";
import type { ResizeManagedTerminalArgs } from "./generated/contracts/bridge/ResizeManagedTerminalArgs";
import type { ResolvePendingApprovalArgs } from "./generated/contracts/bridge/ResolvePendingApprovalArgs";
import type { RespondRuntimeRequestArgs } from "./generated/contracts/bridge/RespondRuntimeRequestArgs";
import type { SavePastedAttachmentArgs } from "./generated/contracts/bridge/SavePastedAttachmentArgs";
import type { ResolveChatImageArgs } from "./generated/contracts/bridge/ResolveChatImageArgs";
import type { PromptQueueEnqueueArgs } from "./generated/contracts/bridge/PromptQueueEnqueueArgs";
import type { PromptQueueEditArgs } from "./generated/contracts/bridge/PromptQueueEditArgs";
import type { PromptQueueReorderArgs } from "./generated/contracts/bridge/PromptQueueReorderArgs";
import type { PromptQueueEntryArgs } from "./generated/contracts/bridge/PromptQueueEntryArgs";
import type { PromptQueueDispatchChatArgs } from "./generated/contracts/bridge/PromptQueueDispatchChatArgs";
import type { PromptQueueFinishArgs } from "./generated/contracts/bridge/PromptQueueFinishArgs";
import type { QueueDraftDto } from "./generated/contracts/QueueDraftDto";
import type { QueuedPromptDto } from "./generated/contracts/QueuedPromptDto";
import type { PromptQueueChangedDto } from "./generated/contracts/PromptQueueChangedDto";
import type { CheckpointTurnDto } from "./generated/contracts/CheckpointTurnDto";
import type { CheckpointRestoreDto } from "./generated/contracts/CheckpointRestoreDto";
import type { CheckpointTurnArgs } from "./generated/contracts/bridge/CheckpointTurnArgs";
import type { CheckpointFileArgs } from "./generated/contracts/bridge/CheckpointFileArgs";
import type { CheckpointRestoreArgs } from "./generated/contracts/bridge/CheckpointRestoreArgs";
import type { CheckpointUndoArgs } from "./generated/contracts/bridge/CheckpointUndoArgs";
import type { PrReviewDto } from "./generated/contracts/PrReviewDto";
import type { PrReviewArgs } from "./generated/contracts/bridge/PrReviewArgs";
import type { PrCommentArgs } from "./generated/contracts/bridge/PrCommentArgs";
import type { PrLineCommentArgs } from "./generated/contracts/bridge/PrLineCommentArgs";
import type { PrMonitorSetArgs } from "./generated/contracts/bridge/PrMonitorSetArgs";
import type { PrMonitorWakeArgs } from "./generated/contracts/bridge/PrMonitorWakeArgs";
import type { SearchChatTranscriptsArgs } from "./generated/contracts/bridge/SearchChatTranscriptsArgs";
import type { SendBackgroundPromptArgs } from "./generated/contracts/bridge/SendBackgroundPromptArgs";
import type { DelegationActArgs } from "./generated/contracts/bridge/DelegationActArgs";
import type { SessionArg } from "./generated/contracts/bridge/SessionArg";
import type { SendAcpPromptArgs } from "./generated/contracts/bridge/SendAcpPromptArgs";
import type { StopChatTaskArgs } from "./generated/contracts/bridge/StopChatTaskArgs";
import type { UndoChatTurnArgs } from "./generated/contracts/bridge/UndoChatTurnArgs";
import type { StopAcpSessionArgs } from "./generated/contracts/bridge/StopAcpSessionArgs";
import type { SetArchivedArgs } from "./generated/contracts/bridge/SetArchivedArgs";
import type { SetKeepAwakeArgs } from "./generated/contracts/bridge/SetKeepAwakeArgs";
import type { SetPushPausedArgs } from "./generated/contracts/bridge/SetPushPausedArgs";
import type { SetSessionLaunchSelectionArgs } from "./generated/contracts/bridge/SetSessionLaunchSelectionArgs";
import type { SetWorkspaceOrderArgs } from "./generated/contracts/bridge/SetWorkspaceOrderArgs";
import type { StartManagedTerminalArgs } from "./generated/contracts/bridge/StartManagedTerminalArgs";
import type { StopManagedTerminalArgs } from "./generated/contracts/bridge/StopManagedTerminalArgs";
import type { TakeoverManagedTerminalArgs } from "./generated/contracts/bridge/TakeoverManagedTerminalArgs";
import type { UnregisterApprovalConsumerArgs } from "./generated/contracts/bridge/UnregisterApprovalConsumerArgs";
import type { WorktreeStatusArgs } from "./generated/contracts/bridge/WorktreeStatusArgs";
import type { WriteManagedTerminalArgs } from "./generated/contracts/bridge/WriteManagedTerminalArgs";
import type { SubagentProbeDto } from "./generated/contracts/SubagentProbeDto";
import type { TerminalScreenFrameDto } from "./generated/contracts/TerminalScreenFrameDto";
export type { TerminalScreenFrameDto };
import type { TerminalPaintDto } from "./generated/contracts/TerminalPaintDto";
import type { ManagedTerminalSnapshotDto } from "./generated/contracts/ManagedTerminalSnapshotDto";
import type { LineageEntryDto } from "./generated/contracts/LineageEntryDto";
import type { PendingApprovalDto } from "./generated/contracts/PendingApprovalDto";
import type { SwitchStartedDto } from "./generated/contracts/SwitchStartedDto";
import type { PendingLaunchDto } from "./generated/contracts/PendingLaunchDto";
import type { PendingInteractionDto } from "./generated/contracts/PendingInteractionDto";
import type { RuntimeRequestDto } from "./generated/contracts/RuntimeRequestDto";
import type { LoginDoneEvent } from "./generated/contracts/LoginDoneEvent";
import type { GitDiffSummaryDto } from "./generated/contracts/GitDiffSummaryDto";
import type { GitChangedFileDto } from "./generated/contracts/GitChangedFileDto";
import type { PullRequestDto } from "./generated/contracts/PullRequestDto";
import type { ForgeStatusDto } from "./generated/contracts/ForgeStatusDto";
import type { GitToolDto } from "./generated/contracts/GitToolDto";
import type { GithubDeviceCodeDto } from "./generated/contracts/GithubDeviceCodeDto";
import type { GithubAccountDto } from "./generated/contracts/GithubAccountDto";
import type { ForgeAccountDto } from "./generated/contracts/ForgeAccountDto";
import type { ForgeAccountsDto } from "./generated/contracts/ForgeAccountsDto";
import type { ForgeDeviceCodeDto } from "./generated/contracts/ForgeDeviceCodeDto";
import type { GitJobDto } from "./generated/contracts/GitJobDto";
import type { MergeResultDto } from "./generated/contracts/MergeResultDto";
import type { PushResultDto } from "./generated/contracts/PushResultDto";
import type { PullResultDto } from "./generated/contracts/PullResultDto";
import type { GitBranchDto } from "./generated/contracts/GitBranchDto";
import type { GitHistoryEntryDto } from "./generated/contracts/GitHistoryEntryDto";
import type { GitBlamePageDto } from "./generated/contracts/GitBlamePageDto";
import type { GitFileDiffDto } from "./generated/contracts/GitFileDiffDto";
import type { RepoChangesDto } from "./generated/contracts/RepoChangesDto";
import type { DirEntryDto } from "./generated/contracts/DirEntryDto";
import type { WorkspaceTextIndexDto } from "./generated/contracts/WorkspaceTextIndexDto";
import type { WorkspaceTextPageDto } from "./generated/contracts/WorkspaceTextPageDto";
import type { FileTextDto } from "./generated/contracts/FileTextDto";
import type { FileOpenerDto } from "./generated/contracts/FileOpenerDto";
import type { ImagePreviewDto } from "./generated/contracts/ImagePreviewDto";
import type { SearchFileHitDto } from "./generated/contracts/SearchFileHitDto";
import type { SearchLineHitDto } from "./generated/contracts/SearchLineHitDto";
import type { SearchResultDto } from "./generated/contracts/SearchResultDto";
import type { ItemAttachmentDto } from "./generated/contracts/ItemAttachmentDto";
import type { ItemDto } from "./generated/contracts/ItemDto";
import type { ItemLedgerEntryDto } from "./generated/contracts/ItemLedgerEntryDto";
import type { ItemLedgerInputDto } from "./generated/contracts/ItemLedgerInputDto";
import type { ItemSessionLinkDto } from "./generated/contracts/ItemSessionLinkDto";
import type { ItemSplitResultDto } from "./generated/contracts/ItemSplitResultDto";
import type { ItemCreateArgs } from "./generated/contracts/bridge/ItemCreateArgs";
import type { ItemIdArgs } from "./generated/contracts/bridge/ItemIdArgs";
import type { ItemLedgerStatusArgs } from "./generated/contracts/bridge/ItemLedgerStatusArgs";
import type { ItemLinkSessionArgs } from "./generated/contracts/bridge/ItemLinkSessionArgs";
import type { ItemListArgs } from "./generated/contracts/bridge/ItemListArgs";
import type { ItemMergeArgs } from "./generated/contracts/bridge/ItemMergeArgs";
import type { ItemSaveImageArgs } from "./generated/contracts/bridge/ItemSaveImageArgs";
import type { ItemSetDoneArgs } from "./generated/contracts/bridge/ItemSetDoneArgs";
import type { ItemSplitLedgerArgs } from "./generated/contracts/bridge/ItemSplitLedgerArgs";
import type { ItemUpdateArgs } from "./generated/contracts/bridge/ItemUpdateArgs";

export type {
  RepoChangesDto,
  GitDiffSummaryDto,
  GitFileDiffDto,
  DirEntryDto,
  FileTextDto,
  FileOpenerDto,
  ImagePreviewDto,
  SearchFileHitDto,
  SearchLineHitDto,
  SearchResultDto,
  ItemAttachmentDto,
  ItemDto,
  ItemLedgerEntryDto,
  ItemLedgerInputDto,
  ItemSessionLinkDto,
  ItemSplitResultDto,
};

/**
 * agent 身份串（`"claude"` / `"kimi"` / …），与 Rust 侧 `meowo_agent::AgentId` 同值。
 *
 * 刻意**不是**联合类型：agent 名单由后端的 `list_agents()` 下发，前端不再维护自己的一份
 * （此前加一个 CLI 要同步 4 处：这个联合、PROVIDERS 表、测试里的 EXPECTED_KEYS、Rust 的枚举）。
 * DB 里还可能存着本版本尚不认识的 id，联合类型会对它撒谎。
 */
export type AgentId = string;

/**
 * 后端下发的一个 agent。前端认识 agent 的唯一途径。
 *
 * 类型由 ts-rs 从 `meowo_agent::descriptor::AgentDescriptor` 生成（字段注释见生成文件，
 * CI diff 守卫同步）；此处仅把 id 收窄为 `AgentId` 别名、保持既有导出名。
 */
export type AgentDescriptor = Omit<AgentDescriptorDto, "id"> & { id: AgentId };

// 启动选项 / 模型预设 / 斜杠命令 / 模式控制：全部由 ts-rs 生成，原名重导出。
export type { LaunchChoice, LaunchOption, ModelPreset, ModelCatalogEntry, SlashCommand, ModeInput, ModeOption, ModeScreenMarker, ModeControl, LaunchDefaults, DynamicModeChoice, ModeTraits, Ask, SessionTuiState };

/**
 * 对话页能力，由**安装实况**组装：插件内置表 ∪ 用户/项目目录里发现的自定义命令 + CLI 版本。
 * 不随 `list_agents()` 静态下发——它依赖会话的 cwd（项目级命令）且随安装变化。
 * 类型由 ts-rs 从 `meowo_agent::chat_ui::ChatUi` 生成。`selector_anchors[].kind` 的取值
 * 约定（"input" | "chat"）与 terminalAttention 对齐，生成类型上是 string——后端为权威。
 */
export type ChatUi = ChatUiDto;

/** API 中转能力表（后端 `RelayUi` 的生成镜像；导出名沿用前端习惯的 RelayCapability）。 */
export type RelayCapability = RelayUi;

/** DB 行类型由 ts-rs 从 meowo-store 生成；此处仅把 status 收窄为已知取值集。 */
export type Todo = Omit<TodoRowDto, "status"> & { status: "pending" | "in_progress" | "completed" };
export type Session = Omit<SessionDto, "status"> & { status: "running" | "waiting" | "ended" | "stale" };

/**
 * 看板/侧栏的一张会话卡 = store 的 `LiveSession`（ts-rs 生成）+ **app 层增补**。
 * 增补字段来自 `session_query.rs` 的 `LiveItem`（serde flatten 到同层）：它们依赖进程表/
 * PTY/屏幕检测，store 层给不出，故仍手写——LiveItem 在 meowo-app crate，不参与契约导出
 * （契约步骤只跑 protocol/agent/store 的 --lib，不编译整个 tauri 宿主）。
 */
export type LiveSession = Omit<LiveSessionDto, "session" | "todos" | "column" | "pending_review" | "provider"> & {
  session: Session;
  todos: Todo[];
  column: "todo" | "doing" | "done";
  /** 待审批子态:回合中途等用户介入(批准工具/回答提问/批准计划);无则 null。 */
  pending_review: "approval" | "question" | "plan" | "gate" | null;
  /** agent 身份（如 "claude"）。DB 里可能存着本版本不认识的 id，故不是联合类型。 */
  provider: AgentId;
} & {
  // ── 以下为 LiveItem 的 app 层增补 ──
  connected: boolean;
  /** 本 GUI 进程正托管该会话的 PTY；门控贴纸卡片菜单「结束会话」的可见性。 */
  pty_managed: boolean;
  /**
   * 「结束会话」入口口径：pty_managed，或会话进程仍活着（broker 已收掉 PTY 记录的孤儿
   * 会话，stop_managed_terminal 会按 pid 杀树兜底）。后台会话恒 false（supervisor 会
   * 拉回）；外库卡恒 false（只有观察权）。后端 session_endable 是唯一口径来源。
   */
  endable: boolean;
  /**
   * 托管会话的屏幕检测状态（后端对 PTY 末屏做终端仿真 + 规则匹配，见 pty.rs ScreenProbe）。
   * 比 DB status 实时：blocked = 屏幕上挂着审批/提问 UI。null/缺省 = 非托管会话、
   * 无规则集或启动宽限内——此时卡片回退 DB status 口径。
   */
  screen_state?: "working" | "idle" | "blocked" | null;
  /**
   * screen_state 是否来自无规则命中的回退（后端 detect.rs FALLBACK_RULE_ID）。回退 idle
   * 是「什么都没认出来」而非「确认空闲」——卡片角标据此从自信的「等你」降级为中性点
   * （T-15）；tab 归属等判定不消费它。
   */
  screen_assumed?: boolean;
  /**
   * 由 agent 自己的后台守护进程托管（Claude Code FleetView 的后台会话）。这类卡片是
   * agent 在会话中途自行派生的——用户没开过它，看板却凭空多出一张卡。界面据此标注来历，
   * 并收起接管/结束/定位终端：那几条路对它注定失败（supervisor 会把被杀的进程拉回来，
   * 它也没有终端窗口可切）。
   */
  background: boolean;
  errored: boolean;
  error_label: string | null;
  error_raw: string | null;
  /**
   * 还在跑的后台子任务数（transcript 分析）。主回合停了（status=waiting/屏幕 idle）
   * 但它非零时，卡片环与分组都按「运行中」处理——后台委派还在独立干活，不该催人。
   */
  busy_subagents: number;
  /**
   * 还在跑的后台命令数。没有子任务、只剩它时活动态是「后台运行」（运行色静态点、不计时），
   * 分组仍归「运行中」。旧后端不带这个字段，按 0 处理。
   */
  busy_shells?: number;
  /**
   * 屏幕上正挂着的自动重试（后端 detect.rs retry_note，与对话页运行条同一串正则）：
   * attempt = 请求出错按次数重试；stalled = 请求发出后迟迟没回应，等倒计时重发。
   * 缺省/null = 没有在重试，或非托管会话（读不到屏幕）。
   */
  screen_retry?: { kind: "attempt"; attempt: number; max: number } | { kind: "stalled" } | null;
  /** 回合结束时用户没在看这个会话（后端 watch 标记，打开即清）。可选：旧后端不带。 */
  unread?: boolean;
  /** 最近一条 AI 正文的轻推预览（清洗+截断），hover 卡片时速览；无正文回合为 null。 */
  preview: string | null;
  /** 所属账号的展示名（profile 已删时回退 id 本身）；null = 默认账号，不显示徽章。 */
  profile_name: string | null;
  /**
   * 来自另一个实例的库（dev 构建只读聚合安装版 ~/.meowo/board.db 的会话）。
   * 该会话的 PTY/审批/收尾归安装版，本实例只有观察权：卡片标注来源，全部操作入口收起。
   * id 已被后端加高位偏移防撞——即使漏禁某个入口，本库无此行，命令落空成 no-op。
   */
  foreign: boolean;
  /** 已归档会话的工作目录已不在磁盘上（worktree 被清理等）。可选：旧后端不带。 */
  cwd_missing?: boolean;
  /** 会话开在 linked worktree 里时主检出的根目录；分组键 = origin_root ?? cwd。可选：旧后端不带。 */
  origin_root?: string | null;
  /**
   * 外部会话：用户在 Meowo 之外的终端里起的、此刻还在跑的会话（后端 session_query::is_external_session
   * 是唯一口径）。侧栏收进底部分组、不上灵动岛、不提醒。只经 externalSessions.ts 读，不自己拼。
   * 可选：旧后端不带，按 false。
   */
  external?: boolean;
};

export type { LiveSessionCounts };

export type ChatItem = GeneratedChatItem;
export type ChatHistory = ChatHistoryDto;

// 桌面和手机都能调用：宿主按真实会话检查目录、账号和操作权限。
/** 主会话还没验收的全部子任务，按编号排列。执行者的会话只返回它自己那件。 */
export function delegationTasks(sessionId: number): Promise<Delegation[]> {
  return invoke("delegation_tasks", { sessionId } satisfies SessionArg);
}
export function delegationHistory(sessionId: number): Promise<Delegation[]> {
  return invoke("delegation_history", { sessionId } satisfies SessionArg);
}
/** 侧栏层级索引。归属由 store 的 child marker 判定，孤立子会话也会返回。 */
export function delegationSessionLinks(): Promise<DelegationSessionLink[]> {
  return invoke("delegation_session_links");
}
export function actOnDelegation(sessionId: number, action: DelegationAction): Promise<Delegation> {
  return invoke("delegation_act", { sessionId, action } satisfies DelegationActArgs);
}
export function updateDelegationSettings(sessionId: number, update: DelegationSettingsUpdate): Promise<Delegation> {
  return invoke("delegation_update_settings", { sessionId, update });
}
/** 一次委派可能派出多个子任务（kimi 的 AgentSwarm），故按分支返回。 */
export type SubagentRun = GeneratedSubagentRun;
/** 一次未结委派的侧车实测状态，见 {@link probeSubagentStates}。 */
export type SubagentProbe = SubagentProbeDto;

export type PendingApproval = PendingApprovalDto;
export type RuntimeRequest = RuntimeRequestDto;

/**
 * 取对话历史。offset>0 只回增量；offset=0 的首读默认只回尾部一屏（长会话可达上千条，
 * 全量会把巨大的 JSON 压到主线程），响应里的 `earliest`/`hasMore` 标记前面还有更早历史。
 * 「加载更早」传 `before`（= 上一屏响应的 earliest）向上翻一屏，只解析还没展示过的那段；
 * `full` 传 true 仍返回整段——只留给接续段历史这类「内容静态、只取一次」的场景。
 */
export function getChatHistory(sessionId: number, offset: number, full?: boolean, before?: number): Promise<ChatHistory> {
  return invoke("get_chat_history", { sessionId, offset, full, before } satisfies GetChatHistoryArgs);
}

/** 对话日志的全部条目（快照，reset=true）。只有 history.journal 为 true 的会话有内容。 */
/** 首开取尾部一页（before 不给）；往上翻传当前窗口下沿的 ord，取它前面的一页。 */
export function chatJournalSnapshot(sessionId: number, before?: number): Promise<JournalBatch> {
  return invoke("chat_journal_snapshot", { sessionId, before: before ?? null } satisfies ChatJournalSnapshotArgs);
}

/** 对话日志里游标之后改动过的条目：推送漏了一批时补齐用。 */
export function chatJournalSince(sessionId: number, cursor: number): Promise<JournalBatch> {
  return invoke("chat_journal_since", { sessionId, cursor } satisfies ChatJournalSinceArgs);
}

/**
 * 取一次子任务委派的完整时间线（用户展开那条 Agent 调用时才调用）。
 *
 * 子任务过程不在主 transcript 里，而在 provider 各自的侧车流中（claude 的
 * `subagents/agent-*.jsonl`、kimi 的 `agents/agent-N/wire.jsonl`）。刻意不并进
 * 历史轮询：一个会话可能有几十个子任务，跟着热路径一起读毫无必要。
 */
export function getSubagentTranscript(sessionId: number, toolUseId: string): Promise<SubagentRun[]> {
  return invoke("get_subagent_transcript", { sessionId, toolUseId } satisfies GetSubagentTranscriptArgs);
}

/**
 * 实测若干条**未结**委派此刻的状态（进度面板展开时才调用）。
 *
 * 折叠状态下的进度只能来自主链回执，而并行委派的回执要等同一步里的工具全部跑完才一起
 * 写盘——整批跑完之前，先收工的子任务在主链上毫无痕迹，面板只能一律显示「在跑」。侧车流
 * 自己带着终结标记，这条按需 I/O 逐条读它的尾部补齐；同 {@link getSubagentTranscript}，
 * 刻意不并进历史轮询。
 *
 * 返回值按 tool_use_id 索引，读不出状态的 id 直接缺席——「读不到」不等于「已结束」。
 */
export function probeSubagentStates(
  sessionId: number,
  toolUseIds: string[],
): Promise<Record<string, SubagentProbe>> {
  return invoke("probe_subagent_states", { sessionId, toolUseIds } satisfies ProbeSubagentStatesArgs);
}

/**
 * 重读会话当前模型并落库。模型平时由 Stop hook 写入，而 `/model` 切换不产生 Stop——
 * GUI 驱动切换后调它，对话页与贴纸才会立刻反映新模型，而不是等下一条消息跑完。
 */
export function refreshSessionModel(sessionId: number): Promise<string | null> {
  return invoke("refresh_session_model", { sessionId } satisfies SessionArg);
}

/**
 * 用会话日志里的待办快照重建 DB，返回条数。
 *
 * 待办平时由 hook 落库，但 hook 只在 meowo 在场时捕获得到——中途才启动、hook 漏接、
 * 或早先解析有误（如状态别名不认识）时，DB 会与 agent 的真实清单脱节，而日志一直是对的。
 * 切换会话时调一次即可；agent 不从日志提供待办时返回 0 并保持 DB 现状。
 */
export function refreshSessionTodos(sessionId: number): Promise<number> {
  return invoke("refresh_session_todos", { sessionId } satisfies SessionArg);
}

export function openChatWindow(sessionId: number): Promise<void> {
  return invoke("open_chat_window", { sessionId });
}

/** 在默认浏览器打开对话内容里的链接。后端只放行 http/https，其余 scheme 一律拒绝。 */
export function openLink(url: string): Promise<void> {
  return invoke("open_link", { url });
}

/** 应用自己发起的外链（关于页、更新窗里的官网 / 发布页）。后端只放行可信域白名单，
 *  比 openLink 更严：这类入口的目标用户没机会审视。 */
export function openUrl(url: string): Promise<void> {
  return invoke("open_url", { url });
}

/** 让后端聚焦（必要时打开）对话窗并切到设置页。窗口内优先走 settingsNav 的原地切页，
 *  灵动岛等没有设置页的窗口才直接调它。远程桥对它返 null。 */
export function openSettingsWindow(): Promise<void> {
  return invoke("open_settings");
}

/**
 * 把粘贴进对话输入框的图片/文件内容落成临时文件，返回绝对路径。
 * webview 剪贴板拿不到源文件路径（File 只有内容），附件协议却是「路径列表交给 CLI 读」，
 * 只能由宿主代为落盘。
 */
/// 让任意目录里的一张图能经 asset 协议预览（只放行这一个文件）。拖进来或文件对话框选的图不在
/// asset 白名单里，缩略图第一次加载失败时调它。桌面专用，手机走 /file 不需要。
export function allowImagePreview(path: string): Promise<boolean> {
  return invoke("allow_image_preview", { path });
}

/** 图片显示失败的原因码（前后端约定见任务目录 research/contract.md）：发图工具回执的
 *  `[Image error: <code>]` 前缀与 resolve_chat_image 的 error.code 同一套。 */
export type ChatImageErrorCode = "not_found" | "not_image" | "too_large" | "download_failed" | "forbidden";
export type ChatImageError = { code: ChatImageErrorCode | string; message: string };
/** resolve_chat_image 的结果：成功给 Meowo 图片目录里的持久路径，失败给原因（不抛错，失败是常态）。 */
export type ResolveChatImageResult = { path: string } | { error: ChatImageError };

/// 正文 Markdown 里的图片（本地路径、相对会话目录的路径、http(s) 网址）交给后端：校验是真图片后复制或下载进
/// ~/.meowo/images，回持久路径，页面再按路径经 asset 协议（手机经 /file）显示。页面不直连第三方，CSP 不放宽。
/// 手机端经远程桥，参数结构体在 meowo-protocol 的 bridge.rs。sessionId 是图所在的会话：手机桥只在该会话的
/// 工作目录、后端按会话推导的 Agent 产物目录与 ~/.meowo/images 内解析本地路径（越界一律 forbidden）。
/// 桌面命令不认这个参数，多带的键 Tauri 会忽略。
export function resolveChatImage(src: string, cwd: string | null, sessionId: number | null = null): Promise<ResolveChatImageResult> {
  return invoke("resolve_chat_image", { src, cwd, sessionId } satisfies ResolveChatImageArgs);
}

/// 灯箱的「保存」：把 Meowo 图片目录里的一张图复制到用户在保存框里选的位置。桌面专用，手机端用浏览器下载。
export function exportChatImage(path: string, dest: string): Promise<void> {
  return invoke("export_chat_image", { path, dest });
}

/// AI 用 send_file 交来的文件（快照在 ~/.meowo/files/sent）：桌面上打开、在文件夹中显示、另存为、问还在不在。
/// 源路径只认交付目录。手机端不走这些，下载走 /download（assetSrc.deliveredDownloadSrc）。
export function openDeliveredFile(path: string): Promise<void> {
  return invoke("open_delivered_file", { path });
}
export function revealDeliveredFile(path: string): Promise<void> {
  return invoke("reveal_delivered_file", { path });
}
export function saveDeliveredFile(path: string, dest: string): Promise<void> {
  return invoke("save_delivered_file", { path, dest });
}
export function deliveredFileExists(path: string): Promise<boolean> {
  return invoke("delivered_file_exists", { path });
}

export function savePastedAttachment(fileName: string, dataBase64: string): Promise<string> {
  return invoke("save_pasted_attachment", { fileName, dataBase64 } satisfies SavePastedAttachmentArgs);
}

export type { QueueDraftDto, QueuedPromptDto, PromptQueueChangedDto };

export function promptQueueList(sessionId: number): Promise<QueuedPromptDto[]> {
  return invoke("prompt_queue_list", { sessionId } satisfies SessionArg);
}

export function promptQueueEnqueue(sessionId: number, draft: QueueDraftDto): Promise<QueuedPromptDto> {
  return invoke("prompt_queue_enqueue", { sessionId, draft } satisfies PromptQueueEnqueueArgs);
}

export function promptQueueEdit(sessionId: number, id: number, draft: QueueDraftDto): Promise<boolean> {
  return invoke("prompt_queue_edit", { sessionId, id, draft } satisfies PromptQueueEditArgs);
}

/** 拖拽排序：ids 是排好的新顺序（只含还在等待的消息）。有一条已被领走或取消就整批不动、返回 false。 */
export function promptQueueReorder(sessionId: number, ids: number[]): Promise<boolean> {
  return invoke("prompt_queue_reorder", { sessionId, ids } satisfies PromptQueueReorderArgs);
}

export function promptQueueCancel(sessionId: number, id: number): Promise<boolean> {
  return invoke("prompt_queue_cancel", { sessionId, id } satisfies PromptQueueEntryArgs);
}

/** 仅对声明支持的对话宿主调用。null 限中断成功后整批续发。 */
export function promptQueueDispatchChat(sessionId: number, id: number | null): Promise<boolean> {
  return invoke("prompt_queue_dispatch_chat", { sessionId, id, afterInterrupt: id === null } satisfies PromptQueueDispatchChatArgs);
}

export function promptQueueClaimBatch(sessionId: number): Promise<QueuedPromptDto[]> {
  return invoke("prompt_queue_claim_batch", { sessionId } satisfies SessionArg);
}

export function promptQueueClaim(sessionId: number, id: number): Promise<QueuedPromptDto | null> {
  return invoke("prompt_queue_claim", { sessionId, id } satisfies PromptQueueEntryArgs);
}

export function promptQueueFinish(sessionId: number, id: number, delivered: boolean, claimedAt: number): Promise<boolean> {
  return invoke("prompt_queue_finish", { sessionId, id, delivered, claimedAt } satisfies PromptQueueFinishArgs);
}

/** 停止时扣下的排队消息（paused）放回等待，按先后自动发出。 */
export function promptQueueRelease(sessionId: number): Promise<void> {
  return invoke("prompt_queue_release", { sessionId } satisfies SessionArg);
}

export function promptQueueRetry(sessionId: number, id: number): Promise<boolean> {
  return invoke("prompt_queue_retry", { sessionId, id } satisfies PromptQueueEntryArgs);
}
export function promptQueueOrphans(): Promise<QueuedPromptDto[]> {
  return invoke("prompt_queue_orphans");
}
export function promptQueueRestoreOrphan(sessionId: number, id: number): Promise<QueuedPromptDto | null> {
  return invoke("prompt_queue_restore_orphan", { sessionId, id } satisfies PromptQueueEntryArgs);
}

/**
 * 把本地图片文件写进系统剪贴板，供紧随其后的 Ctrl-V 走 TUI 原生图片附加（支持多张：
 * 逐张写入、逐张等占位符）。首次写入前后端自动快照现有剪贴板内容；发送结束（无论
 * 成败）必须调 clipboardRestore 还原。失败会 reject——调用方据此回退指令文本，
 * 绝不能照常发 Ctrl-V（那会把剪贴板里别人的内容附给 agent）。
 */
export function clipboardSetImage(path: string): Promise<void> {
  return invoke("clipboard_set_image", { path });
}
/** 拉起系统框选截图，截完落进粘贴目录回路径；取消/超时回 null。只在桌面端用（不进远程白名单）。 */
export function captureScreenRegion(): Promise<string | null> {
  return invoke("capture_screen_region");
}
/** 还原 clipboardSetImage 快照下来的剪贴板内容；没有快照时为空操作。 */
export function clipboardRestore(): Promise<void> {
  return invoke("clipboard_restore");
}
/** 读剪贴板文本(终端右键粘贴)。readText 在 WebView2 要权限弹窗,走后端 arboard 零打扰。 */
export function clipboardText(): Promise<string | null> {
  return invoke("clipboard_text");
}

/**
 * 会话是否可能仍由**外部**终端持有——即托管前需要先接管（杀掉旧进程）而非直接恢复。
 *
 * `stale` 一并算入：它只表示久未有事件，进程未必已死。判活的事实源在后端（实时查进程表），
 * 前端这份 status 是轮询快照，只能保守。宁可多让用户确认一次接管（takeover 对已死进程同样
 * 安全——它会先判活，死了就直接恢复），也不要给出一个必然被后端拒绝的「直接恢复」按钮。
 */
export function isExternallyHeld(status?: string): boolean {
  return status === "running" || status === "waiting" || status === "stale";
}

/**
 * 对话窗/侧栏展示层的会话状态口径(后端 tab_class 是它的跨语言镜像,改任一端须同步)。
 * 优先级:connected 为假时绝不展示「在跑/在等」——DB 的 running 在进程死后、reaper
 * 收尾前是滞留值,直接展示就是假运行中;ended 同理让位于存活观测(恢复会话的轮询
 * 窗口期 DB 还挂着旧 'ended',而 PTY 已在跑,此时按 waiting 过渡而不是谎报已结束);
 * pending(待审批/待交互)高于 errored(出错,数据源为 LiveSession.errored /
 * ChatHistoryDto.errored),errored 高于其余:先处理卡住 Agent 的那件事,再看上一轮的错。
 * 看板 cardTone 同序。
 */

// 活动态阶梯住在 ./activity（无依赖模块，看板侧同源消费）。这里转出一份，历史调用点
// 从 ./api 取它也仍然成立。
export { activityTone };

/** background = 只剩后台命令在跑（见 activityTone）：画法是运行中的静态版——同色、不呼吸、不计时。 */
export type SessionTone = "running" | "background" | "pending" | "waiting" | "offline" | "ended" | "error";
export function sessionTone(
  connected: boolean,
  status?: string,
  pendingReview?: unknown,
  errored?: boolean,
  busySubagents?: number,
  screenState?: string | null,
  screenAssumed?: boolean,
  busyShells?: number,
): SessionTone {
  if (!connected) return status === "ended" ? "ended" : "offline";
  const activity = activityTone({ status, pendingReview, screenState, screenAssumed, busySubagents, busyShells });
  // 需要人做决定的（审批/提问/屏幕阻塞）压过出错（对照 Kimi 的优先级：待审批 > 待回答 > 失败）：
  // 出错只是「上一轮断了」，而审批挂着时 Agent 正卡在那里等你，先处理它才能继续。
  if (activity === "pending") return activity;
  if (errored) return "error";
  if (activity) return activity;
  // 阶梯没结论:已 ended(PTY 还挂着才算连着)如实归「已结束」,别再画成等你输入;
  // 其余按「在等你」兜底——连着又说不出在干嘛,最可能就是停在提示符上。
  return status === "ended" ? "ended" : "waiting";
}

/// 一条会话记录 → 会话状态。界面上的调用点都走这两个入口（对话窗手里的 ChatHistory、侧栏与名单手里的
/// LiveSession），不再逐个字段手传：手传的地方漏过字段——对话窗发送路径没传后台子任务数（主回合停了、
/// 后台子任务还在跑时，标题栏说运行中、发送却按空闲处理），两处「标记完成」的确认没传 screen_assumed
/// （做空 ⑩）。`sessionToneCallSites.test.ts` 扫描源码，保证没有别处再直接调 sessionTone。
export function historyTone(history: Pick<ChatHistory, "connected" | "status" | "pendingReview" | "errored" | "busySubagents" | "screenState" | "screenAssumed"> & Partial<Pick<ChatHistory, "busyShells">> | null | undefined): SessionTone {
  return sessionTone(history?.connected ?? false, history?.status, history?.pendingReview, history?.errored, history?.busySubagents, history?.screenState, history?.screenAssumed, history?.busyShells);
}

/// 主回合此刻的状态：与 historyTone 同一批事实，只是后台子任务不算「在跑」。
///
/// 对话窗的**交互**（发送走排队还是直接提交、能不能撤销/改模型、要不要显示插话去向）只看主回合：
/// 主回合停了、后台子代理还在跑时，Claude Code 的输入框照常可用，Enter 直接提交（终端底部是
/// 「✻ Waiting for 1 background agent to finish」加空闲提示符）。此前发送也按 historyTone 判，
/// 后台在跑就算运行中，消息被扣在「当前任务结束后发送」的队列里，运行条挂着「等这一步完成后
/// 插入你的插话」（实拍 2026-11-18）。**展示**（侧栏状态点、灵动岛、窗口标题记号、标记完成要不要
/// 确认）仍按 historyTone 算「运行中」：后台还在干活，不该催人，也不该被一下勾掉。
export function historyTurnTone(history: Pick<ChatHistory, "connected" | "status" | "pendingReview" | "errored" | "busySubagents" | "screenState" | "screenAssumed"> | null | undefined): SessionTone {
  return sessionTone(history?.connected ?? false, history?.status, history?.pendingReview, history?.errored, 0, history?.screenState, history?.screenAssumed);
}

export function liveSessionTone(row: Pick<LiveSession, "connected" | "session" | "pending_review" | "errored" | "busy_subagents" | "busy_shells" | "screen_state" | "screen_assumed">): SessionTone {
  return sessionTone(row.connected, row.session.status, row.pending_review, row.errored, row.busy_subagents, row.screen_state, row.screen_assumed, row.busy_shells);
}

export type ManagedTerminalSnapshot = ManagedTerminalSnapshotDto;
/** `options`：恢复时对启动选项的改选（option id → choice id，如 {permission:"bypassPermissions"}），
 *  省略 = 沿用会话存的选择。改选会被后端合并写回，成为会话新的持久形态。 */
export function startManagedTerminal(sessionId: number, cols: number, rows: number, options?: Record<string, string>): Promise<void> {
  return invoke("start_managed_terminal", { sessionId, cols, rows, options } satisfies StartManagedTerminalArgs);
}
/**
 * 接上一个后台会话的画面（Agent 自己托管的会话，见 LiveSession.background）。
 *
 * 走的是 Agent 留给自己 UI 的那条旁路 socket：能看画面、能改尺寸、能结束，但**不能发消息**
 * ——键盘输入另有一道 attach 流程尚未打通。所以接上之后只把终端视图当只读画面用。
 */
export function attachBackgroundSession(sessionId: number): Promise<void> {
  return invoke("attach_background_session", { sessionId } satisfies SessionArg);
}

/**
 * 向后台会话发一条消息。走 Agent 守护进程的控制通道，不经过 PTY——后台 worker 不消费
 * stdin，往它的终端写按键会石沉大海。发出后 agent 就开始干活，回复照常落进 transcript。
 */
/** 对话界面会话发一句话（支持原生附件路径，不支持的协议自动回退为文本路径）。 */
export function sendAcpPrompt(sessionId: number, text: string, attachments?: string[]): Promise<void> {
  return invoke("send_acp_prompt", {
    sessionId,
    text,
    ...(attachments && attachments.length > 0 ? { attachments } : {}),
  } satisfies SendAcpPromptArgs);
}

/** 中断对话界面会话的当前回合。 */
export function cancelAcpTurn(sessionId: number): Promise<void> {
  return invoke("cancel_acp_turn", { sessionId } satisfies SessionArg);
}

/** 单独停下一个子任务或后台命令，主回合照常进行。 */
export function stopChatTask(sessionId: number, itemId: string): Promise<void> {
  return invoke("stop_chat_task", { sessionId, itemId } satisfies StopChatTaskArgs);
}

/** 撤回对话界面会话的上一轮（Kimi KAP `:undo`、OpenCode `/revert`、Codex `thread/rollback`）。 */
export function undoChatTurn(sessionId: number, turnId?: string): Promise<void> {
  return invoke("undo_chat_turn", { sessionId, turnId: turnId ?? null } satisfies UndoChatTurnArgs);
}

/** 中断或失败后原位继续上一轮（Kimi KAP `:continue`）。 */
export function continueChatTurn(sessionId: number): Promise<void> {
  return invoke("continue_chat_turn", { sessionId } satisfies SessionArg);
}

/** 接管被外部窗口占用的会话（Kimi KAP `:takeover`）。 */
export function takeoverChatSession(sessionId: number): Promise<void> {
  return invoke("takeover_chat_session", { sessionId } satisfies SessionArg);
}

/** Claude 兼容家族成员的「状态上报」开关：关 = 摘掉 Meowo 的 hook、启动不再接；开 = 立即接线。 */
export function setAgentHooks(agentId: string, enabled: boolean): Promise<void> {
  return invoke("set_agent_hooks", { agentId, enabled });
}

/** 一家 agent 的启动配置。全空 = Meowo 自己找程序、不加参数和变量。 */
export type AgentLaunchConfig = {
  /** 程序路径或名字；空 = 用 Meowo 找到的程序。 */
  command: string;
  /** 启动参数原文，按 shell 规则切分。 */
  args: string;
  /** 设了值的环境变量名。值在系统加密存储里，不下发到界面。 */
  env_names: string[];
};

/** settings.json 里没有、展开行要显示的：不填命令时用的程序，和填了却找不到的程序原文。 */
export type AgentLaunchInfo = { default_command: string; command_missing: string | null; args_dropped_in_chat: boolean; reasoning_levels?: string[] };

export function agentLaunchInfo(agentId: string): Promise<AgentLaunchInfo> {
  return invoke<AgentLaunchInfo>("agent_launch_info", { agentId });
}

/** 保存自定义命令；空串恢复默认。找不到程序也会保存，返回值里 command_missing 非空。 */
export function setAgentCommand(agentId: string, command: string): Promise<AgentLaunchInfo> {
  return invoke<AgentLaunchInfo>("set_agent_command", { agentId, command });
}

/** 保存启动参数；引号没闭合会被拒绝（agent_launch/unclosed_quote）。 */
export function setAgentLaunchArgs(agentId: string, args: string): Promise<void> {
  return invoke("set_agent_launch_args", { agentId, args });
}

/** 设置（value 非空）或删除（value 为 null）一个环境变量。 */
export function setAgentEnv(agentId: string, name: string, value: string | null): Promise<void> {
  return invoke("set_agent_env", { agentId, name, value });
}

/** 会话启动选项里的对话会话标记（后端 terminal.rs 的 CHAT_SESSION_MARKER）。 */
export const CHAT_SESSION_MARKER = "meowo.ui";

/** 目录已删的会话「在原项目里继续」：只复制会话记录、把会话目录改成原项目并放回进行中，返回原项目目录。
 *  续接照常走恢复入口（终端会话拉起托管终端，对话会话发第一句话时重新打开）。 */
export function continueInOrigin(sessionId: number): Promise<string> {
  return invoke("continue_in_origin", { sessionId } satisfies SessionArg);
}

/** CLI 会话「在对话中继续」：收掉终端里的 CLI、确认退出后用同一个原生会话 id 接成对话会话（会话行不变）。 */
export function continueInChat(sessionId: number): Promise<void> {
  return invoke("continue_in_chat", { sessionId } satisfies SessionArg);
}

/** 对话会话「在终端中继续」：收掉对话进程，同一条会话在终端里恢复（会话 id 不变）。手机经桥同样可用。 */
export function continueInTerminal(sessionId: number, cols: number, rows: number): Promise<void> {
  return invoke("continue_in_terminal", { sessionId, cols, rows } satisfies ContinueInTerminalArgs);
}

/** 已结束的对话界面会话在对话里重新打开（沿用原会话行与原生会话 id）。 */
export function reopenChatSession(sessionId: number): Promise<void> {
  return invoke("reopen_chat_session", { sessionId } satisfies SessionArg);
}

/** 对话会话里的 `/clear`：新开一个对话会话接替这一段，返回新会话 id。 */
export function clearChatContext(sessionId: number): Promise<number> {
  return invoke("clear_chat_context", { sessionId } satisfies SessionArg);
}

/** 对话会话里的 `/fork` 和「分叉」：从最新的回复分出一个新的对话会话（原会话不动），返回新会话 id。 */
export function forkChatSession(sessionId: number): Promise<number> {
  return invoke("fork_chat_session", { sessionId } satisfies SessionArg);
}

/** 结束对话界面（ACP）的进程；之后对话页的「恢复」在终端里接着这个会话。
 *  forTerminal：先核对会话能在终端恢复（所属账号还在），不能就报错、不关进程。 */
export function stopAcpSession(sessionId: number, opts?: { forTerminal?: boolean }): Promise<void> {
  return invoke("stop_acp_session", { sessionId, forTerminal: opts?.forTerminal ?? false } satisfies StopAcpSessionArgs);
}

export function sendBackgroundPrompt(sessionId: number, text: string): Promise<void> {
  return invoke("send_background_prompt", { sessionId, text } satisfies SendBackgroundPromptArgs);
}

/** `options` 语义同 startManagedTerminal：接管时改权限模式等启动选项，省略 = 沿用。 */
export function takeoverManagedTerminal(sessionId: number, cols: number, rows: number, options?: Record<string, string>): Promise<void> {
  return invoke("takeover_managed_terminal", { sessionId, cols, rows, options } satisfies TakeoverManagedTerminalArgs);
}
/** 会话存的启动选项（option id → choice id）。恢复权限下拉据此把「沿用原设置」
 *  亮成具体档位；没存过 / 旧后端无此命令时为空。 */
export function sessionLaunchSelections(sessionId: number): Promise<Record<string, string>> {
  return invoke<Record<string, string>>("session_launch_selections", { sessionId } satisfies SessionArg).then((map) => map ?? {}).catch(() => ({}));
}
/** 把单个启动选项写进会话存档（合并写）。模型/权限是启动参数，resume/接管时回放
 *  ——对话页切换后不落库的话，每次重启都回默认档（1M 上下文档回落 200K，实拍）。
 *  写失败要让调用方知道（否则用户切了档、下次 resume 悄悄回默认），错误不在这里吞。 */
export function setSessionLaunchSelection(sessionId: number, option: string, choice: string): Promise<void> {
  return invoke<void>("set_session_launch_selection", { sessionId, option, choice } satisfies SetSessionLaunchSelectionArgs);
}
/**
 * 取终端输出快照。`since` 传上次拿到的 endOffset，只回增量——不传则全量（首帧用）。
 * backlog 上限 1 MiB，轮询里省掉的就是这一整份的 base64 + IPC 传输。
 */
export function managedTerminalSnapshot(sessionId: number, since?: number): Promise<ManagedTerminalSnapshot> {
  return invoke("managed_terminal_snapshot", { sessionId, since } satisfies ManagedTerminalSnapshotArgs);
}
export function managedTerminalBinding(sessionId: number): Promise<number | null> {
  return invoke("managed_terminal_binding", { sessionId } satisfies SessionArg);
}
/** 临时负 id 认领前的 provider/cwd；null = 不是 pending 启动（已认领或从未存在）。 */
export function managedTerminalPendingLaunch(sessionId: number): Promise<PendingLaunchDto | null> {
  return invoke("managed_terminal_pending_launch", { sessionId } satisfies SessionArg);
}
/** 托管 PTY 仿真后的整屏文本（自上而下）；null = 该会话无屏幕仿真。 */
export function managedTerminalFrame(sessionId: number): Promise<TerminalScreenFrameDto | null> {
  return invoke("managed_terminal_frame", { sessionId } satisfies SessionArg);
}

/** 带颜色的整屏（写进同尺寸的 xterm 即还原这一屏）；null = 该会话无屏幕仿真。手机 CLI 页用。 */
export function managedTerminalPainted(sessionId: number): Promise<TerminalPaintDto | null> {
  return invoke("managed_terminal_painted", { sessionId } satisfies SessionArg);
}

export function managedTerminalScreen(sessionId: number): Promise<string[] | null> {
  return invoke("managed_terminal_screen", { sessionId } satisfies SessionArg);
}
/// 分叉会话：后端用 CLI 原生分叉起一个独立的新会话，返回其临时 id（认领后换真 id）。
/// 远程桥未开放（前端在远程模式下不给入口）。
export function forkSession(sessionId: number, cols: number, rows: number): Promise<number> {
  return invoke("fork_session", { sessionId, cols, rows } satisfies ForkSessionArgs);
}
export function writeManagedTerminal(sessionId: number, data: string): Promise<void> {
  return invoke("write_managed_terminal", { sessionId, data } satisfies WriteManagedTerminalArgs);
}
export function resizeManagedTerminal(sessionId: number, cols: number, rows: number): Promise<void> {
  return invoke("resize_managed_terminal", { sessionId, cols, rows } satisfies ResizeManagedTerminalArgs);
}

/** 手机看 CLI 会话时让终端按手机屏幕排版并占住尺寸；cols/rows 传 0 = 放开，电脑恢复原尺寸。只给手机页用。 */
export function fitRemoteTerminal(sessionId: number, cols: number, rows: number): Promise<void> {
  return invoke("fit_remote_terminal", { sessionId, cols, rows } satisfies ResizeManagedTerminalArgs);
}

/** 对话窗右侧面板的「终端」页签：会话目录下的普通 shell（后端 shell_terminal.rs）。
 *  手机端不给，这些命令都不在 remote.rs 白名单里。 */
export type ShellTerminalInfo = {
  id: number; owner: number; title: string; exited: boolean;
  /** 前端轮询补上的：shell 底下正在跑的程序名（node、python…），空闲时没有。 */
  running?: string;
};
/** replay = 前端已显示过的历史，重放时不能再答里面的终端查询。 */
export type ShellTerminalEvent = { kind: "output"; data: string; replay: boolean } | { kind: "exit"; code: number | null };
export function openShellTerminal(owner: number, cwd: string, cols: number, rows: number): Promise<ShellTerminalInfo> {
  return invoke("shell_terminal_open", { owner, cwd, cols, rows });
}
export function listShellTerminals(owner: number): Promise<ShellTerminalInfo[]> {
  return invoke("shell_terminal_list", { owner });
}
/** 全部会话的面板终端（关窗确认用；手机端不给，在 remote.rs 拒绝名单里）。 */
export function listAllShellTerminals(): Promise<ShellTerminalInfo[]> {
  return invoke("shell_terminal_list_all");
}
/** 挂上输出通道；第一帧是历史输出回放。返回代次，卸载时交给 detachShellTerminal。 */
export function attachShellTerminal(id: number, onEvent: (event: ShellTerminalEvent) => void): Promise<number> {
  const channel = new Channel<ShellTerminalEvent>();
  channel.onmessage = onEvent;
  return invoke("shell_terminal_attach", { id, onEvent: channel });
}
export function detachShellTerminal(id: number, generation: number): Promise<void> {
  return invoke("shell_terminal_detach", { id, generation });
}
export function writeShellTerminal(id: number, data: string): Promise<void> {
  return invoke("shell_terminal_write", { id, data });
}
export function resizeShellTerminal(id: number, cols: number, rows: number): Promise<void> {
  return invoke("shell_terminal_resize", { id, cols, rows });
}
export function closeShellTerminal(id: number): Promise<void> {
  return invoke("shell_terminal_close", { id });
}
/** 这些终端里还在跑的程序；只返回不空闲的那些。关页签前用来确认。 */
export type ShellBusy = { id: number; title: string; processes: { pid: number; name: string }[] };
export function shellTerminalBusy(ids: number[]): Promise<ShellBusy[]> {
  return invoke("shell_terminal_busy", { ids });
}

/** 对话窗右侧面板的「浏览器」页签：chat 窗口里叠的原生子 webview（后端 browser_pane.rs）。
 *  手机端不给，这些命令都不在 remote.rs 白名单里。 */
export type BrowserPaneInfo = {
  id: number; owner: number; url: string; title: string; loading: boolean;
  /** agent 正在操作（最近几秒调过浏览器工具）。 */
  agentActive: boolean;
  /** 用户点了「接管」，agent 的操作会被拒绝。 */
  agentPaused: boolean;
  /** 操作这个页签的 agent 叫什么（"Claude" / "Kimi"），没查到是 null。 */
  agentName?: string | null;
  /** agent 眼下这一步；kind 见 i18n 的 browserAgentSteps，target 是网址、元素名或按键。停手时为 null。 */
  agentAction?: { kind: string; target: string | null } | null;
  /** 页面缩放比例（1 = 100%）。 */
  zoom: number;
  /** 最近几次下载，旧的在前；面板只显示最后一条。 */
  downloads: BrowserDownload[];
  /** 网页在等用户答复的权限请求（只给排在最前的一条）。kind 见 browser_permission.rs。 */
  permission: BrowserPermission | null;
  /** 用户刚阻止的请求：同一页面不会再问，被拦的下载也没有事件，留一条提示（刷新后可重试）。 */
  blocked: BrowserPermission | null;
  /** 设备模拟（视口、UA、附加请求头），没模拟是 null。请求头只给名字，不给值。见 browser_emulation.rs。 */
  emulation?: BrowserEmulation | null;
  /** 本页签是否创建在独立扩展环境里（仅 Windows WebView2）。 */
  extensionsEnabled?: boolean;
};
export type BrowserEmulation = {
  metrics: { device: "desktop" | "tablet" | "mobile" | "custom"; width: number; height: number } | null;
  userAgent: string | null;
  headerNames: string[];
};
/** 用户在「…」菜单里选设备或还原（自定义尺寸、请求头只给 Agent 的工具用）。 */
export type EmulateSpec = { device?: "desktop" | "tablet" | "mobile" | "reset"; width?: number; height?: number; userAgent?: string };
export function emulateBrowserPane(id: number, spec: EmulateSpec): Promise<void> {
  return invoke("browser_pane_emulate", { id, device: spec.device ?? null, width: spec.width ?? null, height: spec.height ?? null, userAgent: spec.userAgent ?? null });
}
/** id 每条请求不同：前端据此判断答复是否已送达（见 BrowserPane 的防连点）。 */
export type BrowserPermission = { id: number; kind: string; host: string };
export type BrowserDownload = { id: number; fileName: string; state: "progress" | "done" | "failed" };
/** 网页权限请求的「允许 / 阻止」。 */
export function answerBrowserPanePermission(id: number, permission: number, allow: boolean): Promise<void> {
  return invoke("browser_pane_answer_permission", { id, permission, allow });
}
/** 在文件管理器里选中下好的文件（不打开）。download 是 BrowserDownload.id。 */
export function revealBrowserPaneDownload(id: number, download: number): Promise<void> {
  return invoke("browser_pane_reveal_download", { id, download });
}
export type BrowserExtensionItem = {
  key: string;
  source: "edge" | "chrome" | "custom";
  id: string | null;
  profile: string | null;
  path: string;
  name: string;
  version: string;
  enabled: boolean;
  hasKey: boolean;
  hasOpenPage: boolean;
  usesSidePanel: boolean;
  status: "idle" | "pending" | "loaded" | "failed";
  error: string | null;
};
export type BrowserExtensionList = {
  supported: boolean;
  enabled: boolean;
  extensions: BrowserExtensionItem[];
};
export function listBrowserExtensions(): Promise<BrowserExtensionList> {
  return invoke("browser_ext_list");
}
export function setBrowserExtensionsEnabled(enabled: boolean): Promise<BrowserExtensionList> {
  return invoke("browser_ext_set_enabled", { enabled });
}
export function toggleBrowserExtension(key: string, enabled: boolean): Promise<BrowserExtensionList> {
  return invoke("browser_ext_toggle", { key, enabled });
}
export function addCustomBrowserExtension(path: string): Promise<BrowserExtensionList> {
  return invoke("browser_ext_add_custom", { path });
}
export function removeCustomBrowserExtension(key: string): Promise<BrowserExtensionList> {
  return invoke("browser_ext_remove_custom", { key });
}
export function openBrowserExtensionPage(key: string): Promise<void> {
  return invoke("browser_ext_open_page", { key });
}
export function openBrowserPane(owner: number, url?: string): Promise<BrowserPaneInfo> {
  return invoke("browser_pane_open", { owner, url: url ?? null });
}
export function listBrowserPanes(owner: number): Promise<BrowserPaneInfo[]> {
  return invoke("browser_pane_list", { owner });
}
/** 占位区域的位置（CSS 像素，相对窗口内容区）；visible=false 让开：agent 用过的页签挪到窗口外接着渲染，其余藏起来（见 browser_pane.rs Placement）。 */
export function setBrowserPaneBounds(id: number, rect: { x: number; y: number; width: number; height: number }, visible: boolean): Promise<void> {
  return invoke("browser_pane_set_bounds", { id, ...rect, visible });
}
export function navigateBrowserPane(id: number, url: string): Promise<void> {
  return invoke("browser_pane_navigate", { id, url });
}
export function browserPaneAction(id: number, action: "back" | "forward" | "reload" | "print" | "zoom_in" | "zoom_out" | "zoom_reset"): Promise<void> {
  return invoke("browser_pane_action", { id, action });
}
/** 「接管」/「交还」：接管后 agent 的浏览器操作一律拒绝。 */
export function setBrowserPaneAgentPaused(id: number, paused: boolean): Promise<void> {
  return invoke("browser_pane_set_agent_paused", { id, paused });
}
/** 浮在网页上的提示胶囊（views/chat/AgentBar.tsx）启动时取一次页签状态。 */
export function agentBarState(id: number): Promise<BrowserPaneInfo> {
  return invoke("browser_pane_agent_bar_state", { id });
}
/** 提示胶囊量到自己的大小（含阴影留白），后端按它摆在网页底部中间。 */
export function fitAgentBar(id: number, width: number, height: number): Promise<void> {
  return invoke("browser_pane_agent_bar_fit", { id, width, height });
}
export function closeBrowserPane(id: number): Promise<void> {
  return invoke("browser_pane_close", { id });
}

/**
 * 取 PTY 当前**生效**的网格尺寸 `[cols, rows]`；未知（会话不在/后台旁路/尚未设过）为 `[0, 0]`。
 *
 * 终端页可见时每隔几秒查一次，与本地 fit 出的网格比对——不等就说明某次 resize 没落地，
 * 补发一次把 PTY 拉齐。刻意不复用快照：那个要把整个 backlog（可达 1 MiB）编码重传。
 */
export function managedTerminalGrid(sessionId: number): Promise<[number, number]> {
  return invoke("managed_terminal_grid", { sessionId } satisfies SessionArg);
}
export function stopManagedTerminal(sessionId: number): Promise<void> {
  return invoke("stop_managed_terminal", { sessionId } satisfies StopManagedTerminalArgs);
}
/** 声明 chat 窗终端视图「正在看」的会话——后端 emitter 只对它推送 pty-output 实时帧。 */
export function registerTerminalViewer(sessionId: number): Promise<void> {
  return invoke("register_terminal_viewer", { sessionId });
}
/** 注销「正在看」(后端 CAS,只清自己的注册,重挂竞态安全)。 */
export function unregisterTerminalViewer(sessionId: number): Promise<void> {
  return invoke("unregister_terminal_viewer", { sessionId });
}

/**
 * 「结束会话」的唯一流程:应用内确认模态(appConfirm,系统原生 MessageBox 样式与应用
 * 脱节已弃用;window.confirm 会被 webview 吞掉,同样不可用)→ 杀托管 PTY 进程。
 * 对话页标题栏与终端页操作条两个入口共用,确认文案/停止协议改这里一处。
 * busy 态与错误呈现由调用方负责(两处 UI 槽位不同):`onConfirmed` 在用户确认后、真正
 * 结束前触发,给调用方置 busy;返回 false = 用户取消;抛错 = 结束失败,调用方必须让它可见。
 */
export async function confirmStopSession(
  sessionId: number,
  text: { title: string; message: string },
  onConfirmed?: () => void,
): Promise<boolean> {
  // 保留 danger：杀的是正在执行任务的进程。主按钮复用 title（各入口都传「结束会话」），
  // 说清后果而不是通用「确定」（S-14）。
  const yes = await appConfirm(text.message, { title: text.title, danger: true, confirmLabel: text.title });
  if (!yes) return false;
  onConfirmed?.();
  await stopManagedTerminal(sessionId);
  return true;
}
/**
 * 该会话待处理的审批 + AskUserQuestion 题面，一次取回（合并自两条 400ms 轮询）。
 * push 事件（pending-approval / interactive-question）是主路径；事件在对话窗冷启动时
 * 会打进虚空（Tauri emit 不排队、不重放），轮询这条是把错过的卡补回来的唯一途径。
 */
export function pendingInteraction(sessionId: number): Promise<PendingInteractionDto> {
  return invoke("pending_interaction", { sessionId } satisfies SessionArg);
}
/** 收卡时撤下后端的待处理题面，避免轮询把已答过的题重新弹出来。 */
export function dismissInteractiveQuestion(sessionId: number): Promise<void> {
  return invoke("dismiss_interactive_question", { sessionId } satisfies SessionArg);
}
export function registerApprovalConsumer(sessionId: number, consumerId: string): Promise<void> {
  return invoke("register_approval_consumer", { sessionId, consumerId } satisfies RegisterApprovalConsumerArgs);
}
export function unregisterApprovalConsumer(consumerId: string): Promise<void> {
  return invoke("unregister_approval_consumer", { consumerId } satisfies UnregisterApprovalConsumerArgs);
}
export function resolvePendingApproval(sessionId: number, requestId: string, choice: string): Promise<void> {
  return invoke("resolve_pending_approval", { sessionId, requestId, choice } satisfies ResolvePendingApprovalArgs);
}
export function respondRuntimeRequest(sessionId: number, requestId: string, choice: string): Promise<void> {
  return invoke("respond_runtime_request", { sessionId, requestId, choice } satisfies RespondRuntimeRequestArgs);
}
export function openAttachedTerminal(sessionId: number): Promise<void> {
  return invoke("open_attached_terminal", { sessionId });
}

/**
 * 会话改名（写入与 Claude Code `/rename` 一致的记录，广播 board-changed）。
 * 看板卡片、侧栏、对话窗标题三个入口共用；以 cc_session_id 为键，provider
 * 让后端选对应插件的回写实现。
 */
export function renameSession(
  cwd: string | null | undefined,
  ccSessionId: string,
  title: string,
  provider?: string | null,
): Promise<void> {
  return invoke("rename_session", { cwd, sessionId: ccSessionId, title, provider } satisfies RenameSessionArgs);
}

/** 会话管理页的一页（对照 Kimi Code 的会话管理）。 */
export type SessionAdminPage = { items: LiveSession[]; total: number };
/** 会话管理页查询。status：all / open（进行中）/ done（已完成）；updatedBeforeDays：只要 N 天以前
 *  更新过的，null 不限；page 从 0 起。五个键恒发（远程桥 deny_unknown_fields，样例见 remote.rs）。 */
export function getSessionAdminPage(query: { workspaces: string[]; status: "all" | "open" | "done"; updatedBeforeDays: number | null; page: number; pageSize: number }): Promise<SessionAdminPage> {
  return invoke("get_session_admin_page", {
    workspaces: query.workspaces,
    status: query.status === "all" ? null : query.status,
    updatedBeforeDays: query.updatedBeforeDays,
    page: query.page,
    pageSize: query.pageSize,
  } satisfies GetSessionAdminPageArgs);
}

/** 侧栏拖拽排序：把会话挪到 aboveId 正下方（没有 above 时挂到 belowId 正上方）。
 *  桌面拖动、手机长按拖动共用（远程桥 MoveSessionRankArgs 同形）。 */
export function moveSessionRank(sessionId: number, aboveId: number | null, belowId: number | null): Promise<void> {
  return invoke("move_session_rank", { sessionId, aboveId, belowId } satisfies MoveSessionRankArgs);
}

/** 写工作区分组的手动顺序。只碰 workspace_order 一个字段：手机也要能拖分组头，
 *  而整份 setSettings 在远程是禁区（远程桥 SetWorkspaceOrderArgs 同形）。 */
export function setWorkspaceOrder(order: string[]): Promise<void> {
  return invoke("set_workspace_order", { order } satisfies SetWorkspaceOrderArgs);
}

/** 「运行时防止休眠」开关。手机设置面板用（整份 setSettings 在远程禁止；远程桥 SetKeepAwakeArgs 同形）。 */
export function setKeepAwake(enabled: boolean): Promise<void> {
  return invoke("set_keep_awake", { enabled } satisfies SetKeepAwakeArgs);
}

/** 暂停 / 恢复手机推送，只动开关不动地址（远程桥 SetPushPausedArgs 同形）。 */
export function setPushPaused(paused: boolean): Promise<void> {
  return invoke("set_push_paused", { paused } satisfies SetPushPausedArgs);
}

const pendingArchives = new Map<number, { archived: boolean }>();
let archiveRevision = 0;

// 手机轮询可能在归档写入前读到旧列表，写入后才返回。跨过写入结果的读需要重取，
// 写入还没结束时则只滤掉正在离开当前标签页的会话。
export function sidebarArchiveState() {
  return { revision: archiveRevision, pending: pendingArchives };
}

export async function setArchived(sessionId: number, archived: boolean): Promise<void> {
  const change = { archived };
  pendingArchives.set(sessionId, change);
  try {
    await invoke("set_archived", { sessionId, archived } satisfies SetArchivedArgs);
  } finally {
    if (pendingArchives.get(sessionId) === change) pendingArchives.delete(sessionId);
    archiveRevision++;
  }
}

/** 会话所在 worktree 能不能清理（PR 已合并、无改动、无未推提交…）。判定全在桌面端，手机端经桥拿同一份。 */
export function worktreeStatus(sessionId: number): Promise<WorktreeStatusDto> {
  return invoke("worktree_status", { sessionId } satisfies WorktreeStatusArgs);
}
/**
 * 删除会话所在 worktree 和本地分支。有进程占用时，只有它们全在 confirmedPids（用户看过名字的那批）里
 * 才结束它们继续删；否则什么都不动，返回此刻的占用清单。
 */
export function removeSessionWorktree(sessionId: number, expectedPath: string, confirmedPids: number[]): Promise<WorktreeRemovalDto> {
  // expectedPath：用户在确认框里看到的目录；后端此刻解析出的对不上就拒绝，不拿这次确认去删别处。
  return invoke("remove_session_worktree", { sessionId, expectedPath, confirmedPids } satisfies RemoveSessionWorktreeArgs);
}
/**
 * 按目录删 worktree：清单里没有会话的那些（agent 在终端里自己建的）用它。后端只认清理清单里出现过的目录，
 * 判定和 removeSessionWorktree 同一套；占用进程的处理也一样。
 */
export function removeWorktreePath(path: string, confirmedPids: number[]): Promise<WorktreeRemovalDto> {
  return invoke("remove_worktree_path", { path, confirmedPids } satisfies RemoveWorktreePathArgs);
}
/** Meowo 知道的全部 worktree（任何会话目录所在仓库的，不论里面有没有会话）及各自判定，批量清理用。 */
export function listCleanableWorktrees(): Promise<CleanableWorktreeDto[]> {
  return invoke("list_cleanable_worktrees");
}
export type { WorktreeStatusDto, WorktreeRemovalDto, CleanableWorktreeDto };

/** 在系统文件管理器里打开会话的工作目录。 */
export function openProjectDir(cwd: string): Promise<void> {
  return invoke("open_project_dir", { cwd });
}

/** 工作目录的 git 改动摘要；`isRepo` 为 false 时前端不显示「Diff」入口。 */
/** 当前分支的 Pull Request（经设置里的账号查；没账号 / 没有 PR 时 null）。后端按目录缓存 60s。桌面专用。 */
export function getPullRequest(cwd: string): Promise<PullRequestDto | null> {
  return invoke("git_pull_request", { cwd });
}
/// 按链接查会话里 agent 建过、动过的 PR（不看目录的当前分支，见 views/chat/sessionPrs）。桌面专用，手机不查。
export function getPullRequestByUrl(cwd: string, url: string): Promise<PullRequestDto | null> {
  return invoke("git_pull_request_by_url", { cwd, url });
}
export type { PullRequestDto, PrReviewDto };
export function prReview(cwd: string, sessionId: number, sessionCwd?: string | null): Promise<PrReviewDto | null> {
  return invoke("pr_review", { cwd, sessionId, ...(sessionCwd ? { sessionCwd } : {}) } satisfies PrReviewArgs);
}
export function prComment(cwd: string, number: number, body: string, review: boolean, sessionCwd?: string | null): Promise<void> {
  return invoke("pr_comment", { cwd, number, body, review, ...(sessionCwd ? { sessionCwd } : {}) } satisfies PrCommentArgs);
}
export function prLineComment(cwd: string, number: number, path: string, line: number, side: "NEW" | "OLD", body: string, sessionCwd?: string | null): Promise<void> {
  return invoke("pr_line_comment", { cwd, number, path, line, side, body, ...(sessionCwd ? { sessionCwd } : {}) } satisfies PrLineCommentArgs);
}
export function prMonitorSet(cwd: string, sessionId: number, enabled: boolean, sessionCwd?: string | null, key?: string): Promise<void> {
  return invoke("pr_monitor_set", { cwd, sessionId, enabled, ...(key ? { key } : {}), ...(sessionCwd ? { sessionCwd } : {}) } satisfies PrMonitorSetArgs);
}
export function prMonitorWake(sessionId: number, monitorKey: string, eventId: string): Promise<string> {
  return invoke("pr_monitor_wake", { sessionId, monitorKey, eventId } satisfies PrMonitorWakeArgs);
}

export function checkpointTurns(sessionId: number): Promise<CheckpointTurnDto[]> {
  return invoke("checkpoint_turns", { sessionId } satisfies SessionArg);
}
export function checkpointTurnDetail(sessionId: number, turn: number): Promise<CheckpointTurnDto | null> {
  return invoke("checkpoint_turn_detail", { sessionId, turn } satisfies CheckpointTurnArgs);
}
export function checkpointFileDiff(sessionId: number, turn: number, repoRoot: string, path: string): Promise<GitFileDiffDto> {
  return invoke("checkpoint_file_diff", { sessionId, turn, repoRoot, path } satisfies CheckpointFileArgs);
}
export function checkpointRestore(sessionId: number, turn: number, phase: "start" | "end"): Promise<CheckpointRestoreDto> {
  return invoke("checkpoint_restore", { sessionId, turn, phase } satisfies CheckpointRestoreArgs);
}
export function checkpointUndo(sessionId: number, id: number): Promise<CheckpointRestoreDto> {
  return invoke("checkpoint_undo", { sessionId, id } satisfies CheckpointUndoArgs);
}
export type { CheckpointTurnDto, CheckpointRestoreDto };

export function getGitDiffSummary(cwd: string): Promise<GitDiffSummaryDto> {
  return invoke("git_diff_summary", { cwd } satisfies GitDiffSummaryArgs);
}

/// 侧栏会话行的 PR / CI 与改动数（UI 优化 #54）。只回有 PR 或有改动的目录；PR 走 forge 缓存
/// （每仓库 ≥60s 查一次 GitHub，调用方窗口隐藏时后端只读缓存）。传参改动须同步 meowo_protocol::bridge
/// 的 SidebarGitBadgesArgs 与样例 payload 测试。
export function getSidebarGitBadges(cwds: readonly string[]): Promise<SidebarGitBadgeDto[]> {
  return invoke("sidebar_git_badges", { cwds } satisfies SidebarGitBadgesArgs);
}
export type { SidebarGitBadgeDto };

/** 单个文件的 diff（untracked=true 时由后端读盘合成伪 diff，见 GitFileDiffDto 注释）。 */
/// base：「已提交未合并」段的文件，看 base..HEAD。sessionCwd：cwd 不是会话目录本身（别的仓库、
/// worktree）时带上会话目录，手机远程页据此收口。两者没有就不传（老桥不认识的字段会被拒）。
export async function getGitFileDiff(cwd: string, path: string, untracked: boolean, base?: string | null, sessionCwd?: string | null, staged?: boolean): Promise<GitFileDiffDto> {
  const args = { cwd, path, untracked, ...(base ? { base } : {}), ...(sessionCwd ? { sessionCwd } : {}) } satisfies GitFileDiffArgs;
  if (base || untracked || staged == null) return invoke("git_file_diff", args satisfies GitFileDiffArgs);
  try {
    return await invoke("git_file_diff", { ...args, staged } satisfies GitFileDiffArgs);
  } catch (error) {
    // 手机页可能先于桌面更新。只有旧桥明确拒绝新字段时，才退回旧版的合并差异。
    if (!String(error).includes("remote/bad_args") || !String(error).includes("staged")) throw error;
    return invoke("git_file_diff", args satisfies GitFileDiffArgs);
  }
}

/// 「更改」面板的仓库清单（多仓库 + 已提交未合并），见 git.rs 的 git_changes_overview。
/// commands：会话最近的命令文本。agent 常常 cd 进 worktree 用命令干活，编辑工具一次没碰过它，
/// 后端据命令里出现的路径把这些 worktree 也列出来（用户要求 2026-11-09）。为空不传（老桥不认）。
/// detail：只给哪个仓库算完整内容（增删行数、「本分支已提交」），空串 = 默认那个；其余仓库只给分支和
/// 文件清单，点到时再拉（用户要求 2026-11-09：先显示目录，内容点击后异步）。
export function getGitChangesOverview(cwd: string, touched: readonly string[], commands: readonly string[] = [], detail?: string | null): Promise<RepoChangesDto[]> {
  return invoke("git_changes_overview", { cwd, touched, ...(commands.length > 0 ? { commands } : {}), ...(detail != null ? { detail } : {}) } satisfies GitChangesOverviewArgs);
}

/// 「更改」面板的 git 写操作（用户要求 2026-11-09，对照 VS Code 源代码管理）。paths 相对仓库根，
/// 必须在当前改动清单里。sessionCwd 规则同 getGitFileDiff。
const withSession = (sessionCwd?: string | null) => (sessionCwd ? { sessionCwd } : {});
export function gitStage(cwd: string, paths: readonly string[], sessionCwd?: string | null): Promise<void> {
  return invoke("git_stage", { cwd, paths, ...withSession(sessionCwd) } satisfies GitPathsArgs);
}
export function gitUnstage(cwd: string, paths: readonly string[], sessionCwd?: string | null): Promise<void> {
  return invoke("git_unstage", { cwd, paths, ...withSession(sessionCwd) } satisfies GitPathsArgs);
}
/// 放弃工作区改动：已跟踪的恢复到暂存区内容，未跟踪的移进回收站。调用方负责先确认。
/// 返回撤销号（有已跟踪文件被放弃时；旧后端恒为 null），交给 gitDiscardUndo 写回放弃前的内容（walkthrough P-5）。
export async function gitDiscard(cwd: string, paths: readonly string[], sessionCwd?: string | null): Promise<string | null> {
  const id = await invoke<string | null | undefined>("git_discard", { cwd, paths, ...withSession(sessionCwd) } satisfies GitPathsArgs);
  return typeof id === "string" ? id : null;
}
/// 放弃到一半失败（git.rs DISCARD_PARTIAL，做空第一轮 #1，2026-11-12）：错误串是
/// `git/discard_partial:<撤销号>:<原因>`，拆出撤销号（给「撤销」）和原因（`git/locked` 之类，照常翻译）。
/// 撤销号可以没有（`git/discard_partial:<原因>`）：放弃后的内容记不下来，撤销必然失败，后端不发（做空第二轮 N4）。
export function discardPartialOf(e: unknown): { undoId: string | null; cause: string } | null {
  const raw = typeof e === "string" ? e : e instanceof Error ? e.message : "";
  const m = /^git\/discard_partial:(?:(discard-[0-9a-f]+-[0-9a-f]+):)?([\s\S]*)$/.exec(raw);
  return m ? { undoId: m[1] ?? null, cause: m[2].trim() } : null;
}
export function gitDiscardUndo(cwd: string, undoId: string, sessionCwd?: string | null): Promise<void> {
  return invoke("git_discard_undo", { cwd, undoId, ...withSession(sessionCwd) } satisfies GitDiscardUndoArgs);
}
/// 提交 / 合并报 git/identity 时就地设置（写全局 git 配置，forge.rs set_identity_with）。
export function gitSetIdentity(cwd: string, name: string, email: string, sessionCwd?: string | null): Promise<void> {
  return invoke("git_set_identity", { cwd, name, email, ...withSession(sessionCwd) } satisfies GitSetIdentityArgs);
}
/// 折叠的未跟踪目录（path 以 / 结尾，见 GitChangedFileDto.untrackedFiles）里的文件：点开时才拉，不进 5 秒轮询。
export function getUntrackedDirFiles(cwd: string, path: string, sessionCwd?: string | null): Promise<GitChangedFileDto[]> {
  return invoke("git_untracked_dir_files", { cwd, path, ...withSession(sessionCwd) } satisfies GitDirArgs);
}
/// 把折叠的未跟踪目录加进仓库根的 .gitignore。手机端不放行（remote.rs 拒绝名单），界面上也不显示。
export function gitIgnoreDir(cwd: string, path: string): Promise<void> {
  return invoke("git_ignore_dir", { cwd, path });
}
/// all：没有暂存的更改时提交全部（含未跟踪）。paths：「提交全部」时界面上显示的文件，后端只提交它们
///（列表外、agent 刚写出来的不跟着进）。返回新提交的短 SHA。
export function gitCommit(cwd: string, message: string, all: boolean, sessionCwd?: string | null, paths?: readonly string[]): Promise<string> {
  return invoke("git_commit", { cwd, message, all, ...(all && paths ? { paths } : {}), ...withSession(sessionCwd) } satisfies GitCommitArgs);
}

/// 推送 / 开 PR / 看 CI / 合并（forge.rs，二期包 5）。传参改动须同步 meowo_protocol::bridge 的 GitRepoArgs /
/// GitJobStatusArgs / GitForgeStatusArgs / GhPrCreateArgs / GhPrMergeArgs 与样例 payload 测试。
/// 推送一律走后台任务：手机 RPC 等不了首推的几十秒，桌面用同一套，界面只有一条路径。
export function gitPushStart(cwd: string, sessionCwd?: string | null): Promise<string> {
  return invoke("git_push_start", { cwd, ...withSession(sessionCwd) } satisfies GitRepoArgs);
}
export function gitJobStatus(jobId: string): Promise<GitJobDto> {
  return invoke("git_job_status", { jobId } satisfies GitJobStatusArgs);
}
/// 起推送并等它结束（1 秒查一次，最多等 130 秒，后端自己 120 秒超时）。失败按 Error 抛出原因码。
export async function gitPush(cwd: string, sessionCwd?: string | null, sleep: (ms: number) => Promise<void> = (ms) => new Promise((r) => setTimeout(r, ms))): Promise<PushResultDto> {
  const jobId = await gitPushStart(cwd, sessionCwd);
  for (let waited = 0; waited < 130_000; waited += 1000) {
    const job = await gitJobStatus(jobId);
    if (job.state === "ok" && job.push) return job.push;
    if (job.state === "failed") throw job.error ?? "git/push_failed";
    await sleep(1000);
  }
  throw "git/push_timeout";
}
/// 推送被拒后的「拉取并重试」：拉推送目标那条分支接到本地（forge.rs pull_with，有冲突不合并）。等法同 gitPush。
export async function gitPull(cwd: string, sessionCwd?: string | null, sleep: (ms: number) => Promise<void> = (ms) => new Promise((r) => setTimeout(r, ms))): Promise<PullResultDto> {
  const jobId = await invoke<string>("git_pull_start", { cwd, ...withSession(sessionCwd) } satisfies GitRepoArgs);
  for (let waited = 0; waited < 130_000; waited += 1000) {
    const job = await gitJobStatus(jobId);
    if (job.state === "ok" && job.pull) return job.pull;
    if (job.state === "failed") throw job.error ?? "git/pull_failed";
    await sleep(1000);
  }
  throw "git/pull_timeout";
}
/// force：窗口重新聚焦 / 手动刷新，跳过后端 60s 缓存（后端最短仍隔 10s）。
export function getForgeStatus(cwd: string, force: boolean, sessionCwd?: string | null): Promise<ForgeStatusDto> {
  return invoke("git_forge_status", { cwd, force, ...withSession(sessionCwd) } satisfies GitForgeStatusArgs);
}
export function ghPrCreate(cwd: string, pr: { title: string; body: string; base: string | null; draft: boolean }, sessionCwd?: string | null): Promise<PullRequestDto> {
  return invoke("gh_pr_create", { cwd, title: pr.title, body: pr.body, base: pr.base, draft: pr.draft, ...withSession(sessionCwd) } satisfies GhPrCreateArgs);
}
/// expectedHeadOid：确认框里看到的 PR 头提交，之后有人推了新提交 GitHub 会拒（gh/head_changed）。
export function ghPrMerge(cwd: string, number: number, method: string, expectedHeadOid: string, sessionCwd?: string | null): Promise<MergeResultDto> {
  return invoke("gh_pr_merge", { cwd, number, method, expectedHeadOid, ...withSession(sessionCwd) } satisfies GhPrMergeArgs);
}
/// 多个 GitHub 远端时选 PR 开在哪个远端的仓库（ForgeStatusDto.repoChoices 里的 remote），按仓库记在本机。
/// 传参改动须同步 meowo_protocol::bridge 的 ForgeChooseRepoArgs 与样例 payload 测试。
export function forgeChooseRepo(cwd: string, remote: string, sessionCwd?: string | null): Promise<void> {
  return invoke("forge_choose_repo", { cwd, remote, ...withSession(sessionCwd) } satisfies ForgeChooseRepoArgs);
}
export type { ForgeStatusDto, GitJobDto, MergeResultDto, PullResultDto, PushResultDto };

// ═══ 设置 › 代码托管 › Git（后端 git_tool.rs）═══

export type { GitToolDto };
/** Meowo 实际调用的 git（路径、版本）与全局提交身份。 */
export function gitToolStatus(): Promise<GitToolDto> {
  return invoke("git_tool_status");
}
/** 写全局 user.name / user.email（写前校验，git 拒了回 `git/config_failed: <原话>`）。 */
export function gitIdentitySet(name: string, email: string): Promise<GitToolDto> {
  return invoke("git_identity_set", { name, email });
}

export type { GithubDeviceCodeDto, GithubAccountDto };
/** 账号变了（登录、添加、退出、令牌被拒）：PR 区块、侧栏角标、设置页各自重拉。事件名沿用改版前的写法。 */
export const GITHUB_CHANGED_EVENT = "github-connection-changed";

// ═══ 代码托管账号（设置 › 代码托管 › 平台账号，后端 forge_accounts.rs）═══
// github.com、GitHub 企业版、GitLab、Gitea / Forgejo、Bitbucket Cloud、Gitee 的账号：平台 + 主机 + 账号名。
// 令牌只在后端的系统凭据库里。Meowo 不调用本机 gh。
// 账号变了后端发 GITHUB_CHANGED_EVENT（PR 区块、侧栏角标与设置页一起重拉）。

/** 平台：github（github.com 与企业版）/ gitlab / gitea（含 Forgejo、Codeberg）/ bitbucket / gitee。 */
export type ForgePlatform = "github" | "gitlab" | "gitea" | "bitbucket" | "gitee";
export type { ForgeAccountDto, ForgeAccountsDto, ForgeDeviceCodeDto };
/** github.com 设备码登录结束。取消不发。 */
export const FORGE_LOGIN_EVENT = "forge-login-finished";
export type ForgeLoginFinished = { state: "ok" | "expired" | "denied" | "error"; error: string | null };

export function forgeAccounts(): Promise<ForgeAccountsDto> {
  return invoke("forge_accounts");
}
/** 用个人访问令牌添加（后端先用令牌问一次「我是谁」；github.com 也行）。user：Bitbucket 的 Atlassian 邮箱。 */
export function forgeAccountAdd(platform: ForgePlatform, host: string, token: string, user?: string | null): Promise<ForgeAccountsDto> {
  return invoke("forge_account_add", { platform, host, token, user: user ?? null });
}
export function forgeAccountRemove(platform: string, host: string): Promise<ForgeAccountsDto> {
  return invoke("forge_account_remove", { platform, host });
}
/** github.com 设备码登录：要一次性代码，结果经 FORGE_LOGIN_EVENT 推回来。 */
export function forgeLoginStart(): Promise<ForgeDeviceCodeDto> {
  return invoke("forge_login_start");
}
export function forgeLoginCancel(): Promise<void> {
  return invoke("forge_login_cancel");
}

// 桌面端工作区操作。远程桥没有文件写入和分支管理权限。
export type WorkspaceAction = "file" | "folder" | "rename" | "trash";
export function workspaceEntry(cwd: string, action: WorkspaceAction, rel: string, name: string): Promise<void> {
  return invoke("workspace_entry", { cwd, action, rel, name });
}
export function openWorkspaceText(cwd: string, rel: string): Promise<WorkspaceTextIndexDto> {
  return invoke("open_workspace_text", { cwd, rel });
}
export function readWorkspacePage(cwd: string, rel: string, page: WorkspaceTextPageDto, gbk: boolean): Promise<string> {
  return invoke("read_workspace_page", { cwd, rel, page, gbk });
}
export function saveWorkspacePages(cwd: string, rel: string, revision: string, gbk: boolean, changes: [number, string][]): Promise<void> {
  return invoke("save_workspace_pages", { cwd, rel, revision, gbk, changes });
}
export function saveWorkspaceText(cwd: string, rel: string, original: string, text: string): Promise<string | null> {
  return invoke("save_workspace_text", { cwd, rel, original, text });
}
export function gitHistory(cwd: string, path: string | null, anchor: string | null, offset: number): Promise<GitHistoryEntryDto[]> {
  return invoke("git_history", { cwd, path, anchor, offset });
}
export function gitHistoryFiles(cwd: string, oid: string): Promise<GitChangedFileDto[]> {
  return invoke("git_history_files", { cwd, oid });
}
export function gitHistoryDiff(cwd: string, oid: string, path: string): Promise<GitFileDiffDto> {
  return invoke("git_history_diff", { cwd, oid, path });
}
export function gitBlame(cwd: string, path: string, anchor: string | null, offset: number): Promise<GitBlamePageDto> {
  return invoke("git_blame", { cwd, path, anchor, offset });
}
export function gitBranches(cwd: string): Promise<GitBranchDto[]> {
  return invoke("git_branches", { cwd });
}
export type BranchAction = "create" | "rename" | "switch" | "track" | "pull" | "delete";
export function gitBranchAction(cwd: string, action: BranchAction, branch: string, name: string): Promise<void> {
  return invoke("git_branch_action", { cwd, action, branch, name });
}

/** 「文件」页签：列出 cwd 下 rel 目录的直接子条目（目录在前，后端已排序并跳过 .git）。 */
export function listDirEntries(cwd: string, rel: string, sessionCwd?: string | null): Promise<DirEntryDto[]> {
  return invoke("list_dir_entries", { cwd, rel, ...(sessionCwd ? { sessionCwd } : {}) } satisfies FilePathArgs);
}

/** 桌面由宿主判断能否直接打开。null 表示系统已接手，否则用返回的绝对路径在文件页打开。 */
export function openChatFile(cwd: string, path: string, tryDefault: boolean): Promise<string | null> {
  return invoke("open_chat_file", { cwd, path, tryDefault });
}

/** 桌面对话里的链接在点击时才查预览能力，手机端没有这个入口。 */
export function canPreviewFile(cwd: string, rel: string): Promise<boolean> {
  return invoke("can_preview_file", { cwd, rel });
}

/** 「文件」页签：读取 cwd 下 rel 文件的文本（后端封顶 200KB、嗅探二进制，见 FileTextDto 注释）。 */
export function readFileText(cwd: string, rel: string, sessionCwd?: string | null): Promise<FileTextDto> {
  return invoke("read_file_text", { cwd, rel, ...(sessionCwd ? { sessionCwd } : {}) } satisfies FilePathArgs);
}

/** 「文件」页签：图片预览（后端按扩展名识别、读盘转 data URL，超 8MB 回 tooLarge）。 */
export function readImagePreview(cwd: string, rel: string, sessionCwd?: string | null): Promise<ImagePreviewDto> {
  return invoke("read_image_preview", { cwd, rel, ...(sessionCwd ? { sessionCwd } : {}) } satisfies FilePathArgs);
}

/** 「文件」页签：cwd 下按文件/目录名与文本内容搜索（大小写不敏感，后端带命中/扫描上限）。 */
export function searchProjectFiles(cwd: string, query: string, sessionCwd?: string | null): Promise<SearchResultDto> {
  return invoke("search_project_files", { cwd, query, ...(sessionCwd ? { sessionCwd } : {}) } satisfies FileSearchArgs);
}
/** 输入框 `@` 补全候选（只回相对路径，目录带 `/`，不读文件内容）。
 *  文件浏览四命令经 Remote 的会话与挂载目录授权；传参改动须同步 meowo_protocol::bridge。 */
export function fileMentionCandidates(cwd: string, query: string): Promise<string[]> {
  return invoke("file_mention_candidates", { cwd, query } satisfies FileMentionCandidatesArgs);
}

export type { LeadTaskDto } from "./generated/contracts/LeadTaskDto";
export type { LeadGateDto } from "./generated/contracts/LeadGateDto";
import type { LeadQuestionAnswerDto } from "./generated/contracts/LeadQuestionAnswerDto";
import type { LeadCheckNoteDto } from "./generated/contracts/LeadCheckNoteDto";
export type { LeadQuestionAnswerDto, LeadCheckNoteDto };
export type { LeadGateQuestionDto } from "./generated/contracts/LeadGateQuestionDto";
export type { LeadOutputDto } from "./generated/contracts/LeadOutputDto";
export type { LeadCheckDto } from "./generated/contracts/LeadCheckDto";
export type { LeadProviderInstallationDto } from "./generated/contracts/LeadProviderInstallationDto";

export function leadProviderInstallations(): Promise<import("./generated/contracts/LeadProviderInstallationDto").LeadProviderInstallationDto[]> {
  return invoke("lead_provider_installations");
}

export function setLeadProviderEnabled(provider: string, profileId: string | null, enabled: boolean): Promise<import("./generated/contracts/LeadProviderInstallationDto").LeadProviderInstallationDto> {
  return invoke("set_lead_provider_enabled", { args: { provider, profileId, enabled } satisfies import("./generated/contracts/SetLeadProviderEnabledArgs").SetLeadProviderEnabledArgs });
}

/// Lead 工作流：会话 cwd 所在项目的任务快照；没有任务为 null（入口据此隐藏）。
/// 手机端经远程桥放行（remote.rs 模块头「例外（2026-11-09）」），参数改动须同步 AnswerLeadGateArgs 等桥臂结构体。
export function leadTaskSnapshot(cwd: string, session?: string | null): Promise<LeadTaskDto | null> {
  return invoke("lead_task_snapshot", { cwd, ...(session ? { session } : {}) } satisfies LeadTaskSnapshotArgs);
}

/// Lead 工作流是否已装进 Claude Code（以实际安装为准，不另存设置）。
export function leadWorkflowInstalled(): Promise<boolean> {
  return invoke("lead_workflow_installed");
}

/// 打开 = 把 lead skill、做空子代理、hook 装进 ~/.claude；关闭 = 卸载干净。
export function setLeadWorkflow(enabled: boolean): Promise<void> {
  return invoke("set_lead_workflow", { enabled });
}

/// 团队（team.rs）：默认 Claude 目录是否装着、Lead 是否开着、本机是否另有同名插件、个人层目录。
export type { TeamWorkflowStateDto } from "./generated/contracts/TeamWorkflowStateDto";
export function teamWorkflowState(): Promise<import("./generated/contracts/TeamWorkflowStateDto").TeamWorkflowStateDto> {
  return invoke("team_workflow_state");
}

/// 打开 = 把四个团队角色、两个技能、功底清单和守卫 hook 装进每个 Claude 配置目录；关闭 = 只删这些。
export function setTeamWorkflow(enabled: boolean): Promise<void> {
  return invoke("set_team_workflow", { enabled });
}

/// 团队设置子页（team_personal.rs）：个人层 config.json 里界面管的几项。界面和文件是同一份数据。
export type { TeamPersonalConfigDto } from "./generated/contracts/TeamPersonalConfigDto";
export type { SaveTeamPersonalConfigArgs } from "./generated/contracts/SaveTeamPersonalConfigArgs";
export function teamPersonalConfig(): Promise<import("./generated/contracts/TeamPersonalConfigDto").TeamPersonalConfigDto> {
  return invoke("team_personal_config");
}
/// 保存时带上读到时的 token：文件在那之后被别处改过，后端拒绝（team/config_changed），界面重新载入。
export function saveTeamPersonalConfig(args: import("./generated/contracts/SaveTeamPersonalConfigArgs").SaveTeamPersonalConfigArgs): Promise<import("./generated/contracts/TeamPersonalConfigDto").TeamPersonalConfigDto> {
  return invoke("save_team_personal_config", { args });
}
export function createTeamTaste(token: string): Promise<import("./generated/contracts/TeamPersonalConfigDto").TeamPersonalConfigDto> {
  return invoke("create_team_taste", { token });
}
export function openTeamPersonal(target: "folder" | "config" | "taste"): Promise<void> {
  return invoke("open_team_personal", { target });
}

/// 回答关卡：A 用 confirm/revise，C 用 accept/reject，B 用方案 id；note 为附加意见。
/// 多题卡 choice 为 "answers"、按题放进 answers；C 驳回可带逐项意见 checkNotes。
export function answerLeadGate(cwd: string, gateId: string, choice: string, note: string, version?: string,
  extra?: { answers?: LeadQuestionAnswerDto[]; checkNotes?: LeadCheckNoteDto[] }): Promise<void> {
  return invoke("answer_lead_gate", {
    cwd, gateId, choice, note,
    ...(version ? { version } : {}),
    ...(extra?.answers?.length ? { answers: extra.answers } : {}),
    ...(extra?.checkNotes?.length ? { checkNotes: extra.checkNotes } : {}),
  } satisfies AnswerLeadGateArgs);
}

export function retryLeadGateDelivery(cwd: string, gateId: string): Promise<void> {
  return invoke("retry_lead_gate_delivery", { cwd, gateId } satisfies RetryLeadGateDeliveryArgs);
}

/** 文件面板「打开」菜单：能打开该文件的应用清单（Windows 为系统「打开方式」推荐列表，
 *  含图标；其余平台为探测到的编辑器）。目录返回空；系统默认应用不在其中，前端恒列。 */
export function listFileOpeners(cwd: string, rel: string): Promise<FileOpenerDto[]> {
  return invoke("list_file_openers", { cwd, rel });
}

/** 用指定应用（opener=清单里的 id）或系统默认应用（opener="default"）打开 cwd 内的文件/目录。 */
export function openPathWith(cwd: string, rel: string, opener: string): Promise<void> {
  return invoke("open_path_with", { cwd, rel, opener });
}

/** 把文本存成文件（「导出会话」：路径来自系统保存框，后端只认 .md / .txt）。 */
export function exportTextFile(path: string, text: string): Promise<void> {
  return invoke("export_text_file", { path, text });
}
/** 写一条诊断进日志（安装版落 ~/.meowo/logs，dev 打终端）。尽力而为，失败静默。
 *  远程桥不放行它（往宿主写盘），手机端调用方须自己跳过。 */
export function diagLog(scope: string, message: string): void {
  void invoke("diag_log", { scope, message }).catch(() => {});
}
/** 设置 › 关于：把诊断日志导出成一个文本文件。 */
export function exportDiagLog(path: string): Promise<void> {
  return invoke("export_diag_log", { path });
}

/** 对话窗标题栏「用编辑器打开」：本机装了的、能打开目录的编辑器（Windows 带 exe 图标）。
 *  系统文件管理器不在其中，前端恒列（走 openProjectDir）。 */
export function listFolderEditors(): Promise<FileOpenerDto[]> {
  return invoke("list_folder_editors");
}

/** 用指定编辑器（listFolderEditors 的 id）打开会话目录。 */
export function openFolderIn(cwd: string, editor: string): Promise<void> {
  return invoke("open_folder_in", { cwd, editor });
}

/** 在系统文件管理器里定位（选中）cwd 内的文件/目录。 */
export function revealPathInFileManager(cwd: string, rel: string): Promise<void> {
  return invoke("reveal_path_in_file_manager", { cwd, rel });
}

/** 在系统文件管理器里定位终端里点到的路径（不限会话目录内，路径须存在；相对路径按 cwd 解析）。 */
export function revealTerminalPath(cwd: string, path: string): Promise<void> {
  return invoke("reveal_terminal_path", { cwd, path });
}

/** 对话正文里的一批路径各自在不在（相对路径按 cwd 解析，与 revealTerminalPath 同一套）。 */
export function terminalPathsExist(cwd: string, paths: string[]): Promise<boolean[]> {
  return invoke("terminal_paths_exist", { cwd, paths });
}

/** 对话内容全文搜索的一条命中（后端 chat.rs 的 TranscriptSearchHit，serde camelCase）。 */
export type TranscriptSearchHit = {
  sessionId: number;
  title: string;
  projectName: string;
  excerpt: string;
};

/** 对话内容全文搜索：扫最近会话的 transcript 文件（显式动作，不随击键触发）。
 *  每会话至多一条命中，按活跃序返回，后端带扫描上限（秒级以内）。 */
export function searchChatTranscripts(query: string, filter: "all" | "archived" = "all"): Promise<TranscriptSearchHit[]> {
  return invoke("search_chat_transcripts", { query, filter } satisfies SearchChatTranscriptsArgs);
}

/** 打开「新建会话」独立窗；带 prefill 时预选目录与 agent。 */
export function openNewSessionWindow(prefill?: { cwd?: string | null; provider?: string | null }): Promise<void> {
  return prefill
    ? invoke("open_new_session_window", { cwd: prefill.cwd, provider: prefill.provider })
    : invoke("open_new_session_window");
}

export function getLiveSessionsCounts(): Promise<LiveSessionCounts> {
  return invoke("get_live_sessions_counts");
}

export type StickerFilter = "all" | "running" | "waiting" | "archived";

export type PageCursor = { last_event_at: number; id: number };

/**
 * 会话分页响应。`next_cursor` 是后端的 **SQL 扫描位置**（排序前）：items 会做
 * connected-first 排序，末项不再是本页时间上最旧的一条，拿末项当游标会重复/漏页。
 * 翻下一页必须回传 next_cursor；null = 已到底。
 */
export type LiveSessionsPage = { items: LiveSession[]; next_cursor: PageCursor | null };

export function getLiveSessionsPage(
  filter: StickerFilter,
  search: string | null,
  cursor: PageCursor | null,
  limit: number,
  /** 目录筛选:斜杠归一的精确匹配(后端做),与 search 的子串搜索语义分开——
      同一目录的两种斜杠写法都命中,兄弟目录/标题命中不漏进来。 */
  cwd: string | null = null,
  /** 附带外库(安装版)会话——只有贴纸看板传 true(dev 构建的监控视野补全);
      对话侧栏/归档页按 id 加载详情,外库卡点开必落空,从源头不给。 */
  includeForeign = false,
  /** 附带「正在启动」占位卡(pending PTY:已起 PTY、CLI 未写库的新会话,负 id)——
      同样只有贴纸看板传 true;占位卡不可点,其它消费方给了也是死路。 */
  includePending = false,
  /** 排序:"manual" = 手动排序(对话侧栏默认,没拖过等于创建时间倒序);"created" = 创建时间倒序。
      游标对调用方不透明,原样回传即可。 */
  order: "activity" | "created" | "manual" = "activity",
  /** 不管设置「显示外部会话」，外部会话照样给。只有灵动岛折叠条传 true（它归「外部终端的会话也提醒」管）。 */
  includeExternal = false,
  /** 仅会话侧栏开启。把后端单独返回的 confirmed child 附到本页，供侧栏按
      delegation links 组成嵌套树；其它消费方保持普通会话语义，不把 child 当独立项。 */
  includeDelegatedChildren = false,
): Promise<LiveSessionsPage> {
  return invoke<unknown>("get_live_sessions_page", {
    filter,
    search: search && search.trim() ? search : null,
    cwd: cwd && cwd.trim() ? cwd : null,
    // Tauri 按 camelCase 匹配 Rust 命令参数；snake_case 键会被静默当成缺失（Option → None），
    // 游标永远失效、「加载更多」重复返回第一页。
    beforeLastEventAt: cursor?.last_event_at ?? null,
    beforeId: cursor?.id ?? null,
    limit,
    includeForeign,
    includePending,
    // 只在需要时带键：remote.rs 的桥是 deny_unknown_fields，缺省形态保持与旧后端一致。
    ...(order !== "activity" ? { order } : {}),
    ...(includeExternal ? { includeExternal } : {}),
  } satisfies GetLiveSessionsPageArgs).then((res) => {
    // 真实后端只返回分页形态（前后端同包发布，手机页也由同一个桌面端提供），不会再有「旧后端」。
    // 裸数组分支只服务测试和演示里的 mock：约 60 处 mock 返回数组，其中分页用例依赖「满页按末项
    // 续查」。要删这个分支，先把这些 mock 改成 { items, next_cursor }。
    // undefined = 测试里没 mock 这条命令，静默降级为空列表。
    if (Array.isArray(res)) {
      const rows = res as LiveSession[];
      const last = rows[rows.length - 1];
      return {
        items: rows,
        next_cursor: rows.length >= limit && last
          ? { last_event_at: last.session.last_event_at, id: last.session.id }
          : null,
      };
    }
    const page = res as (Partial<LiveSessionsPage> & { child_items?: LiveSession[] }) | null | undefined;
    if (page && Array.isArray(page.items)) {
      // The backend keeps confirmed children outside ordinary `items` so they do
      // not consume a page slot or cursor. Only the sidebar opts into merging them
      // for its in-memory hierarchy. Other consumers must keep ordinary-session
      // semantics and must not treat a child as a separate top-level item.
      const children = includeDelegatedChildren && Array.isArray(page.child_items) ? page.child_items : [];
      return { items: [...page.items, ...children], next_cursor: page.next_cursor ?? null };
    }
    return { items: [], next_cursor: null };
  });
}

export type ThemeMode = "dark" | "light" | "system";
export type TerminalLineHeight = "compact" | "normal" | "relaxed";
export type ChatContentWidth = "fixed" | "full";

export type Settings = {
  /** 原生账号ID用于协议会话启动；展示名不能作为目录身份。 */
  active_profile?: Partial<Record<AgentId, string>>;
  /** 桌面通知总开关（待交互 + 错误）。 */
  notifications_enabled: boolean;
  /** 需要关注且 Meowo 都不在前台时,请求任务栏注意力(Windows 任务栏闪烁)。 */
  attention_flash_enabled: boolean;
  /** 外部终端的会话也提醒（缺省 false：外部会话不弹通知、不上灵动岛）。可选：旧后端不带。 */
  notify_external_sessions?: boolean;
  show_external_sessions?: boolean;
  /** 后台自动清理已合并、闲置一小时以上的 worktree（缺省 false）。可选：旧后端不带。 */
  worktree_auto_clean?: boolean;
  /** 闲置时提前压缩的上下文门槛（token）；0 = 跟随 Agent 自己的设置。可选：旧后端不带（后端缺省 100000）。 */
  idle_compact_min?: number;
  /** 自动压缩点（token）；0 = 跟随 Agent 自己的设置。可选：旧后端不带。 */
  auto_compact_at?: number;
  /** 自动检查并在后台下载软件更新。 */
  auto_update_enabled: boolean;
  /** 更新通道。null / 缺省 = 没设过，按当前装的版本推断（见 updateChannel.ts）。可选：旧后端不带。 */
  update_channel?: "stable" | "beta" | null;
  /** 外观模式：深色 / 浅色 / 跟随系统。 */
  theme: ThemeMode;
  /** 贴纸背景不透明度（百分比 25–100）。 */
  opacity: number;
  /** 界面密度/字号缩放（百分比，紧凑 90 / 标准 100 / 宽松 112）。 */
  ui_scale: number;
  /** 打开未连接会话用的终端。macOS：terminal/iterm/ghostty；Windows：wt/powershell/cmd。 */
  resume_terminal: ResumeTerminal;
  /** 界面/通知语言：auto（跟随系统）/ zh / en。 */
  language: LangSetting;
  /** 打开终端方式：card = 点击卡片（默认）/ button = 卡片上单独的打开按钮。 */
  terminal_open_mode: TerminalOpenMode;
  /**
   * 打开会话落到哪个视图：terminal = 外部终端（默认，后端 settings.rs 有测试钉住——
   * 老用户升级不该被静默改掉落点）/ chat = Meowo 对话窗口。
   *
   * 两种取值下 agent 都由 Meowo 的 PTY 持有，差的只是用哪个界面看它——terminal 是把同一个
   * PTY attach 到 `resume_terminal` 选定的终端里，不是另起一个进程。
   */
  session_open_in: SessionOpenIn;
  /** 卡片菜单触发方式：button = 卡片菜单按钮（默认）/ context = 右键菜单，二选一。 */
  card_menu_mode: CardMenuMode;
  /** 切换账号时运行中的会话：ask = 每次问（默认）/ restart = 直接重启到新账号 / keep = 留在原账号。 */
  profile_switch_running: ProfileSwitchRunning;
  /** 关掉了定时用量轮询的 agent：只在打开用量面板或手动刷新时取额度（照 Orca「Claude 用量轮询」）。缺省空。 */
  usage_polling_disabled: string[];
  /** 每个 agent 新建会话用哪种界面：`"chat"` = 对话、`"terminal"` = CLI；缺席 = 跟 agent_default_ui。 */
  agent_ui: Record<string, string>;
  /** 新建会话的全局默认界面：`"chat"`（默认）或 `"terminal"`。规则见 views/sessionSurface.ts。 */
  agent_default_ui: string;
  /** 关掉了「状态上报」的家族成员 id（由 setAgentHooks 维护）。缺省空。 */
  hooks_off: string[];
  /** 每家的自定义命令、启动参数、设了值的环境变量名（值不下发）。由 setAgentCommand 等维护。缺省空。 */
  agent_launch?: Record<string, AgentLaunchConfig>;
  /** 是否在卡片显示对话预览（你的提问 + AI 回复两行）。缺省开启。 */
  preview_enabled: boolean;
  /** 已停用的「点击穿透」（灵动岛上打开会点不动，2026-11-05 移除），只为兼容旧配置保留。 */
  click_through_enabled: boolean;
  browser_agent: boolean;
  /** 终端（PTY 画面）字号（px，10–18）。缺省 12。 */
  terminal_font_size: number;
  /** 终端行高预设：compact / normal（默认，1.22）/ relaxed。 */
  terminal_line_height: TerminalLineHeight;
  /** 终端回滚缓冲行数（xterm scrollback，500–50000）。缺省 5000。 */
  terminal_scrollback: number;
  /** 对话内容列宽：fixed = 居中定宽阅读列（默认 720px）/ full = 铺满窗口。 */
  chat_content_width: ChatContentWidth;
  /** 贴纸风格：elevated = 立体感（默认）/ flat = 扁平。 */
  sticker_style: StickerStyle;
  /** 贴纸底色预设 key（neutral/classic/slate/moss/plum/rose/amber）。 */
  sticker_color: string;
  /** 灵动岛（Windows）收起时显示什么。 */
  island_compact: IslandCompactStyle;
  island_visible: boolean;
  /** 灵动岛极简模式：收起时只在屏幕顶边留一条细条。 */
  island_strip: boolean;
  /** 灵动岛压在前台最大化窗口的标题栏上时自动收成细条（Windows）。缺省开。 */
  island_auto_strip: boolean;
  /** 哪些事让灵动岛弹提醒：waiting / approval（含计划确认、屏幕上挂着交互）/ question / error。 */
  island_alerts: string[];
  /** 哪些事弹系统通知（总开关 notifications_enabled 之下再分种类），种类与 island_alerts 同一套。
   *  老设置文件没有这个字段，后端按四类全开补上。 */
  notify_kinds: string[];
  /** 提醒停留秒数（4 / 6 / 10）。 */
  island_alert_seconds: number;
  /** 在贴纸底栏显示配额的 agent id 列表（后端给默认值）。 */
  sticker_quota_providers: AgentId[];
  /** 「新建会话」面板默认选中的 agent（后端给默认值）。 */
  default_agent: AgentId;
  /** 出站代理（用量查询 / OAuth 刷新 / 下载 agent 二进制 / 自更新），可按 agent 覆盖。 */
  proxy: ProxySettings;
  /** API 中转元数据；密钥由独立命令保存，不在此对象中。 */
  relay?: RelaySettings;
  /** 手机远程访问总开关（局域网/Tailscale + token）。默认关闭。 */
  remote_access_enabled: boolean;
  /** 远程 HTTP 服务端口。默认 18620。 */
  remote_access_port: number;
  /** 远程桥绑定网卡：all = 所有网卡(默认,旧行为) / loopback = 仅本机 / tailscale = 仅 Tailscale。 */
  remote_access_bind: RemoteBindMode;
  remote_direct_origin?: string;
  /** 自建中转开关。连接串由后端独立保存，关闭时仍保留。 */
  remote_direct_relay_enabled?: boolean;
  /** 手机预览：手机上点对话里的本机链接，经电脑上的代理打开 dev server（remote_preview.rs）。默认开。 */
  remote_preview_enabled: boolean;
  /** 远程访问 token。由 remote_access_info 惰性生成落盘；get_settings 不返回明文(恒空串),
   *  set_settings 忽略回传值(后端以磁盘值为准)。 */
  remote_access_token: string;
  /** 手机推送（Bark）地址。空 = 不推送；会话需要关注时推到手机（后端 push.rs）。 */
  bark_url: string;
  /** 暂停手机推送（地址保留）。手机设置面板和桌面推送行都能拨。 */
  bark_paused?: boolean;
  /** 侧栏工作区组的手动顺序（路径）。空 = 没排过。桌面拖、手机长按拖分组头写入。 */
  workspace_order: string[];
  /** 固定的常用工作区（路径，按固定先后）。工作区清单与按工作区分组都排在最前。pin_workspace 写入。 */
  pinned_workspaces?: string[];
  /** 有会话在跑时防止电脑休眠（只拦系统休眠，不拦息屏）。 */
  keep_awake_while_running: boolean;
  /** 有 Lead 关卡待拍板时也防止休眠（默认开）。 */
  keep_awake_for_lead_gate: boolean;
  /** 系统通知带提示音（关掉只静音，通知照弹）。 */
  notification_sound: boolean;
  /** 贴纸主窗口几何（W-17）。设置窗不编辑它；后端 set_settings 落盘前以磁盘值回填。
   *  读写走 windowState.ts 的 get/set_sticker_window_state，这里仅为快照对齐。 */
  sticker_window?: {
    normal_width: number | null;
    normal_height: number | null;
    snap_edge: "left" | "right" | "top" | null;
    pinned: boolean;
    x: number | null;
    y: number | null;
  };
};

/** 远程桥绑定模式（与后端 settings.rs remote_access_bind 逐值对齐）。 */
export type RemoteBindMode = "all" | "loopback" | "tailscale";

export type RelayAuth = string;
export type RelayProtocol = string;
export type RelayRule = {
  enabled: boolean;
  base_url: string;
  model: string;
  protocol: RelayProtocol | "";
  auth: RelayAuth;
  /** 勾选的附加环境变量选项 id；旧设置文件没有该字段，读取时按空数组处理。 */
  env_options?: string[];
};
export type RelaySettings = {
  per_agent: Partial<Record<AgentId, RelayRule>>;
};

/** 中转密钥是否已保存；只返回布尔状态，不返回密钥正文。 */
export function getRelaySecretStatus(): Promise<Record<AgentId, boolean>> {
  return invoke("get_relay_secret_status");
}

/** 读取本机已保存的中转密钥，供用户在设置页直接查看和修改。 */
export function getRelaySecrets(): Promise<Partial<Record<AgentId, string>>> {
  return invoke("get_relay_secrets");
}

/** 保存或替换中转密钥。空串用于删除；密钥不会进入 Settings。 */
export function setRelaySecret(agent: AgentId, secret: string): Promise<void> {
  return invoke("set_relay_secret", { agent, secret });
}

/** 从当前中转的兼容 `/models` 端点读取模型 ID；凭据仅由后端读取。 */
export function listRelayModels(
  agent: AgentId,
  baseUrl: string,
  protocol: RelayProtocol | "",
  auth: RelayAuth,
): Promise<string[]> {
  return invoke("list_relay_models", { agent, baseUrl, protocol, auth });
}

/**
 * 代理模式：
 * - `off`：直连，忽略环境变量。
 * - `system`：跟随系统环境变量（HTTPS_PROXY / ALL_PROXY / HTTP_PROXY）。
 * - `custom`：用 `url` 指定。
 */
export type ProxyMode = "off" | "system" | "custom";

export type ProxyRule = {
  mode: ProxyMode;
  /** `custom` 时的代理地址：`http://host:port` / `socks5://host:port`，可带 `user:pass@`。 */
  url: string;
};

export type ProxySettings = ProxyRule & {
  /** agent id → 覆盖规则。没有条目的 agent 一律跟随全局。 */
  per_agent: Record<AgentId, ProxyRule>;
};

/**
 * 某 agent（不传 = 全局规则）当前**生效**的代理串；null = 直连。
 *
 * 设置页用它显示 system 模式下实际读到的环境变量代理；更新窗口用它给 updater 传 proxy
 * （自更新走 reqwest，不经后端的 ureq 客户端，只能这样把设置递过去）。
 */
export function getEffectiveProxy(agent?: AgentId): Promise<string | null> {
  return invoke("get_effective_proxy", { agent: agent ?? null });
}

export type AvailableUpdate = {
  version: string;
  body?: string | null;
  downloadState: "available" | "downloading" | "ready";
  /** 这是「回到正式版」的目标（可能比当前版本旧）。可选：旧后端不带。 */
  rollback?: boolean;
};

/** 检查更新。后端会显式执行「自定义代理」或「直连」，不回退到系统环境代理。 */
export function checkUpdate(): Promise<AvailableUpdate | null> {
  return invoke("check_update");
}

/** 设置页「回到正式版」：后端进入回退模式（允许装比当前试用版旧的正式版）并打开更新窗口。 */
export function openStableRollback(): Promise<void> {
  return invoke("open_stable_rollback");
}

/** 下载最近一次 checkUpdate() 返回的更新；进度经 update-download-progress 事件通知。
 *  被取消时 resolve "available"（回到可重新下载状态）。 */
/** "superseded"：Meowo 自己取消了这次下载（当前通道里已没有可装的版本），调用方不据此改状态。 */
export function downloadUpdate(): Promise<"available" | "downloading" | "ready" | "superseded"> {
  return invoke("download_update");
}

/** 取消进行中的更新下载（S-13）；没在下载时为 no-op。 */
export function cancelUpdateDownload(): Promise<void> {
  return invoke("cancel_update_download");
}

/** 用系统默认应用打开指定 provider 的安装日志（S-8：失败日志从纯文本改可点）。 */
export function openInstallLog(provider: string): Promise<void> {
  return invoke("open_install_log", { provider });
}

/** 首启历史导入的一次性提示（S-12）：有未提示过的导入结果时返回条数，取走即标记已提示。 */
export function firstImportNotice(): Promise<number | null> {
  return invoke("first_import_notice");
}

/** 安装已下载并通过签名校验的更新。Windows 会在安装前退出应用。 */
export function installDownloadedUpdate(): Promise<void> {
  return invoke("install_downloaded_update");
}

/** 手机远程更新的进度（remote_update.rs）。installing = 安装器已拉起，电脑上的 Meowo 马上重启。 */
export type RemoteUpdatePhase = "idle" | "checking" | "downloading" | "installing" | "latest" | "failed";
export type RemoteUpdateStatus = {
  current: string;
  phase: RemoteUpdatePhase;
  version: string | null;
  downloaded: number;
  total: number | null;
  error: string | null;
};
export type RemoteUpdateCheck = { current: string; available: string | null; body: string | null };

// 三条都只给手机桥用（桌面不登记）：手机收不到窗口事件，由后端一条龙跑完、手机轮询进度。
export function remoteUpdateStatus(): Promise<RemoteUpdateStatus> {
  return invoke<RemoteUpdateStatus>("remote_update_status");
}

export function remoteUpdateCheck(): Promise<RemoteUpdateCheck> {
  return invoke<RemoteUpdateCheck>("remote_update_check");
}

export function remoteUpdateStart(): Promise<void> {
  return invoke<void>("remote_update_start");
}

/** 电脑上的 Meowo 在不在线：host_os 是每个版本的手机桥都有的命令，装上的新版没有 remote_update_status 时靠它判断重启完成。 */
export function remoteHostAlive(): Promise<unknown> {
  return invoke("host_os");
}


export type ResumeTerminal = "terminal" | "iterm" | "ghostty" | "wt" | "wezterm" | "powershell" | "cmd";
export type LangSetting = "auto" | "zh" | "en";
export type TerminalOpenMode = "card" | "button";
export type SessionOpenIn = "chat" | "terminal";
export type CardMenuMode = "context" | "button";
export type ProfileSwitchRunning = "ask" | "restart" | "keep";
export type StickerStyle = "elevated" | "flat";
/** 灵动岛收起时的样式：状态计数 / 最要紧的会话 / 只有色点。 */
export type IslandCompactStyle = "counts" | "focus" | "minimal";

/** 本机实际可用的「打开未连接会话」终端 key（供设置页过滤下拉项）。 */
export function availableTerminals(): Promise<ResumeTerminal[]> {
  return invoke("available_terminals");
}

/** 全部已注册 agent 及其本机安装状态。展示名、安装态都来自这里，前端不再硬编码 agent 名单。 */
export function listAgents(): Promise<AgentDescriptor[]> {
  return invoke("list_agents");
}

/** 全部 agent，含没装的基础档（listAgents 只给深度档 + 已装的）。只给设置 › 账号与用量的安装入口用。 */
export function listAllAgents(): Promise<AgentDescriptor[]> {
  return invoke("list_all_agents");
}

/** 「再检查一次」：后端先把持久 PATH 里新出现的目录补进进程，调用方随后重查名单。 */
export function recheckAgents(): Promise<void> {
  return invoke("recheck_agents");
}

/** 正在安装的 agent id（后台安装和终端安装）。设置页打开时用它接回「安装中」状态。 */
export function installsInProgress(): Promise<AgentId[]> {
  return invoke("installs_in_progress");
}

/** 设置 › 扩展：每个已安装 agent 在用户级装的技能、MCP、命令、钩子、插件（只读，桌面专用）。 */
export function listAgentExtensions(): Promise<AgentExtensionsDto[]> {
  return invoke("list_agent_extensions");
}

/**
 * 对话页能力查询。按会话的 provider + cwd 组装：装了什么版本、配了什么自定义命令，
 * 补全就出什么。未知 provider → null，调用方降级为不补全、不给模型菜单。
 */
export function agentChatUi(provider: AgentId, cwd: string | null, sessionId?: number): Promise<ChatUi | null> {
  return invoke("agent_chat_ui", { provider, cwd, sessionId } satisfies AgentChatUiArgs);
}
/**
 * 该 agent 的模型清单，**由 CLI 自己列举**（非交互子命令，后端带进程级缓存）。
 * 空表 = 该 CLI 没有列举子命令，调用方回落到「弹 TUI 菜单 + 屏幕识别」那条路。
 */
/**
 * 该 agent 在用户本机配置里的模型目录（后端读 CLI 自己的配置文件，不起进程、不碰会话）。
 * 空表 = 该 CLI 没声明这项能力或配置读不到。
 */
export function agentModelCatalog(provider: string, sessionId?: number, cwd?: string | null): Promise<ModelCatalogEntry[]> {
  return invoke<ModelCatalogEntry[] | null>("agent_model_catalog", { provider, sessionId: sessionId ?? null, cwd: cwd ?? null } satisfies AgentModelCatalogArgs).then((models) => models ?? []);
}

/** 新建页默认值：CLI 自己配置里此刻的默认模型与各栏默认档（后端现读，不缓存）。 */
export function agentLaunchDefaults(provider: string, cwd?: string | null): Promise<LaunchDefaults> {
  return invoke<LaunchDefaults | null>("agent_launch_defaults", { provider, cwd: cwd ?? null } satisfies AgentLaunchDefaultsArgs)
    .then((defaults) => defaults ?? { model: null, choices: {} });
}

/** 运行时才知道的模式选项（OpenCode 的自定义 agent，后端起 `opencode agent list`）。 */
export function agentDynamicModeChoices(provider: string, cwd?: string | null): Promise<DynamicModeChoice[]> {
  return invoke<DynamicModeChoice[] | null>("agent_dynamic_mode_choices", { provider, cwd: cwd ?? null } satisfies AgentDynamicModeChoicesArgs)
    .then((choices) => choices ?? []);
}

/** 回合结束时读到的会话当前模型 / 模式写回存档（做空 M5），之后的恢复与重启按它回放。 */
export function recordSessionSettings(sessionId: number, model: string | null, modes: Record<string, string>): Promise<void> {
  return invoke<void>("record_session_settings", { sessionId, model, modes } satisfies RecordSessionSettingsArgs);
}

/** 「这一轮结束后切换」的队列存在宿主里、按会话记（做空 M3）：返回合并后的整份。 */
export function queueSessionSettings(sessionId: number, request: unknown): Promise<unknown> {
  return invoke<unknown>("queue_session_settings", { sessionId, request } satisfies QueueSessionSettingsArgs);
}

export function queuedSessionSettings(sessionId: number): Promise<unknown> {
  return invoke<unknown>("queued_session_settings", { sessionId } satisfies SessionArg);
}

export function takeQueuedSessionSettings(sessionId: number): Promise<unknown> {
  return invoke<unknown>("take_queued_session_settings", { sessionId } satisfies SessionArg);
}

/** 撤掉排着的切换（不管等待条件）；返回是否真的撤掉了（已经执行了就是 false）。 */
export function cancelQueuedSessionSettings(sessionId: number): Promise<boolean> {
  return invoke<boolean>("cancel_queued_session_settings", { sessionId } satisfies SessionArg);
}

/** 会话此刻的模型与模式（后端 session_settings::LiveSettings）：会话服务机制读 rollout 最新段，
 *  TUI 对话框机制读最后一条用户消息；带参重启的两家返回空（transcript 增量负责）。 */
export type LiveSettings = { model: string | null; effort: string | null; modes: { dimension: string; value: string }[] };

export function sessionLiveSettings(sessionId: number): Promise<LiveSettings> {
  return invoke<LiveSettings | null>("session_live_settings", { sessionId } satisfies SessionArg)
    .then((live) => live ?? { model: null, effort: null, modes: [] });
}

/** 会话里切模型 / 模式的结果（后端 session_settings::SettingsOutcome）。 */
export type SettingsOutcome = {
  // queued = 宿主收进了队列，等条件满足自己执行（Lead 关卡答复并续跑后 / 会话打开握手后），队列里的 waitFor 说等什么。
  kind: "applied" | "restarted" | "reopened" | "next_open" | "needs_new_session" | "unsupported" | "not_now" | "queued";
  sessionId: number;
  confirmed: boolean;
  reason: string | null;
  /** 切完当场读回的实际模型显示名（OpenCode 只切 agent 时会换模型）。 */
  model?: string | null;
};

/** 切模型 / 模式：后端按插件声明的机制分派（会话服务 / 带参重启接回 / TUI 对话框 / 未建会话重开）。
 *  运行中或有待批审批时不要调：调用方排到这一轮之后。 */
export function applySessionSettings(args: {
  sessionId: number;
  model?: string | null;
  effort?: string | null;
  modes?: Record<string, string>;
  current?: Record<string, string>;
  tui?: SessionTuiState;
}): Promise<SettingsOutcome> {
  return invoke<SettingsOutcome>("apply_session_settings", {
    sessionId: args.sessionId,
    model: args.model ?? null,
    effort: args.effort ?? null,
    modes: args.modes ?? null,
    current: args.current ?? null,
    tui: args.tui ?? null,
  } satisfies ApplySessionSettingsArgs);
}

export function agentModels(provider: string, sessionId?: number): Promise<string[]> {
  // 旧后端/demo 对未知命令返回 undefined——统一兜成空表，调用方不必各自判空。
  return invoke<string[] | null>("agent_models", { provider, sessionId: sessionId ?? null } satisfies AgentModelsArgs).then((models) => models ?? []);
}

/**
 * 按 id 取展示名。未知 id（DB 里存着本版本不认识的 agent，或 list_agents 尚未 resolve）
 * 回退为 id 本身——显示 `"gemini"`（已退役的旧会话）好过显示 `"Claude Code"`。
 */
export function agentName(agents: AgentDescriptor[], id: AgentId): string {
  return agents.find((a) => a.id === id)?.display_name ?? id;
}

/** 用量状态条与面板上的名字（照 Orca 叫服务名：Claude、Kimi、Antigravity）。 */
export function usageName(agents: AgentDescriptor[], id: string, fallback: string = id): string {
  const a = agents.find((x) => x.id === id);
  return a?.usage_name ?? a?.display_name ?? fallback;
}

export function getSettings(): Promise<Settings> {
  return invoke("get_settings");
}

export function setSettings(settings: Settings): Promise<void> {
  return invoke("set_settings", { settings });
}

/** 归类后的可达地址候选：kind 决定 UI 怎么标注「手机什么情况下连得上」。 */
export type RemoteIpCandidate = {
  ip: string;
  kind: "tailscale" | "lan";
};

/** 设置页远程访问配对信息（桌面专用命令，不经 /rpc）。 */
export type RemoteAccessInfo = {
  direct?: { origin: string; key: string } | null;
  enabled: boolean;
  port: number;
  /** 惰性生成的 token；二维码 URL = http://<ip>:<port>/#token=<token>。 */
  token: string;
  /** 可达地址候选，Tailscale 优先（可能为空,回退手输）。 */
  ips: RemoteIpCandidate[];
  /** 最近一次启动失败原因（端口被占等），无错为 null。 */
  lastError: string | null;
  /** 本实例实际监听的端口（server 运行中），未运行为 null。与 port（配置值）可能
   *  分叉：多实例共享 settings.json，另一实例改端口后本实例 listener 不跟随——
   *  二维码必须按它生成。 */
  boundPort: number | null;
};

export function remoteAccessInfo(): Promise<RemoteAccessInfo> {
  return invoke("remote_access_info");
}

/** 重新生成远程访问令牌（桌面专用）。换发即吊销:server 重启,已配对手机全部回配对页。 */
/** 自建中转的状态。地址不含密钥，关闭时仍保留，便于再次开启。 */
export type DirectRelayStatus = { address: string | null; enabled: boolean };

export function directRelayStatus(): Promise<DirectRelayStatus> {
  return invoke("direct_relay_status");
}

/** 复制完整的自建中转连接串。密钥只进入系统剪贴板，不回到前端。 */
export function copyDirectRelay(): Promise<void> {
  return invoke("copy_direct_relay");
}

/** 自建中转的地址（不含密钥）。保留旧命令供旧版宿主和视觉演示使用。 */
export function directRelayAddress(): Promise<string | null> {
  return invoke("direct_relay_address");
}

/** 保存自建中转连接串；空串表示移除。 */
export function setDirectRelay(link: string): Promise<void> {
  return invoke("set_direct_relay", { link });
}

/** 开关自建中转，关闭时保留连接串。 */
export function setDirectRelayEnabled(enabled: boolean): Promise<void> {
  return invoke("set_direct_relay_enabled", { enabled });
}

export function regenerateRemoteToken(): Promise<void> {
  return invoke("regenerate_remote_token");
}

/** 设置页「发一条测试」：用输入框里的 Bark 地址（不必先保存）推一条到手机。桌面专用。 */
export function testBarkPush(url: string): Promise<void> {
  return invoke("test_bark_push", { url });
}

/** 全部会话里正在等用户的清单(审批+同步题面)。远程徽标 3s 扫描用——push 事件到不了
 *  浏览器,非当前会话的审批只能靠它点亮侧栏徽标;桌面走事件,不调这条。 */
export function awaitingInteractionSessions(): Promise<number[]> {
  return invoke("awaiting_interaction_sessions");
}

/** 远程新建会话的页内目录浏览（只列目录名）。path 为空 = 磁盘/根列表。 */
export type DirListing = {
  /** 当前目录规范化绝对路径；根列表时为空串。 */
  path: string;
  /** 上一级；空串 = 回磁盘列表；null = 已在顶层。 */
  parent: string | null;
  dirs: { name: string; path: string }[];
};

/** 仅远程模式可用：命令只在 /rpc 白名单登记，桌面 invoke 会被拒（桌面有系统对话框）。 */
export function listSubdirectories(path?: string): Promise<DirListing> {
  return invoke("list_subdirectories", { path: path ?? null } satisfies ListSubdirectoriesArgs);
}

// 纯函数：根据 todo 列表算完成度。
export function todoProgress(todos: Todo[]): { done: number; total: number; percent: number } {
  const total = todos.length;
  const done = todos.filter((t) => t.status === "completed").length;
  const percent = total === 0 ? 0 : Math.round((done / total) * 100);
  return { done, total, percent };
}

export type UsageKind = "five_hour" | "seven_day" | "opus" | "weekly" | "model_weekly" | "balance" | "other";
export type UsageLane = {
  kind: UsageKind;
  used_pct: number | null;
  used: number | null;
  limit: number | null;
  unit: string | null;
  resets_at: string | null;
  /** 泳道附加名。目前只有 model_weekly 用:被限定的模型名(如 "Fable")。可选兼容旧后端。 */
  label?: string | null;
};
export type ProviderUsage = { lanes: UsageLane[]; note: string | null };
export type Account = {
  email: string | null;
  display_name: string | null;
  organization: string | null;
  plan: string | null;
  login_label: string | null;
  /** 资料还在但凭据彻底失效、只能重新登录（后端 Account::login_expired；缺省 = 没失效）。 */
  login_expired?: boolean;
};
export type ProviderAccountPayload = {
  provider: string;
  account: Account | null;
  usage: ProviderUsage | null;
  usage_supported: boolean;
  /** 任一账号能查用量（当前账号要重新登录时 usage_supported 为 false，这个仍可能为 true）。缺省按 usage_supported。 */
  usage_supported_any?: boolean;
  relay_enabled?: boolean;
  /** 当前账号是 API 账号：没有登录态和官方用量，但能用（不能当成「未登录」）。 */
  active_is_api?: boolean;
  /** 当前启动会钉死的模型（旧全局中转，或模型必填的家的当前 API 账号）；null = 模型菜单照常可选。 */
  pinned_model?: string | null;
  /** 钉死的是当前 API 账号的模型时，中转上可换的全部模型（钉死的排第一）；少于两个时为空。 */
  api_models?: string[];
  /** `api_models` 非空时，那个 API 账号的 id（给 setApiProfileModel 用）。 */
  api_profile_id?: string | null;
  /** 当前活跃账号的展示名；null/缺省 = 默认账号（不显示任何账号提示）。 */
  active_profile_name?: string | null;
  /** 当前活跃账号的 id；null = 默认账号。API 账号的 token 用量按它查。 */
  active_profile_id?: string | null;
};

export function getAccounts(): Promise<ProviderAccountPayload[]> {
  return invoke("get_accounts");
}
export function refreshUsage(provider: string): Promise<ProviderUsage> {
  return invoke("refresh_usage", { provider } satisfies RefreshUsageArgs);
}

/** 查看指定账号的用量，不切换 active；非 active 结果不写 active 缓存。桌面账号页专用。 */
export function refreshProfileUsage(provider: AgentId, profile: string | null): Promise<ProviderUsage> {
  return invoke("refresh_profile_usage", { provider, profile } satisfies RefreshProfileUsageArgs);
}

/** 某账号上次成功取到的用量与时刻（毫秒）。 */
export type SavedUsage = { usage: ProviderUsage; fetchedAt: number };
/** 读某账号上次成功取到的用量，不联网；没有记录或是 API 账号时为 null。 */
export function savedProfileUsage(provider: AgentId, profile: string | null): Promise<SavedUsage | null> {
  return invoke("saved_profile_usage", { provider, profile } satisfies RefreshProfileUsageArgs);
}

/** 一个 15 分钟桶里的 token：未缓存输入、读缓存、写缓存、输出（含思考）。 */
export type TokenBucket = { startMs: number; input: number; cacheRead: number; cacheWrite: number; output: number };
/** 某账号近 31 天的 token 用量；supported=false 表示这家的会话日志里读不到拆分用量。 */
export type ProfileTokenUsage = { supported: boolean; bucketMs: number; buckets: TokenBucket[] };
/** 按会话日志统计某账号的 token 用量（API 账号拿不到官方额度时用），不联网。 */
export function profileTokenUsage(provider: AgentId, profile: string): Promise<ProfileTokenUsage> {
  return invoke("profile_token_usage", { provider, profile } satisfies ProfileTokenUsageArgs);
}

/** 某 provider 的 meowo-reporter hooks 接入状态。unknown = 无法确认（读取失败/位置未知）。 */
/** none = 这家本来就不接 hook，不提示也不给修复入口。 */
export type HooksStatus = "installed" | "missing" | "unknown" | "none";

/** 新建一个全新会话：起托管 PTY，视图与终端类型由设置的 session_open_in / resume_terminal 决定。 */
/** `options`：启动选项的选择（option id → choice id），映射成 flag 由后端按插件声明表完成。 */
/** 返回：桌面命令回 () → null（reveal 开窗即导航，前端无需句柄）；远程桥回临时负 id，
 *  移动页据此选中新会话（ChatWindow 的 binding 轮询认领后重绑成真 id）。 */
export function newSession(cwd: string, provider: AgentId, options?: Record<string, string>, source?: ModelSource): Promise<number | null> {
  return invoke("new_session", { cwd, provider, options, source } satisfies NewSessionArgs);
}

/** 最近使用过的工作目录（新建面板快捷选择）。 */
/// 从工作区列表里移除（只是不显示；之后又在这里开会话会自动回来）。
export function hideWorkspace(cwd: string): Promise<void> {
  return invoke("hide_workspace", { cwd } satisfies HideWorkspaceArgs);
}

/// 撤销刚才的移除（侧栏 5 秒撤销条）。
export function restoreWorkspace(cwd: string): Promise<void> {
  return invoke("hide_workspace", { cwd, restore: true } satisfies HideWorkspaceArgs);
}

/** 固定 / 取消固定一个常用工作区：固定的排在工作区清单最前、久不用也不掉出去（远程桥 PinWorkspaceArgs 同形）。 */
export function pinWorkspace(cwd: string, pinned: boolean): Promise<void> {
  return invoke("pin_workspace", { cwd, pinned } satisfies PinWorkspaceArgs);
}

/// includeHidden：连「从列表里移除」过的也要（会话管理页按工作区筛会话用）。
export function recentCwds(limit: number, includeHidden = false): Promise<string[]> {
  return invoke("recent_cwds", { limit, ...(includeHidden ? { includeHidden } : {}) } satisfies RecentCwdsArgs);
}

export type SwitchStarted = SwitchStartedDto;
export type LineageEntry = LineageEntryDto;

/**
 * 把会话复制到另一个 provider：结构化历史导出成交接文件，在同一目录用目标 agent 起一个
 * 独立的新会话（返回临时负 id，走既有 binding 轮询换真 id）。原会话不结束、不串接续链。
 */
/** 会话所用的账号。id 为空 = 这个 Agent 的默认登录；relay = 用 API 地址和密钥的账号。 */
export type ModelSource = NonNullable<NewSessionArgs["source"]>;
export type ModelSourceView = ModelSource & { name: string; current: boolean; models: ModelCatalogEntry[] };

export function modelSources(provider: AgentId, sessionId?: number, cwd?: string | null): Promise<ModelSourceView[]> {
  return invoke("model_sources", { provider, sessionId: sessionId ?? null, cwd: cwd ?? null } satisfies AgentModelCatalogArgs);
}
/** 对话里换账号：仍是同一条会话。from 是菜单里显示的当前账号，会话已变时后端拒绝。 */
export function switchSessionSource(sessionId: number, provider: AgentId, from: ModelSource, source: ModelSource, model: string): Promise<void> {
  return invoke("switch_session_source", { sessionId, provider, from, source, model } satisfies SwitchSessionSourceArgs);
}

/** 对话里换引擎：仍是同一条会话。from 是当前引擎；source、model 不给就用目标引擎现在的账号和默认模型。 */
export function switchSessionEngine(
  sessionId: number, from: AgentId, provider: AgentId, source?: ModelSource, model?: string, permission?: string | null,
): Promise<void> {
  return invoke("switch_session_engine", {
    sessionId, from, provider, source: source ?? null, model: model ?? null, permission: permission ?? null,
  } satisfies SwitchSessionEngineArgs);
}

export function copySessionToProvider(
  sessionId: number,
  targetProvider: AgentId,
  options?: Record<string, string>,
): Promise<SwitchStarted> {
  return invoke("copy_session_to_provider", { sessionId, targetProvider, options });
}

/** 接续链回看（按时间升序）。不在链上的会话返回仅含自身的单段。 */
export function getSessionLineage(sessionId: number): Promise<LineageEntry[]> {
  return invoke("get_session_lineage", { sessionId } satisfies SessionArg);
}

/** 检测某 provider 的 meowo-reporter hooks 是否已接入（决定新建后会不会入库）。 */
export function checkProviderHooks(provider: AgentId): Promise<HooksStatus> {
  return invoke("check_provider_hooks", { provider } satisfies CheckProviderHooksArgs);
}

/** 修复接线失败的原因（后端 setup::RepairReason），null = 成功/已是目标状态。 */
export type RepairReason =
  | "not-detected"
  | "need-login"
  | "reporter-not-found"
  | "config-unreadable"
  | "write-failed";

export type RepairResult = { status: HooksStatus; reason: RepairReason | null };

/** 手动修复某 provider 的 hooks：立即执行一次 setup::apply_provider，返回最新状态与失败原因。 */
export function repairProviderHooks(provider: AgentId): Promise<RepairResult> {
  return invoke("repair_provider_hooks", { provider } satisfies RepairProviderHooksArgs);
}

/** 安装某 agent：深度档后台跑官方安装（结束发 install-done）；基础档在终端里跑官方命令，后端等它装好再发 install-done。 */
export function installAgent(provider: AgentId): Promise<void> {
  return invoke("install_agent", { provider });
}

/**
 * 单个 agent 的版本与更新探测结果（check_agent_updates 的单元）。
 * 两个版本字段各自独立降级：探测失败为 null，前端据此隐去对应 UI（latest 为 null → 无更新入口），
 * 而不是红字报错——版本探测是锦上添花，不该打扰账号页的主流程。
 */
export type AgentUpdateInfo = {
  provider: string;
  /** 本机版本，探测失败为 null。 */
  installed_version: string | null;
  /** 远端最新版，探测失败为 null。 */
  latest_version: string | null;
  update_available: boolean;
};

/** 各 agent 的本机版本与远端最新版探测（后端带 10 分钟缓存，窗口聚焦/install-done 重查不会扇出）。 */
export function checkAgentUpdates(): Promise<AgentUpdateInfo[]> {
  return invoke("check_agent_updates");
}

/** 只探本机版本、不联网（latest_version 恒 null）：先把「当前 vX」亮出来，不等 checkAgentUpdates 的联网。 */
export function installedAgentVersions(): Promise<AgentUpdateInfo[]> {
  return invoke("installed_agent_versions");
}

/** 取消进行中的安装：后端强杀脚本进程树（直下路径丢弃结果），并补发 cancelled 的 install-done。 */
export function cancelInstall(provider: AgentId): Promise<void> {
  return invoke("cancel_install", { provider });
}

/** 后台安装结束事件 payload（对应后端 install-done）。logPath 为安装脚本输出的落盘处（可能为 null）。
 *  cancelled=true 是用户主动取消（由 cancel_install 代发），应回到初始态而非按失败展示。 */
export type InstallDone = { provider: AgentId; ok: boolean; code: number | null; logPath: string | null; cancelled: boolean };

/**
 * 该 agent 装好了、但它的 bin 目录不在持久 PATH 上 → 返回该目录；无需处理时 null。
 *
 * 存在的理由：官方安装器不保证写 PATH（claude 在 Windows 上只打印一行提示就 exit 0），
 * 而 meowo 启动 agent 走绝对路径、察觉不到，用户要到手敲 `claude` 才发现打不开。
 * 非 Windows 恒为 null——unix 的 PATH 由 shell profile 决定，不代用户改。
 */
export function agentPathGap(provider: AgentId): Promise<string | null> {
  return invoke("agent_path_gap", { provider });
}

/** 把该 agent 的 bin 目录写进用户级 PATH（幂等）。已开的终端需重开才能看到。 */
export function addAgentToUserPath(provider: AgentId): Promise<void> {
  return invoke("add_agent_to_user_path", { provider });
}

/**
 * 在终端里拉起该 agent 的交互式登录（claude 是 `auth login`，codex/kimi 是 `login`）。
 * 登录走浏览器 OAuth、终端是 detach 的，拿不到退出码——后端改为轮询账号解析结果，
 * 完成或超时（5 分钟）后 emit `login-done`。terminal 省略则用设置里的默认终端。
 */
/**
 * 拉起交互式登录。`profile` = 登进哪个账号：省略表示当前活跃账号，显式 null 表示默认账号。
 *
 * 多账号下要明确调用意图：省略时会操作当前活跃账号（通常是默认账号）；若要操作账号列表中的
 * 特定一行，应显式传它的 id，默认账号则显式传 null。
 */
export function loginAgent(
  provider: AgentId,
  terminal?: string,
  profile?: string | null,
  operationId: string = createLoginOperationId(provider),
): Promise<void> {
  return invoke("login_agent", {
    provider,
    terminal,
    profile: profile ?? null,
    useActive: profile === undefined,
    operationId,
  });
}

export function createLoginOperationId(provider: AgentId): string {
  const suffix = Math.random().toString(36).slice(2);
  return `login-${provider}-${Date.now().toString(36)}-${suffix}`;
}

/** 一个账号（profile）。`id === null` 即**默认账号**——agent 自己的目录，不可删除。 */
export type ProfileView = {
  id: string | null;
  /** 展示名。默认账号为空串，由前端本地化。 */
  name: string;
  active: boolean;
  /** 该账号自己的登录态。null = 未登录。 */
  account: Account | null;
  /** 首次对齐时和默认账号冲突、留在账号目录里待用户处理的条目。默认账号恒为空。 */
  set_aside: ProfileSetAside[];
  /** 有值 = API 账号（此时 account 恒为 null）。老后端没有这个字段。 */
  api?: ProfileApiView | null;
};

/** API 账号的接入配置（后端 relay::ProfileApi）。密钥另传，不在这里。 */
export type ProfileApi = {
  base_url: string;
  /** 模型：能留空的家（Claude）留空交给 Agent 自己的默认；其余家必填。 */
  model: string;
  auth: RelayAuth;
  env_options: string[];
  /** 接口协议（有协议选项的家才有）；空串按插件默认。 */
  protocol?: string;
};

export type ProfileApiView = ProfileApi & {
  /** 地址的主机名（没起名时卡片显示它）。 */
  host: string;
  has_secret: boolean;
};

/** 改 API 账号选定的模型（之后新开的会话都用它）。只认中转报过的模型。 */
export function setApiProfileModel(provider: AgentId, id: string, model: string): Promise<void> {
  return invoke("set_api_profile_model", { provider, id, model });
}

/** 新建 API 账号（建目录 + 接线 + 存密钥），返回 id。不会自动切过去。 */
export function createApiProfile(provider: AgentId, name: string, api: ProfileApi, secret: string): Promise<string> {
  return invoke("create_api_profile", { provider, name, api, secret });
}

/** 改 API 账号的配置；secret 为空串表示密钥不变。 */
export function updateApiProfile(provider: AgentId, id: string, api: ProfileApi, secret: string): Promise<void> {
  return invoke("update_api_profile", { provider, id, api, secret: secret.trim() ? secret : null });
}

/** 编辑框回填用的明文密钥（只走本机）。 */
export function getProfileApiSecret(provider: AgentId, id: string): Promise<string> {
  return invoke("get_profile_api_secret", { provider, id });
}

/** 用 API 账号的配置查模型列表。secret 为空时用该账号已存的密钥（id 必填）。 */
export function listProfileApiModels(provider: AgentId, id: string | null, baseUrl: string, auth: RelayAuth, protocol: string, secret: string): Promise<string[]> {
  return invoke("list_profile_api_models", { provider, id, baseUrl, auth, protocol: protocol || null, secret: secret.trim() ? secret : null });
}

/** 一项留存的冲突（后端 profile::SetAside）。 */
export type ProfileSetAside = {
  /** 绝对路径（「在文件夹中显示」用）。 */
  path: string;
  /** 相对账号数据目录的名字。 */
  name: string;
  /** 是目录时里面的文件数（数到一万为止）；是文件时为 1。 */
  files: number;
};

/**
 * 某 agent 的账号列表（默认账号 + 自定义），每个都带自己的登录态。
 *
 * 不支持多账号的 agent（antigravity：数据目录没有可覆盖的环境变量）只会返回**一条**默认账号——
 * 前端据此不给「添加账号」入口。
 */
export function listProfiles(provider: AgentId): Promise<ProfileView[]> {
  return invoke("list_profiles", { provider } satisfies ProviderArg);
}

/** 新建账号（建目录 + 接线）。返回它的 id。不会自动切过去，也不会自动登录。 */
export function createProfile(provider: AgentId, name: string): Promise<string> {
  return invoke("create_profile", { provider, name });
}

/**
 * 给账号改名。`id = null` → 默认账号（它的名字单独存，不在 profiles 里）。
 *
 * 只改展示名，不动它的目录（id）——id 是目录名，改了等于换了个账号。
 */
export function renameProfile(
  provider: AgentId,
  id: string | null,
  name: string,
): Promise<void> {
  return invoke("rename_profile", { provider, id, name });
}

/**
 * 切换活跃账号。`id = null` → 切回默认账号。
 *
 * 只改设置——进程中途换不了账号。要让**运行中**的会话也跟过去，得在用户点头后接着调
 * {@link applyActiveProfileToSessions}。
 */
export function setActiveProfile(provider: AgentId, id: string | null): Promise<void> {
  return invoke("set_active_profile", { provider, id } satisfies SetActiveProfileArgs);
}

/**
 * 切到当前活跃账号后，还有几个托管会话挂在别的账号上（＝{@link applyActiveProfileToSessions}
 * 会动几个）。只读，不碰任何进程。
 *
 * **必须在 {@link setActiveProfile} 之后调**：判据是「和当前活跃账号不同」，切之前问等于拿
 * 旧账号跟自己比，恒为 0。计数与重启在后端共用同一条判据，两个数字因此不会各说各话。
 */
export function sessionsOffActiveProfileCount(provider: AgentId): Promise<number> {
  return invoke("sessions_off_active_profile_count", { provider } satisfies ProviderArg);
}

/**
 * 把该 agent 正在托管运行的会话就地重启到**当前活跃账号**（＝替用户做掉「结束会话 → 恢复」）。
 * 返回立刻重启了几个（restarted）、还在干活所以等它空下来再换的有几个（deferred：回合在跑、子任务没结束、
 * 等审批、终端输入框有字）。后者由后端每几秒看一次，空了自动换，不用前端再调。
 *
 * 必须在 {@link setActiveProfile} 之后调：后端按「此刻的活跃账号」恢复。会杀进程，
 * 故调用前必须让用户确认。不支持跨账号搬会话的 agent（descriptor 的
 * `moves_sessions_across_accounts` 为 false）后端直接返回 0，不动任何会话。
 */
export type ProfileMove = { restarted: number; deferred: number };

export function applyActiveProfileToSessions(provider: AgentId): Promise<ProfileMove> {
  return invoke("apply_active_profile_to_sessions", { provider } satisfies ProviderArg);
}

/** 删除账号，**连同它的整个目录**（凭据、配置、该账号的会话历史）。不可逆。 */
export function deleteProfile(provider: AgentId, id: string): Promise<void> {
  return invoke("delete_profile", { provider, id });
}

/** 「改用系统默认」：把账号留存的冲突项移到 `~/.meowo/profile-merge-archive/…`（不删除），返回归档目录。 */
export function archiveProfileSetAside(provider: AgentId, id: string): Promise<string> {
  return invoke("archive_profile_set_aside", { provider, id });
}

/**
 * 把账号**合并进默认账号**：数据目录并入（不覆盖默认账号已有的文件）、会话改挂默认账号、
 * 账号从列表移除。与删除的根本区别是数据全留下。有进行中的会话时后端会拒绝。
 */
export function mergeProfileIntoDefault(provider: AgentId, id: string): Promise<void> {
  return invoke("merge_profile_into_default", { provider, id });
}

/**
 * 取消该 agent 的登录等待。
 *
 * 点完登录后如果终端被关掉（手动关、崩溃、agent 自己退出），后端毫不知情——它只轮询账号文件，
 * 会一直等到 5 分钟超时。这个出口让用户立刻落回可点状态。
 *
 * 后端仍会 emit 带同一 operationId 的 `login-done`；取消前会再查一次账号并返回明确 outcome。
 */
export function cancelLogin(provider: AgentId, operationId: string): Promise<void> {
  return invoke("cancel_login", { provider, operationId });
}

/**
 * 用 API Key 登录（`supports_api_key_login` 的 agent；通用能力，目前没有插件声明，最初为已移除的 gemini
 * 插件引入）。同步落盘、当场生效：后端把 key 写进 CLI 自己认的位置，
 * resolve 后重查账号即可。`profile` 语义同 logoutAgent（省略/null = 当前活跃账号）。
 */
export function apiKeyLogin(provider: AgentId, key: string, profile?: string | null): Promise<void> {
  return invoke("api_key_login", { provider, key, profile: profile ?? null });
}

/** 退出官方账号。不会删除模型配置、会话、hooks 或中转配置。 */
/**
 * 退出登录。`profile` = 登出哪个账号（省略/null = 当前活跃账号）。
 *
 * 多账号下**必须传**：登出会清掉那个账号目录里的凭据，漏传就会去清默认账号的——而删凭据是
 * 不可逆的。它与「删除账号」不是一回事：登出只清凭据，目录、配置、会话历史都留着，还能再登回来；
 * 而默认账号压根删不掉（那是 agent 自己的目录），登出是它唯一的退出手段。
 */
export function logoutAgent(provider: AgentId, profile?: string | null): Promise<void> {
  return invoke("logout_agent", { provider, profile: profile ?? null });
}

/** 登录结束事件 payload。operationId 将结果严格关联到发起它的那一轮登录。 */
export type LoginDone = LoginDoneEvent;

/** 该 provider 是否已登录：账号能解析出来就算登录（三家判据各异，已在后端 account() 内收敛）。 */
export function isLoggedIn(payload: ProviderAccountPayload | undefined): boolean {
  // 当前是 API 账号：凭据是 Key，不走 OAuth 登录，亮登录入口只会登进错的地方。
  if (payload?.active_is_api) return true;
  // 凭据彻底失效（login_expired）的账号资料还在，但已登不上，按未登录处理。
  return !!payload?.account && !payload.account.login_expired;
}

// ── 工作区「事项」（主线）命令（桌面与手机远程页共用） ──

export function itemList(workspaceCwd: string | null = null, includeDone = true): Promise<ItemDto[]> {
  return invoke("item_list", { workspaceCwd, includeDone } satisfies ItemListArgs);
}

export function itemGet(id: number): Promise<ItemDto | null> {
  return invoke("item_get", { id } satisfies ItemIdArgs);
}

export function itemUpdate(
  id: number,
  patch: {
    title?: string | null;
    note?: string | null;
    plan?: string | null;
    conclusion?: string | null;
    attachments?: ItemAttachmentDto[] | null;
  },
): Promise<ItemDto> {
  return invoke("item_update", {
    id,
    title: patch.title ?? null,
    note: patch.note ?? null,
    plan: patch.plan ?? null,
    conclusion: patch.conclusion ?? null,
    attachments: patch.attachments ?? null,
  } satisfies ItemUpdateArgs);
}

export function itemSetDone(id: number, done: boolean, conclusion: string | null = null): Promise<ItemDto> {
  return invoke("item_set_done", { id, done, conclusion } satisfies ItemSetDoneArgs);
}

export function itemDelete(id: number): Promise<void> {
  return invoke("item_delete", { id } satisfies ItemIdArgs);
}

export function itemLinkSession(
  itemId: number,
  sessionId: number,
  role: string | null = null,
  summary: string | null = null,
): Promise<ItemDto> {
  return invoke("item_link_session", { itemId, sessionId, role, summary } satisfies ItemLinkSessionArgs);
}

export function itemSetLedgerStatus(
  itemId: number,
  entryId: number,
  status: string,
  note: string | null = null,
): Promise<ItemDto> {
  return invoke("item_set_ledger_status", { itemId, entryId, status, note } satisfies ItemLedgerStatusArgs);
}

export function itemSplitLedger(itemId: number, entryId: number): Promise<ItemSplitResultDto> {
  return invoke("item_split_ledger", { itemId, entryId } satisfies ItemSplitLedgerArgs);
}

export function itemMerge(targetId: number, sourceId: number): Promise<ItemDto> {
  return invoke("item_merge", { targetId, sourceId } satisfies ItemMergeArgs);
}

export function itemSaveImage(name: string, base64: string): Promise<ItemAttachmentDto> {
  return invoke("item_save_image", { name, base64 } satisfies ItemSaveImageArgs);
}
