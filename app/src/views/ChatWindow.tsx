import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type Dispatch, type SetStateAction, useLayoutEffect } from "react";
import { FEEDBACK_MS } from "../hooks/useFlash";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
// 文件拖入走 Tauri 的 drag-drop 事件(webview 原生 drop 被拦截,DOM 拿不到 File;
// Tauri 事件反而直接给**源路径**,附件协议正好只要路径)。
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { folderName, pathKey, unquotePath } from "../paths";
import { COMPACTING_ACTIVITY } from "../activity";
import { appConfirm } from "../confirm";
import { clearChatContext, forkChatSession, forkSession, agentChatUi, attachBackgroundSession, sendBackgroundPrompt, sendAcpPrompt, cancelAcpTurn, stopAcpSession, reopenChatSession, CHAT_SESSION_MARKER, clipboardRestore, clipboardSetImage, confirmStopSession, dismissInteractiveQuestion, getChatHistory, chatJournalSnapshot, chatJournalSince, getGitChangesOverview, getGitDiffSummary, getLiveSessionsPage, getSessionLineage, isExternallyHeld, managedTerminalBinding, managedTerminalPendingLaunch, managedTerminalScreen, managedTerminalSnapshot, openNewSessionWindow,  refreshSessionModel, refreshSessionTodos, renameSession as renameSessionCmd, savePastedAttachment, sessionLaunchSelections, setArchived as setArchivedCmd, historyTone, historyTurnTone, liveSessionTone, startManagedTerminal, copySessionToProvider, takeoverManagedTerminal, writeManagedTerminal, type AgentId, type ChatHistory, type ChatItem, type ChatUi, type GitDiffSummaryDto, type RepoChangesDto, type LiveSession, type ModelPreset, type PendingApproval, type RuntimeRequest } from "../api";
import { hasEscLayers } from "../escLayers";
import { useTauriEvent } from "../hooks/useTauriEvent";
import { useVisibleInterval } from "../hooks/useVisibleInterval";
import { useSettingsEffect } from "../hooks/useSettings";
import { confirmMarkDone, markDoneEndsWork, useSessionActions } from "../hooks/useSessionActions";
import { useHistoryLayer } from "../hooks/useHistoryLayer";
import { useT } from "../i18n";
import { deliveryStatusLabel } from "../i18n/statusVocab";
import { runningPlaceholder, runningReceipt, runningSendMode, unrecognizedPromptNotice } from "./chat/sendCopy";
import { logChatEvent, logShownError, maskScreenLine, useOutgoingDiag } from "./chat/chatDiag";
import { chatModeStates } from "./chat/chatModeStates";
import { chatHostCommand, chatSlashMatches, chatSlashRows, matchEffort, type ChatHostCommand } from "./chat/chatSlashCommands";
import { requestSidebarAgentFilter } from "./chat/sidebarAgentFilter";
import { controlAvailability, effortEntry, modeButtonMechanism, savesDefaultHint, modeMenuAvailability, modelListMechanism, modelMenuState, slashEntryAvailability, slashSendAvailability } from "./chat/availability";
import { imeComposing } from "../ime";
import { isHandoffInjectedPrompt, sameHistoryMeta } from "./chat/historyMeta";
import { rememberViewPref, storedViewPref } from "./chat/viewPref";
import { pickFilesViaInput } from "./chat/pickFiles";
import { useMediaQuery } from "./chat/useMediaQuery";
import { formatBackendError } from "../i18n/errors";
import { useShowWhenReady } from "../useShowWhenReady";
import { reduceChatEvents } from "../chat/reducer";
import { JournalTimeline, journalToChatItems } from "../chat/journal";
import type { JournalBatch } from "../generated/contracts/JournalBatch";
import { ApprovalCard } from "./chat/ApprovalCard";
import { ApprovalRequestCard } from "./chat/ApprovalRequestCard";
import { TerminalPromptCard, TerminalQuestionCard } from "./chat/TerminalRequestCards";
import { approvalCardModel, cardBadge, cardTitle, denyReasonOf, isApprovalEndedNotice, isPersistentChoice, terminalFeedbackFor, terminalInputForChoice, terminalOptionForChoice, type ApprovalChoice } from "./chat/requestCard";
import { clickOptionInTerminal } from "./chat/terminalPointer";
import { typeAnswerIntoTerminal } from "./chat/terminalTypedAnswer";
import { holdSwitchDialog } from "./chat/switchConfirm";
import { cardLockHint, composerCardLock, lockForPendingReview, lockForScreenCard, screenCardLockKind } from "./chat/composerCardLock";
import { followUpInput, type PendingFollowUp } from "./chat/terminalFollowUp";
import { CardAnnouncer } from "./chat/cardAnnouncer";
import { isSidebarToggleKey } from "./terminalKeys";
import { copyPlainText } from "./chat/clipboard";
import { ReviewBar } from "./chat/ReviewBar";
import { readSideAnswer, sideQuestionText } from "./chat/sideQuestion";
import { approvalChoiceForKey, digitKeysOwnedElsewhere, useBrokerResolver } from "./chat/BrokerApprovalCard";
import { answersRepresentable, composeAnswers, matchFocusedQuestion, matchOptionByLabel, observeTranscriptForDismiss, parseAskUserQuestions, planQueuedChoiceWrites, type QuestionAnswerDraft, type QuestionDismissTracker, type StructuredQuestion } from "./chat/askUserQuestion";
import { detectAtToken, useAtFileCompletion, useSlashCompletion } from "./chat/composerCompletion";
import { useApprovalChannel } from "./chat/useApprovalChannel";
import { asTerminalRuntimeRequest, runtimeRequestBrokerLive, runtimeRequestTerminalLive } from "./chat/runtimeRequest";
import { useModelPresets } from "./chat/useModelPresets";
import { useModelControls } from "./chat/useModelControls";
import { ContextMeter } from "./chat/ContextMeter";
import { ChatStatusBar } from "./chat/ChatStatusBar";
import { ImageRef, splitUserText } from "./chat/Message";
import { parseUserText } from "./chat/localCommand";
import { ChatActionsContext, type ChatActions } from "./chat/chatActions";
import { rejectedUndoTarget } from "./chat/rejectedRecovery";
import { anchorFrom, echoItemId, freshAnchor, EchoActionsContext, EchoPhaseContext, outgoingStore, useOutgoingPrompts, type PromptAck } from "./chat/outgoingPrompts";
import { DockWork, leadTabLink } from "./chat/DockWork";
import { useLeadTask, type LeadTaskState } from "./chat/LeadPanel";
import { ANCHOR_PX, countsAsUnseen, stickToBottom, useStickToBottom } from "./chat/useStickToBottom";
import { useSidebarLayout } from "./chat/useSidebarLayout";
import { pasteImagesNatively, useInterrupt, writeInterruptKeys } from "./chat/terminalInput";
import { leaveSubagentView } from "./chat/subagentView";
import { SubagentViewNotice } from "./chat/SubagentViewNotice";
import { clearPartialImageDraft, createSendQueue, IMAGE_PASTE_LANDING_POLLS, LATE_IMAGE_GRACE_MS, RESUME_VERIFY_WINDOW_MS, setSingleLinePaste, submitToTerminal as writeToTerminal, terminalInput, waitForTerminalReady, type SubmitInput, type TerminalReadyMessages, type TerminalStartupResult } from "./chat/terminalSubmit";
import { ComposerBlocked, composerBlockEvent, composerBlockExit, composerBlockNotice, useNativeDraft } from "./chat/nativeDraft";
import { useSessionRef, useSessionScope, useSessionState, useSessionTimer } from "./chat/sessionScope";
import { launchGrid } from "./chat/terminalGrid";
import { managedTerminalFrame, agentDynamicModeChoices, promptQueueClaim, promptQueueEnqueue, promptQueueFinish, promptQueueRelease, promptQueueRetry, type DynamicModeChoice, type QueuedPromptDto } from "../api";
import { QueuedPrompts, queueAttachments } from "./chat/QueuedPrompts";
import { SessionPrsContext, sessionPullRequestUrls } from "./chat/sessionPrs";
import { usePromptQueue } from "./chat/usePromptQueue";
import { BottomSheet, SheetOnPhone } from "./chat/BottomSheet";
import { liveToolActivity, runningActivityView, RunningBar, SnakeSpinner, TurnAnnouncer, useCliStatusStore } from "./chat/RunningBar";
import { ModelPicker, readStarred, type ModelPickerItem } from "./chat/ModelPicker";
import { currentPresetId } from "./chat/modelLabels";
import { ModelMenu, effortLabel } from "./chat/ModelMenu";
import { mustDefer, requestRestarts, useSessionSettings, type TerminalAction } from "./chat/useSessionSettings";
import { launchChoiceName, launchChoiceSub, modeChoiceViews, screenShowsAny } from "./chat/modeChoices";
import { QuestionPanels } from "./chat/QuestionPanels";
import { appendQuote, QuoteSelection } from "./chat/QuoteSelection";
import { RemoteTerminalKeys } from "./chat/RemoteTerminalKeys";
import { forgetHistory, peekSessionMeta, prefetchPending, recallHistory, rememberHistory, takePrefetch, trackPrefetch } from "./chat/historyCache";
import { ChatTitleMenu, ChatTitlePlaceholder } from "./chat/TitleMenus";
import { displayKeys, QuickSwitcher, RenameModal, ShortcutSheet, tipWithKeys, type PaletteCommand } from "./chat/WindowModals";
import { buildPaletteCommands, OPEN_WITH_PREFIX } from "./chat/paletteCommands";
import { openFolderWith, useFolderOpeners } from "./chat/TitleBarTools";
import { attentionTone, nextAttentionSession } from "./chat/nextAttention";
import { isBackgroundShell, isSubagentDelegation } from "./chat/shared";
import { Transcript, type TranscriptAgent } from "./chat/Transcript";
import { SessionAliveContext, turnActivityOf } from "./chat/toolState";
import { sessionCapabilities } from "./session/capabilities";
import { journalAdmits } from "./chatsession/projection";
import { JournalTranscript } from "./chatsession/JournalTranscript";
import type { JournalItem } from "../generated/contracts/JournalItem";
import { UserMessageNav } from "./chat/UserMessageNav";
import { TranscriptSearch } from "./chat/TranscriptSearch";
import { formatReviewComments, type ReviewComment } from "./chat/diffComments";
import { changedFileCount, sessionTouchedPaths } from "./chat/gitDiff";
import { setPanelLinkHandler } from "./chat/panelLinks";
import { setPreviewSession } from "./chat/phonePreview";
import { absolutePath, RevealChangeContext } from "./chat/panelReveal";
import { localUrlsIn } from "./chat/localUrls";
import { useGuardedWindowClose } from "./chat/windowClose";
import { usePanel } from "./chat/usePanel";
import { SessionInfo } from "./chat/SessionInfo";
import { ImageAnnotator } from "./chat/ImageAnnotator";
import { ImageReplyContext } from "./chat/imageReply";
import { prepareUploadQueued, UploadPrepareError } from "./chat/prepareUpload";
import { ChatCwdContext } from "./chat/ToolActivity";
import { ChatSessionContext } from "./chat/remoteImageGate";
import { WelcomePanel, type WelcomeInfo } from "./chat/WelcomePanel";
import { parseCliRetry, parseCliStatus } from "./chat/cliStatus";
import { ChatSidebar } from "./ChatSidebar";
import { ChevronDownIcon } from "./sticker/icons";
import { useStarred } from "./sticker/helpers";
// 终端视图独立成 chunk：xterm 及其插件约 500KB，占对话窗 chunk 四成。手机远程页钉在对话页，
// 终端只为屏幕识别按需挂载（terminalMonitorNeeded），首屏不该为它多等 1.2MB 里的一半。
// 桌面端在下面的 effect 里预取，切终端页无感；此处不能改回静态 import，否则又并回一个 chunk。
const ManagedTerminal = lazy(() => import("./ManagedTerminal").then((m) => ({ default: m.ManagedTerminal })));
// 改动面板同样懒加载：它独占 rehype-raw + rehype-sanitize（整套 HTML 解析器，约 193KB
// minified / 43KB brotli，见 chat/FileMarkdown.tsx），远程 UI 只在点开改动列表时才用到。
// 静态 import 时这 43KB 白白压在手机首屏 chunk 里——那是首屏 brotli 体积的四分之一。
// 桌面端下方 effect 预取，点开无感；手机端点开时现取。
const GitDiffView = lazy(() => import("./chat/GitDiffView").then((m) => ({ default: m.GitDiffView })));
const SidePanel = lazy(() => import("./chat/SidePanel").then((m) => ({ default: m.SidePanel })));
const SettingsPage = lazy(() => import("./About").then((m) => ({ default: m.SettingsPage })));
import { WindowControls } from "./WindowControls";
import { DevBadge } from "./DevBadge";
import { isMac } from "../platform";
import { remoteUi, SELECT_SESSION_EVENT } from "../remoteMode";
import { openAgentSettings, openAgentUsage } from "../settingsNav";
import { busyProps } from "../busyButton";
import { REMOTE_PREFS_EVENT, remoteTurnFolding } from "../remotePrefs";
import { RemoteSessionList } from "../mobile/RemoteSessionList";
import { performUndo, typedUndoTarget, undoConfirmMessage } from "./chat/undoTerminal";
import { useOutgoingUpkeep } from "./chat/useOutgoingUpkeep";
import { useComposerSuggestion } from "./chat/useComposerSuggestion";
import { composerSuggestion as suggestionOnScreen, readComposerFrame, terminalComposerIo } from "./chat/composer";
import { useQuestionFormProbe } from "./chat/useQuestionFormProbe";
import { SessionAdmin } from "./chat/SessionAdmin";
import { NewSessionPage } from "./chat/NewSessionPage";
import { ChatTitleBar } from "./chat/ChatTitleBar";
import { openLink, type PullRequestDto } from "../api";
import { WorktreeSetupBar } from "./chat/WorktreeSetupBar";
import { useConversationExport } from "./chat/useConversationExport";
import { useMainPages } from "./chat/useMainPages";
import { AddMenu } from "./chat/AddMenu";
import { focusAfterRemoval } from "./chat/focusAfterRemoval";
import { SendErrorExits, type SendErrorExit } from "./chat/SendErrorExits";
import { chatFailureText } from "./chat/chatFailure";
import { DIFF_PANEL_MIN_WIDTH, useDiffPanelWidth } from "./chat/useDiffPanelWidth";
import { fitPanes, surfaceGutter, useElementWidth } from "./chat/paneLayout";
import { attachmentOf, base64OfBuffer, formatBytes, loadStoredDrafts, promptWithAttachments, saveStoredDraft, type Attachment } from "./chat/drafts";
import { appendTerminalText, modeFromScreen, terminalAttention as detectTerminalAttention, visibleTerminalText, type AttentionGrammar, type TerminalAttention, type TerminalAttentionOption } from "../terminalAttention";
import { Dropdown, useMenuPopup } from "./menu";
// 恢复时的权限改选需要 agent 的启动选项声明表（与新建会话面板同源）。
import { agentName, listAgents, type AgentDescriptor } from "../api";
// 「切换引擎」分组的目标 agent 图标（前端资产表，未知 id 走中性兜底）。
import { agentAssets, tintStyle } from "../providers";
import appLogoUrl from "../../src-tauri/icons/64x64.png";
import { Icon } from "../icons/Icon";
import { modeIconGlyph, modeIconName, permissionTierGlyph } from "./chat/modeIcon";
import { icArrowLeftRight, icArrowUp, icChevronLeft, icClock, icCollapse, icExpand, icFile, icMessage, icShield, icSidebarLeft, icSparkles, icStop, icUndo } from "../icons/glyphs.chat";
import { icAlert, icCheck, icChevronDown, icClose, icPencil, icRefreshCw } from "../icons/glyphs";


/// 对话页意外退出说明附几行终端输出：够看出报错，不把输入框上方铺满。
const CRASH_TAIL_LINES = 4;
/** 远程刷新后回到上次看的会话(桌面开窗恒带 ?sessionId,不落到这条)。 */
const REMOTE_LAST_SESSION_KEY = "meowo-remote-last-session";
/** initialSessionId 若用了存储恢复,记下该 id:恢复目标可能已被删/归档,首次加载
 *  失败要放弃恢复回空态,而不是卡在「读取失败」(自审 M4)。 */
let restoredSessionId = 0;

function initialSessionId(): number {
  const value = new URLSearchParams(window.location.search).get("sessionId");
  const id = Number(value);
  if (Number.isSafeInteger(id) && id !== 0) return id;
  if (remoteUi()) {
    const stored = Number(localStorage.getItem(REMOTE_LAST_SESSION_KEY));
    if (Number.isSafeInteger(stored) && stored > 0) {
      restoredSessionId = stored;
      return stored;
    }
  }
  // 0 = 尚未选中任何会话：窄屏远程渲染全屏列表，宽屏远程保留「去侧栏选会话」空态。
  return 0;
}

/** 列表不属于当前会话时渲染的空表（固定引用，免得下游 memo 每轮失效）。 */
const NO_ITEMS: ChatItem[] = [];
const NO_REVIEW_COMMENTS: readonly ReviewComment[] = [];
const NO_TOUCHED_PATHS: readonly string[] = [];
const NO_URLS: readonly string[] = [];
const SESSION_INFO_KEY = "meowo-session-info";
const SESSION_INFO_WIDE_QUERY = "(min-width: 1100px)";

// 稳定的空数组：`?? []` 每次渲染都是新引用，作为 props/依赖会让下游 memo/effect 空转
// （chatUi 未就绪时每轮历史轮询都渲染一次，ManagedTerminal 的标记 key 就白算一次）。
const EMPTY_MARKERS: string[] = [];


/** 终端就绪等待超过这么多秒才上横幅（之前只有发送钮转圈，见横幅处注释）。 */
const TERMINAL_WAIT_NOTICE_S = 20;
/// 屏幕卡答完后压住「去终端处理」兜底卡的最长时间（见 screenAnswered）。transcript 推送一般 1 秒内
/// 就把 pendingReview 清掉；过了这个时间还没清，多半是终端真的还在等，放出兜底卡。
const SCREEN_ANSWER_GRACE_MS = 4_000;
/// 主列（标题栏 + 消息区 + 输入区）矮于这个高度（按 100% 缩放计）算「矮窗」，卡片走紧凑排法。
/// 580 取自实测：620×760、1280×800@100% 主列 712/752 不算矮；620×480 是 432、1280×800@150% 折合 501。
const SHORT_MAIN_HEIGHT = 580;
/// 主列窄于这个宽度（按 100% 缩放计）时输入框的模型、权限按钮只留图标。360 取自实测：620 宽开右侧
/// 面板主列约 300；手机 375、1280×800@150% 开面板折合 368，名字都放得下，不算窄。
const NARROW_MAIN_WIDTH = 360;
/// 主列窄于这个宽度（按 100% 缩放计）时收掉子任务头的类型胶囊。620 宽的窗口主列 604：100% 下放得下，
/// 124% 起折合不到 520，胶囊与描述抢位（做空实测 150% 下胶囊被硬裁一半）。
const SLIM_MAIN_WIDTH = 520;

/// 新建会话页发出的第一句话：回执编号、它落在哪个会话（临时 id → 认领后的真 id），以及
/// 发完（成功/失败/过期）才放行的闸门——后面再发的消息排在它之后。
type FirstEcho = { tempId: number; realId: number | null; echoId: number; done: Promise<void>; release: () => void };
/// 插件没声明贴图键时的兜底（Ctrl-V），与 sendPrompt 里同一个值。
const CLIPBOARD_PASTE_FALLBACK = String.fromCharCode(0x16);

/// 一颗按钮同时挂两个 ref（菜单 hook 的锚点 + 命令面板要点的那颗）。useRef 出来的 RefObject
/// 在类型上只读，运行时就是普通对象。
function assignRef<T>(ref: { readonly current: T | null }, node: T | null) {
  (ref as { current: T | null }).current = node;
}

export function ChatWindow() {
  const t = useT();
  // 窗口以 visible:false 创建（window.rs），首帧渲染后再显示，消除打开瞬间的白框闪烁。
  useShowWhenReady();
  const [sessionId, setSessionId] = useState(initialSessionId);
  const [history, setHistory] = useState<ChatHistory | null>(null);
  // 插件声明的对话页能力（斜杠命令、撤回、分叉等），按 provider 取；会话能力（下面 caps）也读它。
  const [chatUi, setChatUi] = useState<ChatUi | null>(null);
  // 对话会话的日志副本（只读日志的新时间线画它；等待中的审批/提问卡也按它出不出）。终端会话为 null。
  const [journalList, setJournalList] = useState<JournalItem[] | null>(null);
  // 对话会话（在对话里开的，进程停了也是）：没有终端画面可切，结束后不出恢复门卡，发消息时自动重新打开。
  // 会话能做什么（session/capabilities）：下面按能力决定行为，不按会话种类分支。
  const caps = sessionCapabilities(history, chatUi);
  const chatQueues = caps.queuesMidTurn;
  const hasTerminalRef = useRef(caps.terminal);
  hasTerminalRef.current = caps.terminal;
  // 已停用的「Meowo 托管」会话（托管路线已删，旧库里的只读保留）：门卡换成停用说明，
  // 有原生会话 id 时给「用官方 CLI 打开」（走原生恢复路径）。
  const retiredManaged = history?.retiredManaged ?? null;
  // 目录已删除（worktree 被清理、目录被手动删了）且进程不在：只读回看历史。输入区换成说明与「新开会话」，
  // 不给「恢复会话」——agent 按目录找会话记录，换个目录续不上，原目录又没了，恢复注定失败。
  const dirGone = !!history?.cwdMissing && !history.connected && !history.background;
  // 「新开会话」的去处：推得出原项目就预填它；推不出不预填（不拿已经没了的目录去预填）。
  const dirGoneOrigin = dirGone ? history?.originRoot ?? null : null;
  // 消息列表带上它属于哪个会话（owner）：渲染、增量合并、写快照只认 owner === 当前会话的那份。
  // 2026-11-26 用户实拍：新建会话的第一条消息上方出现了同工作区另一个会话 14:29 的旧回复
  // （新会话 transcript 干净、后端按 id 精确读取，内容与那个会话的前端快照吻合），具体是哪条
  // 异步路径把别的会话的内容写进来没能复现。所以不逐个补 guard，而是让所有写入口经 setItemsFor
  // 声明归属：别的会话的内容即便迟到落进来，也显示不到当前会话上，并写一行 foreign_timeline 日志。
  const [timeline, setTimeline] = useState<{ owner: number; items: ChatItem[] }>(() => ({ owner: sessionId, items: [] }));
  const items = timeline.owner === sessionId ? timeline.items : NO_ITEMS;
  const timelineRef = useRef(timeline);
  timelineRef.current = timeline;
  /** 写某个会话的消息列表。列表此刻不归这个会话（已经换走了）就丢弃这次写入：替换掉会把当前会话的列表清空，
   *  它之后的增量又从已推进的位置续读，已显示的历史就丢了（做空审查指出）。换会话只由 resetTo 切归属。 */
  const setItemsFor = useCallback((owner: number, next: ChatItem[] | ((prev: ChatItem[]) => ChatItem[])) => {
    const current = timelineRef.current;
    if (current.owner !== owner) {
      // 正常流程里写入前都有「还是不是这个会话」的同步守卫，走到这里就是那条没定位的竞态。
      logChatEvent(current.owner, { kind: "foreign_timeline", reason: "write_dropped", detail: { from: owner } });
    }
    setTimeline((prev) => {
      if (prev.owner !== owner) return prev;
      const value = typeof next === "function" ? next(prev.items) : next;
      return value === prev.items ? prev : { owner, items: value };
    });
  }, []);
  // 渲染时发现手上的列表属于别的会话（被藏起来了）：记一次，便于定位是谁写进来的。每对 (持有者, 当前会话) 只记一次。
  const foreignLoggedRef = useRef("");
  useEffect(() => {
    if (sessionId === 0 || timeline.owner === sessionId || timeline.items.length === 0) return;
    const key = `${timeline.owner}>${sessionId}`;
    if (foreignLoggedRef.current === key) return;
    foreignLoggedRef.current = key;
    logChatEvent(sessionId, { kind: "foreign_timeline", reason: "hidden_foreign", detail: { from: timeline.owner, count: timeline.items.length } });
  }, [sessionId, timeline]);
  // CLI 的送达回执（claude 入队记录）：不进时间线，只喂给发出消息的对账。按会话归零。
  const [queueAcks, setQueueAcks] = useState<readonly PromptAck[]>([]);
  // 异步流程里读最新消息（撤回要等被撤的那条从对话里消失）。
  const itemsRef = useRef(items);
  itemsRef.current = items;
  const [loading, setLoading] = useState(true);
  // 加载占位延后 250ms 才显示（Kimi ChatPane 同值）：本地会话首读通常一发轮询内完成，
  // 立刻渲染占位只会「闪一下」造成整屏三段跳；真慢（远程/超长会话首读）才值得给骨架屏。
  const [loadingShown, setLoadingShown] = useState(false);
  useEffect(() => {
    if (!loading) {
      setLoadingShown(false);
      return;
    }
    const timer = window.setTimeout(() => setLoadingShown(true), 250);
    return () => window.clearTimeout(timer);
  }, [loading]);
  const [failed, setFailed] = useState(false);
  // 同步中断（C-18）：轮询 IPC 连续失败 ≥3 次（≈2s）才单列为「同步中断」——一次瞬时
  // 抖动只配通用「读取失败，正在重试」。它与 tone 解耦：tone 讲 agent 进程（connected），
  // syncLost 只讲「窗口与后端的通道断了」，两种事实不再共用一套措辞。
  const [syncLost, setSyncLost] = useState(false);
  // 最近一次读取失败的原因：连续失败（syncLost）时写在错误行下面，只说「正在重试」用户无从判断
  // 是该等还是该做点什么（UI 调研 chat #13，参照 C-18 的分级）。
  const [loadReason, setLoadReason] = useState<{ error: unknown } | null>(null);
  const failStreakRef = useRef(0);
  // 首读裁剪掉的更早消息：hasMore 只在首读那一发为 true，轮询会把它带回 false，
  // 所以单独存一份状态，别直接读 history.hasMore（提示会闪一下就没）。
  const [hasEarlier, setHasEarlier] = useState(false);
  const [loadingEarlier, setLoadingEarlier] = useState(false);
  // 「加载更早」的失败提示：此前 catch 是空块，失败了按钮只是默默复原，像没点上。
  const [earlierError, setEarlierError] = useState(false);
  // 新建会话（负数临时 id）落在用户偏好的视图上：对话页此时渲染「启动中」占位，
  // 发送链路（writeManagedTerminal）对临时 id 本就可用。已有会话恒从对话页进。
  const [view, setViewState] = useState<"chat" | "terminal">(
    remoteUi() ? "chat" : sessionId < 0 ? storedViewPref() : "chat",
  );
  // 远程 UI 没有可用的 xterm 终端视图(手机上不渲染 250KB 终端,也没有 pty-output 实时流)。
  // setView 在此收口:远程一律钉在对话页,散落各处的 setView("terminal")(后台自动切、
  // 空态出口、去终端作答兜底)统统无害化——隐藏的 ManagedTerminal 仍按需挂载做屏幕识别,
  // 但 visible 恒 false。桌面无此改写,行为逐字不变。
  const setView = useCallback<Dispatch<SetStateAction<"chat" | "terminal">>>((next) => {
    setViewState((prev) => {
      const resolved = typeof next === "function" ? next(prev) : next;
      // 对话会话底下没有终端进程：Ctrl+2、命令面板、各处的「去终端」都留在对话页。
      return (remoteUi() || !hasTerminalRef.current) && resolved === "terminal" ? "chat" : resolved;
    });
  }, []);
  // 从终端会话切到对话会话时，视图可能还停在终端上。
  useEffect(() => {
    if (!caps.terminal) setViewState((prev) => (prev === "terminal" ? "chat" : prev));
  }, [caps.terminal]);
  // 认领迟迟不来（信任目录询问/登录把 CLI 启动卡住，SessionStart hook 不触发）时，
  // 启动占位下亮「打开终端」出口——那些询问只在终端画面上，对话页看不见。
  // 计时器而非屏幕识别：认领前 provider 未知（history 还是 null），拿不到识别标记，
  // 且超时出口对报错退出等一切启动阻塞都兜底。
  const [startingSlow, setStartingSlow] = useState(false);
  useEffect(() => {
    setStartingSlow(false);
    if (sessionId >= 0) return;
    const timer = window.setTimeout(() => setStartingSlow(true), 8_000);
    return () => window.clearTimeout(timer);
  }, [sessionId]);
  const [prompt, setPrompt] = useState("");
  const [sending, setSending] = useState(false);
  const [sendError, setSendErrorText] = useState("");
  // 错误条上的出路（重试 / 看终端画面，见 chat/SendErrorExits）。和错误文案一起写、一起清：
  // 任何一次 setSendError（换成别的错误、打字清空、发送前复位）都把上一条的出路作废，
  // 「重试」不会挂到不相干的下一条错误上。
  const [sendErrorExit, setSendErrorExit] = useState<SendErrorExit | null>(null);
  const shownErrorRef = useRef({ sessionId, t });
  shownErrorRef.current = { sessionId, t };
  const setSendError = useCallback((value: SetStateAction<string>, exit: SendErrorExit | null = null) => {
    setSendErrorText(value);
    setSendErrorExit(exit);
    // 上屏的每一句都留一行运行日志（见 chatDiag 的 logShownError）。
    if (typeof value === "string") logShownError(shownErrorRef.current.sessionId, value, shownErrorRef.current.t);
  }, []);
  // 终端就绪等待(waitForTerminalReady,最长 45s)的已等秒数:null = 没在等。
  // 只转圈没有下文时用户分不清「还在启动」还是「卡死」——显示秒数并给「去终端页看」。
  const [terminalWaitSeconds, setTerminalWaitSeconds] = useState<number | null>(null);
  // 桌面端预取终端 chunk（本地文件，几毫秒）：终端页是一等页签，不让首次切换看到空白。
  // 远程不预取：那边切不到终端页，需要时（屏幕识别）Suspense 按需拉。
  useEffect(() => {
    if (remoteUi()) return;
    void import("./ManagedTerminal");
    // 改动面板同理:本地文件几毫秒,预取掉首次点开「查看改动」的白屏。
    void import("./chat/GitDiffView");
    void import("./chat/SidePanel");
  }, []);
  // 已知交互但题面未知时保留原稿，并提供就地查看原生终端的入口。
  const [softPromptNotice, setSoftPromptNotice] = useState(false);
  // 远程：软拦横幅里就地展开的终端画面与按键（RemoteTerminalKeys）。
  const [remoteKeysOpen, setRemoteKeysOpen] = useState(false);
  // 撤回成功的回执（「已撤回，原文已放回输入框」）：下一次发送或换会话即收。
  const [undoNotice, setUndoNotice] = useState(false);
  // 终端停在子代理视图、自动切不回主会话(见 chat/subagentView):提示这条横幅给一键切回。
  // 同一会话同一子代理提示过之后用户仍点发送 = 明知去向,照发(横幅文案已说明会交给它)。
  const [subagentStuck, setSubagentStuck] = useState<{ sid: number; name: string | null } | null>(null);
  const subagentStuckRef = useRef<{ sid: number; name: string | null } | null>(null);
  // 侧问（对照 Kimi「侧边聊天」）的问答卡：答案只在 CLI 屏幕覆盖层上、不进 transcript，
  // 读下来挂在 composer 上方。只存本页内存，换会话即清（Kimi 同样「关闭后对话无法恢复」）。
  const [sideAnswers, setSideAnswers] = useState<{ id: number; question: string; answer: string | null; failed?: boolean }[]>([]);
  const sideSeqRef = useRef(0);
  // 「复制恢复命令」的回执：菜单点完即收，没有它用户不知道复制成没成；2.5s 自动消失。
  // 会话还在跑时回执换成「先结束」的提醒，多读一会儿，留 5s。
  const [copyNotice, setCopyNotice] = useState<{ text: string; long?: boolean } | null>(null);
  useEffect(() => {
    if (!copyNotice) return;
    const timer = window.setTimeout(() => setCopyNotice(null), copyNotice.long ? 5000 : FEEDBACK_MS);
    return () => window.clearTimeout(timer);
  }, [copyNotice]);
  // 发出的消息（空闲态回显 + 运行中插话回执）：生命周期与对账在 chat/outgoingPrompts，
  // 按会话分仓。这里只读视图、在发送成功时登记、在证据变化时触发对账。
  const outgoing = useOutgoingPrompts(sessionId);
  const { items: persistedQueue, refresh: refreshPromptQueue, upsert: upsertPromptQueue } = usePromptQueue(sessionId);
  const [queueBusy, setQueueBusy] = useState(false);
  // 对话会话里用户按了停止：排着的消息不自动接着发（Agent 被叫停却又开始干活，redteam-4 N6）。
  // 宿主在停止时把它们改成 paused 存进库里（换窗口、切会话、手机页都认得，redteam-5 N10），
  // 留在排队卡片上，用户再发一句或点「现在交给 Agent」才放回等待。
  // 不限对话会话：扣下的跟着会话 id 走，以后同一会话转到终端也不能让后面的插队（redteam-6 N14）。
  const queueHeldByStop = persistedQueue.some((item) => item.state === "paused");
  const queuedInterjections = useMemo(() => outgoing.filter((prompt) => prompt.kind === "queued"), [outgoing]);
  const pendingEchoes = useMemo(() => outgoing.filter((prompt) => prompt.kind === "echo"), [outgoing]);
  const queuedPending = queuedInterjections.filter((prompt) => prompt.phase === "pending" || prompt.phase === "accepted").length
    + persistedQueue.filter((prompt) => prompt.state === "held" || prompt.state === "paused").length;
  const persistedQueueShown = useMemo(() => persistedQueue.filter((queued) =>
    !outgoing.some((prompt) => prompt.queueId === queued.id)), [persistedQueue, outgoing]);
  // 排队区只放还没进对话的：已插入的那条此刻已经以「回合中插入」的气泡出现在对话里，
  // 回执再挂一份就是同一句话显示两遍（用户实拍）。已插入的状态仍由运行条那句交代。
  const queuedShown = useMemo(() => queuedInterjections.filter((prompt) => prompt.phase !== "inserted"), [queuedInterjections]);
  // 回显气泡的状态（未确认要在气泡上照实标出来），经 context 交给 Message。
  const echoPhases = useMemo(
    () => new Map(pendingEchoes.map((echo) => [echoItemId(echo.id), echo.phase] as const)),
    [pendingEchoes],
  );
  // 渲染序列 = 真实 transcript + 乐观回显（以 user_text 形态挂在末尾）。
  // 消解/计数等逻辑一律读真实 items，回显只进显示层。交接注入语同样只在显示层处理：
  // 早先「切换引擎」串成接续链的会话，前序段已内联、分隔条说过来历，直接滤掉；复制出来的
  // 独立会话没有前序段，换成一句来历说明，否则开头凭空少一截、看不出上下文从哪来。
  const copiedSession = history?.predecessorId == null;
  const displayItems = useMemo<ChatItem[]>(() => {
    const visible = items.flatMap((item): ChatItem[] => {
      if (item.type !== "user_text" || !isHandoffInjectedPrompt(item.text)) return [item];
      return copiedSession ? [{ type: "meta", id: item.id, timestamp: item.timestamp, kind: "handoff-copied" }] : [];
    });
    if (pendingEchoes.length === 0) return visible;
    return [
      ...visible,
      ...pendingEchoes.map((echo) => ({
        type: "user_text" as const,
        id: echoItemId(echo.id),
        timestamp: null,
        text: echo.text,
      })),
    ];
  }, [items, pendingEchoes, copiedSession]);
  // 会话确实还活在用户自己的终端里（后端按 pid 判定）：就地给接管入口，而不是把用户
  // 打发去终端页自己找按钮。retryRef 记住被拒的那个动作，接管成功后原样重放。
  const [needsTakeover, setNeedsTakeover] = useState(false);
  const retryRef = useRef<(() => void | Promise<void>) | null>(null);
  const [terminalAttention, setTerminalAttention] = useState<TerminalAttention | null>(null);
  // 7C-2：「仅收起」此前是单向门——收完屏幕签名没变，ManagedTerminal 的去重不会再报同一张卡，
  // 用户想回看只剩终端页。收起的卡先留在这里，overlay 底部换成一条可再展开的折叠条；
  // 收起后可继续编辑草稿；提交仍检查尚未了结的交互，防 Enter 意外确认选项。
  const [dismissedAttention, setDismissedAttention] = useState<TerminalAttention | null>(null);
  // 收起的题面卡（同上，见 collapseQuestion）。类型与 structuredQuestion 同源。
  const [dismissedQuestion, setDismissedQuestion] = useState<RuntimeRequest | null>(null);
  const [questionCustomText, setQuestionCustomText] = useState("");
  const [attachments, setAttachments] = useState<Attachment[]>([]);
  // 附件超上限被截断时给用户的可见提示（此前 .slice(0, 12) 静默丢弃）。
  const [attachmentNotice, setAttachmentNotice] = useState("");
  const promptRef = useRef(prompt);
  const attachmentsRef = useRef(attachments);
  const viewRef = useRef(view);
  const promptInputRef = useRef<HTMLTextAreaElement>(null);
  // 终端视图一旦显示过就常驻树上（隐藏而非卸载），避免来回切 tab 反复 dispose/new Terminal。
  const terminalEverShownRef = useRef(view === "terminal");
  // 活跃托管 PTY 需要一个隐藏的 xterm 来执行 ANSI 光标/清行序列并得到真实屏幕；这不改变
  // 当前 tab，只把 xterm 从“可见终端 UI”降为后台屏幕状态机。
  const [terminalMonitorNeeded, setTerminalMonitorNeeded] = useState(view === "terminal");
  // 已挂载的 ManagedTerminal 暴露的重启复位钩子：对话页重启 PTY（sendText/changeMode）后
  // 调它把输出偏移归零，否则新进程的输出全被旧偏移判成重复而丢弃。
  const terminalRearmRef = useRef<(() => void) | null>(null);
  // 已挂载的 ManagedTerminal 暴露的当前网格读取口：恢复/接管的 PTY 初始尺寸用它
  // （硬编码 100×30 会让 CLI 先按占位宽度排版，fit 落地后再 resize 整屏重排一遍）。
  const terminalGridRef = useRef<(() => { cols: number; rows: number } | null) | null>(null);
  // 终端起不来的三种报错（启动后退出 / 拉不起 / 等不到就绪）以异常抛出，落到发送错误条。
  // 原因都在终端画面上（退出前的输出、卡住的启动交互），错误条得给看画面的出口（手机上
  // 就地展开画面与按键），此前文案写「请在终端页查看」，手机上没有终端页（走查 C-4 同类）。
  // 记下产出过的文案，catch 里据此认出它们，挂上 terminal 出口。
  const startupFailureTextsRef = useRef(new Set<string>());
  const rememberStartupFailure = (text: string) => { startupFailureTextsRef.current.add(text); return text; };
  const terminalReadyMessages: TerminalReadyMessages = {
    exited: (code, tail) => rememberStartupFailure(t.chat.terminalStartExited(code, tail)),
    failed: rememberStartupFailure(t.chat.terminalStartFailed),
    timeout: rememberStartupFailure(t.chat.terminalReadyTimeout),
  };
  /// 把异常写进错误条；终端启动类的报错带上看终端画面的出口。
  const failWithError = (error: unknown) => {
    // 终端输入框没收拾好：说清原因，给能在对话页完成的出路（重试 / 仍然发送、看终端画面）。
    if (error instanceof ComposerBlocked) {
      logChatEvent(sessionId, composerBlockEvent(error.block));
      setSendError(composerBlockNotice(error.block, t).message, composerBlockExit(error.block, t, (next) => { nativeDraft.setNext(next); void retryRef.current?.(); }));
      return;
    }
    const message = formatBackendError(error, t.locale);
    const raw = error instanceof Error ? error.message : String(error ?? "");
    setSendError(message, startupFailureTextsRef.current.has(raw) ? { terminal: true } : null);
  };
  // 这次终端菜单是我们为「选模型」发起的吗——识别到选项时据此学习真实清单（见 modelLabels）。
  const modelPickerOpenPendingRef = useRef(false);
  const terminalMenuOpenRef = useRef(false);
  const terminalMenuSeenRef = useRef(false);
  const [terminalMenuOpen, setTerminalMenuOpen] = useState(false);
  // 静默探测：CLI 菜单只用来「问清单」，识别到就立刻 Esc 收掉，全程不上屏——用户看到的
  // 始终是 GUI 下拉，不是终端里闪一下的 TUI 菜单加一条「正在识别」的等待条。
  const silentProbeRef = useRef(false);
  const modelProbeConfirmedRef = useRef(false);
  const learnModelLabelsRef = useRef<(options: TerminalAttentionOption[]) => void>(() => {});
  /// 从配置目录里点选的模型（菜单型 CLI）：发 /model 后在它弹出的菜单里替用户选中这一项。
  // 会话级状态的归零登记处（见 chat/sessionScope）：下面用 useSession* 声明的，换会话时自动归零。
  const sessionScope = useSessionScope();
  const pendingModelPickRef = useSessionRef<{ id: string; label: string; at: number; searched?: boolean } | null>(sessionScope, null);
  // 静默选模型进行中：CLI 菜单只是执行通道，不出卡片、不出「正在识别」条，忙态只体现在模型钮转圈。
  const [modelPicking, setModelPicking] = useSessionState(sessionScope, false);
  const modelPickTimer = useSessionTimer(sessionScope);
  /// 菜单识别到时尝试自动选中；返回 true = 已替用户选了（不再上屏那张卡）。每次渲染刷新。
  const autoPickModelRef = useRef<(options: TerminalAttentionOption[]) => boolean>(() => false);
  const finishSilentProbeRef = useRef<() => void>(() => {});
  /// 刚在屏幕审批卡上点了持久放行：CLI 若再弹二次确认页，由 revealTerminalAttention 替用户确认。
  const followUpRef = useRef<PendingFollowUp | null>(null);
  /// 清掉「审批已在别处了结」的说明（只清这几句，别的错误不动）。每次渲染刷新，见下方定义处。
  const clearEndedNoticeRef = useRef<() => void>(() => {});
  /// 会话的进程换了代：清掉上一个进程留下的东西。桌面由 pty-restarted 事件触发，手机页由轮询里的进程代次触发。
  const processRestartedRef = useRef<() => void>(() => {});
  const revealTerminalAttention = useCallback((attention: TerminalAttention | null) => {
    // 屏幕不再匹配（提示已在终端里被处理掉）或换了一张新卡时，收起条一并作废。
    setDismissedAttention(null);
    if (!attention) {
      if (terminalMenuSeenRef.current) {
        terminalMenuOpenRef.current = false;
        terminalMenuSeenRef.current = false;
        setTerminalMenuOpen(false);
      }
      setTerminalAttention(null);
      return;
    }
    if (terminalMenuOpenRef.current) terminalMenuSeenRef.current = true;
    terminalEverShownRef.current = true;
    // CLI 弹出的模型菜单被识别成选项了：把清单学下来，之后直接渲染 GUI 下拉。
    if (modelPickerOpenPendingRef.current && attention.options && attention.options.length > 0) {
      modelPickerOpenPendingRef.current = false;
      learnModelLabelsRef.current(attention.options);
      if (silentProbeRef.current && attention.kind === "menu") {
        modelProbeConfirmedRef.current = true;
        finishSilentProbeRef.current();
        return;
      }
    }
    if (attention.kind === "menu" && autoPickModelRef.current(attention.options ?? [])) return;
    // 刚在卡片上点了持久放行、CLI 弹出二次确认页：替用户按下确认，不再出第二张卡（见 terminalFollowUp）。
    // 写不进去就照常出卡，让用户自己选。
    const followUp = followUpInput(followUpRef.current, attention, activeSessionRef.current, Date.now());
    if (followUp) {
      followUpRef.current = null;
      void writeManagedTerminal(activeSessionRef.current, followUp).catch(() => setTerminalAttention(attention));
      return;
    }
    // 新的卡片来了：上一张审批卡「已在别处处理或已过期」的说明不再成立，清掉（它解释的是上一张卡去哪了）。
    clearEndedNoticeRef.current();
    // 切模型、切思考档的命令刚发出：CLI 的二次确认框先不上屏，等切换流程决定代按还是交给用户（见 chat/switchConfirm）。
    if (holdSwitchDialog(activeSessionRef.current, attention, (held) => setTerminalAttention(held))) return;
    setTerminalAttention((current) => current?.id === attention.id
      && current.text === attention.text
      && JSON.stringify(current.options) === JSON.stringify(attention.options)
      ? current : attention);
  }, []);
  // 惰性初始化:从 localStorage 灌入历史草稿(useRef 的参数每次渲染都会求值,不能直接放)。
  const [initialDrafts] = useState(loadStoredDrafts);
  const draftsRef = useRef(initialDrafts);
  // 挂载恢复当前会话草稿(resetTo 只覆盖切换路径,首开窗口这条要单独走)。
  useEffect(() => {
    const draft = draftsRef.current.get(sessionId);
    if (draft && (draft.prompt || draft.attachments.length > 0)) {
      setPrompt(draft.prompt);
      setAttachments(draft.attachments);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- 仅首帧恢复一次
  }, []);
  // 草稿落盘:400ms 防抖合并连续击键;空草稿删条目(发送成功清空输入框即自动清理)。
  // 每会话一个 key,只写/删自己这条——多窗并存互不覆盖,无读-改-写竞态。
  useEffect(() => {
    if (sessionId <= 0) return;
    const timer = window.setTimeout(() => saveStoredDraft(sessionId, prompt, attachments), 400);
    return () => window.clearTimeout(timer);
  }, [sessionId, prompt, attachments]);
  // submitToTerminal 回车前复核用的实时镜像:闭包里读 state 会拿到过期值。
  const terminalAttentionRef = useRef<TerminalAttention | null>(null);
  promptRef.current = prompt;
  attachmentsRef.current = attachments;
  viewRef.current = view;
  terminalAttentionRef.current = terminalAttention;
  if (view === "terminal") terminalEverShownRef.current = true;
  const terminalMounted = terminalEverShownRef.current || terminalMonitorNeeded;
  const activeSessionRef = useRef(sessionId);
  // 会话 A→B→A 也必须作废 A 的旧操作；只比 id 会让旧发送清掉返回 A 后的新草稿。
  const sessionEpochRef = useRef(0);
  const operationEpoch = sessionEpochRef.current;
  const sendLockRef = useRef<symbol | null>(null);
  const interruptLockRef = useRef<symbol | null>(null);
  const partialImageDraftsRef = useRef(new Set<number>());
  const [imageDraftBlocked, setImageDraftBlocked] = useState(false);
  const interactionBlockedRef = useRef(false);
  // 先上屏再发送（用户要求，对照微信）：正文消息不再占住输入框的 sending，而是按会话串成
  // 一条链依次写进终端——连发几条按顺序落，不会互相插键；切走会话也不中断。
  const sendQueueRef = useRef(createSendQueue());
  // 切走那一刻各会话的「终端在等交互」判定：在途发送回车前复核要用发起会话的状态，
  // 切走后 interactionBlockedRef 已换成新会话的，不能拿来替旧会话把关。
  const leftBlockedRef = useRef(new Map<number, boolean>());

  // 组件是否还挂着。用于挡住**在途异步链的晚到副作用**：窗口关掉后，PTY 写入这类带
  // 外部后果的动作绝不能再发出去（setState 晚到只是无害的 no-op，写终端不是）。
  const mountedRef = useRef(true);
  // 挂载时置回 true:StrictMode(dev)会挂-卸-挂各跑一遍 effect,只在卸载时置 false 的话
  // 第二次挂载后它永远是 false——ChatWindow 里粘贴落盘回来全被当成「已卸载」丢掉(dev 实测)。
  useEffect(() => {
    mountedRef.current = true;
    return () => { mountedRef.current = false; };
  }, []);
  // broker 审批/题面的接收通道（租约注册、push 监听、轮询兜底、领养、倒计时）抽在
  // useApprovalChannel.ts;本组件保留「回应」侧——queuedAnswers 的排队作答（点选的答案
  // 先记下,等屏幕识别确认表单在屏后才落键,绝不向未确认就绪的表单盲写）与 decideApproval。
  const {
    approval: liveApproval, setApproval, approvalCountdown, approvalTimedOut,
    structuredQuestion: liveStructuredQuestion, setStructuredQuestion, liveQuestionId,
    approvalAwaitingIds, setApprovalAwaitingIds,
    brokerOwnsReview, setBrokerOwnsReview,
    lastInteractiveQuestionRef, collapsedQuestionIdRef, answeringApprovalIdRef,
  } = useApprovalChannel({ sessionId, activeSessionRef, viewRef, setView, setSendError, onProcessRestart: () => processRestartedRef.current() });
  // 有日志的会话：卡出不出看日志里这条请求还等不等（journalAdmits），活请求只管作答通道。
  const approval = liveApproval && journalAdmits(journalList, liveApproval.requestId) ? liveApproval : null;
  const structuredQuestion = liveStructuredQuestion && journalAdmits(journalList, liveStructuredQuestion.requestId) ? liveStructuredQuestion : null;
  // 有卡片待处理时输入框怎么办：五家、两条通道同一条规则，见 chat/composerCardLock。
  // 发送是否被拦、控件是否停用、说明用哪一句，都从这一个结果取。
  const screenCard = terminalAttention ?? dismissedAttention;
  const cardLock = composerCardLock({
    terminalCard: screenCard ? { kind: screenCardLockKind(screenCard.kind), collapsed: !terminalAttention } : null,
    brokerApproval: !!approval,
    brokerQuestion: !!(structuredQuestion || dismissedQuestion),
    pendingReview: history?.pendingReview && history.pendingReview !== "gate" ? history.pendingReview : null,
    terminalMenuOpen: terminalMenuOpenRef.current,
    reportedBlocked: history?.screenBlockedKind ?? null,
  });
  interactionBlockedRef.current = cardLock.send;
  // 在途的发送流程要读最新的原因（闭包里的是发起那一刻的）。
  const cardLockRef = useRef(cardLock);
  cardLockRef.current = cardLock;
  // 发起会话已切走时本会话可能没有卡在拦：退回通用的那一句。
  const blockedMessage = () => cardLockHint(cardLockRef.current, t) || t.chat.cardLockPrompt;
  const isCurrentOperation = () => mountedRef.current && activeSessionRef.current === sessionId
    && sessionEpochRef.current === operationEpoch;
  /// 最近一次认领(临时 id → 真 id)。在途的粘贴落盘回来时,本会话若已被认领,结果仍归它。
  const claimedRef = useRef<{ from: number; to: number } | null>(null);
  // 排队中的点选答案，按问题 keyed（键=问题下标，值=label 列表）：单选至多一条（点即换）、
  // 多选可攒多条，屏幕识别确认该题在屏后才落键（多问题先认第几题，见落键 effect 注释）。
  const [queuedAnswers, setQueuedAnswers] = useState<ReadonlyMap<number, readonly string[]>>(new Map());
  // 作答卡（broker 挂起代答）上的逐题草稿。按 requestId 整体重置：新一轮提问不继承
  // 上一轮的选择。
  const [questionAnswers, setQuestionAnswers] = useState<ReadonlyMap<number, QuestionAnswerDraft>>(new Map());
  useEffect(() => {
    setQuestionAnswers(new Map());
  }, [structuredQuestion?.requestId]);
  // t 的实时镜像:mount-once 监听(拖放附件上限提示)里的闭包 state 是过期值。
  const tRef = useRef(t);
  tRef.current = t;
  const externalRunning = isExternallyHeld(history?.status);
  // 展示层状态口径:DB status 必须经存活校正才能显示「在跑」,存活事实只信后端 connected
  // ——它已把 pid 判活、事件宽限与托管 PTY 活性(pty registry,随每次轮询新鲜)合并成
  // 单一真相。不要再引入前端自计的 PTY 活性标志(曾有 managedPtyActive:探测循环移交
  // ManagedTerminal 后停更,PTY 退出后悬死 true,把 tone 钉死「运行中」——已整根拆除)。
  // history 未加载时按离线处理,避免首帧闪一下运行态。屏幕状态与侧栏同口径带上:DB 的
  // running 可能迟迟没有事件纠正,只看 DB 会把空闲会话当运行中、发送改按排队键——正文停在输入框
  // 里发不出去(前科:0.6.11 实机,已移除的 gemini 插件启动即落 running)。
  // 两个口径（见 historyTurnTone）：sessionWideTone 与侧栏、灵动岛同源，后台子任务还在跑也算
  // 「运行中」，管窗口标题记号与标记完成的确认；tone 只看主回合，管发送、排队、撤销、运行条——
  // 主回合停了、只剩后台子代理在跑时，终端输入框照常可用，对话页也要能直接发。
  const sessionWideTone = historyTone(history);
  const tone = historyTurnTone(history);
  const backgroundOnly = sessionWideTone === "running" && tone === "waiting";
  // 要在终端里答的交互。Lead 关卡（gate）不算：它有自己的卡片（DockWork 的 LeadGateCard），
  // 不能再冒出一张「Agent 请求权限 / 去终端批准」的降级卡和发送软拦（做空审查 M2）。
  const terminalReview = history?.pendingReview && history.pendingReview !== "gate" ? history.pendingReview : null;
  const toneRef = useRef(tone);
  toneRef.current = tone;
  // 运行条：压缩中的哨兵顶替首行动词；真实命令才进次行（空值/哨兵不占次行）。
  const compactingNow = history?.currentActivity === COMPACTING_ACTIVITY;
  // 次行优先取 transcript 里还没回执的那条调用（正在跑的那一步）；记录给不出时退回 hook 值
  // ——hook 只在工具跑完时写，长命令跑着时它是上一条已完成的命令（见 liveToolActivity）。
  const liveTool = useMemo(() => liveToolActivity(items, t), [items, t]);
  const runningActivity = compactingNow ? null
    : liveTool ?? (history?.currentActivity ? runningActivityView(history.currentActivity, t.chat.compacting, t.chat.running) : null);
  const cliStatusStore = useCliStatusStore();
  // 换会话清掉上一个会话的状态行，别让它在新会话的运行条上活 3 秒。
  useEffect(() => { cliStatusStore.set(null); cliStatusStore.setRetry(null); }, [sessionId, cliStatusStore]);
  // 状态行正则由插件声明（ChatUi.status_line_pattern）；没声明的 agent 不解析，运行条走本地计时。
  const statusLinePatternRef = useRef<string | null>(null);
  const retryLinePatternRef = useRef<string | null>(null);
  // 终端最近一帧（屏幕识别吃的同一份文本），供提问卡迟迟认不出表单时写诊断。
  const lastScreenRef = useRef("");
  const handleScreen = useCallback((text: string) => {
    lastScreenRef.current = text;
    const pattern = statusLinePatternRef.current;
    if (pattern) {
      const status = parseCliStatus(text, pattern);
      if (status) cliStatusStore.set(status);
    }
    const retryPattern = retryLinePatternRef.current;
    if (retryPattern) {
      const retry = parseCliRetry(text, retryPattern);
      if (retry) cliStatusStore.setRetry(retry);
    }
  }, [cliStatusStore]);
  // 后台会话的 transcript 可能**永远是空的**:claude 以 fork/resume 起的后台 worker 存在
  // 不落盘的老毛病(实测 2.1.220:新会话文件里只有 ai-title / agent-name 两行元数据,正文
  // 既不在自己名下、也不在 fork 源里,只活在进程内存)。对这类会话,对话页给不出任何东西,
  // 而终端旁路拿得到完整画面——那就直接落在终端页,别让用户对着一句「还没有对话记录」发呆。
  // 只在首次加载判一次:此后用户自己切到哪就是哪。
  const autoTerminalRef = useRef(false);
  useEffect(() => {
    if (autoTerminalRef.current || !history) return;
    autoTerminalRef.current = true;
    // 只在**确认没有任何内容**时才切：items 空只说明这一帧没读到，而 hook 落库的最近往来
    // 是独立证据——两者都空才是真的没东西可显示。曾经只看 items，把一个有对话的后台会话
    // 也甩去了终端页，用户以为对话丢了。
    const hasAnything =
      history.items.length > 0 || !!history.lastUserText || !!history.lastAiText;
    if (history.background && !hasAnything) setView("terminal");
  // eslint-disable-next-line react-hooks/exhaustive-deps -- setView 是本组件 useCallback([]) 包出来的，引用稳定
  }, [history]);
  // 后台会话(Agent 自己托管的,见 LiveSession.background):画面不在托管 PTY 表里,要先接上
  // 那条旁路 socket,终端页才有东西可看。background 每次翻真都接(后端 attach 幂等,活着
  // 就直接返回)——不能用一次性门闩:resume 接管会 detach 摘掉旁路,若会话之后又回到后台
  // 形态,门闩会让画面永久断供。接失败(worker 已退出/花名册没它了)就让终端页维持空画面
  // ——它本来就不是我们能拉起的进程,没有可重试的动作。
  useEffect(() => {
    if (!history?.background) return;
    attachBackgroundSession(sessionId).catch(() => {});
  }, [history?.background, sessionId]);
  // 窗口标题随会话与状态更新:任务栏/Alt-Tab 上也能看出 agent 在跑还是在等。
  // 后端 apply_language 已不再写 chat 窗标题(双写互相覆盖);窗口无装饰,标题只出现在
  // 任务栏,宜短。▶=在跑,●=等待/待处理,离线不加记号。
  useEffect(() => {
    const name = history?.title || t.chat.title;
    const marker = sessionWideTone === "running" ? "▶ " : tone === "pending" || tone === "waiting" ? "● " : "";
    // 非 Tauri 环境(测试/浏览器)下 getCurrentWindow 会抛错,吞掉即可(同 Sticker 的置顶写法)。
    try { void getCurrentWindow().setTitle(`${marker}${name} · Meowo`).catch(() => {}); } catch { /* noop */ }
  }, [tone, sessionWideTone, history?.title, t]);
  // 「结束会话」:结束正在跑的 Agent 此前只有终端页操作条里的入口,不开终端页的 GUI 用户
  // 无从结束,会话就一直在后台占着进程。可见性由后端 endable 门控——本 GUI 托管的 PTY,
  // 或进程仍活着的孤儿会话(broker 已收掉 PTY 记录,后端按 pid 杀树兜底);外部终端里跑的
  // 会话不亮(要先走接管)。确认+停止走与终端页共用的
  // confirmStopSession(api.ts),两个入口的协议与文案不再各自为政。
  const [endingSession, setEndingSession] = useState(false);
  const endSession = async () => {
    try {
      // 成功后不用做别的:kill → waiter 收尾 → 下一轮历史轮询里 connected/pty_managed
      // 双双翻 false,徽标退「未连接」、本按钮随之卸载。失败必须可见,否则用户以为已停。
      await confirmStopSession(
        sessionId,
        { title: t.chat.endSession, message: t.chat.endSessionConfirm },
        () => setEndingSession(true),
      );
    } catch (e) {
      setSendError(formatBackendError(e, t.locale));
    } finally {
      setEndingSession(false);
    }
  };
  // 「归档」:此前只有贴纸看板的卡片菜单能归档。用户读完一个会话往往就停在对话窗里,
  // 要收纳它却得先切回看板、在一堆卡片里找回同一条——把入口补在这里,读完即可收。
  // 语义与看板逐字一致(同一条 set_archived,同一个 archived 列):只改看板可见性,
  // 不动进程、不影响本窗继续对话,故不做二次确认(误点再点一次即还原)。
  const [archiving, setArchiving] = useState(false);
  // 侧栏当前显示顺序的镜像（ChatSidebar 写入）：归档当前会话后跳「用户看到的下一条」,
  // 与侧栏入口的归档同一取序（useSessionActions 的 pickNextAfterArchive）。侧栏收起时
  // 镜像为空,退回后端现查（toggleArchived 的 fallbackNext）。
  const sidebarOrderRef = useRef<number[]>([]);
  // 同一份镜像里「待处理或出错」的会话（侧栏按 sessionTone 判定写入），Alt+Shift+↓ 跳转用。
  const sidebarAttentionRef = useRef<Set<number>>(new Set());
  // 归档动作与撤销条统一走 useSessionActions（C-13）：与侧栏入口同一条 set_archived、
  // 同一个「下一条」取序。对话窗不挂撤销条（用户实拍「不要显示这个」），完成的会话从
  // 侧栏「已完成」找回。
  const { archive: archiveSessions } = useSessionActions({
    onNavigate: (id) => resetTo(id),
    onError: (message) => setSendError(message),
  });
  // 标题菜单的置顶/重命名（Kimi 式）。置顶走 useStarred（看板/侧栏同款：
  // 同一份写入口 + 同窗口自定义事件/跨窗口 storage 双通道同步）。
  const [renaming, setRenaming] = useState(false);
  const { starred: starredSet, toggleStar: toggleStarById } = useStarred();
  const toggleStar = () => {
    const id = history?.ccSessionId;
    if (id) toggleStarById(id);
  };
  const renameSession = async (title: string) => {
    if (!history) return;
    // 与侧栏/看板同一条命令、同一套参数（cc_session_id 为键）。成功后标题由历史
    // 轮询自然刷新，rename_session 也会广播 board-changed 让侧栏跟上。
    await renameSessionCmd(history.cwd, history.ccSessionId, title, history.provider);
  };
  const toggleArchived = async () => {
    if (!history || archiving) return;
    const next = !history.archived;
    // 标记完成会顺带结束会话（后端 set_archived，用户要求两步合一）。Agent 正在干活时
    // 先确认：这颗钮就挨着「结束会话」，那边点了要确认，这边误触却直接停掉一个跑到一半的任务。
    // 停在提示符上的会话（等你/空闲）不拦，勾掉就是勾掉。口径与侧栏、会话管理页共用（S-1，
    // 2026-11-12）：卡在审批上的（pending）回合也没走完，同样先问。
    if (next && markDoneEndsWork(historyTone(history)) && !(await confirmMarkDone([{ working: true }], t))) return;
    setArchiving(true);
    // 乐观翻转:IPC 往返 + 下一轮轮询才回真值,期间按钮维持旧文案会让人以为没点上。
    // 失败回滚并报错——静默失败等于骗用户「已归档」。
    setHistory((current) => (current ? { ...current, archived: next } : current));
    if (next) {
      // 归档 = 收纳:侧栏里它当场消失,右边却还停在它的对话上,等于「收起来了却还摊在桌上」。
      // 顺手跳到「下一条」(取序与侧栏入口一致,见 useSessionActions);取不到(它是唯一一条,
      // 或查询失败)就留在原地——空窗比自作主张关窗好,用户仍可继续读这段对话。
      await archiveSessions({
        ids: [sessionId],
        visibleOrder: sidebarOrderRef.current,
        activeId: sessionId,
        fallbackNext: async () => {
          const page = await getLiveSessionsPage("all", null, null, 5).catch(() => null);
          const fallback = page?.items.find((item) => item.session.id !== sessionId);
          return fallback ? fallback.session.id : null;
        },
        // 回滚仅限还停在这条会话上:跳转是乐观的,失败时人若已切走,翻的会是新会话的 history。
        onFailure: () => {
          if (activeSessionRef.current === sessionId) {
            setHistory((current) => (current ? { ...current, archived: false } : current));
          }
        },
        errorMessage: (reason) => formatBackendError(reason, t.locale),
      });
      setArchiving(false);
      return;
    }
    try {
      await setArchivedCmd(sessionId, false);
    } catch (e) {
      setHistory((current) => (current ? { ...current, archived: true } : current));
      setSendError(formatBackendError(e, t.locale));
    } finally {
      setArchiving(false);
    }
  };
  // broker 挂起请求的结算（审批与结构化提问共用一把锁、失败原因按 requestId 绑定），
  // 见 chat/BrokerApprovalCard.useBrokerResolver。
  const broker = useBrokerResolver(sessionId);
  const resolvingApproval = broker.resolving;
  // 侧栏版式（停靠收起/宽度、窄窗抽屉、分栏柄）：规则见 chat/useSidebarLayout。
  const {
    sidebarCollapsed, sidebarWidth, narrow, overlaySidebar, setOverlaySidebar,
    drawerMounted, sidebarVisible, toggleDocked, startSidebarResize, nudgeSidebarWidth, sidebarMinWidth,
    resetSidebarWidth, uiScale,
  } = useSidebarLayout();
  const chatBodyRef = useRef<HTMLDivElement>(null);
  const chatBodyWidth = useElementWidth(chatBodyRef);
  const toggleSidebar = () => {
    if (narrow) {
      if (remoteUi()) {
        restoredSessionId = 0;
        try { localStorage.removeItem(REMOTE_LAST_SESSION_KEY); } catch { /* 隐私模式退化为每次手选 */ }
        resetTo(0);
        return;
      }
    }
    toggleDocked();
  };
  // 窗口级快捷键（均带 Ctrl/Cmd，不与输入冲突）：B=收展侧栏，1/2=对话/终端视图，
  // N=新建会话，F=在当前内容里找字（监听就在下方）；Esc 语义各归其主（审批/菜单/弹层）。
  // 此前整个对话窗除 Esc 外零快捷键，收侧栏、切视图、新建全要鼠标。
  const toggleSidebarRef = useRef(toggleSidebar);
  toggleSidebarRef.current = toggleSidebar;
  // 命令面板的「搜索会话」聚焦侧栏搜索框：收起着时先展开（窄窗开抽屉）再聚焦。
  // Ctrl+F 不再走这里（二期 #8），搜会话的快捷键是 Ctrl+K。
  const sidebarSearchRef = useRef<HTMLInputElement | null>(null);
  const sidebarVisibleRef = useRef(sidebarVisible);
  sidebarVisibleRef.current = sidebarVisible;
  // 命令面板的「聚焦搜索」：桌面窄窗开抽屉，远程窄屏回列表页；视图切换后要过一拍渲染，
  // 搜索框才挂得上。
  const focusSidebarSearch = () => {
    if (!sidebarVisibleRef.current) toggleSidebarRef.current();
    requestAnimationFrame(() => {
      sidebarSearchRef.current?.focus();
      sidebarSearchRef.current?.select();
    });
  };
  // 应用内设置页状态与回调镜像（供下方早于 useMainPages 注册的窗口快捷键监听读取最新值）。
  const settingsOpenRef = useRef(false);
  const openSettingsRef = useRef<(section?: string | null) => void>(() => {});
  const closeSettingsRef = useRef<() => void>(() => {});
  const settingsTeamDirtyRef = useRef(false);
  const settingsTeamHoldRef = useRef<(() => void) | null>(null);
  // 切入设置页前快照对话滚动区与侧栏列表滚动位置，返回主界面时精确还原（display:none 会清空 scrollTop）。
  const savedChatScrollTopRef = useRef<number | null>(null);
  const savedSidebarScrollTopRef = useRef<number | null>(null);
  // Ctrl/Cmd+F 在当前内容里找字：对话视图开对话内搜索，终端视图开终端搜索（与浏览器、
  // VS Code、Slack 一致，二期 #8 推翻 C-17 的「F 找会话、Shift+F 找字」分工）。Ctrl+Shift+F
  // 保留为别名。此前两个监听各管一半，Ctrl+F 那个没排除 Shift，按 Ctrl+Shift+F 会连带
  // 展开侧栏、把焦点抢去会话搜索框。焦点已在 xterm 里时让位给它自己的键处理（同一动作）。
  const terminalFindRef = useRef<(() => void) | null>(null);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (settingsOpenRef.current) return;
      if (!(e.ctrlKey || e.metaKey) || e.altKey || e.code !== "KeyF") return;
      if (document.activeElement?.closest(".managed-terminal")) return;
      e.preventDefault();
      if (viewRef.current === "terminal") terminalFindRef.current?.();
      else setSearchOpen(true);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  // 侧栏回调的稳定引用:ChatSidebar 已 memo,内联箭头函数每次击键都换新引用会让 memo
  // 失效——composer 每个字符都重建整张会话列表(上百条 item)就是这么来的。
  const collapseSidebar = useCallback(() => toggleSidebarRef.current(), []);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 来自 useSidebarLayout 的 useState setter，引用稳定
  const closeOverlaySidebar = useCallback(() => setOverlaySidebar(false), []);
  // 远程记住最后看的会话:刷新/重开页面直接回到它(桌面开窗恒带 query,不用这条)。
  useEffect(() => {
    if (remoteUi() && sessionId > 0) {
      try {
        localStorage.setItem(REMOTE_LAST_SESSION_KEY, String(sessionId));
      } catch {
        /* 隐私模式禁写:退化为每次都要手选 */
      }
    }
  }, [sessionId]);
  // Ctrl/Cmd+K 命令面板（QuickSwitcher：搜会话 + 搜并执行窗口命令，U1-14 专项）。
  const [switcherOpen, setSwitcherOpen] = useState(false);
  // ? 打开快捷键速查表（输入框内的 ? 是正文，不拦）。
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // Ctrl+, / Cmd+, 开合应用内设置页（远程手机端无桌面设置页不拦截）。
      if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.code === "Comma" && !remoteUi()) {
        e.preventDefault();
        if (settingsOpenRef.current) {
          if (settingsTeamDirtyRef.current) settingsTeamHoldRef.current?.();
          else closeSettingsRef.current();
        } else {
          openSettingsRef.current();
        }
        return;
      }
      if (settingsOpenRef.current) return;
      if (e.key === "?" && !e.ctrlKey && !e.metaKey && !e.altKey) {
        const el = document.activeElement;
        if (el instanceof HTMLElement && (el.tagName === "TEXTAREA" || el.tagName === "INPUT" || el.isContentEditable)) return;
        e.preventDefault();
        setShortcutsOpen(true);
        return;
      }
      if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey) return;
      if (e.code === "KeyK") {
        e.preventDefault();
        // 同键开合（VS Code/Slack 惯例）：已开着时再按一次是「收起」，不是无操作。
        setSwitcherOpen((open) => !open);
      } else if (e.code === "KeyB") {
        // 焦点在托管终端里的 Ctrl+B 归 claude（转后台），xterm 已经发了 \x02（Ctrl+B 的控制字节），这里不再收侧栏。
        if (!isSidebarToggleKey(e, document.activeElement)) return;
        e.preventDefault();
        toggleSidebarRef.current();
      } else if (e.code === "Digit1") {
        e.preventDefault();
        rememberViewPref("chat");
        setView("chat");
      } else if (e.code === "Digit2") {
        e.preventDefault();
        rememberViewPref("terminal");
        setView("terminal");
      } else if (e.code === "KeyN") {
        e.preventDefault();
        void openNewSessionWindow().catch(() => {});
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- setView 是本组件 useCallback([]) 包出来的，引用稳定
  }, []);
  const [modelPickerOpen, setModelPickerOpen] = useState(false);
  // 模型市场（完整清单：搜索、收藏、切换引擎）。模型按钮先开就地菜单，「更多模型…」才进这里。
  const [modelMarketOpen, setModelMarketOpen] = useState(false);
  /// 刚发出一条会弹菜单的命令：在这个时间点之前让屏幕识别去认光标菜单。
  /// 不常开是刻意的——菜单形态（导航提示 + ❯）虽然特征明确，但常开等于把 agent 平时
  /// 画的任何选择列表都变成弹卡片，噪声大于价值。
  const [menuWatchUntil, setMenuWatchUntil] = useState(0);
  const [modeMenu, setModeMenu] = useState<string | null>(null);
  // 模型/模式菜单建在 menu.tsx 的 useMenuPopup 上（click-away、Esc+焦点归还、方向键导航）；
  // 定位交给 CSS（.chat-model-menu 绝对定位上弹），互斥写在受控 setOpen 里：开一个即关另一个。
  const modelPickerOpenUi = useMenuPopup({
    cssPositioned: true,
    open: modelPickerOpen,
    setOpen: (v) => { setModelPickerOpen(v); if (v) setModeMenu(null); },
  });
  const modeMenuUi = useMenuPopup({
    cssPositioned: true,
    open: modeMenu !== null,
    setOpen: (v) => { if (!v) setModeMenu(null); },
  });
  // Ctrl+K「切换模型 / 切换权限模式」直接点底栏这两颗按钮（UI 优化 #53）：开菜单的逻辑写在按钮的
  // onClick 里（探测、互斥、恢复态改选），命令面板复用它，不另抄一份。
  const modelButtonRef = useRef<HTMLButtonElement | null>(null);
  const permissionButtonRef = useRef<HTMLButtonElement | null>(null);
  // 标题栏查到的 PR（ChatTitleBar 回报），命令面板的「打开 PR」用它。
  const [titlePullRequest, setTitlePullRequest] = useState<PullRequestDto | null>(null);
  // 会话里 agent 最近用 gh 建过、动过的 PR：标题栏先看它，不看目录分支（见 chat/sessionPrs）。
  const sessionPrUrls = useMemo(() => sessionPullRequestUrls(items), [items]);
  const sessionPrUrl = sessionPrUrls[sessionPrUrls.length - 1] ?? null;
  // 对话页能力由安装实况组装（基础命令 ∪ 用户/项目命令 ∪ 当前会话 runtime skill 清单），
  // 按 provider+cwd 查询——换会话、换项目都重取，装了新命令下次打开就见。
  // 未知 provider / 查询未回时为空：不补全、不给菜单，宁缺毋滥。
  // 回合在跑时发出的话去哪：回合中接不住话的对话会话（ACP 各家，适配器能力 mid_turn_input=false）进宿主
  // 队列、回合结束后发；Claude、Codex 的对话照旧直接发，CLI 自己并进当前回合。
  const sendMode = chatQueues ? "queue" as const : runningSendMode(chatUi);
  // 建议回复：Claude 回合结束后在终端输入框里画的「预测的下一句」，读出来放到输入框上方（只填不发）。
  // 只在主回合停下、终端由 Meowo 托管、没有待答的终端交互时读。
  // 终端一有输出就让建议回复去读一次（见下方 pty-output 监听），不用干等定时读。
  const ptyOutputListenersRef = useRef(new Set<() => void>());
  const subscribePtyOutput = useCallback((onOutput: () => void) => {
    const listeners = ptyOutputListenersRef.current;
    listeners.add(onOutput);
    return () => void listeners.delete(onOutput);
  }, []);
  const [composerSuggestion, dismissSuggestion] = useComposerSuggestion(sessionId, chatUi?.composer, tone !== "running" && history?.ptyManaged === true && !terminalReview, undefined, subscribePtyOutput);
  // 所有往终端提交消息的路径（输入框、出错卡「继续」、方案卡、排队、侧问）都经这里：真写进终端那一刻，
  // 那句建议就过期了，别在回合跑起来之前又冒出来、Tab 又填回去。放在写终端处而不是发送入口：
  // 被拦下没发的不算（独立审查第 1 条与复验第 1、2 条）。
  const submitToTerminal: typeof writeToTerminal = (...args) => {
    dismissSuggestion();
    return writeToTerminal(...args);
  };
  // 往终端写东西之前收拾它的输入框（有草稿就收起或搬进对话页，见 chat/nativeDraft）。
  const nativeDraft = useNativeDraft({
    scope: sessionScope, sessionId, spec: chatUi?.composer, newline: chatUi?.newline_input, setPrompt,
    isCurrent: () => isCurrentOperation(),
    running: () => toneRef.current === "running",
    storeDraft: (sid, merge) => {
      const stored = draftsRef.current.get(sid);
      draftsRef.current.set(sid, { prompt: merge(stored?.prompt ?? ""), attachments: stored?.attachments ?? [] });
    },
  });
  // Kimi 2.6 首条消息前不建会话、不触发 SessionStart（屏幕原文 `No session yet — one will be created on your
  // first message.`，research-kimi-gemini §2.6），临时 id 永远等不到认领——这不是启动卡住。认出插件声明的原文就
  // 如实说「已就绪，发第一条消息后开始」，不再 8 秒后报「启动被卡住」。首条消息后由 hook 认领成真 id。
  const [awaitingFirstMessage, setAwaitingFirstMessage] = useState(false);
  const awaitingMarkerKey = (chatUi?.awaiting_first_message_markers ?? []).join("\0");
  useEffect(() => {
    setAwaitingFirstMessage(false);
    if (sessionId >= 0 || !awaitingMarkerKey) return;
    const markers = awaitingMarkerKey.split("\0");
    let stopped = false;
    let timer = 0;
    let tries = 0;
    const tick = async () => {
      const lines = await managedTerminalScreen(sessionId).catch(() => null);
      if (stopped) return;
      // 每次按屏幕如实说：发了第一条消息、这句没了就复位，认领仍失败时 startingSlow 的兜底出口
      // （去终端、手机按键）照常出现（做空 L1）。有限次读，不常驻轮询。
      setAwaitingFirstMessage(!!lines && screenShowsAny(lines, markers));
      if (++tries < 120) timer = window.setTimeout(() => void tick(), 1_000);
    };
    void tick();
    return () => { stopped = true; window.clearTimeout(timer); };
  }, [sessionId, awaitingMarkerKey]);
  // 运行条状态行解析读它（handleScreen 在上方声明，ref 在此处 chatUi 就位后同步）。
  statusLinePatternRef.current = chatUi?.status_line_pattern ?? null;
  retryLinePatternRef.current = chatUi?.retry_line_pattern ?? null;
  const [capabilityOffset, setCapabilityOffset] = useState(0);
  // 临时负 id 认领前没有 history,provider/cwd 取后端 pending 启动登记。claude 的目录信任页
  // 出现在 hook 认领之前(未信任目录不跑 hook),不提前拿到该家的识别规则,信任页永远认不出,
  // 对话页一直停在「会话正在启动…」(2026-10-21 dev 实拍)。
  const [pendingLaunch, setPendingLaunch] = useState<{ sessionId: number; provider: string; cwd: string | null } | null>(null);
  useEffect(() => {
    if (sessionId >= 0) return;
    let cancelled = false;
    managedTerminalPendingLaunch(sessionId).then((launch) => {
      if (!cancelled && launch) setPendingLaunch({ sessionId, provider: launch.provider, cwd: launch.cwd });
    }).catch(() => {});
    return () => { cancelled = true; };
  }, [sessionId]);
  const launchInfo = pendingLaunch?.sessionId === sessionId ? pendingLaunch : null;
  const provider = history?.provider ?? launchInfo?.provider;
  // 运行日志：发出的消息落进「发送失败」「未确认送达」各记一行（chat/chatDiag，验收 19）。
  useOutgoingDiag(sessionId, provider, outgoing);
  const cwd = history?.cwd ?? launchInfo?.cwd ?? null;
  // 目录已删时一切要读这个目录的东西（改动数胶囊、「更改」「文件」面板、用编辑器打开）都不挂：
  // 读一个不存在的目录只会拿到报错或空壳。标题、会话信息照常用 cwd 显示它原来在哪。
  const liveCwd = dirGone ? null : cwd;
  const folderOpeners = useFolderOpeners(liveCwd ?? "", setSendError).options;
  // 「文件」入口有 cwd 即可用；「改动」入口仅当后端确认 cwd 是 git 仓库时出现。
  // 两个入口共用同一停靠面板，activeTab 保证面板不卸载时也能直达对应页签。
  const [gitSummary, setGitSummary] = useState<GitDiffSummaryDto | null>(null);
  // 右侧面板：改动、文件、终端、浏览器同一排页签，按会话各存一份（照 Kimi Code，
  // 模型见 chat/panelTabs.ts，状态与动作见 chat/usePanel.ts）。
  // 会话已结束（库里 ended 且进程不在了）：面板不再补开它旧的终端和浏览器。
  const sessionEnded = history?.status === "ended" && !history?.connected;
  // 目录已删时不给面板目录、也不补开终端：不会在一个不存在的目录里起 shell（shell_terminal_open）。
  const panel = usePanel(sessionId, liveCwd, setSendError, sessionEnded, dirGone);
  const panelActions = panel.actions;
  const panelState = panel.state;
  // 会话信息栏（chat/SessionInfo）：面板收起时露出来。开关全局一份、默认开（同 Kimi）；
  // 窗口窄于 1100px 放不下停靠的一列，改成点按钮弹浮层。
  const [infoOn, setInfoOn] = useState(() => {
    try { return localStorage.getItem(SESSION_INFO_KEY) !== "0"; } catch { return true; }
  });
  const [infoFloating, setInfoFloating] = useState(false);
  const infoWide = useMediaQuery(SESSION_INFO_WIDE_QUERY);
  const toggleInfo = () => {
    if (!infoWide) { setInfoFloating((open) => !open); return; }
    setInfoOn((on) => {
      try { localStorage.setItem(SESSION_INFO_KEY, on ? "0" : "1"); } catch { /* 存不下就只在本次有效 */ }
      return !on;
    });
  };
  // 面板宽度：拖拽 / 键盘调宽与持久化见 chat/useDiffPanelWidth（全局一份，不分会话）。
  const diffResize = useDiffPanelWidth();
  // 对话里点本机地址（dev server）在面板浏览器里开（见 panelLinks）。
  useEffect(() => {
    if (remoteUi()) return;
    setPanelLinkHandler(panelActions.openUrl);
    return () => setPanelLinkHandler(null);
  }, [panelActions]);
  // 手机上点本机地址经电脑上的预览代理打开（phonePreview.ts），后端要凭会话认端口归属。
  useEffect(() => {
    if (!remoteUi()) return;
    setPreviewSession(sessionId);
    return () => setPreviewSession(null);
  }, [sessionId]);
  // 对话里点改过的文件 → 面板「更改」里它的 diff（panelReveal.ts）。手机远程页没有右侧面板，不提供，
  // 工具行和改动卡也就不出这个入口。
  const revealChange = useMemo(
    () => (remoteUi() || !cwd ? null : (path: string) => panelActions.revealDiff(absolutePath(path, cwd))),
    [panelActions, cwd],
  );
  // 面板快捷键（照 Kimi Code）：Ctrl+Shift+B 开合面板，Ctrl+Shift+G 改动，Ctrl+Shift+E 文件
  // （正在看就收起），Ctrl+T 新浏览器，Ctrl+` 面板终端，Ctrl+W 关当前页签，Ctrl+(Shift+)Tab 切换。
  // 焦点在终端里时这些键 xterm 自己吃掉（Ctrl+W 是删词、Ctrl+T 是换字），只有 Ctrl+` 被放行。
  const isRepoRef = useRef(false);
  const effectiveSummaryRef = useRef<GitDiffSummaryDto | null>(null);
  isRepoRef.current = !!effectiveSummaryRef.current?.isRepo;
  const panelStateRef = useRef(panelState);
  panelStateRef.current = panelState;
  useEffect(() => {
    if (remoteUi()) return;
    const onKey = (e: KeyboardEvent) => {
      if (settingsOpenRef.current) return;
      if (!(e.ctrlKey || e.metaKey) || e.altKey || imeComposing(e)) return;
      const visible = panelStateRef.current.visible;
      const hasActive = panelStateRef.current.active !== null;
      let handled = true;
      if (e.shiftKey && e.code === "KeyB") panelActions.toggle();
      else if (e.shiftKey && e.code === "KeyG") { if (isRepoRef.current) panelActions.openDiff(); }
      else if (e.shiftKey && e.code === "KeyE") panelActions.toggleFiles();
      else if (!e.shiftKey && e.code === "KeyT") panelActions.newBrowser();
      else if (!e.shiftKey && e.code === "Backquote") panelActions.toggleTerminal();
      else if (!e.shiftKey && e.code === "KeyW" && visible && hasActive) panelActions.close(panelStateRef.current.active as string);
      else if (e.code === "Tab" && visible) panelActions.cycle(e.shiftKey ? -1 : 1);
      else handled = false;
      if (handled) e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [panelActions]);
  const diffCwd = liveCwd;
  // 改动面板里写的行评论,按会话分开攒着:切去别的会话再回来还在,点「插入输入框」
  // 才拼成一段文字交给用户自己发(发之前还能再改几句)。
  const [reviewComments, setReviewComments] = useState<ReadonlyMap<number, readonly ReviewComment[]>>(new Map());
  const sessionReviewComments = reviewComments.get(sessionId) ?? NO_REVIEW_COMMENTS;
  const setSessionReviewComments = useCallback((update: (list: readonly ReviewComment[]) => readonly ReviewComment[]) => {
    setReviewComments((prev) => {
      const next = new Map(prev);
      const list = update(prev.get(sessionId) ?? NO_REVIEW_COMMENTS);
      if (list.length > 0) next.set(sessionId, list);
      else next.delete(sessionId);
      return next;
    });
  }, [sessionId]);
  // dir：评论所在仓库的根（多仓库「更改」里别的仓库 / worktree 的评论记在它自己下面，插入输入框时
  // formatReviewComments 才会拼成绝对路径；记成会话目录的话 agent 会去会话目录下找这个相对路径）。
  const addReviewComment = useCallback((comment: Omit<ReviewComment, "id" | "dir">, dir?: string) => {
    const at = dir ?? diffCwd;
    if (!at) return;
    const id = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
    setSessionReviewComments((list) => [...list, { ...comment, id, dir: at }]);
  }, [diffCwd, setSessionReviewComments]);
  const removeReviewComment = useCallback((id: string) => {
    setSessionReviewComments((list) => list.filter((comment) => comment.id !== id));
  }, [setSessionReviewComments]);
  // 「只看本会话改的」的依据。items 每轮轮询都换新引用,用拼接键稳住,别让 memo 的
  // GitDiffView 跟着每帧重渲染。只算已加载的这段时间线:很早以前改过、还没翻到的
  // 那部分历史不在里面。
  const touchedKey = useMemo(() => sessionTouchedPaths(items, cwd).join("\0"), [items, cwd]);
  const touchedPaths = useMemo(() => (touchedKey ? touchedKey.split("\0") : NO_TOUCHED_PATHS), [touchedKey]);
  // 浏览器起始页的建议地址：最近 200 条里出现过的本机地址。拼成字符串当键，
  // 每轮轮询 items 换新引用时不让面板跟着重渲染。
  const browserSuggestionKey = useMemo(() => {
    const texts: string[] = [];
    for (const item of items.slice(-200)) {
      if (item.type === "user_text" || item.type === "assistant_text" || item.type === "tool_result") texts.push(item.text);
    }
    return localUrlsIn(texts).join("\n");
  }, [items]);
  const browserSuggestions = useMemo(() => (browserSuggestionKey ? browserSuggestionKey.split("\n") : NO_URLS), [browserSuggestionKey]);
  // 「本轮」= 最后一条用户消息之后（对照 Kimi 的「本轮改动」）：跑着时是当前这轮，停下后是
  // 刚答完的那轮。回答「它刚才改了什么」，不必在整个会话的改动里自己挑。
  const turnTouchedKey = useMemo(() => {
    let start = items.length;
    while (start > 0 && items[start - 1].type !== "user_text") start -= 1;
    return sessionTouchedPaths(items.slice(start), cwd).join("\0");
  }, [items, cwd]);
  const turnTouchedPaths = useMemo(() => (turnTouchedKey ? turnTouchedKey.split("\0") : NO_TOUCHED_PATHS), [turnTouchedKey]);
  // 会话可访问的目录（审批卡的范围标签用）。memo 稳住引用，审批卡不必每帧重算。
  const diffDirs = useMemo(() => (cwd ? [cwd] : []), [cwd]);
  // 多仓库「更改」（用户要求 2026-11-09）：会话改过的文件可能在别的仓库 / 新开的 worktree 里，
  // 工作目录也可能是父目录。面板可见时拉一次、「更改」开着时随 5 秒轮询一起刷新；内容没变不换对象。
  const [repoChanges, setRepoChanges] = useState<RepoChangesDto[] | null>(null);
  const diffCwdRef = useRef(diffCwd);
  diffCwdRef.current = diffCwd;
  // 「更改」「文件」共用的选中仓库（SourceControl）。
  const [scmRoot, setScmRoot] = useState<string | null>(null);
  const scmRootRef = useRef(scmRoot);
  scmRootRef.current = scmRoot;
  // 认出过的仓库 / worktree 粘住：命令和编辑记录会随翻页滑出加载窗口，滑出去就又认不出来，
  // 列表里的 worktree 忽隐忽现。按会话记着，下次拉清单时当作「碰过的路径」一并交给后端。
  const usedRootsRef = useRef<Set<string>>(new Set());
  // 换会话不能露出上一个会话的仓库分组（同一个工作目录的两个会话改的仓库不同）。但一律清空会让「更改」页
  // 每次切会话都先空一下再画回来（2026-11-18 用户：「每次切换会话，更改页都会闪烁一次」）。按会话记住上一次
  // 的清单：切回来先显示它自己的旧结果，后台照常刷新、内容没变不重画；没来过的会话才从空开始。
  const changesKey = `${sessionId}\u0000${diffCwd ?? ""}`;
  const changesStateKeyRef = useRef(changesKey);
  const changesCacheRef = useRef(new Map<string, { repos: RepoChangesDto[] | null; scmRoot: string | null; usedRoots: Set<string> }>());
  useEffect(() => {
    // 只记「属于当前会话」的状态：换会话那一帧状态还是上一个会话的，不能记到新会话名下。
    if (changesStateKeyRef.current !== changesKey) return;
    const cache = changesCacheRef.current;
    cache.delete(changesKey);
    cache.set(changesKey, { repos: repoChanges, scmRoot, usedRoots: usedRootsRef.current });
    // 只留最近 20 个会话，长时间不关窗口也不涨内存。
    while (cache.size > 20) cache.delete(cache.keys().next().value as string);
  }, [changesKey, repoChanges, scmRoot]);
  useEffect(() => {
    const cached = changesCacheRef.current.get(changesKey);
    changesStateKeyRef.current = changesKey;
    setRepoChanges(cached?.repos ?? null);
    setScmRoot(cached?.scmRoot ?? null);
    usedRootsRef.current = cached ? new Set(cached.usedRoots) : new Set();
  }, [changesKey]);
  // 会话最近的命令文本（用户要求 2026-11-09）：agent 常 cd 进 worktree 用命令干活，编辑工具一次没碰过，
  // 只认编辑记录就看不到这个 worktree。后端按命令里出现的路径认（绝对 / 相对 / Git Bash 写法）。
  const commandsKey = useMemo(() => {
    const out: string[] = [];
    for (let i = items.length - 1; i >= 0 && out.length < 300; i--) {
      const item = items[i];
      if (item.type === "tool_use" && item.detail?.kind === "command" && item.detail.command) out.push(item.detail.command.slice(0, 4096));
    }
    return out.reverse().join("\u0001");
  }, [items]);
  // 上一轮还没回来就不发下一轮：仓库多时一轮可能超过 5 秒，不拦会越积越多（做空复现）。
  // 在途时又要拉（会话又改了文件、面板刚打开）：记一笔，这一轮回来后用最新参数补拉一次。只挡不记
  // 的话，被取消的那轮结果作废、新的又被挡掉，就再也不拉了（做空复现：入口因此又消失）。
  const repoChangesInflightRef = useRef(false);
  const repoChangesAgainRef = useRef(false);
  const loadRepoChangesRef = useRef<(cancelled: () => boolean) => void>(() => {});
  const loadRepoChanges = useCallback((cancelled: () => boolean) => {
    if (!diffCwd) return;
    if (repoChangesInflightRef.current) { repoChangesAgainRef.current = true; return; }
    repoChangesInflightRef.current = true;
    const forCwd = diffCwd;
    // 粘住的仓库排最前：后端最多查 MAX_ROOT_LOOKUPS 个不同目录，排在编辑过的文件后面会被截掉（做空）。
    const touched = [...usedRootsRef.current, ...(touchedKey ? touchedKey.split("\0") : [])];
    getGitChangesOverview(diffCwd, touched, commandsKey ? commandsKey.split("\u0001") : [], scmRootRef.current ?? "")
      .then((result) => {
        if (forCwd === diffCwdRef.current) for (const repo of result) if (!repo.isCwdRepo) usedRootsRef.current.add(repo.root);
        // 被取消的只要还是同一个会话目录就照收：只是参数旧了一点，下面会补拉新的。
        if ((!cancelled() || forCwd === diffCwdRef.current)) setRepoChanges((prev) => (JSON.stringify(prev) === JSON.stringify(result) ? prev : result));
      })
      .catch(() => {})
      .finally(() => {
        repoChangesInflightRef.current = false;
        if (repoChangesAgainRef.current) {
          repoChangesAgainRef.current = false;
          loadRepoChangesRef.current(() => forCwd !== diffCwdRef.current);
        }
      });
  }, [diffCwd, touchedKey, commandsKey]);
  loadRepoChangesRef.current = loadRepoChanges;
  // 换了选中的仓库：它多半还只有分支和文件清单（没选中的仓库后端不算行数和已提交段），立刻补拉完整的。
  useEffect(() => {
    if (scmRoot == null) return;
    loadRepoChangesRef.current(() => false);
  }, [scmRoot]);
  // git 写操作（暂存 / 提交 / 放弃）之后立刻重拉，不等 5 秒轮询。
  const refreshChanges = useCallback(() => {
    if (!diffCwd) return;
    getGitDiffSummary(diffCwd).then(setGitSummary).catch(() => {});
    loadRepoChangesRef.current(() => false);
  }, [diffCwd]);
  // 工作目录不是仓库（会话开在 workspace 这种父目录）时，面板没开也先拉一次：标题栏胶囊、Ctrl+Shift+G、
  // 面板「+」菜单这些入口都靠它才知道有没有改动可看（做空复现：此前全只认工作目录本身是不是仓库，
  // 这种会话根本打不开「更改」）。会话又改了文件（touched 变了）隔 2 秒再拉。
  const cwdNotRepo = !!gitSummary && !gitSummary.isRepo;
  useEffect(() => {
    if (!cwdNotRepo) return;
    let cancelled = false;
    const timer = window.setTimeout(() => loadRepoChanges(() => cancelled), 2000);
    loadRepoChanges(() => cancelled);
    return () => { cancelled = true; window.clearTimeout(timer); };
  }, [cwdNotRepo, loadRepoChanges]);
  // 各入口与标题栏用的摘要：工作目录是仓库就是它自己；不是的话取第一个仓库（规格终态 6）。
  // 不是仓库时取选中的那个（只有它带增删行数），没选过就是第一个。
  const pickedRepo = repoChanges && !gitSummary?.isRepo
    ? repoChanges.find((repo) => scmRoot != null && repo.root.replace(/\\/g, "/").toLowerCase() === scmRoot.replace(/\\/g, "/").toLowerCase()) ?? repoChanges[0]
    : undefined;
  const effectiveSummary = gitSummary?.isRepo ? gitSummary : (pickedRepo?.summary ?? gitSummary);
  effectiveSummaryRef.current = effectiveSummary;
  isRepoRef.current = !!effectiveSummary?.isRepo;
  // 摘要只跟工作目录有关：按目录记住上一次的，换会话时先显示该目录自己的旧摘要，不先露出上一个目录的。
  const summaryCacheRef = useRef(new Map<string, GitDiffSummaryDto>());
  useEffect(() => {
    if (gitSummary && diffCwdRef.current) summaryCacheRef.current.set(diffCwdRef.current, gitSummary);
  }, [gitSummary]);
  useEffect(() => {
    if (!diffCwd) { setGitSummary(null); return; }
    setGitSummary(summaryCacheRef.current.get(diffCwd) ?? null);
    let cancelled = false;
    getGitDiffSummary(diffCwd)
      .then((result) => { if (!cancelled) setGitSummary((prev) => (JSON.stringify(prev) === JSON.stringify(result) ? prev : result)); })
      .catch(() => { if (!cancelled) setGitSummary(null); });
    return () => { cancelled = true; };
  }, [diffCwd]);
  // 面板每次转为可见都重拉摘要:agent 随时在提交/改文件,进窗时拉的那份清单会过期
  // ——点开「更改」看到的是已提交文件的空 diff(实拍反馈)。git status 毫秒级,不设节流。
  useEffect(() => {
    if (!diffCwd || !panelState.visible) return;
    let cancelled = false;
    getGitDiffSummary(diffCwd)
      .then((result) => { if (!cancelled) setGitSummary(result); })
      .catch(() => {});
    loadRepoChanges(() => cancelled);
    return () => { cancelled = true; };
  }, [diffCwd, panelState.visible, loadRepoChanges]);
  // 「更改」页签开着时每 5 秒重拉一次摘要（照 Kimi Code 的改动面板：agent 一边改，列表一边动）。
  // 内容没变就不换对象，免得 ChangesView 每 5 秒作废一遍缓存。
  const diffTabShown = panelState.visible && panelState.tabs.some((tab) => tab.key === panelState.active && tab.type === "diff");
  useEffect(() => {
    if (!diffCwd || !diffTabShown) return;
    let cancelled = false;
    const timer = window.setInterval(() => {
      if (document.hidden) return;
      getGitDiffSummary(diffCwd)
        .then((result) => {
          if (!cancelled) setGitSummary((prev) => (JSON.stringify(prev) === JSON.stringify(result) ? prev : result));
        })
        .catch(() => {});
      loadRepoChanges(() => cancelled);
    }, 5000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [diffCwd, diffTabShown, loadRepoChanges]);
  // 恢复/接管时的权限改选："" = 沿用会话存的选择；选了具体档就随本次恢复下发，
  // 后端按选项维度合并写回，成为会话新的持久形态——覆盖「当年不是以跳过权限新建、
  // 恢复时想切过去」的场景（存量会话同样适用）。没声明权限类选项的 agent 不显示。
  const [resumePermission, setResumePermission] = useState("");
  // 换会话即归零：改选是对「这一条会话的下一次恢复」说的，带给别的会话就是暗改人家权限。
  useEffect(() => setResumePermission(""), [sessionId]);
  // 会话存的启动选项（新建/接管改选时后端落库）：有它就把「沿用原设置」亮成具体档位，
  // 一句黑盒不如直接告诉用户沿用的是什么（实拍反馈）。换会话重取。
  const [storedSelections, setStoredSelections] = useState<Record<string, string>>({});
  useEffect(() => {
    setStoredSelections({});
    // 快速 A→B 切换且 A 响应慢时,迟到的 A 结果会盖掉 B 的——存的权限档随后还会
    // 下发给 B 的 resume。同文件其它异步 effect 都有 cancelled 守卫,这条补齐。
    let cancelled = false;
    sessionLaunchSelections(sessionId).then((map) => {
      if (!cancelled) setStoredSelections(map);
    });
    return () => {
      cancelled = true;
    };
  }, [sessionId]);
  const [agentsForOptions, setAgentsForOptions] = useState<AgentDescriptor[] | null>(null);
  useEffect(() => {
    listAgents().then(setAgentsForOptions).catch(() => {});
  }, []);
  // 本会话的 agent 已不在本机（名单里没有它、或深度档标着没装）：恢复必然失败，给「去安装」。
  // 名单没到手时不下结论。
  const providerMissing = !!provider && Array.isArray(agentsForOptions)
    && !agentsForOptions.some((agent) => agent.id === provider && agent.installed);
  // 运行时才知道的档（OpenCode 自定义 agent）：对话框的模式菜单与新建页同一份（第三轮 C6）。
  // 只有声明了对话框切换栏的 agent 才去读（opencode agent list 要起进程）。
  const [dynamicModeChoices, setDynamicModeChoices] = useState<DynamicModeChoice[]>([]);
  const wantsDynamicModes = !!provider && !!agentsForOptions?.find((agent) => agent.id === provider)
    ?.launch_options?.some((option) => option.switch === "dialog");
  useEffect(() => {
    setDynamicModeChoices([]);
    // 目录已删：输入区整块换成门卡，没有模式菜单可用，也不拿已删的目录去问 agent。
    if (!provider || !wantsDynamicModes || dirGone) return;
    let cancelled = false;
    agentDynamicModeChoices(provider, cwd).then((value) => { if (!cancelled) setDynamicModeChoices(value ?? []); }).catch(() => {});
    return () => { cancelled = true; };
  }, [provider, cwd, wantsDynamicModes, dirGone]);
  const permissionOption = (provider
    ? agentsForOptions
        ?.find((agent) => agent.id === provider)
        ?.launch_options?.find((option) => option.id === "permission" || option.id === "approval")
    : null) ?? null;
  const resumeOptions = resumePermission && permissionOption
    ? { [permissionOption.id]: resumePermission }
    : undefined;
  // 会话存的权限档（在插件声明的 choices 里能对上号才算数——存了未知值不能拿去显示）。
  const storedPermission = permissionOption
    ? permissionOption.choices.find((choice) => choice.id === storedSelections[permissionOption.id]) ?? null
    : null;
  // 恢复权限档的选项清单：「沿用原设置」占位 + 插件声明的档位。resumePermissionPicker
  // 与休眠态权限胶囊共用同一份构造——此前两处各写一遍,改一处漏一处。
  // 有存值时不放「沿用原设置」占位项：直接预选存的那一档（沿用=选中它本身，不写覆盖），
  // 用户一眼看到沿用的是什么；没存过原值只有 CLI 自己知道，才退回占位文案。
  const permissionChoiceOptions = useMemo(() => {
    if (!permissionOption) return [];
    return [
      ...(storedPermission ? [] : [{ value: "", label: t.chat.resumeKeepOptions }]),
      ...permissionOption.choices.map((choice) => ({
        value: choice.id,
        label: launchChoiceName(t, permissionOption, choice),
        sub: launchChoiceSub(t, permissionOption, choice, false),
      })),
    ];
  }, [permissionOption, storedPermission, t]);
  // 容器不挂 data-tip：提示气泡会盖在展开的下拉菜单上挡住选项（用户实拍两回）。
  // 「选了会记住」的说明性文案价值低于被它糊住的菜单，整个去掉。
  const resumePermissionPicker = permissionOption ? (
    <div className="chat-resume-permission">
      <Dropdown
        align="left"
        value={storedPermission ? (resumePermission || storedPermission.id) : resumePermission}
        options={permissionChoiceOptions}
        onChange={(value) => setResumePermission(
          storedPermission && String(value) === storedPermission.id ? "" : String(value),
        )}
      />
    </div>
  ) : null;
  const transcriptCapabilitiesReady = capabilityOffset > 0;
  const runtimeCapabilityProbe = chatUi?.runtime_commands_pending
    ? capabilityOffset
    : transcriptCapabilitiesReady ? 1 : 0;
  const startupAttentionMarkerKey = (chatUi?.startup_attention_markers ?? []).join("\0");
  // 屏幕识别要不要去认编号选择表单。hook 写的 pendingReview 之外，broker 带来的结构化题面
  // 也算：hook 漏写或被后台任务的事件冲掉时（用户实拍：会话挂着后台 Bash），题面卡照样
  // 显示、照样收下点选的答案，识别却一直不开，答案永远等不到「表单就绪」，去终端页也一样。
  // 后端读屏判定「在等选择」（screenState blocked）时也要认选择器：Claude 自己弹的框（LSP 插件推荐等）
  // 不经会话记录，没有 pendingReview。只认不出卡的话，发送被拦、对话页只能叫人去终端（2026-11-16 实拍）。
  const terminalInteractivePrompt = history?.pendingReview === "question" || history?.pendingReview === "plan"
    || structuredQuestion != null || history?.screenState === "blocked";
  // 识别文法:provider 门控(claude 专有整句规则只对 claude 生效)+ 插件声明的选择器
  // 锚点。chatUi 未就绪时锚点为空——ManagedTerminal 的 grammarKey 复扫会在其到达后补投。
  const attentionGrammar = useMemo<AttentionGrammar>(() => ({
    provider,
    selectorAnchors: chatUi?.selector_anchors ?? [],
    attentionPatterns: chatUi?.attention_patterns ?? [],
  }), [provider, chatUi]);
  // 文法的**值**指纹。下面的 PTY 探测 effect 只能依赖它,不能依赖 attentionGrammar 对象:
  // runtime 清单未就绪时(claude 常态)chatUi 每 2s 被重新拉取一次,即便内容一字未变也是
  // 新对象 → 新 grammar 引用 → effect 拆掉重建 → since 归零 → 整份 PTY backlog(上限
  // 1 MiB)被重新拉取并逐字节解码,只为留最后 16 KB。活跃会话下这是每窗口约 0.7 MB/s 的
  // 白流量,且恰好发生在 agent 正干活、主线程最吃紧的时候。ManagedTerminal 的 grammarKey
  // 早就是这么做的,这里补齐。
  const grammarKey = JSON.stringify(attentionGrammar);
  const attentionGrammarRef = useRef(attentionGrammar);
  attentionGrammarRef.current = attentionGrammar;
  // runtime 清单未就绪时，探测键随每轮历史轮询的 offset 变化而变化——不能每变一次就
  // 打一发 agent_chat_ui（后端要重扫命令目录、探 transcript）。同一会话内限频到 2s 一查；
  // 换会话/换 provider/换 cwd 仍立即查。
  const chatUiProbeRef = useRef({ key: "", at: 0 });
  useEffect(() => {
    // 目录已删：对话页只读，用不到交互能力表，也不拿已删的目录去探 agent。
    if (!provider || dirGone) return;
    let stale = false;
    let timer = 0;
    const key = `${provider}\0${cwd ?? ""}\0${sessionId}`;
    const fetchUi = () => {
      chatUiProbeRef.current = { key, at: Date.now() };
      agentChatUi(provider, cwd, sessionId).then((ui) => { if (!stale) setChatUi(ui); }).catch(() => {});
    };
    const last = chatUiProbeRef.current;
    const wait = last.key === key ? 2_000 - (Date.now() - last.at) : 0;
    if (wait > 0) timer = window.setTimeout(fetchUi, wait);
    else fetchUi();
    return () => { stale = true; window.clearTimeout(timer); };
  }, [provider, cwd, sessionId, runtimeCapabilityProbe, dirGone]);

  // 启动阻塞属于会话状态，不属于终端视图。即使用户从未打开终端 tab，也先用轻量增量
  // snapshot 探测 PTY；发现活跃 PTY 后在屏幕外挂载 xterm，还原 ANSI 当前屏并持续识别选择器。
  useEffect(() => {
    // 临时负 id 也要探:信任页正是认领之前的阻塞,只等真 id 就永远等不到。
    if (sessionId === 0) return;
    let cancelled = false;
    let timer = 0;
    let since = 0;
    let outputTail = "";
    let reportedId: string | null = null;
    const decoder = new TextDecoder();
    const markers = chatUi?.startup_attention_markers ?? [];
    // 这条探测是**兜底**(主路径是 ManagedTerminal 的事件监听):PTY 一直不活跃时,原先固定
    // 1.2s 一发、无退避也无停止条件——停在一个已结束的会话上就是每小时 3000 次空转 IPC,
    // 每次都进 spawn_blocking 读一趟。十个窗口最小化去开两小时会白跑近 20 万次。
    // 现在按 1.2s 起、每次 ×1.6 退到 30s 封顶;窗口不可见时不发(可见性一恢复立刻补一发,
    // 见下面的 visibilitychange)。发现活跃 PTY 即转事件监听,与退避无关。
    let delay = 1_200;
    const nextDelay = () => {
      delay = Math.min(30_000, Math.round(delay * 1.6));
      return delay;
    };
    const poll = async () => {
      // 窗口不可见时不打 IPC:兜底探测的意义是「用户看着这个会话时别漏掉启动阻塞」,
      // 最小化的窗口没有观众。重新可见时下面的监听会立刻补一发并把退避重置。
      if (document.hidden) {
        timer = window.setTimeout(() => void poll(), nextDelay());
        return;
      }
      try {
        const snapshot = await managedTerminalSnapshot(sessionId, since);
        if (cancelled) return;
        if (snapshot.endOffset < since) {
          since = 0;
          outputTail = "";
          reportedId = null;
        }
        outputTail = appendTerminalText(outputTail, snapshot.data, decoder);
        since = snapshot.endOffset;
        if (snapshot.data) {
          const attention = detectTerminalAttention(outputTail, markers, terminalInteractivePrompt, false, attentionGrammarRef.current);
          if (attention) {
            if (attention.id !== reportedId) revealTerminalAttention(attention);
            reportedId = attention.id;
          } else {
            reportedId = null;
          }
        }
        if (snapshot.active) {
          // 后续输出和 ANSI 屏幕识别交给 ManagedTerminal 的事件监听，不再重复轮询 IPC。
          setTerminalMonitorNeeded(true);
          return;
        }
        timer = window.setTimeout(() => void poll(), nextDelay());
      } catch {
        if (!cancelled) timer = window.setTimeout(() => void poll(), nextDelay());
      }
    };
    // 窗口重新可见:退避归零并立刻补一发——用户切回来时不该再等最长 30s 才看到启动阻塞。
    const onVisible = () => {
      if (cancelled || document.hidden) return;
      delay = 1_200;
      window.clearTimeout(timer);
      void poll();
    };
    document.addEventListener("visibilitychange", onVisible);
    void poll();
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", onVisible);
    };
    // 文法按值指纹入依赖(理由见 grammarKey);实时值走 ref,不吃陈旧闭包。
    // eslint-disable-next-line react-hooks/exhaustive-deps -- 文法按值指纹 grammarKey 入依赖，实时值走 ref
  }, [sessionId, startupAttentionMarkerKey, terminalInteractivePrompt, revealTerminalAttention, grammarKey]);
  // ↑ 取回历史消息(CLI 惯例):空输入框按 ↑ 进入浏览,↑/↓ 前后翻,翻回最新即回到空框;
  // 一旦手动编辑退出浏览态(当前文本保留成草稿)。只浏览自己发过的 user_text。
  const historyNavRef = useRef<{ index: number } | null>(null);
  const userHistory = useMemo(
    () => items
      .filter((item) => item.type === "user_text" && !isHandoffInjectedPrompt(item.text))
      .map((item) => {
        // 召回的是「要再编辑的正文」，不是落盘原文：附件指令头、[Image: source: …] 路径
        // 原文塞回输入框既脏又会二次误发。与气泡渲染同一条链路（parseUserText →
        // splitUserText），口径永不漂移。
        const { body, images } = splitUserText(parseUserText((item as { text: string }).text).text);
        if (body) return body;
        // 纯图片消息正文为空：退回文件名占位——路径任何形式都不进输入框（同 Message 的
        // 「路径不上屏」纪律）。
        return images.map((image) => image.path.split(/[\\/]/).pop() ?? "").filter(Boolean).join(" ");
      })
      .filter((text) => text.length > 0),
    [items],
  );
  useEffect(() => { historyNavRef.current = null; }, [sessionId]);
  // `@` 文件补全与 `/` 斜杠补全:状态、取数与插入在 composerCompletion.ts;键盘交互
  // 仍在下方 composer 的 onKeyDown(与发送/历史浏览交织,拆不动也不该拆)。
  const { atQuery, setAtQuery, atFiles, setAtFiles, atActive, setAtIndex, pickAtFile } =
    useAtFileCompletion({ cwd, prompt, setPrompt, promptInputRef });
  // 对话界面会话：Agent 报的模型和思考档（ChatHistoryDto.acpOptions，当前值以用户选的为准）。
  const acpOptions = history?.acp ? history.acpOptions : undefined;
  const acpModels = acpOptions?.models ?? [];
  const acpCurrentModel = acpModels.find((model) => model.id === acpOptions?.model) ?? null;
  // 对话界面会话的斜杠列表：Meowo 自己执行的几条 + Agent 自己报的目录（终端那份固定表不适用）。
  // 切模式的命令（`/plan`、`/default`）由插件声明；这家把那一栏固定在启动时的不列。
  const chatSlash = history && caps.agentSlashCatalog
    ? chatSlashRows(history.acpCommands, {
      modes: (chatUi?.chat_host_commands.modes ?? []).filter((mode) => !(history.acpFixedModes ?? []).includes(mode.option)),
      fork: history.acpFork || (!history.acp && !!chatUi?.fork),
      usage: chatUi?.chat_host_commands.usage ?? false,
      fallback: chatUi?.slash_commands,
      text: {
        model: t.chat.chatSlashModel,
        effort: t.chat.chatSlashEffort,
        modes: { plan: t.chat.chatSlashPlan, default: t.chat.chatSlashDefault },
        clear: t.chat.chatSlashClear,
        compact: t.chat.chatSlashCompact,
        fork: t.chat.chatSlashFork,
        resume: t.chat.chatSlashResume,
        usage: t.chat.chatSlashUsage,
      },
    })
    : null;
  const { setSlashIndex, slashDismissed, setSlashDismissed, slashMenuRef, slashMatches, slashActive, slashArgHint } =
    useSlashCompletion<{ name: string; description: string | null; kind?: "command" | "skill" }>(
      prompt,
      chatSlash ?? chatUi?.slash_commands,
      // 对话界面会话：名字和说明都能搜，命令、技能分组限条数（chat/chatSlashCommands）。
      chatSlash ? (text) => chatSlashMatches(chatSlash, text.charAt(0), text.slice(1)) : undefined,
    );
  /// 补全里的这一项此刻选不了的原因（回合在跑时要开 CLI 菜单的命令）；选得了回 null。
  /// 对话界面会话没有 CLI 菜单，一律选得了（回合中的 /clear、/compact 发送时再说明）。
  const slashBlocked = (name: string): string | null => {
    if (caps.agentSlashCatalog) return null;
    const entry = slashEntryAvailability(t, chatUi, name, tone);
    return entry.state === "disabled" ? entry.reason : null;
  };
  // transcript 之外的兜底时间线：hook 落库的最近一问一答（UserPromptSubmit / Stop）。
  // transcript 尚未落盘/尚未定位到、或该 agent 不提供结构化 transcript 时用它渲染，
  // 让「会话已在工作」有真实内容可看。transcript 一旦就位（items 非空）即被完整记录取代。
  // useMemo：它作为 items 传给 Transcript（memo 按引用比较），每次渲染新建数组会让
  // 历史轮询期间整棵消息树白白重建一遍。
  const provisional = useMemo<ChatItem[]>(() => {
    const out: ChatItem[] = [];
    if (history?.lastUserText) out.push({ type: "user_text", id: "hook:last-user", timestamp: null, text: history.lastUserText });
    if (history?.lastAiText) out.push({ type: "assistant_text", id: "hook:last-ai", timestamp: null, text: history.lastAiText });
    return out;
  }, [history?.lastUserText, history?.lastAiText]);
  // 模型清单三来源(CLI 自举/学到的标签/插件别名)的合流在 useModelPresets.ts;
  // 静默探测与菜单编排(与 sendText、终端 attention 交织)仍在本组件。
  const { modelPresets, modelCatalog, modelMenuCommand, modelDropdownReady, learnModelLabels, reloadCatalog } =
    // 临时 id 认领前也要有清单：Kimi 2.6 首条消息前不建会话，用户正是在这时先选模型（leader 实拍）。
    useModelPresets(provider ?? null, chatUi, sessionId);
  // attention 处理(组件顶部的 handleAttention)在 render 前定义,经 ref 转接读它。
  learnModelLabelsRef.current = learnModelLabels;
  // 静默探测进行中：按钮显示为忙，不弹任何终端界面。
  const [modelProbing, setModelProbing] = useState(false);
  const modelProbeTimerRef = useRef<number | undefined>(undefined);
  // 换会话/卸载必须清掉探测兜底 timer：它的闭包捕获旧 sessionId，12 秒后照样触发
  // endSilentProbe，往早已离开的会话终端写 Esc（幽灵按键；测试里表现为跨用例的写入泄漏）。
  useEffect(() => () => window.clearTimeout(modelProbeTimerRef.current), [sessionId]);
  // 这个会话的模型菜单读不到（该 CLI 的菜单形态未取证/输入通道不通）：不再反复空转，
  // 按钮改为「去终端页切」的直达入口。换会话时复位——换个 agent 可能就能读到。
  const [modelProbeFailed, setModelProbeFailed] = useState(false);
  useEffect(() => setModelProbeFailed(false), [sessionId, history?.provider]);
  // ── 跨 provider 切换（切换引擎）──
  // 展开的目标 agent（模型下拉里二级子项的开合）与惰性取到的目标模型预设。
  const [switchTarget, setSwitchTarget] = useState<AgentId | null>(null);
  const [switchPresets, setSwitchPresets] = useState<Record<string, ModelPreset[]>>({});
  useEffect(() => { if (!modelPickerOpen) setSwitchTarget(null); }, [modelPickerOpen]);
  // 待注入的第一句话：复制到其他引擎的交接提示，或新建会话页里写下的第一句话。记下要发的话、
  // 目标 provider 与临时 id，新会话认领成真 id（realId，binding 轮询里记下）、终端就绪后由注入
  // effect 消费。ref 而非 state：注入是流程记账，不驱动渲染。
  // attachments / echoId 只有新建会话页的第一句话带：它先以「发送中」气泡上屏（echoId 是那条回执），
  // 附件随正文走对话页同一条发送路。
  const firstEchoRef = useRef<FirstEcho | null>(null);
  // 新建页起过、还没在本窗口认领的临时 id。启动中切走时 binding 轮询不在它身上跑，回执会
  // 一直挂在临时 id 下——发送中的、失败的都一样，回到真 id 看不见（做空复现）。
  const unclaimedTempsRef = useRef(new Set<number>());
  const handoffRef = useRef<{ prompt: string; failMessage: string; expectProvider: AgentId; at: number; tempId: number; realId: number | null; attachments?: Attachment[]; echoId?: number } | null>(null);
  /// handoffRef 只有一个槽：还没发出去的第一句话要被新的注入顶掉时（连开两个新会话、
  /// 或在它身上复制到其他引擎），先结算成失败气泡、放行闸门。不然它永远「发送中」，
  /// 那条会话后面每条消息都要先空等 60 秒（做空复现）。
  const abandonFirstPrompt = () => {
    const first = firstEchoRef.current;
    if (!first) return;
    outgoingStore.settle(first.echoId, { phase: "failed" });
    firstEchoRef.current = null;
    first.release();
    if (handoffRef.current?.echoId === first.echoId) handoffRef.current = null;
  };
  // 当前会话 provider 的 descriptor：切换入口的可见性由后端下发的能力位决定
  //（supports_chat_export），前端不判 id——守卫测试盯着。
  const currentAgentDescriptor = provider
    ? agentsForOptions?.find((agent) => agent.id === provider) ?? null
    : null;
  // 回合头署名。useMemo 保引用稳定:Transcript 是 memo 组件,每次渲染换新对象会让它白 memo。
  const agentDisplayName = currentAgentDescriptor?.display_name ?? provider ?? null;
  // 设置「消息自动折叠」：已结束的回复只露最终回答（Transcript 拼装时套 ReplyFold）。
  // 手机页优先用手机自己拨的那份（见 remotePrefs），没拨过跟电脑。
  const [desktopFold, setDesktopFold] = useState(false);
  const [phoneFold, setPhoneFold] = useState(() => (remoteUi() ? remoteTurnFolding() : null));
  useSettingsEffect((settings) => setDesktopFold(settings.chat_turn_folding === true));
  useEffect(() => {
    if (!remoteUi()) return;
    const sync = () => setPhoneFold(remoteTurnFolding());
    window.addEventListener(REMOTE_PREFS_EVENT, sync);
    return () => window.removeEventListener(REMOTE_PREFS_EVENT, sync);
  }, []);
  const foldTurns = phoneFold ?? desktopFold;
  const transcriptAgent = useMemo<TranscriptAgent | null>(
    () => (provider && agentDisplayName ? { provider, name: agentDisplayName, model: history?.model || null } : null),
    [provider, agentDisplayName, history?.model],
  );
  // 空会话欢迎面板的事实条与起手入口。git 摘要是改动面板已在拉的同一份，不额外查询。
  const welcomeInfo: WelcomeInfo | null = transcriptAgent && {
    provider: transcriptAgent.provider,
    name: transcriptAgent.name,
    version: chatUi?.version ?? null,
    model: transcriptAgent.model,
    branch: effectiveSummary?.isRepo ? effectiveSummary.branch : null,
    changes: effectiveSummary?.isRepo ? changedFileCount(effectiveSummary.files) : 0,
  };
  // 评论拼成文字接在已打的字后面,光标放到末尾:用户可能还想补一句总的要求再发。
  const insertReviewComments = () => {
    const block = formatReviewComments(sessionReviewComments, cwd, {
      intro: t.chat.reviewCommentsIntro,
      removedLine: t.chat.reviewCommentsRemovedLine,
    });
    const current = promptRef.current.trimEnd();
    const text = current ? `${current}\n\n${block}` : block;
    setPrompt(text);
    setSessionReviewComments(() => []);
    requestAnimationFrame(() => {
      const input = promptInputRef.current;
      if (!input) return;
      input.focus();
      input.setSelectionRange(text.length, text.length);
    });
  };
  const welcomeCommands = (chatSlash ?? chatUi?.slash_commands ?? []).map((command) => command.name);
  /// 「+」菜单把触发符放进输入框：「/」只在开头生效（slashMatchesFor），且只在空输入框时给；
  /// 「@」插在光标处，前面不是空白时补一个空格（@ 补全要求 token 前是空白或行首）。
  const insertIntoPrompt = (token: string, atStart = false) => {
    const current = promptRef.current;
    const input = promptInputRef.current;
    const caret = atStart ? 0 : (input?.selectionStart ?? current.length);
    const before = current.slice(0, caret);
    const insert = !atStart && before && !/\s$/.test(before) ? ` ${token}` : token;
    const next = before + insert + current.slice(caret);
    const at = before.length + insert.length;
    setPrompt(next);
    requestAnimationFrame(() => {
      const el = promptInputRef.current;
      if (!el) return;
      el.focus();
      el.setSelectionRange(at, at);
    });
  };
  // 面板路径菜单的「添加到对话」：认 @ 补全的 agent 插 `@路径`，其余插裸路径（agent 一样读得懂）。
  // SidePanel 是 memo 的，经 ref 拿最新的 insertIntoPrompt，回调本身保持稳定。
  const insertIntoPromptRef = useRef(insertIntoPrompt);
  insertIntoPromptRef.current = insertIntoPrompt;
  const mentionPrefix = chatUi?.attachment_mention ? "@" : "";
  const mentionPath = useCallback((rel: string) => insertIntoPromptRef.current(`${mentionPrefix}${rel} `), [mentionPrefix]);
  // 选中 AI 回复里的一段点「引用」：引用块接在输入框已有内容后面（可以连引几段），光标停在后面接着写。
  // 聚焦不带滚动：对话区停在原来读到的位置（QuoteSelection.tsx）。
  const quoteIntoPrompt = useCallback((text: string) => {
    const next = appendQuote(promptRef.current, text);
    setPrompt(next);
    requestAnimationFrame(() => {
      const el = promptInputRef.current;
      if (!el) return;
      el.focus({ preventScroll: true });
      el.setSelectionRange(next.length, next.length);
    });
  }, []);
  // 建议回复：填进输入框、光标放到末尾接着改，不发。
  const acceptSuggestion = (text: string) => {
    setPrompt(text);
    requestAnimationFrame(() => {
      const el = promptInputRef.current;
      if (!el) return;
      el.focus({ preventScroll: true });
      el.setSelectionRange(text.length, text.length);
    });
  };
  // 检查卡的「让 AI 重跑 / 修」：输入框空着就整句放进去；已经有这句就不再重复；有别的草稿就接在后面另起一段。
  const fillPromptText = useCallback((text: string) => {
    const current = promptRef.current;
    const next = current.includes(text) ? current : current.trim() ? `${current.replace(/\s+$/, "")}\n\n${text}` : text;
    setPrompt(next);
    requestAnimationFrame(() => {
      const el = promptInputRef.current;
      if (!el) return;
      el.focus({ preventScroll: true });
      el.setSelectionRange(next.length, next.length);
    });
  }, []);
  // 「更改」面板的「交给 agent」（冲突、拉取冲突）：把现成的一句话放进输入框，用户看过再发。
  const insertPanelPrompt = useCallback((text: string) => insertIntoPromptRef.current(text), []);
  const pickStarter = (text: string) => {
    setPrompt(text);
    // 预填后光标放到末尾:斜杠命令接着打参数,@ 接着触发文件补全。
    requestAnimationFrame(() => {
      const input = promptInputRef.current;
      if (!input) return;
      input.focus();
      input.setSelectionRange(text.length, text.length);
    });
  };
  // 远程桥的白名单没有放行 copy_session_to_provider——远程直接不给这一组，免得用户点了收一句 404。
  // 同样在宿主起进程的分叉（fork_session）是放行的；要不要一并放行属于远程安全面的取舍，
  // 不在对话窗这一层决定（走查输入 B10，另立任务）。
  const switchTargets = !remoteUi() && currentAgentDescriptor?.supports_chat_export
    ? (agentsForOptions ?? []).filter((agent) => agent.installed && agent.id !== provider)
    : [];
  // 模型市场的清单：当前 provider 的预设（菜单型 CLI 用配置目录）+ 可切换的其他引擎。
  const modelPickerItems: ModelPickerItem[] = [
    ...modelCatalog.map((entry) => ({ id: entry.id, label: entry.label, provider: provider ?? "unknown" })),
    ...modelPresets.map((preset) => ({
      id: preset.id,
      label: preset.label,
      desc: t.chat.modelDesc[preset.id] ?? undefined,
      provider: provider ?? "unknown",
    })),
    ...switchTargets.map((agent) => ({
      id: `provider:${agent.id}`,
      label: t.chat.switchProviderDefaultModel,
      provider: agent.display_name,
    })),
  ];
  // 错误条「重试」要的是最新闭包（超时兜底的 timer 里拿到的是 12 秒前那次渲染的 onModelPick）。
  const onModelPickRef = useRef<(id: string) => void>(() => {});
  /// 旧路线：往终端发 `/model` 再识别弹出的菜单替用户选中。只作兜底——清单为空、或会话够不着
  /// CLI 的服务（Lead 未装的 Codex / OpenCode）时才走（任务 20261114-tui-model-switch）。
  const pickViaTerminalMenu = (id: string) => {
    const configured = modelCatalog.find((entry) => entry.id === id);
    if (configured && modelMenuCommand) {
      pendingModelPickRef.current = { id: configured.id, label: configured.label, at: Date.now() };
      setModelPicking(true);
      void openTerminalMenu(modelMenuCommand, true).then((sent) => {
        // 菜单还没发出去人就切走了：这次选择已随会话归零，别在新会话上计时。
        if (!isCurrentOperation()) return;
        if (!sent) { pendingModelPickRef.current = null; setModelPicking(false); return; }
        armModelPickTimeout();
      });
    }
  };
  const onModelPick = (id: string) => {
    setModelPickerOpen(false);
    setModelMarketOpen(false);
    const configured = modelCatalog.find((entry) => entry.id === id);
    // 对话界面会话没有终端菜单可开：清单里的模型一律交给后端（写进存档，下次打开会话时生效；
    // 对话里切不了的家照实报错）。
    if (caps.settingsViaHost) {
      const reported = acpModels.find((entry) => entry.id === id);
      if (reported) sessionSettings.request({ model: { id: reported.id, label: reported.label }, label: reported.label });
      else if (configured) sessionSettings.request({ model: { id: configured.id, label: configured.label }, label: configured.label });
      else if (id.startsWith("provider:")) {
        const agent = switchTargets.find((candidate) => candidate.id === id.slice("provider:".length));
        if (agent) void startProviderCopy(agent);
      }
      return;
    }
    // 主路线：清单里的模型交给后端按插件声明的机制切（会话服务 / 带参重启接回 / TUI 对话框 / 未建会话重开），
    // 在跑或有待批审批时排到这一轮之后（useSessionSettings）。
    if (configured && chatUi?.model_switch) {
      sessionSettings.request({ model: { id: configured.id, label: configured.label }, label: configured.label });
      return;
    }
    if (configured && modelMenuCommand) { pickViaTerminalMenu(id); return; }
    if (id.startsWith("provider:")) {
      const agent = switchTargets.find((candidate) => candidate.id === id.slice("provider:".length));
      if (agent) void startProviderCopy(agent);
      return;
    }
    const preset = modelPresets.find((candidate) => candidate.id === id);
    if (preset) void selectModel(preset);
  };
  onModelPickRef.current = onModelPick;
  // ── 接续会话的前序段历史（跨 provider 切换的连续性）──
  // 切换引擎后新会话的时间线不从空白开始：前序段（已结束、内容静态）的完整消息内联在
  // 上方，段间以「切换至 X」分隔条衔接（见 timelineItems）。内容不变，进会话只取一次。
  const [prefixSegments, setPrefixSegments] = useState<{ provider: string; items: ChatItem[]; cleared: boolean }[]>([]);
  useEffect(() => {
    if (sessionId <= 0 || history?.predecessorId == null || prefixSegments.length > 0) return;
    let cancelled = false;
    (async () => {
      try {
        const chain = await getSessionLineage(sessionId);
        const predecessors = chain.filter((entry) => entry.id !== sessionId);
        const segments: { provider: string; items: ChatItem[]; cleared: boolean }[] = [];
        for (const entry of predecessors) {
          const full = await getChatHistory(entry.id, 0, true).catch(() => null);
          if (cancelled) return;
          segments.push({
            provider: entry.provider,
            items: full && full.supported !== false ? full.items.filter((item) => item.type !== "prompt_queued") : [],
            cleared: full?.clearedContext ?? false,
          });
        }
        if (!cancelled) {
          // 前序段是旧历史（同 loadEarlier 的前插）：未读快照同步抬高，否则接续段
          // 在脱离底部期间到达时，整段旧消息会被差值算成未读。
          if (awayCountRef.current !== null) {
            awayCountRef.current += segments.reduce((n, segment) => n + segment.items.filter(countsAsUnseen).length, 0);
          }
          setPrefixSegments(segments);
        }
      } catch {
        // 链读取失败：prefixSegments 保持空，时间线退回 handoffContinued 注脚。
      }
    })();
    return () => { cancelled = true; };
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 来自聊天滚动 hook 的 ref 对象，引用稳定
  }, [sessionId, history?.predecessorId, prefixSegments.length]);
  // 渲染序列 = 前序段（含段间与当前段的分隔条）+ 当前会话消息。分隔条的展示名在渲染期
  // 解析（agentsForOptions 可能晚于拉取到达），拿不到就退回 provider id。`/clear` 接出来的那一段
  // 前面写「已清空上下文」，不写「完整上下文已交接」（那一段确实没带上下文）。
  const timelineItems = useMemo<ChatItem[]>(() => {
    const filled = prefixSegments.filter((segment) => segment.items.length > 0);
    if (filled.length === 0) return displayItems;
    const nameOf = (id: string) => agentsForOptions?.find((agent) => agent.id === id)?.display_name ?? id;
    const out: ChatItem[] = [];
    const divider = (id: string, cleared: boolean, to: string): ChatItem =>
      ({ type: "meta", id, timestamp: null, kind: cleared ? "context-cleared" : `handoff:${nameOf(to)}` });
    filled.forEach((segment, index) => {
      if (index > 0) out.push(divider(`handoff-${index}`, segment.cleared, segment.provider));
      out.push(...segment.items);
    });
    out.push(divider("handoff-current", history?.clearedContext ?? false, provider ?? ""));
    return [...out, ...displayItems];
  }, [prefixSegments, displayItems, agentsForOptions, provider, history?.clearedContext]);
  // 运行行的说法：压缩中 > CLI 状态行 > 工作中/请求中。插话的去向由对话末尾的排队气泡交代，
  // 运行行始终显示 agent 正在做的事，不被插话提示顶掉（leader 2026-11-19 截图）。
  // 「工作中」与「请求中」之分：本轮在最后一条用户消息之后有没有任何输出——还没有就是
  // 请求刚发出去、在等模型，有了就是在干活。只认真实 items，回显不算输出。
  const liveTurnHasOutput = useMemo(() => {
    for (let index = items.length - 1; index >= 0; index -= 1) {
      if (items[index].type === "user_text") return false;
      if (items[index].type !== "meta") return true;
    }
    return false;
  }, [items]);
  const runningOverride = compactingNow ? t.chat.compacting : null;
  // 运行条本地计时的起点（读不到屏幕状态行时用）：本轮 = 最后一条用户消息起；
  // transcript 还没落这条（或不带时间戳）时退回「GUI 看到它开跑」的时刻。
  const lastUserAt = useMemo(() => {
    for (let index = timelineItems.length - 1; index >= 0; index -= 1) {
      const item = timelineItems[index];
      if (item.type !== "user_text") continue;
      const at = Date.parse(item.timestamp ?? "");
      return Number.isNaN(at) ? null : at;
    }
    return null;
  }, [timelineItems]);
  const runningSinceRef = useRef<number | null>(null);
  if (tone !== "running") runningSinceRef.current = null;
  else runningSinceRef.current ??= Date.now();
  const turnStartedAt = tone === "running" ? lastUserAt ?? runningSinceRef.current : null;
  // 未读计数的口径：只数真实内容项。handoff 分隔条是 meta 行（结构标记，不是消息），
  // 混进 length 快照/差值会让「回到最新」徽章虚高 1。
  const timelineContentCount = useMemo(
    () => timelineItems.reduce((n, item) => n + (countsAsUnseen(item) ? 1 : 0), 0),
    [timelineItems],
  );
  // 前序内容没取到（或本来就没有）时的来历注脚；取到后由分隔条接力表达同一事实。
  const showHandoffNote = history?.predecessorId != null && prefixSegments.every((segment) => segment.items.length === 0);
  // 切模型 / 模式前从 TUI 搬进对话页的草稿（没重启时撤回用）。
  const rescuedRef = useRef<string | null>(null);
  // 终端项（Kimi /plan、Claude /model、循环快捷键）运行中排队与回合结束执行：动作函数在下面
  // useModelControls 才有，经 ref 接上。
  const terminalRunnerRef = useRef<(action: TerminalAction) => Promise<void>>(async () => {});
  const deferTerminalRef = useRef<(action: TerminalAction, label: string) => void>(() => {});
  // 切模型 / 模式（清单预先列好、选中按机制生效、在跑时排到这一轮之后，见 useSessionSettings）。
  const sessionSettings = useSessionSettings({
    chatHost: caps.settingsViaHost,
    sessionId,
    tone,
    history,
    setHistory,
    setSendError,
    moveTo: (id) => resetToRef.current(id, true),
    // 重启前把 TUI 输入框里没发的字搬进对话页输入框（standards：Meowo 先把用户内容保住，做空 H2）。
    // 不重启的路线只报「有字」：TUI 里的原稿还在，再搬一份用户会发两遍（做空 N9）。
    rescueDraft: async (move) => {
      const { state, text } = await nativeDraft.peek();
      if (state !== "occupied" || !move) return state;
      rescuedRef.current = text;
      setPrompt((prev) => (prev.trim() ? `${prev}\n${text}` : text));
      return "moved";
    },
    readsComposer: () => !!chatUi?.composer,
    takeDraft: () => nativeDraft.take(),
    applyTerminal: (action) => terminalRunnerRef.current(action),
    // 搬了却没重启（排进队列、被拒）：TUI 里原稿还在，撤回对话页这份；只撤刚追加的那段，用户改过就不动。
    undoRescue: () => {
      const text = rescuedRef.current;
      rescuedRef.current = null;
      if (!text) return;
      setPrompt((prev) => (prev === text ? "" : prev.endsWith(`\n${text}`) ? prev.slice(0, -(text.length + 1)) : prev));
    },
    // 对话界面会话没有终端进程可重启：切换由宿主当场做或记到下次打开，不搬草稿、不拦首回合。
    restarts: (request) => caps.terminal && requestRestarts(request, {
      sessionId, modelSwitch: chatUi?.model_switch, currentModes: history?.agentModes,
      options: agentsForOptions?.find((agent) => agent.id === provider)?.launch_options,
    }),
    // 会话此刻的实际值：transcript 的模式、底栏原文认的模式（Antigravity 审批模式只有这里有），当前模型的清单 id。
    readCurrent: async () => {
      const current: Record<string, string> = {};
      for (const mode of history?.agentModes ?? []) current[mode.dimension] = mode.value;
      const screenControls = modeControls.filter((control) => (control.screen_markers ?? []).length > 0);
      if (screenControls.length > 0) {
        const lines = await managedTerminalScreen(sessionId).catch(() => null);
        for (const control of screenControls) {
          const value = lines ? modeFromScreen(lines.join("\n"), control.screen_markers) : null;
          if (value) current[control.dimension] = value;
        }
      }
      const model = currentPresetId(modelCatalog, history?.model, history?.contextWindow);
      if (model) current.model = model;
      return current;
    },
    // 未认领会话里第一条消息已经发出：重开会掐掉第一轮，等会话建好再切（做空 L4）。
    firstTurnPending: sessionId < 0 && timelineContentCount > 0,
    fallbackModel: pickViaTerminalMenu,
    // 够不着 TUI 服务时（外部终端、服务没起来），OpenCode agent 退回 Tab 循环到位。
    fallbackMode: (dimension, value) => {
      const control = modeControls.find((candidate) => candidate.dimension === dimension);
      if (!control?.cycle_input) return false;
      void cycleToMode(dimension, value, control.cycle_input, control.screen_markers ?? []);
      return true;
    },
    modelLabel: (id) => modelCatalog.find((entry) => entry.id === id)?.label ?? id,
  });
  // 对话界面会话没有终端：模式类的终端动作改成只交后端的选择，其余（TUI 模型菜单、思考档命令）不做。
  deferTerminalRef.current = (action, label) => !caps.terminal
    ? (action.kind === "mode" ? sessionSettings.request({ label, modes: { [action.dimension]: action.value } }) : undefined)
    : sessionSettings.request({
    label,
    terminal: [action],
    ...(action.kind === "mode" ? { modes: { [action.dimension]: action.value } } : {}),
  });
  // 对话界面会话：切换做完后重读存档，底栏按它显示（chatModeStates）。
  const chatSettingsApplying = caps.settingsViaHost && sessionSettings.applying;
  const chatSettingsWasApplying = useRef(false);
  useEffect(() => {
    const was = chatSettingsWasApplying.current;
    chatSettingsWasApplying.current = chatSettingsApplying;
    if (!was || chatSettingsApplying) return;
    let cancelled = false;
    void sessionLaunchSelections(sessionId).then((map) => { if (!cancelled) setStoredSelections(map); }).catch(() => {});
    return () => { cancelled = true; };
  }, [chatSettingsApplying, sessionId]);
  // Agent 上报的模式变了（批准计划后宿主切回权限档、关掉存档里的计划开关）：存档也跟着重读，底栏不停在「计划」。
  const reportedModesKey = caps.settingsViaHost ? JSON.stringify(history?.agentModes ?? null) : "";
  useEffect(() => {
    if (!reportedModesKey || sessionId <= 0) return;
    let cancelled = false;
    void sessionLaunchSelections(sessionId).then((map) => { if (!cancelled) setStoredSelections(map); }).catch(() => {});
    return () => { cancelled = true; };
  }, [reportedModesKey, sessionId]);
  // 识别窗口是个时间点，不是布尔——过期后要真的停下来，故用一个到点自灭的计时器驱动重渲染。
  const [menuWatching, setMenuWatching] = useState(false);
  useEffect(() => {
    const remaining = menuWatchUntil - Date.now();
    if (remaining <= 0) { setMenuWatching(false); return; }
    setMenuWatching(true);
    const timer = window.setTimeout(() => setMenuWatching(false), remaining);
    return () => window.clearTimeout(timer);
  }, [menuWatchUntil]);
  const modeControls = chatUi?.mode_controls ?? [];
  // 底栏「权限模式」按钮对应的维度：插件声明的权限启动项优先，否则按维度名认（UI 优化 #53）。
  const permissionDimension = permissionOption?.id
    ?? [...modeControls.map((control) => control.dimension), ...(history?.agentModes ?? []).map((mode) => mode.dimension)]
      .find((dimension) => dimension === "permission" || dimension === "approval")
    ?? null;
  const offsetRef = useRef(0);
  // 轮询从 transcript 尾部累计读到的条目数，只增不减。「问题已了结」的收卡判定拿它
  // 判断有没有新内容落盘，不受「加载更早」前插旧历史影响（见 observeTranscriptForDismiss 调用处）。
  const tailGrowthRef = useRef(0);
  // 已加载窗口首行在 transcript 里的字节偏移：「加载更早」向上翻页的上界
  //（后端整读/翻页响应里的 earliest）。0 = 还没首读或已翻到文件头。
  const earliestRef = useRef(0);
  // 每次拿到新内容就刷新本会话的快照（historyCache），换走再切回时直接用它出画面。
  // 只记「已加载完、且确属当前会话」的状态：加载中/切换瞬间的半成品记进去，下次恢复就是错的。
  useEffect(() => {
    if (loading || sessionId <= 0 || !history || history.sessionId !== sessionId) return;
    rememberHistory(sessionId, { history, items, offset: offsetRef.current, earliest: earliestRef.current, hasEarlier });
  }, [sessionId, history, items, hasEarlier, loading]);
  const busyRef = useRef(false);
  const scrollRef = useRef<HTMLDivElement>(null);
  // 区内搜索（TranscriptSearch）的开关：Ctrl/Cmd+Shift+F 或命令面板打开，Esc / 点正文关闭。
  const [searchOpen, setSearchOpen] = useState(false);
  // 跟着最新消息（吸底、让路、视图往返恢复、回到最新与未读数）：规则见 chat/useStickToBottom。
  const {
    followRef, touchingRef, awayCountRef, atBottom, setAtBottom,
    onScroll, jumpToLatest, resetForSession: resetScrollForSession, unseenCount,
  } = useStickToBottom({ scrollRef, visible: view === "chat", timelineItems, contentCount: timelineContentCount });
  // 「加载更早」的顶部哨兵（观察者见 loadEarlier 下方的 effect）。
  const earlierSentinelRef = useRef<HTMLDivElement>(null);

  // 7C-2：overlay 的卡片从锚点向上溢出，盖住 transcript 末尾约 500px——零位移的代价
  // 本来「可接受」，但计划审批时刚写完的计划正文正好落在这一段，滚到底也露不出来。
  // 把卡片实高回写成 --chat-overlay-h，喂给滚动内容末尾的占位块（.chat-overlay-spacer）：
  // 文档流不动（overlay 仍 height:0），滚动区却多出一段可滚空白，被盖住的内容能滚出卡片上缘。
  // 占位块不能换回 padding-bottom：padding 是滚动区的最小高度，flex:1 压不到它以下，矮窗/手机
  // 键盘态下 dock 被挤、输入框掉出窗口（UI 优化 c2/m2：620×480 输入 14 行时 composer 落在
  // 377–489，SE 键盘态 341–449/376，Playwright layout.js 实测）。
  // 同时回写 --chat-overlay-room = 卡片能占的高度（锚点到滚动区上沿，即标题栏之下、composer
  // 之上那一段，多卡并存时均分），卡片按它限高、超出卡内滚动。它只取决于 dock 与窗口，
  // 不随卡高变，回写不会自激。
  // 卡片高度随正文/按钮变，所以观察每张卡（ResizeObserver）+ 卡片增删（MutationObserver）；
  // 区域高度随窗口、键盘、composer 变，所以也观察滚动区和主列本身。
  const overlayRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = overlayRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const apply = () => {
      const scroll = scrollRef.current;
      // 变量写在 overlay 的父容器（.chat-main）上而不是滚动区自己：滚动区里的占位块、
      // sticky 的「回到最新」浮钮、卡片自身都要读它，只有共同祖先能同时喂到（7C-2 / 7C-3）。
      const host = el.parentElement;
      if (!scroll || !host) return;
      // 锚点 = overlay 在流中的位置（零高，等于 dock 上沿）；卡片向上溢出到 top。
      const anchor = el.getBoundingClientRect().bottom;
      let top = anchor;
      const cards = Array.from(el.children).filter((child) => child.getBoundingClientRect().height > 0);
      for (const child of cards) top = Math.min(top, child.getBoundingClientRect().top);
      const height = Math.max(0, Math.round(anchor - top));
      host.style.setProperty("--chat-overlay-h", `${height}px`);
      // 可用区上沿：对话视图取滚动区上沿；终端视图滚动区 display:none，取标题栏下沿。
      const bar = host.querySelector(":scope > .chat-bar");
      const ceiling = !scroll.hidden ? scroll.getBoundingClientRect().top : bar ? bar.getBoundingClientRect().bottom : host.getBoundingClientRect().top;
      const room = Math.max(0, Math.floor((anchor - ceiling) / Math.max(1, cards.length)));
      host.style.setProperty("--chat-overlay-room", `${room}px`);
      // 主列矮（620×480、150% 缩放的 1280×800、手机键盘弹出）时挂 data-short：卡片把次要行压成一行、
      // 选项说明并到同一行，高度留给命令与选项（做空审查：这些尺寸下关键内容被挤到折叠线下）。
      // 判据只看主列自身高度与界面缩放——不看卡片、也不看 dock（关卡卡片就在 dock 里，
      // 拿 room 判会和卡高互相牵动，重蹈 dockCardHeight 那次自激闪烁）。
      const ui = parseFloat(getComputedStyle(host).getPropertyValue("--cc-ui")) || 1;
      const mainHeight = host.getBoundingClientRect().height;
      host.toggleAttribute("data-short", mainHeight > 0 && mainHeight < SHORT_MAIN_HEIGHT * ui);
      // 主列窄（620 宽开着右侧面板，只剩约 300px）时挂 data-narrow：输入框里的模型、权限按钮只留图标，
      // 名字进悬停提示——否则被压成「O…」「权…」（做空审查）。同样只看主列自身宽度。
      const mainWidth = host.getBoundingClientRect().width;
      host.toggleAttribute("data-narrow", mainWidth > 0 && mainWidth < NARROW_MAIN_WIDTH * ui);
      // 再宽一档的 data-slim：子任务头里的类型胶囊（general-purpose）让位给描述与状态。
      host.toggleAttribute("data-slim", mainWidth > 0 && mainWidth < SLIM_MAIN_WIDTH * ui);
      // 占位块变高不改变滚动容器自身的 border-box 尺寸，useStickToBottom 的尺寸观察者
      // 不一定接得到——已吸底的用户在这里自己钉回去（走 stickToBottom，裸写会被 smooth 动画化）。
      if (!scroll.hidden && followRef.current && !touchingRef.current) stickToBottom(scroll);
    };
    const sizes = new ResizeObserver(apply);
    const rewatch = () => {
      sizes.disconnect();
      for (const child of Array.from(el.children)) sizes.observe(child);
      if (scrollRef.current) sizes.observe(scrollRef.current);
      if (el.parentElement) sizes.observe(el.parentElement);
      apply();
    };
    const children = new MutationObserver(rewatch);
    children.observe(el, { childList: true });
    rewatch();
    return () => { sizes.disconnect(); children.disconnect(); };
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 来自聊天滚动 hook 的 ref 对象，引用稳定
  }, []);

  /// claim=true:临时负 id 被认领成真 id。这不是换会话——同一个 PTY、同一个 CLI 进程,只是
  /// 换了编号。原先一律按换会话处理:输入框的字和已粘的图存进临时 id 名下、换上真 id 的
  /// 空草稿,认领那一刻全部消失(用户反馈「新会话无法粘贴图片」即此)。
  // 切模型重开未建会话时要切到新的临时 id；resetTo 定义在后面，经 ref 取。
  const resetToRef = useRef<(id: number, claim?: boolean) => void>(() => {});
  // 上一次换会话是从哪个会话换过来的：串内容的日志里拿它当「残留可能来自谁」的线索。
  const switchedFromRef = useRef(0);
  const resetTo = useCallback((id: number, claim = false) => {
    // 远程窄屏的 0 是真实的「会话列表」页面；桌面保留旧守卫，不会误入无会话空态。
    if (!Number.isSafeInteger(id) || (id === 0 && !remoteUi())) return;
    if (id === activeSessionRef.current) return;
    const from = activeSessionRef.current;
    let draft: { prompt: string; attachments: Attachment[] } | undefined;
    if (claim) {
      draft = { prompt: promptRef.current, attachments: attachmentsRef.current };
      draftsRef.current.delete(from);
      // 终端输入框里残留的图片占位也属于同一个 PTY,跟着换编号。
      if (partialImageDraftsRef.current.delete(from)) partialImageDraftsRef.current.add(id);
      outgoingStore.move(from, id);
      unclaimedTempsRef.current.delete(from);
      if (firstEchoRef.current?.tempId === from) firstEchoRef.current.realId = id;
      claimedRef.current = { from, to: id };
    } else {
      draftsRef.current.set(from, {
        prompt: promptRef.current,
        attachments: attachmentsRef.current,
      });
      draft = draftsRef.current.get(id);
    }
    // 常驻只为省下同一会话内来回切 tab 的 dispose/new Terminal。换会话时 ManagedTerminal
    // 内部按会话复位（sessionChangedRef），不再随 key 重挂——继续记着「显示过」只会让
    // 每次切换都在后台白挂一个终端（xterm 创建 + 两个 listen + 一次全量 backlog 拉取）。
    // 终端模式下 view 仍是 terminal，常驻照旧生效，不影响「切会话保持终端模式」。
    terminalEverShownRef.current = viewRef.current === "terminal";
    // 「每个会话判一次」的一次性闸门，换会话必须重开：不重置的话落页判断只对本窗口
    // 加载的第一个会话生效过。（后台旁路的 attach 已无门闩——background 翻真即接,
    // 幂等由后端保证,无需在这里重置。）
    autoTerminalRef.current = false;
    offsetRef.current = 0;
    earliestRef.current = 0;
    leftBlockedRef.current.set(from, interactionBlockedRef.current);
    activeSessionRef.current = id;
    switchedFromRef.current = from;
    sessionEpochRef.current += 1;
    sendLockRef.current = null;
    interruptLockRef.current = null;
    setImageDraftBlocked(partialImageDraftsRef.current.has(id));
    // 人已经切过来了，授权徽标的使命完成——接下来的审批卡由本会话轮询接管。
    setApprovalAwaitingIds((prev) => {
      if (!prev.has(id)) return prev;
      const next = new Set(prev);
      next.delete(id);
      return next;
    });
    // 归属与 sessionId 同一批切过去：之后哪个写入方还拿着旧会话的 id 写，都落不到这个会话上。
    setTimeline({ owner: id, items: NO_ITEMS });
    setQueueAcks([]);
    setPrefixSegments([]);
    setHistory(null);
    setQuestionCustomText("");
    setLoading(true);
    setFailed(false);
    failStreakRef.current = 0;
    setSyncLost(false);
    setPrompt(draft?.prompt ?? "");
    setSendError("");
    // 发送态与其派生卡片按会话归零:发送类长异步(ensureWritableTerminal→waitForTerminalReady
    // 最长 45s)在旧会话在途时,sending 卡在 true 会让切过去的新会话圆钮永转圈禁用;
    // needsTakeover/softPromptNotice 不清则旧会话的接管卡/软提示跟着漏到新会话。
    // (在途路径的**晚到** setState 由 withSendGuard/ensureWritableTerminal 的活跃会话复核挡住,
    //  这里只负责切换瞬间的即时归零。)
    setSending(false);
    setNeedsTakeover(false);
    setSoftPromptNotice(false);
    setUndoNotice(false);
    // 用 useSession* 声明的会话级状态在这里一并归零（选模型的转圈与计时、草稿搬运提示等）。
    // 新增的会话级状态不要再往这串里加行，见 chat/sessionScope。
    sessionScope.reset();
    setSubagentStuck(null);
    subagentStuckRef.current = null;
    setCopyNotice(null);
    setSideAnswers([]);
    setTerminalWaitSeconds(null);
    // 静默模型探测(probeModelMenu,~12s)也按会话作废:只清兜底 timer 不够,modelProbing
    // 残留会让新会话模型钮一直转圈,silentProbeRef/modelPickerOpenPendingRef 残留会串到新会话的
    // 菜单识别里。timer 的 [sessionId] cleanup 会在下次渲染清,这里同步先清一遍。
    window.clearTimeout(modelProbeTimerRef.current);
    setModelProbing(false);
    silentProbeRef.current = false;
    modelProbeConfirmedRef.current = false;
    modelPickerOpenPendingRef.current = false;
    terminalMenuOpenRef.current = false;
    terminalMenuSeenRef.current = false;
    setTerminalMenuOpen(false);
    setTerminalAttention(null);
    setTerminalMonitorNeeded(false);
    setMenuWatchUntil(0);
    setAttachments(draft?.attachments ?? []);
    setAttachmentNotice("");
    setApproval(null);
    setModelPickerOpen(false); setModelMarketOpen(false);
    setModeMenu(null);
    setSlashIndex(0);
    setSlashDismissed(false);
    setAtQuery(null);
    setAtFiles([]);
    historyNavRef.current = null;
    setChatUi(null);
    setCapabilityOffset(0);
    setBrokerOwnsReview(false);
    setHasEarlier(false);
    setLoadingEarlier(false);
    setEarlierError(false);
    resetScrollForSession();
    // 收起的卡也归零：旧会话的折叠条对新会话无意义。
    setDismissedAttention(null);
    setDismissedQuestion(null);
    // 切会话一律保持当前视图：用户在终端就显示终端，在对话就显示对话。负 id（尚未
    // 认领的新会话）也不再强制进终端——对话页有「启动中」占位，claim 成真 id 时
    // 同样走这里，视图原地不动。
    setView(viewRef.current);
    // 看过的会话直接用快照出画面（对照 Kimi 的会话池），不清屏、不出骨架屏；随后的增量
    // 轮询从快照的 offset 续读，期间的新消息照常补上。必须排在上面那串清零之后，同一批
    // 更新里后写的生效。
    let snapshot = recallHistory(id);
    // 快照按会话 id 存，内容也得是这个会话的：对不上就扔掉、照常加载（串内容事故的兜底之一）。
    if (snapshot && snapshot.history.sessionId !== id) {
      logChatEvent(id, { kind: "foreign_timeline", reason: "snapshot_mismatch", detail: { from: snapshot.history.sessionId, count: snapshot.items.length } });
      forgetHistory(id);
      snapshot = undefined;
    }
    if (snapshot) {
      offsetRef.current = snapshot.offset;
      earliestRef.current = snapshot.earliest;
      setTimeline({ owner: id, items: snapshot.items });
      setHistory(snapshot.history);
      setHasEarlier(snapshot.hasEarlier);
      setCapabilityOffset(snapshot.offset);
      setLoading(false);
    }
    setSessionId(id);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 这些都是拆出去的 hook 里的 useState setter 或 useCallback，引用稳定
  }, []);
  resetToRef.current = resetTo;
  // Alt+↑/↓ 切到侧栏里的上一条/下一条会话（对照 Kimi 的「上一条/下一条」）：按用户眼前的
  // 顺序走（分组、筛选、排序都算上，同归档跳转用的那份镜像），挨个过一遍在跑的会话不必摸鼠标。
  // 侧栏收起时镜像为空，不动。终端里让位给 shell 自己的 Alt 组合键；到头不循环。
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (settingsOpenRef.current) return;
      if (!e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || imeComposing(e)) return;
      if (e.key !== "ArrowUp" && e.key !== "ArrowDown") return;
      if (document.activeElement?.closest(".managed-terminal")) return;
      const order = sidebarOrderRef.current;
      const at = order.indexOf(activeSessionRef.current);
      if (at < 0) return;
      const next = order[at + (e.key === "ArrowUp" ? -1 : 1)];
      e.preventDefault();
      if (next === undefined) return;
      // 用户主动换会话：新建页 / 管理页让位，不然主区还盖着、换了也看不见。
      leavePages();
      resetTo(next);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 来自 useMainPages 的 useCallback([])，引用稳定
  }, [resetTo]);
  // Alt/Option+Shift+↓ 跳到下一个待批准、提问或出错的会话（二期 #5，leader 定：按侧栏顺序、
  // 循环、不另起视图）。贴纸下线后没有「等待中」聚合入口，多开时挨个点侧栏找谁在等太慢。
  // 侧栏收起时镜像为空，退回后端同一列表现查（默认手动排序，与侧栏没调过排序时一致）。
  // 终端里让位给 shell 的 Alt 组合键，同 Alt+↑/↓。
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (settingsOpenRef.current) return;
      if (!e.altKey || !e.shiftKey || e.ctrlKey || e.metaKey || imeComposing(e) || e.key !== "ArrowDown") return;
      if (document.activeElement?.closest(".managed-terminal")) return;
      e.preventDefault();
      const go = (next: number | null) => {
        if (next == null) {
          setCopyNotice({ text: tRef.current.chat.noPendingSession });
          return;
        }
        leavePages();
        resetTo(next);
      };
      const order = sidebarOrderRef.current;
      if (order.length > 0) {
        const attention = sidebarAttentionRef.current;
        go(nextAttentionSession(order, (id) => attention.has(id), activeSessionRef.current));
        return;
      }
      getLiveSessionsPage("all", null, null, 200)
        .then((page) => {
          const needs = new Set(page.items
            .filter((row) => attentionTone(liveSessionTone(row)))
            .map((row) => row.session.id));
          go(nextAttentionSession(page.items.map((row) => row.session.id), (id) => needs.has(id), activeSessionRef.current));
        })
        .catch(() => {});
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 来自 useMainPages 的 useCallback([])，引用稳定
  }, [resetTo]);
  // 窄窗抽屉里的选中:先收抽屉再切(resetTo 自带同 id 守卫)。稳定引用给 memo 的
  // ChatSidebar 用,理由见 collapseSidebar。
  // 会话列表项按下/悬停即预取首屏（对照 Kimi 的 prefetchMainTranscript）：手机上从按下到
  // 点击生效、桌面上从悬停到点击都有一段空档，先读起来，点进去时多半已在快照里，直接出画面。
  // 已有快照、正在看、已在读的都跳过；读回来时人已经切过去了，就交给 refresh 记快照。
  const prefetchSession = useCallback((id: number) => {
    if (id <= 0 || id === activeSessionRef.current || recallHistory(id) || prefetchPending(id)) return;
    const request = getChatHistory(id, 0);
    trackPrefetch(id, request);
    request.then((next) => {
      if (activeSessionRef.current === id || (next.reset && next.items.length === 0)) return;
      if (next.sessionId !== id) {
        logChatEvent(id, { kind: "foreign_timeline", reason: "response_mismatch", detail: { from: next.sessionId, via: "prefetch" } });
        return;
      }
      rememberHistory(id, {
        history: { ...next, agentModes: next.agentModes ?? [] },
        items: reduceChatEvents([], next.items, true),
        offset: next.offset,
        earliest: next.earliest,
        hasEarlier: next.hasMore,
      });
    }).catch(() => {});
  }, []);
  // 主区的新建会话页 / 会话管理页 / 应用内设置页：开合、入口事件、选会话时让位（chat/useMainPages）。
  const {
    adminOpen, adminStatus, adminWorkspaces, newSessionOpen, newSessionDrop, newSessionOpenRef,
    settingsOpen, settingsRequest, openSettingsPage, closeSettingsPage,
    openAdmin, openAdminDone, openAdminFromOverlay, openAdminFor, closeAdmin, leavePages, selectSession, selectFromOverlay, dropFolder,
  } = useMainPages({
    resetTo,
    closeOverlay: closeOverlaySidebar,
    onBeforeOpenSettings: () => {
      // 隐藏主工作区之前同步记下当前滚动位置，避免 display:none 把 scrollTop 归零；同时收起悬浮弹层。
      savedChatScrollTopRef.current = scrollRef.current?.scrollTop ?? null;
      savedSidebarScrollTopRef.current = chatBodyRef.current?.querySelector<HTMLElement>(".chat-sidebar-list")?.scrollTop ?? null;
      setSwitcherOpen(false);
      setShortcutsOpen(false);
      setModelPickerOpen(false);
      setModeMenu(null);
    },
  });
  settingsOpenRef.current = settingsOpen;
  openSettingsRef.current = openSettingsPage;
  closeSettingsRef.current = closeSettingsPage;
  // 从设置页返回主界面时精确还原消息区与侧栏滚动位置，并在终端视图下触发一次尺寸重算。
  const prevSettingsOpenRef = useRef(settingsOpen);
  useLayoutEffect(() => {
    const wasOpen = prevSettingsOpenRef.current;
    prevSettingsOpenRef.current = settingsOpen;
    if (!wasOpen || settingsOpen) return;
    if (savedChatScrollTopRef.current !== null && scrollRef.current) {
      const node = scrollRef.current;
      const prevBehavior = node.style.scrollBehavior;
      node.style.scrollBehavior = "auto";
      node.scrollTop = savedChatScrollTopRef.current;
      node.style.scrollBehavior = prevBehavior;
    }
    if (savedSidebarScrollTopRef.current !== null) {
      const list = chatBodyRef.current?.querySelector<HTMLElement>(".chat-sidebar-list");
      if (list) list.scrollTop = savedSidebarScrollTopRef.current;
    }
    if (viewRef.current === "terminal") {
      requestAnimationFrame(() => window.dispatchEvent(new Event("resize")));
    }
  }, [settingsOpen]);
  // 新建会话页 / 会话管理页 / 应用内设置页盖住主区时，右侧面板跟着让位（用户实拍 2026-11-09：新建页还挂着上一个
  // 会话的「更改」）。只把可见性压成收起、不卸载：回到会话时终端、浏览器、打开的文件原样还在；
  // 走 visible=false 而不是藏 DOM，面板里的浏览器是原生 webview，只有收起态才会把它藏掉。
  const pageCovered = adminOpen || !!newSessionOpen || settingsOpen;
  const shownPanelState = useMemo(() => (pageCovered ? { ...panelState, visible: false } : panelState), [pageCovered, panelState]);

  // Lead 任务在这里取一次，停靠区（DockWork）和侧边面板的 Lead 页签共用：两边各自轮询的话，
  // 一边作答后另一边要等下一拍才对上。只在用得着时取（对话视图，或面板里开着 Lead 页签），
  // 和原先「停靠区挂着才轮询」一致，终端视图下不白拉。
  // 手机远程页没有右侧面板：页签状态一概不认，停靠区保持原样、不出「在侧边面板打开」。
  const openLeadTab = panelActions.openLead;
  const leadTab = useMemo(() => leadTabLink(panelState, shownPanelState.visible, openLeadTab), [panelState, shownPanelState.visible, openLeadTab]);
  const leadTabOpen = !!leadTab?.open;
  const [leadTaskNow, leadRefresh, leadFailure] = useLeadTask(
    sessionId !== 0 && (view === "chat" || leadTabOpen) ? cwd : null,
    history ? history.ccSessionId ?? null : undefined,
  );
  const leadState = useMemo<LeadTaskState>(() => ({ task: leadTaskNow, refresh: leadRefresh, failure: leadFailure }), [leadTaskNow, leadRefresh, leadFailure]);

  const refresh = useCallback(async () => {
    if (sessionId <= 0 || busyRef.current) {
      // 0(远程未选会话)与负数(冷启动临时 id)都不该停留在加载态——0 漏掉的话
      // 骨架屏占位会永远挂着。
      if (sessionId <= 0) setLoading(false);
      return;
    }
    busyRef.current = true;
    try {
      // 首读若已在列表上预取（按下/悬停时发出），直接接过那一发，不重复读。
      const requested = offsetRef.current;
      const prefetched = requested === 0 ? takePrefetch(sessionId) : undefined;
      const next = await (prefetched ?? getChatHistory(sessionId, requested));
      if (activeSessionRef.current !== sessionId) {
        // 人已经切走：这一发作废。带着消息的才记一行（切会话时常有，空批次不记，免得刷屏），串内容再发生时
        // 能对上「谁的结果晚到了」。
        if (next.items.length > 0) logChatEvent(activeSessionRef.current, { kind: "foreign_timeline", reason: "late_discarded", detail: { from: sessionId, count: next.items.length, via: "poll" } });
        return;
      }
      // 响应里写的会话和请求的不是同一个：一条都不收（O(1) 比较，做空审查 P3）。
      if (next.sessionId !== sessionId) {
        logChatEvent(sessionId, { kind: "foreign_timeline", reason: "response_mismatch", detail: { from: next.sessionId, count: next.items.length, via: "poll" } });
        return;
      }
      // 空批次的 reset 不采信:transcript 暂不可解析(换 profile 的路径切换途中、compaction
      // 重写期间 resolve 不到文件)时,后端会回 reset=true + items=[] + offset 原值。照单清屏
      // 会把整段历史抹掉,而 offset 不回 0,之后只拿增量,历史永久丢失。忽略这一发(消息、
      // offset、agentModes 全都不动),真正的「文件重建」reset 随后必然带全量 items 再来,
      // 到时再清不迟;offset 保持原值也让「文件确实变小」的场景在下一轮触发带内容的 reset。
      // 例外：CLI 撤回了最近几轮（undone，或我们正等着撤回生效——opencode 撤回靠换代重导，
      // 后端不标 undone），撤掉唯一一轮时整读结果确实为空，照单清屏。
      const emptyReset = next.reset && next.items.length === 0 && !next.undone && !undoPendingRef.current;
      const reset = next.reset && !emptyReset;
      if (!emptyReset) {
        setCapabilityOffset(next.offset);
        // hasMore 只有整读那一发才可能为 true，后续增量恒为 false——单独记下来。reset 重读
        // 按这一发重定（撤回后剩下的不满一屏时，「加载更早」不能还挂着）。
        // 桌面的日志会话按自己的时间线窗口判断（快照和往上翻时设），轮询带回的是手机页的窗口。
        if (!next.journal || remoteUi()) {
          if (reset) setHasEarlier(next.hasMore);
          else if (next.hasMore) setHasEarlier(true);
        }
        // 整读（首读/reset 重读）才采信 earliest：增量响应里它无意义（恒 0）。
        if (reset || offsetRef.current === 0) earliestRef.current = next.earliest;
        offsetRef.current = next.offset;
      }
      // 保留旧引用（而非无条件 setHistory）——稳态下这些字段一轮都不变，但 next 每次
      // 都是新对象，无脑 set 会让整个窗口每一轮都重渲染一次。items 已在下面单独短路。
      setHistory((prev) => {
        // mode 只在 transcript 出现新模式记录时随增量返回。普通增量为 null 时保留上次观测；
        // 文件 reset 则必须采信全量重读结果，避免沿用旧 transcript 的状态。
        const updates = next.agentModes ?? [];
        const agentModes = reset || prev?.sessionId !== next.sessionId
          ? updates
          : [...(prev?.agentModes ?? [])];
        if (!reset && prev?.sessionId === next.sessionId) {
          for (const update of updates) {
            const index = agentModes.findIndex((mode) => mode.dimension === update.dimension);
            if (index >= 0) agentModes[index] = update;
            else agentModes.push(update);
          }
        }
        // 刚切成功、还没有新回复的模型由宿主在快照里给出（session_settings::pinned_history_model，最终做空
        // P1/P2），这里照收，前端不另存钉子。
        const merged = { ...next, agentModes };
        return sameHistoryMeta(prev, merged) ? prev : merged;
      });
      // 从头读（offset 0）的这一发就是这个会话的全部内容：此前手上不该有任何消息（看过的会话走快照，
      // offset 不为 0）。真有，就是别处混进来的（串内容事故的兜底之二）——以这一发为准整段替换，并记一行。
      // 日志会话的内容由 chat-journal 推送先到，手上有条目是正常的，不算残留（redteam-3 N5）。
      const journalOwned = next.journal && !remoteUi();
      const leftover = !journalOwned && requested === 0 && timelineRef.current.owner === sessionId ? timelineRef.current.items.length : 0;
      if (leftover > 0) {
        // 残留的出处未知：记下这次是从哪个会话切过来的，以及残留首末两条的时间（不记正文），够对照 transcript 认出是谁的。
        const left = timelineRef.current.items;
        logChatEvent(sessionId, { kind: "foreign_timeline", reason: "first_read_leftover", detail: {
          from: switchedFromRef.current, count: leftover, first: left[0]?.timestamp, last: left[left.length - 1]?.timestamp,
        } });
      }
      const replace = reset || leftover > 0;
      // 内容来自对话日志的会话：桌面订阅 chat-journal 推送拿内容（见下面的 journalRef），这里只收元数据。
      if (!journalOwned) {
        setItemsFor(sessionId, (prev) => next.items.length || replace ? reduceChatEvents(prev, next.items, replace) : prev);
        // reset 整读回来的是全量历史，不是新落盘的内容，计进去同样会误判「答案已送达」。
        if (!reset) tailGrowthRef.current += next.items.length;
      }
      if (!emptyReset) {
        const acks = next.items.filter((item): item is PromptAck => item.type === "prompt_queued");
        if (reset) setQueueAcks(acks);
        else if (acks.length > 0) setQueueAcks((prev) => [...prev, ...acks]);
      }
      setLoading(false);
      setFailed(false);
      failStreakRef.current = 0;
      setSyncLost(false);
      setLoadReason(null);
      // 存储恢复的会话加载成功:解除恢复标记,此后的瞬时失败按普通失败处理。
      if (restoredSessionId === sessionId) restoredSessionId = 0;
    } catch (error) {
      // 远程从 localStorage 恢复的会话可能已被删/归档:恒失败会卡在「读取失败」,
      // 空态与自动拉抽屉都进不去。首败即放弃恢复回「选会话」空态(误伤瞬时网络
      // 抖动可接受——抽屉在场,点回去即可);用户手选的会话不受此影响。
      if (restoredSessionId === sessionId) {
        restoredSessionId = 0;
        try {
          localStorage.removeItem(REMOTE_LAST_SESSION_KEY);
        } catch {
          /* ignore */
        }
        setSessionId(0);
        setLoading(false);
        return;
      }
      setLoading(false);
      setFailed(true);
      setLoadReason({ error });
      failStreakRef.current += 1;
      if (failStreakRef.current >= 3) setSyncLost(true);
    } finally {
      busyRef.current = false;
    }
  }, [sessionId, setItemsFor]);

  // 读取失败时的「立即重试」：轮询本来就在重试，但用户只能干等下一拍（UI 调研 chat #13）。
  const retryNow = <button type="button" className="chat-retry-now" onClick={() => void refresh()}>{t.chat.retryNow}</button>;

  // C-14 收尾：流式刷新已事件驱动（托管会话 pty-output + 后端 transcript 文件 watch
  // 推送 chat-transcript，见下），本定时器降级为最终兜底——事件在窗口重挂间隙丢失、
  // watcher 重建等缝隙靠它补回，故桌面端从 650ms 降到 2s。远程模式没有 Tauri 事件桥，
  // 两条事件通道都收不到，轮询仍是唯一驱动，保持 650ms。单测（MODE==="test"，与
  // DevBadge 同一开关）也保持 650ms：一批历史测试的真实定时器等待是按这个节奏写的。
  const FALLBACK_POLL_MS = remoteUi() || import.meta.env.MODE === "test" ? 650 : 2000;
  // 页面隐藏时跳过、重新可见立即补拉（useVisibleInterval）。换会话时 refresh 换引用，
  // 那一刻也要立刻拉一次——此前靠 effect 依赖 refresh 重跑做到，这里保留同样的行为。
  useEffect(() => {
    void refresh();
  }, [refresh]);
  useVisibleInterval(() => void refresh(), FALLBACK_POLL_MS);

  // 事件驱动的提前刷新（C-14）：两条事件通道共用同一个 200ms 合流窗口——
  // - pty-output：托管会话的输出帧，agent 打印时 transcript 多半同步在写；
  // - chat-transcript：后端 watch 到 transcript 文件写入的推送（真·push），
  //   外部终端会话没有 pty-output，这条是它的实时通道。
  // 把「流式蹦字」的感知节奏压到输出帧粒度；兜底轮询见上。
  const outputRefreshTimerRef = useRef(0);
  const scheduleEventRefresh = useCallback(() => {
    if (outputRefreshTimerRef.current) return; // 合流：高频输出下最多 200ms 一次
    outputRefreshTimerRef.current = window.setTimeout(() => {
      outputRefreshTimerRef.current = 0;
      void refreshRef.current?.();
    }, 200);
  }, []);
  useTauriEvent<{ sessionId: number }>("pty-output", (event) => {
    if (event.payload.sessionId !== activeSessionRef.current) return;
    scheduleEventRefresh();
    for (const onOutput of ptyOutputListenersRef.current) onOutput();
  });
  useTauriEvent<{ sessionId: number }>("chat-transcript", (event) => {
    if (event.payload.sessionId !== activeSessionRef.current) return;
    scheduleEventRefresh();
  });
  // T-14：外部同步终端（attach）与对话窗同写同一 PTY，输入无互斥。在线状态初值由
  // ManagedTerminal 的快照回报（onExternalViewers），实时增删走后端推送的这个事件；
  // 对话页据此在 composer 上方挂「两边同时输入会交错」的提示。
  const [externalViewersOnline, setExternalViewersOnline] = useState(false);
  useEffect(() => setExternalViewersOnline(false), [sessionId]);
  useTauriEvent<{ sessionId: number; online: boolean }>("pty-external-viewers", (event) => {
    if (event.payload.sessionId === activeSessionRef.current) {
      setExternalViewersOnline(event.payload.online);
    }
  });
  const refreshRef = useRef(refresh);
  refreshRef.current = refresh;
  useEffect(() => () => window.clearTimeout(outputRefreshTimerRef.current), []);

  // 对话日志（宿主写、chat-journal 推送）：适配器写日志的对话会话，内容只从这里来，不再读 CLI 会话文件。
  // 先拿快照，之后每收到一批就按条目 id 合并；漏了批次（游标对不上）用 since 补齐。手机页没有事件
  // 通道：兜底轮询带回的游标比手里新时用 since 补（下面 journalCursor），时间线与桌面同一套。
  const journalLive = !!history?.journal && history.sessionId === sessionId;
  const journalRef = useRef<JournalTimeline | null>(null);
  const [journalReady, setJournalReady] = useState(false);
  // 日志里有在跑的回合：宿主发出 prompt 时立刻写回合行并推送，比轮询带回的会话状态早一两秒。
  // 对话会话判断「回合在跑、这句该排队」用它补上那段空档（真机：发出后马上再发一句，第二句没进排队卡片）。
  const [journalTurnRunning, setJournalTurnRunning] = useState(false);
  const journalTurnRunningRef = useRef(false);
  // 日志条目原样（新时间线 JournalTranscript 只读它）；下面换算出的 items 留给导航、计划面板这些按 ChatItem 读的地方。
  const renderJournal = useCallback((timeline: JournalTimeline) => {
    if (journalRef.current !== timeline || activeSessionRef.current !== timeline.sessionId) return;
    const list = timeline.list();
    setJournalList(list);
    const turnRunning = list.some((item) => item.body.kind === "turn" && item.body.state === "running");
    journalTurnRunningRef.current = turnRunning;
    setJournalTurnRunning(turnRunning);
    const items = journalToChatItems(list);
    setItemsFor(timeline.sessionId, (prev) => reduceChatEvents(prev, items, true));
  }, [setItemsFor]);
  const catchUpJournal = useCallback(async (timeline: JournalTimeline) => {
    try {
      const batch = await chatJournalSince(timeline.sessionId, timeline.cursor);
      if (timeline.apply(batch) === "applied") renderJournal(timeline);
    } catch {
      // 补不上就等下一批或兜底轮询发现游标落后再补。
    }
  }, [renderJournal]);
  useEffect(() => {
    setJournalList(null);
    if (!journalLive) {
      journalRef.current = null;
      journalTurnRunningRef.current = false;
      setJournalTurnRunning(false);
      return;
    }
    const timeline = new JournalTimeline(sessionId);
    journalRef.current = timeline;
    setJournalReady(false);
    let retry: number | undefined;
    const load = () => {
      chatJournalSnapshot(sessionId)
        .then((batch) => {
          if (journalRef.current !== timeline) return;
          const result = timeline.apply(batch);
          if (result !== "ignored") renderJournal(timeline);
          if (result === "gap") void catchUpJournal(timeline);
          // 长会话只读了尾部一页：顶上给「加载更早」（6.14）。
          setHasEarlier(timeline.hasMore);
          setJournalReady(true);
          setLoading(false);
        })
        // 读库失败（锁、IO）：隔一秒再取，不让页面一直空着。
        .catch(() => {
          if (journalRef.current === timeline) retry = window.setTimeout(load, 1000);
        });
    };
    load();
    return () => {
      window.clearTimeout(retry);
      if (journalRef.current === timeline) journalRef.current = null;
    };
  }, [journalLive, sessionId, renderJournal, catchUpJournal]);
  useTauriEvent<JournalBatch>("chat-journal", (event) => {
    const timeline = journalRef.current;
    if (!timeline) return;
    const result = timeline.apply(event.payload);
    if (result === "applied") renderJournal(timeline);
    else if (result === "gap") void catchUpJournal(timeline);
  });
  // 兜底轮询带回的游标（history.offset 借来记日志游标）比手里的新：推送丢过，补齐。
  const journalCursor = history?.journal ? history.offset : 0;
  useEffect(() => {
    const timeline = journalRef.current;
    // 快照还没回来时不补：快照本身就是全量，和它并发的 since(0) 会和它抢先后。
    if (timeline?.ready && journalCursor > timeline.cursor) void catchUpJournal(timeline);
    // journalReady：轮询早于快照带回了最终游标时，快照到了也要补一次。
  }, [journalCursor, journalReady, catchUpJournal]);

  useEffect(() => {
    if (sessionId >= 0) return;
    let cancelled = false;
    const resolve = () => managedTerminalBinding(sessionId).then((id) => {
      if (cancelled || !id) return;
      // 复制出来的会话认领成真 id：注入 effect 只认这一条（不再有接续链可凭）。
      if (handoffRef.current?.tempId === sessionId) handoffRef.current.realId = id;
      resetTo(id, true);
    }).catch(() => {});
    void resolve();
    const timer = window.setInterval(() => void resolve(), 250);
    return () => { cancelled = true; window.clearInterval(timer); };
  }, [resetTo, sessionId]);

  // 打开/切换会话时用会话日志重建一次待办。hook 只在 meowo 在场时才捕获得到待办，
  // 中途启动、hook 漏接、早先解析有误（状态别名不认识）都会让 DB 与真实清单脱节，
  // 而 agent 自己的日志一直是对的。一次有界读，不进历史轮询。
  useEffect(() => {
    if (sessionId <= 0) return;
    void refreshSessionTodos(sessionId).catch(() => {});
    // 模型与思考档位同理：kimi 的这两项平时由 Stop hook 读会话日志落库（hook 跑的是安装目录
    // 的 reporter），会话打开时还没走到那一步就是空的——模型钮只剩别名末段、菜单里没有
    // 「思考」行（用户实拍）。打开时自己读一次，下一轮历史轮询即带上。claude 走 statusline，
    // 这里读不到任何东西，不写库。
    void refreshSessionModel(sessionId).catch(() => {});
  }, [sessionId]);

  useEffect(() => {
    let un: (() => void) | undefined;
    let cancelled = false;
    // 被带去某个会话（点卡片、通知、新会话 reveal）时新建页 / 管理页让位。
    listen<number>("chat-session-changed", (event) => {
      leavePages();
      resetTo(event.payload);
    }).then((fn) => {
      if (cancelled) fn(); else un = fn;
    }).catch(() => {});
    return () => { cancelled = true; un?.(); };
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 来自 useMainPages 的 useCallback([])，引用稳定
  }, [resetTo]);

  // 会话的进程被就地换了一个（切账号把会话重启到新账号、Kimi 与 Antigravity 重启续接切模型，都发 pty-restarted）：
  // 上一个进程留下的东西作废。此前只有终端视图听这条事件，对话页不知道进程换了代：旧进程被杀时挂着的审批
  // 留下一条「该审批已在别处处理或已过期」，一直挂在新进程的画面上（用户实拍 2026-11-15）；旧进程屏幕上认出的
  // 卡与它的收起条同理。手机页收不到宿主事件，靠上面「新卡到来时清掉」那一条兜底。
  clearEndedNoticeRef.current = () => setSendErrorText((current) => (isApprovalEndedNotice(current, tRef.current) ? "" : current));
  processRestartedRef.current = () => {
    clearEndedNoticeRef.current();
    setDismissedAttention(null);
    setTerminalAttention(null);
  };
  useEffect(() => {
    let un: (() => void) | undefined;
    let cancelled = false;
    listen<{ sessionId: number }>("pty-restarted", (event) => {
      if (event.payload.sessionId === activeSessionRef.current) processRestartedRef.current();
    }).then((fn) => {
      if (cancelled) fn(); else un = fn;
    }).catch(() => {});
    return () => { cancelled = true; un?.(); };
  }, []);

  // 题面的轮询兜底在 useApprovalChannel 的 pendingInteraction 合并轮询里（同一次 IPC
  // 取审批 + 题面）。兜底过期：识别一直没就绪、用户已在终端答完的情况下，别让展示卡挂一辈子。
  // 题面卡消失（过期/收起/会话切换）时排队的答案一并作废——没有卡背书的按键不许落。
  //
  // dismiss 后端待处理表只允许「本窗口真的展示过这张卡、且卡在同一会话上消解」时发：
  // 会话切换/挂载也会把 structuredQuestion 置 null，但那不是「问题了结」——若此时按新
  // sessionId 无条件 dismiss，会把目标会话里挂着的题面（超出 3s 领养窗口、要靠轮询兜底
  // 才能取到的那种）从后端待处理表里抹掉，题面卡永远不出现，用户只能回终端作答。
  const shownQuestionSessionRef = useRef<number | null>(null);
  // 这一次的置空是「仅收起」而不是「了结」（见 collapseQuestion）。
  const collapsingQuestionRef = useRef(false);
  useEffect(() => {
    if (!structuredQuestion) {
      setQueuedAnswers(new Map());
      // 卡已消解：清掉领养 ref；仅当消解发生在展示卡的同一会话上（= 过期/收起/答完，
      // 而非切会话）才清后端待处理表，防止切走再切回时弹幽灵卡。
      lastInteractiveQuestionRef.current = null;
      const shownSid = shownQuestionSessionRef.current;
      shownQuestionSessionRef.current = null;
      // 收起路径例外（见 collapseQuestion）：挂起没了结，后端表留着，折叠条才判得出活。
      if (shownSid != null && shownSid === sessionId && sessionId > 0 && !collapsingQuestionRef.current) {
        void dismissInteractiveQuestion(shownSid).catch(() => {});
      }
      collapsingQuestionRef.current = false;
      return;
    }
    shownQuestionSessionRef.current = structuredQuestion.sessionId;
    // 作答卡不吃 180s 过期：broker 一直挂着等作答；交还终端后回答能力随轮询翻
    // false，本 effect 因对象更换重跑，展示卡的 180s 从那一刻起算。
    if (runtimeRequestBrokerLive(structuredQuestion)) return;
    const timer = window.setTimeout(() => {
      setStructuredQuestion(null);
      // 过期不能只是凭空消失（用户离开一会儿回来，分不清是自己漏点还是超时）——
      // 说清卡去哪了、该去哪继续。
      // 表单在终端上：给看终端画面的出口（桌面去终端页，手机就地展开画面与按键）。
      setSendError(remoteUi() ? t.chat.questionExpiredRemote : t.chat.questionExpired, { terminal: true });
    }, 180_000);
    return () => window.clearTimeout(timer);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 来自 useApprovalChannel 的 useState setter 与 ref，引用稳定
  }, [structuredQuestion, sessionId, t]);
  // 作答卡不显示倒计时：提问不限时（用户要求 2026-11-09，broker 等待上限见 QUESTION_WAIT_SECS），
  // 一直等到作答、「去终端页」交还或 agent 取消。
  // 「问题已了结」的收卡信号：判定逻辑见 observeTranscriptForDismiss。
  //
  // 计数**必须**读独立累积的 items state，不能读 history.offset/history.items——那两个
  // 字段在 HISTORY_META_EXCLUDED 里，meta 未变时 setHistory 保留旧对象，从它身上读到的
  // 是冻结值，且增量到达时本效果根本不会重跑（sameHistoryMeta 注释里「数据变了界面
  // 不动」事故的第四回，实测踩过：卡永远收不掉）。status 在 meta 内，其变化会换新
  // history 对象，回合结束信号照常送达。
  //
  // 静置期 1.5s：提问自身的 tool_use 先于题面事件落盘、至迟一个事件推送/轮询周期进
  // items，1.5s 足够吸收；真人 Esc 快不过它，快过了还有 180s 兜底过期。
  //
  // 收起后的折叠条也吃这套消解（复核指出）：题面被收起、用户转头去终端答掉时，展示卡
  // 这一档在后端只有 150s TTL 兜底，折叠条会空挂最多 150s，点开是一张已经作废的卡。
  // transcript 一确证回合结束就连折叠条一起撤掉，比等 TTL 准得多。
  const questionTranscriptBaseline = useRef<QuestionDismissTracker | null>(null);
  const watchedQuestion = structuredQuestion ?? dismissedQuestion;
  useEffect(() => {
    questionTranscriptBaseline.current = watchedQuestion
      ? { armAt: Date.now() + 1_500, count: null }
      : null;
  }, [watchedQuestion]);
  useEffect(() => {
    const baseline = questionTranscriptBaseline.current;
    if (!watchedQuestion || !baseline) return;
    // broker 还持有的提问（hook 在等作答、终端里没有表单）不靠推测收卡：transcript 变长、
    // 回合状态都证明不了它了结了，收掉就只剩一张答不了的兜底卡（2026-11-20 实拍：hook 挂了
    // 10 小时）。它的了结以后端终态为准——轮询拿到非 pending 时 useApprovalChannel 会收卡，
    // 折叠条也随 liveQuestionId 变化撤掉。
    if (runtimeRequestBrokerLive(watchedQuestion)) return;
    const observation = {
      // 只数轮询从尾部读到的新条目：「加载更早」往头部前插旧历史也会让 items 变长，
      // 拿 items.length 判「答案已送达」会在用户往上翻的那一刻把挂起中的题面撤掉，
      // 手机只剩「没认出选项」的兜底卡（2026-11-05 实拍：题面 36s 就从后端表里消失，
      // hook 却还挂着）。
      count: tailGrowthRef.current,
      // 提问只可能发生在回合中（UserPromptSubmit 已把状态写成 running，且先于题面事件
      // 落库）；确证离开 running = 回合已结束 = 问题必已了结（作答或取消）。
      // history 未加载时是 **null（未知）** 而非 false——见 observeTranscriptForDismiss。
      running: history ? history.status === "running" : null,
    };
    if (!observeTranscriptForDismiss(baseline, observation, Date.now())) return;
    // 卡还开着就收卡；已经收起成折叠条了就把折叠条撤掉，并把后端待处理表也清干净
    // （收起那次刻意跳过了 dismiss，见 collapseQuestion）。
    if (structuredQuestion) {
      setStructuredQuestion(null);
    } else if (dismissedQuestion) {
      setDismissedQuestion(null);
      if (sessionId > 0) void dismissInteractiveQuestion(sessionId).catch(() => {});
    }
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 来自 useApprovalChannel 的 useState setter 与 ref，引用稳定
  }, [watchedQuestion, structuredQuestion, dismissedQuestion, sessionId, history, items]);

  // 屏幕卡（终端里的审批框、菜单）刚在对话页答完：按键已写进终端，但 transcript 的 pendingReview
  // 要慢一拍才清。这段空档里卡片已收、pendingReview 还在，会冒出一张「去终端处理」的兜底卡闪一下
  // （2026-11-18 用户实拍：Kimi 每张授权卡点完都闪一次）。与 brokerOwnsReview 同理压住兜底，
  // 但屏幕通道没有 broker 的了结信号，再加一个上限：超时仍未清空就放出兜底，免得真卡住时看不到卡。
  const [screenAnswered, setScreenAnswered] = useState(false);
  useEffect(() => {
    if (!screenAnswered) return;
    const timer = window.setTimeout(() => setScreenAnswered(false), SCREEN_ANSWER_GRACE_MS);
    return () => window.clearTimeout(timer);
  }, [screenAnswered]);
  useEffect(() => { setScreenAnswered(false); }, [sessionId]);
  useEffect(() => {
    // transcript 的 pendingReview 比 broker 的实时状态慢一拍。只有历史状态确实清空后，
    // 才重新启用“去终端处理”的兼容提示，避免 GUI 审批完成时闪一下旧提示。
    if (!history?.pendingReview) { setBrokerOwnsReview(false); setScreenAnswered(false); }
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 来自 useApprovalChannel 的 useState setter 与 ref，引用稳定
  }, [history?.pendingReview]);

  // 终端页会把焦点交给 xterm（且 footer 整个卸载，回来的 textarea 是全新节点）；
  // 用户切回对话时把焦点还给输入框。只在「终端 → 对话」的切换沿触发——chat 内的
  // 普通重渲染不动焦点，不打断正在输入的人。
  // 首焦点规则（UI 优化 c3）：开窗、切会话时焦点给 composer。此前焦点停在 body，审批卡挂载时
  // 抢去「说明并拒绝」，开窗就打字的人一个空格点开理由框、回车即误拒。焦点已在别的输入框或
  // 弹层里不动（命令面板、重命名框等自己管焦点）；终端视图焦点归 xterm；手机远程不移焦——
  // 聚焦输入框会弹键盘，WebKit 还把程序化 focus 画成焦点环（mobile m11）。推迟一帧：
  // 命令面板选中会话后先收起自己，再轮到这里判断。
  useEffect(() => {
    if (remoteUi() || sessionId === 0) return;
    const frame = requestAnimationFrame(() => {
      if (viewRef.current !== "chat") return;
      const active = document.activeElement;
      if (active instanceof HTMLElement && active !== document.body
        && (active.tagName === "INPUT" || active.tagName === "TEXTAREA" || active.isContentEditable
          || active.closest("[role=\"dialog\"], [aria-modal=\"true\"]"))) return;
      promptInputRef.current?.focus({ preventScroll: true });
    });
    return () => cancelAnimationFrame(frame);
  }, [sessionId]);
  const prevViewRef = useRef(view);
  useEffect(() => {
    const prev = prevViewRef.current;
    prevViewRef.current = view;
    if (view === "chat" && prev === "terminal") promptInputRef.current?.focus();
  }, [view]);

  // 输入框随内容长高（上限与 CSS max-height:150px 对齐）：rows=1 + min-height 曾把高度
  // 钉死不动，max-height 是死代码——写 5 行提示词只能在 3 行可视高的框里内部滚动。
  // 依赖 prompt 而非 onChange：清空发送、恢复草稿等程序化赋值也要跟着缩/涨。
  // 展开编辑（对照 Kimi「展开输入框进行多行编辑」）：长提示词在 150px 的框里只能内部滚着改，
  // 展开后编辑区拉高到约半屏。内容写长了才给展开钮；清空（发送后）自动收回。
  const [composerExpanded, setComposerExpanded] = useState(false);
  const promptLong = prompt.split("\n").length >= 4 || prompt.length > 300;
  useEffect(() => { if (!prompt) setComposerExpanded(false); }, [prompt]);
  useEffect(() => {
    const el = promptInputRef.current;
    if (!el) return;
    el.style.height = "auto";
    const cap = composerExpanded ? Math.min(Math.round(window.innerHeight * 0.55), 560) : 150;
    // 展开态直接给满高度，空行少时也是一块完整的编辑区，不是只长一点点。
    el.style.height = `${composerExpanded ? cap : Math.min(el.scrollHeight, cap)}px`;
  }, [prompt, view, composerExpanded]);

  /// 向上翻一屏被首读裁掉的更早消息，并保持用户当前看的那一行不动。
  /// 增量翻页：before = 当前窗口首行字节（earliestRef），后端只解析还没展示过的那段，
  /// 长会话反复上翻不再是整文件重读；翻到文件头（hasMore=false）后按钮消失，可点次数不限。
  /// 直接前插 items 会让滚动位置塌到顶部——记下加载前的 scrollHeight，补回增量即可。
  /// 与轮询共用 busyRef：两者都会写 items，交叉执行时先返回的一方会被后返回的
  /// 覆盖——轮询刚追加的新消息会被这里的前插抹掉（下一轮才补回来，表现为闪烁）。
  const loadEarlier = async () => {
    if (loadingEarlier || busyRef.current) return;
    busyRef.current = true;
    setLoadingEarlier(true);
    setEarlierError(false);
    const el = scrollRef.current;
    const prevHeight = el?.scrollHeight ?? 0;
    const prevTop = el?.scrollTop ?? 0;
    try {
      const timeline = journalRef.current;
      if (timeline) {
        // 桌面的日志会话：按时间线的窗口下沿取前一页，前插（6.14）。
        if (timeline.floor === null) { setHasEarlier(false); return; }
        const batch = await chatJournalSnapshot(sessionId, timeline.floor);
        if (journalRef.current !== timeline || activeSessionRef.current !== sessionId) return;
        timeline.prepend(batch);
        setHasEarlier(timeline.hasMore);
        renderJournal(timeline);
      } else {
        const page = await getChatHistory(sessionId, 0, undefined, earliestRef.current);
        if (activeSessionRef.current !== sessionId) {
          if (page.items.length > 0) logChatEvent(activeSessionRef.current, { kind: "foreign_timeline", reason: "late_discarded", detail: { from: sessionId, count: page.items.length, via: "earlier" } });
          return;
        }
        if (page.sessionId !== sessionId) {
          logChatEvent(sessionId, { kind: "foreign_timeline", reason: "response_mismatch", detail: { from: page.sessionId, count: page.items.length, via: "earlier" } });
          return;
        }
        // 前插：本屏是现有头部之前的一段。两条 reduce 接缝处的相邻去重（同戳同文 user_text
        // 等）由 reduceChatEvents 的既有规则顺带处理。
        // 与轮询共用 busyRef，此处 items 闭包就是当前值，可以先算合并结果再一次性落。
        const merged = reduceChatEvents(reduceChatEvents([], page.items, true), items, false);
        setItemsFor(sessionId, merged);
        // 前插的是旧消息，不算未读：未读快照同步抬高，否则「加载更早」会把徽章灌大。
        // 增量按 countsAsUnseen 同一口径数，与徽章计数一致。
        if (awayCountRef.current !== null) {
          awayCountRef.current += merged.filter(countsAsUnseen).length - items.filter(countsAsUnseen).length;
        }
        earliestRef.current = page.earliest;
        setHasEarlier(page.hasMore);
      }
      // 跳过一次自动吸底，否则用户会被弹回最新消息。
      followRef.current = false;
      requestAnimationFrame(() => {
        const node = scrollRef.current;
        if (!node) return;
        // 保位是程序化定位：必须瞬移，smooth 会把「保持原位」动画成一次上下滑动。
        const behavior = node.style.scrollBehavior;
        node.style.scrollBehavior = "auto";
        node.scrollTop = prevTop + (node.scrollHeight - prevHeight);
        node.style.scrollBehavior = behavior;
        // 按落位重算吸底状态。内容不足一屏时 scrollTop 仍是 0，不会有 scroll 事件来
        // 恢复 followRef，漏掉这一步会让之后的新消息再也不自动滚到底。
        const at = node.scrollHeight - node.scrollTop - node.clientHeight <= ANCHOR_PX;
        followRef.current = at;
        setAtBottom(at);
      });
    } catch {
      // 失败不清空已有消息：按钮复原可再点，旁边挂一行错误文案说清刚才失败了
      // （此前静默吞掉，用户只能以为是自己没点上）。
      setEarlierError(true);
    } finally {
      busyRef.current = false;
      setLoadingEarlier(false);
    }
  };

  // loadEarlier 每轮重建（它吃 items 的最新引用），观察者只建一次，靠这份 ref 取当下
  // 那一版——否则闭包里留着首帧的 items，前插会把刚追加的新消息整批丢掉。
  const loadEarlierRef = useRef(loadEarlier);
  loadEarlierRef.current = loadEarlier;
  // 顶部哨兵：滚到离顶不到 200px 就把更早的一段补上，不用等人去点按钮（阈值与 Kimi
  // ChatPane 的 rootMargin 同值）。只在「人已离开底部」时翻页——贴着底部说明正在读最新
  // 消息，不打扰。按钮保留作兜底（无 IntersectionObserver 的环境仍能手点）。
  useEffect(() => {
    const node = earlierSentinelRef.current;
    if (!node || typeof IntersectionObserver !== "function" || earlierError) return;
    const observer = new IntersectionObserver((entries) => {
      if (!entries.some((entry) => entry.isIntersecting)) return;
      if (!hasEarlier || loadingEarlier || loading || followRef.current) return;
      void loadEarlierRef.current();
    }, { root: scrollRef.current ?? null, rootMargin: "200px 0px 0px 0px" });
    observer.observe(node);
    return () => observer.disconnect();
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 来自聊天滚动 hook 的 ref 对象，引用稳定
  }, [hasEarlier, loadingEarlier, earlierError, loading]);

  // 面板终端里有程序在跑或设置页团队子页有未保存改动时先拦截（标题栏按钮与系统原生关闭都经过这里，见 windowClose.ts）。
  const close = useGuardedWindowClose(t, {
    active: settingsOpen,
    canClose: () => {
      if (!settingsTeamDirtyRef.current) return true;
      settingsTeamHoldRef.current?.();
      return false;
    },
  });
  // Ctrl+K 命令面板的命令清单（U1-14，UI 优化 #53 补面板/模型/权限/PR/打开方式）：每条都映射到
  // 窗口已有动作，不发明新能力。清单本身见 chat/paletteCommands（纯函数，单测钉住）。
  const paletteCommands = buildPaletteCommands(t, {
    remote: remoteUi(),
    hasCwd: !!cwd,
    isRepo: !!effectiveSummary?.isRepo,
    panelVisible: panelState.visible,
    // 与底栏模型按钮的可用条件同口径（见下方 .chat-model-select）。
    canSwitchModel: modelPresets.length > 0 || !!modelMenuCommand || switchTargets.length > 0,
    canSwitchPermission: !!permissionDimension,
    terminal: caps.terminal,
    pullRequest: titlePullRequest,
    openers: folderOpeners,
  });
  const runPaletteCommand = (id: string) => {
    switch (id) {
      case "new-session": void openNewSessionWindow().catch(() => {}); break;
      case "view-chat": rememberViewPref("chat"); setView("chat"); break;
      case "view-terminal": rememberViewPref("terminal"); setView("terminal"); break;
      case "toggle-sidebar": toggleSidebarRef.current(); break;
      case "focus-search": focusSidebarSearch(); break;
      case "search-transcript": setSearchOpen(true); break;
      // 终端视图下对话滚动区只是 hidden 未卸载，跳底仍是有效动作。
      case "jump-latest": jumpToLatest(); break;
      case "show-shortcuts": setShortcutsOpen(true); break;
      case "open-settings": openSettingsPage(); break;
      // 面板类与快捷键监听调同一组动作（见上方面板快捷键 useEffect）。
      case "panel-toggle": panelActions.toggle(); break;
      case "panel-changes": panelActions.openDiff(); break;
      case "panel-files": panelActions.toggleFiles(); break;
      case "panel-browser": panelActions.newBrowser(); break;
      case "panel-terminal": panelActions.toggleTerminal(); break;
      case "panel-next-tab": panelActions.cycle(1); break;
      // 模型与权限：等于点一下底栏那颗按钮（开菜单、或无菜单时按一次轮换），语义与禁用态全随按钮走。
      // 按钮在弹层关掉之后才点：AppModal 卸载时焦点已归还，菜单的焦点管理不被打断。
      case "switch-model": modelButtonRef.current?.click(); break;
      case "switch-permission": permissionButtonRef.current?.click(); break;
      case "open-pr": if (titlePullRequest) void openLink(titlePullRequest.url).catch(() => {}); break;
      default:
        if (id.startsWith(OPEN_WITH_PREFIX) && cwd) openFolderWith(cwd, id.slice(OPEN_WITH_PREFIX.length), setSendError, t.locale);
    }
  };
  /// 发送类动作的公共守卫:sending 置位/清错 → 终端占用检查 → 确保可写终端 → 执行 body,
  /// 统一 catch/收尾。sendText/sendWithClipboardImages/changeMode 三个入口共用——门控语义
  /// (新增不可写原因、needsTakeover 复位时机)只需改这一处,不会漏出某条不检查占用的路径。
  ///
  /// detached:正文消息的发送（见 sendQueueRef / createSendQueue）。不占输入框的 sending、不拿 sendLockRef
  /// (同会话的串行由发送链保证)；切走会话后照样写完，界面副作用仍只落在正在看的会话上。
  const withSendGuard = async (body: () => Promise<boolean>, { detached = false }: { detached?: boolean } = {}): Promise<boolean> => {
    const current = isCurrentOperation();
    if (detached) {
      // 还在这个会话上时，其它发送类动作（切模式、撤回）占着终端就别插进去。
      if (current && (sendLockRef.current || interruptLockRef.current)) return false;
    } else if (!current || sendLockRef.current || interruptLockRef.current || sendQueueRef.current.busy(sessionId)) {
      return false;
    }
    const token = Symbol();
    if (!detached) {
      sendLockRef.current = token;
      setSending(true);
    }
    if (current) {
      setSendError("");
      setSoftPromptNotice(false);
      setUndoNotice(false);
      nativeDraft.dismiss();
      setNeedsTakeover(false);
    }
    const alive = () => detached || isCurrentOperation();
    const blocked = () => (isCurrentOperation() ? interactionBlockedRef.current : blockedAfterLeave());
    try {
      // 上次发图失败的残图:能识别 composer 的 agent 在发送前自动清掉再继续(用户要求:
      // 别拦着让人去终端手动清);识别不了的才退回拦截。清理要写终端,放在占用检查之后。
      const partialDraft = partialImageDraftsRef.current.has(sessionId);
      const autoClear = partialDraft && chatUi?.composer?.stash && chatUi.clipboard_image_paste
        ? { stash: chatUi.composer, marker: chatUi.clipboard_image_paste } : null;
      if (partialDraft && !autoClear) {
        if (isCurrentOperation()) setSendError(t.chat.imagePasteUnconfirmed);
        return false;
      }
      if (blocked()) {
        if (isCurrentOperation()) {
          terminalEverShownRef.current = true;
          if (!terminalAttention && terminalReview && !approval && !brokerOwnsReview) setSoftPromptNotice(true);
          setSendError(blockedMessage());
        }
        return false;
      }
      // 题面识别失败不能解除已知的待批状态：正文后的Enter可能落到原生审批默认项。
      if (current && !terminalAttention && terminalReview && !approval && !brokerOwnsReview) {
        setSoftPromptNotice(true);
        setSendError(blockedMessage());
        return false;
      }
      if (!await ensureWritableTerminal(detached) || !alive()) return false;
      if (blocked()) {
        if (isCurrentOperation()) setSendError(blockedMessage());
        return false;
      }
      if (autoClear) {
        // 残图清理写的是发起会话的终端，切走了也照做（正文消息切走不中断）；提示只落在正在看的会话。
        if (!await clearPartialImageDraft(sessionId, autoClear.stash, autoClear.marker) || !alive()) {
          if (isCurrentOperation()) setSendError(t.chat.imagePasteUnconfirmed);
          return false;
        }
        partialImageDraftsRef.current.delete(sessionId);
        if (isCurrentOperation()) setImageDraftBlocked(false);
      }
      return await body();
    } catch (error) {
      // 切走后再报错会把错误横幅挂到别的会话上;只对仍在看的发起会话落错。
      if (isCurrentOperation()) failWithError(error);
      return false;
    } finally {
      // 同理:切走后别用旧路径的收尾去动新会话的 sending(新会话的发送态归它自己管,
      // 切换瞬间已由 resetTo 归零)。仍在发起会话上才清。
      if (sendLockRef.current === token) sendLockRef.current = null;
      if (!detached && isCurrentOperation()) setSending(false);
    }
  };
  /// 已切走的会话：用切走那一刻记下的判定；又切回来了就用实时的。
  const blockedAfterLeave = () => (activeSessionRef.current === sessionId
    ? interactionBlockedRef.current
    : leftBlockedRef.current.get(sessionId) ?? false);
  /// 回车前复核(见 submitToTerminal 的 abortIf):正文落下后、回车发出前,交互提示
  /// 恰好弹出的话,这个回车会替用户回答它——命中就中止提交。
  const attentionAbort = () => !isCurrentOperation() ? t.chat.sendSessionChanged
    : interactionBlockedRef.current ? blockedMessage() : null;
  /// 正文消息的回车前复核：切走会话不再算中止理由（用户要求切走也照发），只看发起会话
  /// 是不是弹出了交互提示——回车会替用户回答它。
  const detachedAbort = () => (isCurrentOperation() ? interactionBlockedRef.current : blockedAfterLeave())
    ? blockedMessage() : null;
  /// 恢复/接管的完成时刻:险区窗口内(RESUME_VERIFY_WINDOW_MS)的发送做写后回显验证。
  const resumedAtRef = useRef(0);
  /// 写正文前把终端从子代理视图切回主会话：对话页代表主会话，停在子代理视图时写进去的话
  /// 会被子代理收走（用户实拍：输入框「Message @general-purpose…」，消息挂「未确认送达」）。
  /// 返回 false = 切不回且这次还没提示过，调用方不写，消息退回输入框、横幅给一键切回。
  /// 必须在暂存草稿之前：视图里的上边框挂着子代理描述，暂存认不出 composer。
  /// strict：中断、撤回这类按键写入，看过提示也不照发——视图里 Esc 中断的是被看的子代理，
  /// `/rewind` 进的是子代理的 composer（做空第二轮 B），切不回就一律不写。
  const leaveSubagentViewBeforeWrite = async (strict = false): Promise<boolean> => {
    const spec = chatUi?.subagent_view;
    const composer = chatUi?.composer;
    if (!spec || !composer) return true;
    const result = await leaveSubagentView({
      screen: () => managedTerminalScreen(sessionId),
      write: (data) => writeManagedTerminal(sessionId, data),
    }, spec, composer);
    const shown = subagentStuckRef.current;
    if (result.ok) {
      subagentStuckRef.current = null;
      if (isCurrentOperation()) setSubagentStuck(null);
      return true;
    }
    if (!strict && shown && shown.sid === sessionId && shown.name === result.name) return true;
    subagentStuckRef.current = { sid: sessionId, name: result.name };
    // 这条走的是单独的横幅，不经错误条，日志要自己写。子代理的名字不落日志。
    logChatEvent(sessionId, { kind: "send_blocked", reason: "subagent_view_stuck" });
    if (isCurrentOperation()) setSubagentStuck({ sid: sessionId, name: result.name });
    return false;
  };
  /// 横幅上的「切回主会话」：再走一遍切回，成功即收起横幅。
  const retryLeaveSubagentView = () => withSendGuard(async () => {
    subagentStuckRef.current = null;
    return leaveSubagentViewBeforeWrite();
  });
  /// 发送一段文本到会话（消息正文与斜杠命令共用）。返回是否真的送达。
  const preserveNativeDraftBeforeWrite = async () => {
    const partial = outgoingStore.get(sessionId).filter((entry) => entry.bodyWritten && entry.phase === "uncertain");
    // 清出来的若是上一条没提交成的正文（Meowo 自己写进去的残稿），不当成用户的草稿搬进输入框。
    const prepared = await nativeDraft.tidy(partial.map((entry) => entry.text));
    // 上一条的正文可能还停在终端输入框里：没能确认输入框是空的就不再写一遍。
    if (partial.length && chatUi?.composer && prepared.kind === "clean" && !prepared.verified) throw new Error("terminal/composer_partial");
    // 只解除“原生残稿仍在”的阻挡，不把空框当作模型已消费；原文回执继续独立对账。
    for (const entry of partial) outgoingStore.settle(entry.id, { bodyWritten: false });
  };
  const sendText = (content: string, submitInput: SubmitInput = "\r", detached = false, onBodyWritten?: () => void): Promise<boolean> => withSendGuard(async () => {
    const verify = Date.now() - resumedAtRef.current < RESUME_VERIFY_WINDOW_MS
      // 回显没来多半是终端停在恢复确认 / 启动询问上：同启动类报错，错误条给看终端画面的出口。
      ? { message: rememberStartupFailure(t.chat.sendEchoTimeout) }
      : undefined;
    if (!await leaveSubagentViewBeforeWrite()) return false;
    await preserveNativeDraftBeforeWrite();
    await submitToTerminal(sessionId, content, detached ? detachedAbort : attentionAbort, verify, submitInput, onBodyWritten);
    return true;
  }, { detached });
  /// 撤回等待期间为 true：refresh 据此采信「撤掉唯一一轮」的空重灌。
  const undoPendingRef = useRef(false);
  /// 撤回某条用户消息及之后的内容（对照 Kimi 用户消息上的「撤回」）：发插件声明的撤回命令，
  /// 带参的（kimi `/undo N`）N = 这条起往后的非插话用户消息数（CLI 不把插话算一轮）；不带参的
  /// （opencode）一次一轮，只有最后一条可撤；菜单式的（claude `/rewind`）在菜单里上移 N 格。
  /// 生效以 transcript 为准——这条消息从对话里消失才算成，再把原文放回输入框；屏幕上的拒绝行
  /// 原样报给用户。菜单式撤回不写 transcript，以屏幕为准，成功后本地收掉被撤的消息（下一条
  /// 消息落盘时读取层按分叉收回，与本地一致）。
  const undoFrom = async (id: string, text: string, confirmed = false) => {
    const control = chatUi?.undo;
    if (!control) return;
    if (toneRef.current === "running") { setSendError(t.chat.undoBusy); return; }
    const list = itemsRef.current;
    const index = list.findIndex((item) => item.id === id);
    if (index < 0) return;
    const turns = list.slice(index).filter((item) => item.type === "user_text" && !item.interjected && !item.to_agent).length;
    if (turns === 0) return;
    if (!control.count_arg && !control.menu && turns !== 1) return;
    const yes = confirmed || await appConfirm(undoConfirmMessage(t, control), { title: t.chat.undoTitle, danger: true, confirmLabel: t.chat.undoConfirmLabel });
    if (!yes || !isCurrentOperation()) return;
    // 终端协议在 chat/undoTerminal；这里只管界面：收掉本地消息、原文放回输入框、按结局报错。
    await withSendGuard(async () => {
      // `/rewind` 写进子代理视图会进子代理的 composer：先切回，切不回不撤（横幅说明）。
      if (!await leaveSubagentViewBeforeWrite(true)) return false;
      const outcome = await performUndo({
        sessionId,
        control,
        turns,
        text,
        composer: chatUi?.composer,
        attentionAbort,
        isCurrent: isCurrentOperation,
        stillHas: async () => {
          await refreshRef.current?.();
          return itemsRef.current.some((item) => item.id === id);
        },
        // 终端输入框里原有的草稿：接在对话页输入框已有内容后面，撤回成功与否都不丢。
        onDraftMoved: (draft) => setPrompt((current) => current.trim() ? `${current}\n\n${draft}` : draft),
        onUndone: () => {
          // 菜单式撤回不写 transcript：本地先收掉被撤的消息（下一条落盘时读取层按分叉收回）。
          if (control.menu) {
            setItemsFor(sessionId, (current) => {
              const at = current.findIndex((item) => item.id === id);
              return at < 0 ? current : current.slice(0, at);
            });
          }
          // 输入框里已有草稿就接在原文后面，不覆盖用户正在写的东西。
          setPrompt((current) => current.trim() ? `${text}\n\n${current}` : text);
        },
        onPending: (pending) => { undoPendingRef.current = pending; },
      });
      // 撤回没成或没确认：原因用结局的代码，CLI 拒绝时的那行原文不落日志。
      if (outcome.kind !== "done" && outcome.kind !== "stale") logChatEvent(sessionId, { kind: "undo_failed", reason: outcome.kind });
      else if (outcome.kind === "done" && !outcome.clean) logChatEvent(sessionId, { kind: "undo_failed", reason: outcome.retryClear ? "input_residue" : "input_unreadable" });
      switch (outcome.kind) {
        case "done":
          if (outcome.clean) setUndoNotice(true);
          // 撤回成功，但 CLI 放回它自己输入框的原文没清掉：不清就会拼进下一条消息。Meowo 能再按一次
          // CLI 的清空键（retryClear），不叫用户去终端清（用户 2026-11-10：「不要让用户去终端去清除」）。
          else if (!outcome.retryClear) setSendError(t.chat.undoInputUnreadable, { terminal: true });
          else {
            const { retryClear } = outcome;
            setSendError(t.chat.undoInputResidue, {
            retryLabel: t.chat.undoClearInput,
            retry: () => void withSendGuard(async () => {
              if (await retryClear()) { setUndoNotice(true); return true; }
              setSendError(t.chat.undoInputUnreadable, { terminal: true });
              return false;
            }),
            terminal: true,
            });
          }
          promptInputRef.current?.focus();
          return true;
        // 终端输入框里有草稿、没能自动清空：什么都还没撤，原样再来一次是安全的（不再弹确认，
        // 用户刚确认过）。
        case "composer_busy": setSendError(t.chat.undoComposerBusy, { retry: () => void undoFromRef.current(id, text, true), terminal: true }); return false;
        case "mismatch": setSendError(t.chat.undoMenuMismatch); return false;
        case "rejected": setSendError(t.chat.undoRejected(outcome.line)); return false;
        // 没等到撤回生效：命令已经发出，可能只是 CLI 慢，重试有撤两轮的风险，只给看终端画面。
        case "unconfirmed": setSendError(t.chat.undoUnconfirmed, { terminal: true }); return false;
        case "stale": return false;
      }
    });
  };
  const undoFromRef = useRef(undoFrom);
  undoFromRef.current = undoFrom;
  const sendTextRef = useRef(sendText);
  /// 对话会话里卡片（方案卡、表单）以用户身份发的一句：和输入框同一条路——回合在跑（或停止后扣着）先进宿主
  /// 队列，否则在对话里发出（进程停了先重新打开）。终端那条 sendText 要写终端，对话会话没有终端：点了方案卡
  /// 显示「没发出去」，底栏还被带成「接管」（Codex 对话会话实测）。
  const sendChatText = async (text: string): Promise<boolean> => {
    try {
      if (chatQueues && (toneRef.current === "running" || journalTurnRunningRef.current || queueHeldByStop)) {
        if (queueHeldByStop) await promptQueueRelease(sessionId);
        upsertPromptQueue(await promptQueueEnqueue(sessionId, { prompt: text, attachments: [] }));
        await refreshPromptQueue();
        return true;
      }
      await ensureChatOpen();
      await sendAcpPrompt(sessionId, text);
      return true;
    } catch (error) {
      if (isCurrentOperation()) setSendError(formatBackendError(error, t.locale));
      return false;
    }
  };
  sendTextRef.current = caps.hostSend ? sendChatText : sendText;
  // 能撤回的用户消息：当前段（接续的前序段不在这个 CLI 进程的上下文里）、非插话、不是发给子代理的（不算主会话的一轮），且空闲时
  // （kimi 的 /undo 只在空闲可用）。运行中整个置空——流式期间 items 每轮都变，不必跟着重算。
  // 撤回命令不带轮数、也不是菜单式的（opencode）只能撤最近一轮，只挂最后一条。
  const undoAvailable = !!chatUi?.undo && caps.terminal && tone !== "running" && view === "chat";
  const undoStepwise = chatUi?.undo ? !chatUi.undo.count_arg && !chatUi.undo.menu : false;
  const undoableIds = useMemo(() => {
    if (!undoAvailable) return undefined;
    const ids = items.filter((item) => item.type === "user_text" && !item.interjected && !item.to_agent).map((item) => item.id);
    return new Set(undoStepwise ? ids.slice(-1) : ids);
  }, [undoAvailable, undoStepwise, items]);
  // 给对话流里消息用的动作（出错卡「继续」、用户消息「撤回」）。引用保持稳定：用户消息
  // 也读这个 context，每次渲染都换新对象会让所有消息跟着重渲染。
  const rejectedUndo = useMemo(() => rejectedUndoTarget(items, undoableIds), [items, undoableIds]);
  const chatActions = useMemo<ChatActions>(() => ({
    sendText: (text) => sendTextRef.current(text),
    undoFrom: undoableIds ? (id, text) => void undoFromRef.current(id, text) : undefined,
    undoableIds,
    newSession: () => void openNewSessionWindow({ cwd: dirGone ? dirGoneOrigin : cwd, provider }).catch(() => {}),
    undoRejected: rejectedUndo ? () => void undoFromRef.current(rejectedUndo.id, rejectedUndo.text) : undefined,
    fillPrompt: fillPromptText,
  }), [fillPromptText, undoableIds, cwd, provider, rejectedUndo, dirGone, dirGoneOrigin]);
  /// 原生图片附加：逐张把附件写进系统剪贴板 → 发插件声明的粘贴键（claude 的 Ctrl-V、
  /// kimi 在 Windows 上的 Alt+V——发 Ctrl-V 会被它的 composer 无视，真机实拍）让 TUI
  /// 自己读（claude 的 `[Image #N]`、kimi 的 `[image #N (W×H)]`）→ 等第 N 个占位符出现
  /// 再贴下一张，全部落地后提交正文。剪贴板是发送通道的耗材：首次写入前后端自动快照，
  /// 这里 finally 还原。首张尚未粘贴、或已贴的残图确认清干净时才降级到文本路径；清不掉的
  /// 残图必须保留原稿等待人工清理(带着残图降级会重复附图)。
  const sendWithClipboardImages = async (content: string, marker: string, pasteInput: string, images: Attachment[], submitInput: SubmitInput, detached = false, onBodyWritten?: () => void): Promise<"sent" | "fallback" | "blocked"> => {
    let fallbackSafe = false;
    const abort = detached ? detachedAbort : attentionAbort;
    const sent = await withSendGuard(async () => {
      if (!await leaveSubagentViewBeforeWrite()) return false;
      if (typeof submitInput === "function") await submitInput();
      await preserveNativeDraftBeforeWrite();
      // 原生贴图没确认上(占位符超时、剪贴板中途被占):清掉 composer 里贴了一半的残图,
      // 改走文本路径(附图片路径,agent 自己读图)把同一条消息发出去。用户要求「无感」:
      // 原先直接报「图片附加未完成」让人去终端手动清理(2026-10-21 实拍)。残图清不掉
      // (认不出 composer)才退回报错——带着残图降级会重复附图。
      const abandonNativePaste = async (): Promise<boolean> => {
        const stash = chatUi?.composer;
        if (!stash?.stash || !await clearPartialImageDraft(sessionId, stash, marker)) return false;
        await new Promise((resolve) => window.setTimeout(resolve, LATE_IMAGE_GRACE_MS));
        if (!await clearPartialImageDraft(sessionId, stash, marker)) return false;
        partialImageDraftsRef.current.delete(sessionId);
        return true;
      };
      try {
        const outcome = await pasteImagesNatively({
          images: images.map((image) => image.path),
          marker,
          pasteInput,
          io: {
            setClipboardImage: clipboardSetImage,
            write: (data) => writeManagedTerminal(sessionId, data),
            snapshot: (since) => managedTerminalSnapshot(sessionId, since),
          },
          abort,
          abandon: abandonNativePaste,
          onPasteStarted: () => partialImageDraftsRef.current.add(sessionId),
          landingPolls: IMAGE_PASTE_LANDING_POLLS,
          unconfirmed: t.chat.imagePasteUnconfirmed,
        });
        if (outcome === "fallback") { fallbackSafe = true; return false; }
        await submitToTerminal(sessionId, content, abort, undefined, submitInput, onBodyWritten);
        partialImageDraftsRef.current.delete(sessionId);
        return true;
      } finally {
        if (isCurrentOperation()) setImageDraftBlocked(partialImageDraftsRef.current.has(sessionId));
        await clipboardRestore().catch(() => {});
      }
    }, { detached });
    return sent ? "sent" : fallbackSafe ? "fallback" : "blocked";
  };
  /// 确保有一个可写的托管终端；没有就地拉起。返回 false 表示已把原因写进 sendError。
  ///
  /// 关键点：**不再靠前端的 status 猜**「是不是还在外部终端跑着」。status 为 stale 只说明
  /// 一段时间没上报，进程很可能早就没了——而旧逻辑会把这类会话一律拒掉，用户明明可以直接发。
  /// 后端的 `session_agent_alive` 是按 pid 的权威判定，让它来拒：拒了才说明进程真活着，
  /// 这时给出就地接管入口，而不是一句「请自己切到终端页」的死路。
  ///
  /// detached:正文消息的发送(见 withSendGuard)。切走会话后照样拉起终端、等就绪——
  /// 只有接管卡、等待秒数、注意力卡、错误条这些界面提示限于正在看的会话。需要用户拍板的
  /// (外部进程要接管、启动时弹信任/登录提示)切走时没人能确认,返回 false 让消息标发送失败,
  /// 回来点重发会重新走这一趟、提示照常出现。
  async function ensureWritableTerminal(detached = false): Promise<boolean> {
    const alive = () => detached || isCurrentOperation();
    const snapshot = await managedTerminalSnapshot(sessionId);
    // 必须同时 managed:后台会话旁路的快照 active 只代表旁观连接活着,不代表能输入。
    // 曾只看 active,恢复会话被旁路活性短路——托管 PTY 根本没起,之后终端打字全无回显。
    if (snapshot.active && snapshot.managed) return true;
    if (!alive()) return false;
    // capability 查询通常已随 history 完成；用户极快发送时就在这里补等一次，不能因为
    // React 状态尚未落下而漏掉 provider 声明的信任/登录提示。
    const ui = chatUi ?? (provider ? await agentChatUi(provider, cwd, sessionId).catch(() => null) : null);
    // 初始网格取当前 xterm 的 cols/rows：硬编码 100×30 会让 CLI 先按占位宽度排版，
    // 终端页 fit 落地后再 resize 整屏重排一遍（首屏闪）。终端未挂载时才退回占位尺寸。
    const grid = launchGrid(terminalGridRef.current);
    try {
      await startManagedTerminal(sessionId, grid.cols, grid.rows, resumeOptions);
    } catch (error) {
      // 拉终端可跑 45s,await 期间用户可能已切走:这条路的失败结果(接管卡/错误)只属于
      // 发起它的会话,落到当前正看的别的会话就是凭空冒出的「需要接管」。切走了就静默收场
      //(正文消息随之标发送失败,回来重发时接管入口照常出现)。
      if (!isCurrentOperation()) return false;
      // Agent 自己的守护进程托管着它（FleetView 后台会话）：接管这条路走不通——杀掉进程
      // 只会被 supervisor 按 respawnFlags 拉回来。给一句说明而不是一个注定失败的按钮。
      if (history?.background) {
        setSendError(t.chat.sendBackgroundSession);
        return false;
      }
      // 后端确认进程仍活着 → 接管要杀掉外部进程，必须由用户显式确认，不能由一次发送代劳。
      // 后端的拒绝本身就是权威判定（terminal.rs「会话仍在外部终端运行，请先在终端页选择接管」）：
      // 前端的 externalRunning 还没跟上时也照样给就地接管入口，不把那句「请先在终端页选择接管」
      // 甩给用户（手机上没有终端页，第三轮验收 13）。
      const raw = error instanceof Error ? error.message : String(error ?? "");
      if (externalRunning || raw.startsWith("会话仍在外部终端运行，请先在终端页")) {
        setNeedsTakeover(true);
        setSendError(t.chat.sendNeedsTakeover);
        return false;
      }
      throw error;
    }
    // 已挂载的后台终端还停在旧进程的输出偏移上，必须归零重拉，否则新 PTY 的输出
    // 会被它当成「已写过」整段丢弃，画面定格、屏幕识别全部失效。挂着的终端跟着正在看的
    // 会话走:切走了就别去重置别人的终端,切回来时它按会话复位、自己从头拉。
    if (!alive()) return false;
    if (isCurrentOperation()) terminalRearmRef.current?.();
    // 刚拉起的终端进入回显验证险区(见 RESUME_VERIFY_WINDOW_MS)。
    resumedAtRef.current = Date.now();
    // 等待进度上屏(最长 45s 不能只有转圈):整秒翻动由 waitForTerminalReady 报送,
    // 切走后旧路径的晚到报送/清理不得动新会话的状态(同 sending 的纪律)。
    const reportWaitProgress = (seconds: number | null) => {
      if (isCurrentOperation()) setTerminalWaitSeconds(seconds);
    };
    let startup: TerminalStartupResult;
    try {
      startup = await waitForTerminalReady(sessionId, ui?.startup_attention_markers ?? [], terminalReadyMessages, { provider: history?.provider, selectorAnchors: ui?.selector_anchors ?? [], attentionPatterns: ui?.attention_patterns ?? [] }, reportWaitProgress);
    } finally {
      reportWaitProgress(null);
    }
    // 就绪等待(最长 45s)期间切走的话,注意力卡/错误不再落到当前会话。
    if (!alive()) return false;
    if (startup !== "ready") {
      if (isCurrentOperation()) {
        terminalEverShownRef.current = true;
        setTerminalAttention(startup);
        setSendError(cardLockHint(lockForScreenCard(startup), t));
      }
      return false;
    }
    return true;
  }

  /// 就地接管：结束外部进程、在 Meowo 的 PTY 里恢复同一会话，然后重试刚才那个动作。
  /// 接管是破坏性的（杀掉用户自己终端里的 agent），故必须显式确认。
  const takeoverAndRetry = async (retry: () => void | Promise<void>) => {
    // 确认框走应用内模态(appConfirm)。**不是 `window.confirm`**:后者在 Tauri 的
    // webview(尤其 macOS WKWebView)里会被直接吞掉、恒返回 false;系统原生 MessageBox
    // (plugin-dialog)则与应用样式脱节,已弃用。
    const yes = await appConfirm(t.chat.terminalTakeoverConfirm, {
      title: t.chat.terminalTakeover,
      danger: true,
      // 主按钮说后果（S-14）：结束外部进程，不是通用「确定」。
      confirmLabel: t.chat.terminalTakeover,
    });
    if (!yes) return;
    setSending(true);
    setSendError("");
    // 接管等待的进度上屏(同 ensureWritableTerminal):秒数 + 「去终端页看」。
    const reportWaitProgress = (seconds: number | null) => {
      if (isCurrentOperation()) setTerminalWaitSeconds(seconds);
    };
    try {
      // 初始网格取当前 xterm(同 ensureWritableTerminal):硬编码占位会让首屏重排一遍。
      const grid = launchGrid(terminalGridRef.current);
      await takeoverManagedTerminal(sessionId, grid.cols, grid.rows, resumeOptions);
      if (!isCurrentOperation()) return;
      terminalRearmRef.current?.();
      // 接管刚完成同样进入回显验证险区(见 RESUME_VERIFY_WINDOW_MS)。
      resumedAtRef.current = Date.now();
      setNeedsTakeover(false);
      const startup = await waitForTerminalReady(sessionId, chatUi?.startup_attention_markers ?? [], terminalReadyMessages, attentionGrammar, reportWaitProgress);
      if (!isCurrentOperation()) return;
      if (startup !== "ready") {
        terminalEverShownRef.current = true;
        setTerminalAttention(startup);
        setSendError(cardLockHint(lockForScreenCard(startup), t));
        return;
      }
    } catch (error) {
      if (isCurrentOperation()) failWithError(error);
      return;
    } finally {
      reportWaitProgress(null);
      if (isCurrentOperation()) setSending(false);
    }
    if (isCurrentOperation()) await retry();
  };

  /// 复制到其他引擎（用户要求：转移不如直接复制）：后端导出交接文件并起独立的新会话 →
  /// 本窗切到临时负 id（既有 binding 轮询会把它换成真 id）→ 注入 effect 在新终端就绪后
  /// 发交接提示。原会话不结束也不改，所以不弹确认——想回去点回原会话即可。
  const startProviderCopy = async (target: AgentDescriptor, model?: string) => {
    setModelPickerOpen(false); setModelMarketOpen(false);
    setSending(true);
    setSendError("");
    try {
      const started = await copySessionToProvider(sessionId, target.id, model ? { model } : undefined);
      abandonFirstPrompt();
      handoffRef.current = { prompt: t.chat.handoffPrompt(started.handoffPath), failMessage: t.chat.handoffInjectFailed, expectProvider: target.id, at: Date.now(), tempId: started.tempId, realId: null };
      resetTo(started.tempId);
    } catch (error) {
      setSendError(formatBackendError(error, t.locale));
    } finally {
      setSending(false);
    }
  };

  // 在自己的终端里接着跑本会话的命令（对照 Kimi「复制 Session ID」，见后端 ChatUi.resume_command）。
  // 带 cd：claude 等按目录找会话，换个目录直接粘贴会报找不到。分号在 PowerShell 与 bash/zsh 都通用。
  // 可选链：手机页可能先于安装版后端更新，旧后端不下发这个字段。
  const resumeCommand = chatUi?.resume_command?.length && history?.ccSessionId && sessionId > 0
    ? `${history.cwd ? `cd "${history.cwd}"; ` : ""}${[...chatUi.resume_command, history.ccSessionId].join(" ")}`
    : null;
  // 会话还在这里跑着就去终端恢复，会有两个进程写同一份会话（对照 Kimi 的「会话已被其他进程
  // 更新」警告：它是事后发现，我们在复制这一刻就能提醒）。命令照给，只把回执换成提醒。
  // 会话菜单的导出（复制对话 / 最终回答 / 导出文件）：chat/useConversationExport。
  const conversationExport = useConversationExport({
    items: timelineItems,
    title: history?.title,
    provider,
    agents: agentsForOptions,
    onNotice: (text) => setCopyNotice({ text }),
    onError: setSendError,
  });
  const copyResumeCommand = (command: string) => {
    const live = !!history?.connected;
    void copyPlainText(command).then((ok) => setCopyNotice(
      !ok ? { text: t.chat.copyFailed }
        : live ? { text: t.chat.resumeCommandCopiedLive, long: true }
          : { text: t.chat.resumeCommandCopied },
    ));
  };
  /// 分叉会话（对照 Kimi 会话菜单的「分叉会话」）：后端用 CLI 原生分叉在原目录起一个独立的
  /// 新会话（带完整上下文，原会话不动），这里切过去——与切换引擎同样落在临时会话上等认领。
  const forkCurrent = async () => {
    if (sessionId <= 0) return;
    setSending(true);
    setSendError("");
    try {
      // 分叉出来的终端与当前终端同尺寸（写死的话首屏先按占位宽度排版，挂上后再整屏重排）。
      // 对话界面会话分出来的也是对话会话（Claude --fork-session、Codex thread/fork、ACP session/fork）。
      if (caps.hostSend) {
        resetTo(await forkChatSession(sessionId));
        return;
      }
      const grid = launchGrid(terminalGridRef.current);
      resetTo(await forkSession(sessionId, grid.cols, grid.rows));
    } catch (error) {
      setSendError(formatBackendError(error, t.locale));
    } finally {
      setSending(false);
    }
  };

  /// 交接注入：新建会话的第一句话、复制到其他引擎时的「请读交接文件」，等终端可写再发进去。
  /// 不等认领成真 id：临时 id 就精确对应这次启动的终端。认领靠 CLI 的 SessionStart hook，
  /// 有的 CLI 要等收到第一条消息才报，于是第一句话等认领、认领等消息，卡死到用户自己在终端
  /// 敲一句，认领完成后第一句话又补发一遍（2026-11-05 Mac 实测）。启动交互（目录信任等）拦路时亮出注意力卡、保留待注入
  /// 记账，用户处理完（attention 清除）本 effect 重跑续注。任何失败都把注入语落回
  /// 输入框当草稿——宁可让用户多按一次回车，不能让交接静默丢失。
  const handoffInjectingRef = useRef(false);
  // 切走后再回来时补认领用：变一下让注入 effect 重跑。
  const [handoffClaimTick, setHandoffClaimTick] = useState(0);
  // 启动中切走、认领后才从列表回到真 id：binding 轮询只在临时 id 上跑，没人记下真 id，
  // 第一句话不发、失败气泡也看不见（做空复现）。回到真 id 时挨个查新建页起过的临时 id，
  // 认领成了这条的，回执（发送中、失败的都算）搬过来，第一句话补记真 id 后重跑注入。
  useEffect(() => {
    if (sessionId <= 0 || unclaimedTempsRef.current.size === 0) return;
    let stale = false;
    for (const temp of [...unclaimedTempsRef.current]) {
      void managedTerminalBinding(temp).then((id) => {
        if (stale || id == null) return;
        unclaimedTempsRef.current.delete(temp);
        outgoingStore.move(temp, id);
        const first = firstEchoRef.current;
        if (first?.tempId === temp) first.realId = id;
        if (handoffRef.current?.tempId === temp) handoffRef.current.realId = id;
        if (id === sessionId) setHandoffClaimTick((tick) => tick + 1);
      }).catch(() => {});
    }
    return () => { stale = true; };
  }, [sessionId]);
  useEffect(() => {
    const pending = handoffRef.current;
    if (!pending || handoffInjectingRef.current) return;
    const first = pending.echoId != null ? firstEchoRef.current : null;
    // 发不出去：人还在这条会话、输入框也空着，就收掉气泡把原文和附件放回输入框（合并，
    // 不冲掉别的草稿）；否则留成失败气泡，由用户点「重发 / 放回输入框」。此前一律
    // setPrompt 覆盖，切走后失败或过期时会把第一句话塞进正在看的另一个会话（做空复现）。
    // 返回人是否还在这条会话上：不在就只留失败气泡，错误条也不挂到别的会话上。
    const fail = (partial = false): boolean => {
      if (partial) {
        if (first) outgoingStore.settle(first.echoId, { phase: "uncertain", bodyWritten: true });
        else outgoingStore.add(sessionId, { kind: "echo", text: pending.prompt, attachmentOnly: !pending.prompt.trim(),
          phase: "uncertain", bodyWritten: true, anchor: freshAnchor(),
          draft: { prompt: pending.prompt, attachments: pending.attachments ?? [] } });
        return first ? activeSessionRef.current === first.tempId || activeSessionRef.current === first.realId : isCurrentOperation();
      }
      if (!first) { setPrompt(pending.prompt); return true; }
      const here = activeSessionRef.current === first.tempId || activeSessionRef.current === first.realId;
      if (here && !promptRef.current.trim() && attachmentsRef.current.length === 0) {
        outgoingStore.settle(first.echoId, null);
        setPrompt(pending.prompt);
        if (pending.attachments?.length) setAttachments(pending.attachments);
      } else {
        outgoingStore.settle(first.echoId, { phase: "failed" });
      }
      return here;
    };
    const finish = () => {
      if (first && firstEchoRef.current === first) { firstEchoRef.current = null; first.release(); }
    };
    // 过期防污染：拖过 10 分钟（比如用户一直没处理信任提示就去干别的）不再自动注入。
    if (Date.now() - pending.at > 600_000) {
      handoffRef.current = null;
      if (first) outgoingStore.settle(first.echoId, { phase: "failed" });
      finish();
      return;
    }
    // 回到真 id、但还不知道它是不是这条第一句话的会话：等下面的补认领 effect 查完再说。
    if (first && sessionId > 0 && sessionId !== first.tempId && first.realId == null && unclaimedTempsRef.current.has(first.tempId)) return;
    if (provider !== pending.expectProvider || !chatUi) return;
    // 只认这次启动的那条会话：认领前是临时 id，认领后是 binding 记下的真 id。
    if (sessionId !== pending.tempId && sessionId !== pending.realId) return;
    if (terminalAttention) return; // 等用户处理完启动交互，attention 清除后重跑
    let cancelled = false;
    const injectPrompt = pending.prompt;
    const injectFiles = pending.attachments ?? [];
    handoffInjectingRef.current = true;
    let sending = false;
    let bodyWritten = false;
    const markBodyWritten = () => { bodyWritten = true; };
    (async () => {
      try {
        const startup = await waitForTerminalReady(
          sessionId,
          chatUi.startup_attention_markers ?? [],
          terminalReadyMessages,
          attentionGrammar,
        );
        if (cancelled) return;
        if (startup !== "ready") {
          terminalEverShownRef.current = true;
          setTerminalAttention(startup);
          // 卡在启动交互（信任/登录）：先放行排在后面的消息——它们会撞上同一个交互、马上报
          // 原因，不用空等 60 秒（做空复现）。第一句话仍留着，交互处理完 effect 重跑续发。
          first?.release();
          return;
        }
        // 发出前就记为已发：用临时 id 发的途中往往正好认领成真 id（这一句就会触发 hook），
        // 本 effect 换成真 id 重跑，记账还在就会再发一遍。
        handoffRef.current = null;
        sending = true;
        // 带附件：和对话页同一套——全是图片且 CLI 支持就原生贴图，否则把路径附进正文。
        const clipMarker = !remoteUi() && chatUi.clipboard_image_paste;
        let sent = false;
        if (clipMarker && injectFiles.length > 0 && injectFiles.every((file) => file.image)) {
          const result = await sendWithClipboardImages(injectPrompt, clipMarker, chatUi.clipboard_paste_input ?? CLIPBOARD_PASTE_FALLBACK, injectFiles, "\r", true, markBodyWritten);
          if (result === "blocked") throw new Error(pending.failMessage);
          sent = result === "sent";
        }
        if (!sent) {
          const text = promptWithAttachments(injectPrompt, injectFiles, t.chat.attachmentInstruction, chatUi.attachment_mention ?? false);
          await preserveNativeDraftBeforeWrite();
          await submitToTerminal(sessionId, text, detachedAbort, { message: pending.failMessage }, "\r", markBodyWritten);
        }
        // 按回执编号结算：发送途中认领成真 id 时回执已搬走，按会话找会落空（做空复现：
        // 气泡永远停在「发送中」，落盘后显示两条）。
        if (first) outgoingStore.settle(first.echoId, { phase: "pending", at: Date.now() });
        // 原生贴图途中认领成真 id：残图标记跟着搬到了真 id，sendWithClipboardImages 清的却是
        // 临时 id，真 id 从此被当成「有残图」拦住所有发送（做空复现）。
        if (first?.realId != null && partialImageDraftsRef.current.delete(first.realId) && activeSessionRef.current === first.realId) {
          setImageDraftBlocked(false);
        }
        finish();
      } catch (error) {
        // 已经开始发了：即便会话已换成真 id，失败也要把这句话落回输入框，不能静默丢。
        if (cancelled && !sending) return;
        handoffRef.current = null;
        const here = fail(bodyWritten);
        finish();
        // 新会话的第一句话（或复制到新会话的交接语）没发出去：此前只有错误条，日志里没有（做空⑧）。
        logChatEvent(sessionId, {
          kind: "send_failed",
          reason: pending.failMessage === t.newSession.firstPromptFailed ? "first_prompt_failed" : "handoff_inject_failed",
          detail: { body_written: bodyWritten, shown: here },
        });
        if (here) setSendError(formatBackendError(error, t.locale));
      } finally {
        handoffInjectingRef.current = false;
      }
    })();
    return () => { cancelled = true; handoffInjectingRef.current = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- t/attentionGrammar 随渲染变化，注入只由会话代际与就绪信号驱动
  }, [sessionId, provider, history?.predecessorId, chatUi, terminalAttention, handoffClaimTick]);

  /// 对话界面会话里 Meowo 自己执行的命令。返回 false = 不归 Meowo 管（如带参数的 /plan、空闲时的 /compact），
  /// 照常原样发给 Agent。
  /// `name`：用户敲的命令名（`/plan`、`/default`…），提示里照用。
  const runChatHostCommand = async (
    host: { command: ChatHostCommand; name: string; args: string; mode?: { option: string; choice: string } },
    clearDraft: () => void,
  ): Promise<boolean> => {
    const name = host.name;
    switch (host.command) {
      case "model": {
        // Agent 还没报模型（进程刚起、清单还在拉）时不开空菜单，留着草稿说明一句。
        if (acpModels.length === 0 && modelCatalog.length === 0) {
          setSendError(t.chat.chatSlashNoModels);
          return true;
        }
        if (!host.args) {
          clearDraft();
          modelButtonRef.current?.click();
          return true;
        }
        const wanted = host.args.toLowerCase();
        // 对话界面会话先认 Agent 报的模型。
        const pool: { id: string; label: string }[] = acpModels.length > 0 ? acpModels : modelCatalog;
        const entry = pool.find((model) => model.id.toLowerCase() === wanted || model.label.toLowerCase() === wanted);
        if (!entry) {
          setSendError(t.chat.chatSlashNoModel(host.args));
          return true;
        }
        clearDraft();
        onModelPick(entry.id);
        return true;
      }
      case "effort": {
        if (!effortMenu) {
          setSendError(t.chat.chatSlashNoEffort);
          return true;
        }
        if (!host.args) {
          clearDraft();
          modelButtonRef.current?.click();
          return true;
        }
        const level = matchEffort(effortMenu.levels, host.args);
        if (!level) {
          setSendError(t.chat.chatSlashNoEffortLevel(host.args, effortMenu.levels.join(", ")));
          return true;
        }
        clearDraft();
        pickEffort(level);
        return true;
      }
      case "mode": {
        // 带参数的 `/plan 说明` 不归 Meowo：原样发给 Agent。
        if (host.args || !host.mode) return false;
        clearDraft();
        sessionSettings.request({ modes: { [host.mode.option]: host.mode.choice }, label: name });
        return true;
      }
      case "fork":
      case "resume":
      case "usage": {
        if (host.args) {
          setSendError(t.chat.chatSlashNoArgs(name));
          return true;
        }
        clearDraft();
        if (host.command === "fork") {
          if (toneRef.current === "running") {
            setSendError(t.chat.chatSlashBusy(name));
            return true;
          }
          await forkCurrent();
        } else if (host.command === "resume") {
          if (provider) requestSidebarAgentFilter({ provider, name: agentDisplayName ?? provider });
          focusSidebarSearch();
        } else if (provider) {
          openAgentUsage(provider);
        }
        return true;
      }
      case "clear": {
        if (host.args) {
          setSendError(t.chat.chatSlashNoArgs(name));
          return true;
        }
        if (toneRef.current === "running") {
          setSendError(t.chat.chatSlashBusy(name));
          return true;
        }
        setSending(true);
        setSendError("");
        try {
          const next = await clearChatContext(sessionId);
          clearDraft();
          resetTo(next);
        } catch (error) {
          setSendError(formatBackendError(error, t.locale));
        } finally {
          setSending(false);
        }
        return true;
      }
      case "compact": {
        if (toneRef.current === "running") {
          setSendError(t.chat.chatSlashBusy(name));
          return true;
        }
        return false;
      }
    }
  };
  const composerDraft = { prompt, attachments };
  /// override：重发一条失败的消息（气泡上的「重发」），内容取自它当时的草稿而不是输入框。
  const sendPrompt = async (
    override?: { prompt: string; attachments: Attachment[] },
    _queueId?: number,
    onQueueSettled?: (handedOff: boolean) => void,
  ) => {
    const { prompt, attachments } = override ?? composerDraft;
    if ((!prompt.trim() && attachments.length === 0) || sending || !isCurrentOperation()
      || sendLockRef.current || interruptLockRef.current) return;
    // 重发（override）同样走这里：输入框里若正是这段原文（失败后被退回的），一并清掉。
    const clearSubmittedDraft = () => {
      if (!isCurrentOperation()) return;
      // 发送期间仍可编辑：只清掉本次提交的快照，不能吞掉用户后来输入的新内容。
      if (promptRef.current === prompt) setPrompt("");
      setAttachments((current) => current.filter((file) => !attachments.some((sent) => sent.path === file.path)));
      setAttachmentNotice("");
    };
    const submitInput = toneRef.current === "running" ? chatUi?.queue_input : "\r";
    // 交互式内置命令（/config、/resume、无参 /model…）裸发出去会在终端里弹选择器：
    // 对话页什么都看不见，后续输入还会打进那个看不见的菜单。命中插件声明的清单时
    // 改走菜单识别通道——与「切换模型」按钮同一条路。只认精确命中（带参数的
    // `/model sonnet` 是内联执行，不弹菜单，照常发送）。
    const bare = prompt.trim();
    // 对话会话：Meowo 自己执行的几条命令在这里处理，其余原样发给 Agent（下面 hostSend 那段）。
    // 终端那套（手敲撤回、CLI 菜单识别、侧问）都要写终端，对话会话没有终端，一律不走。
    if (caps.agentSlashCatalog && attachments.length === 0 && chatSlash) {
      // 进程停了（应用重启后）顺手在后台重新打开：模型、思考档这些要它报。/clear、/fork 不等它。
      if (!history?.acp) void ensureChatOpen().catch(() => {});
      const host = chatHostCommand(bare, chatSlash);
      if (host && await runChatHostCommand(host, clearSubmittedDraft)) return;
      // `/fork` 不在列表里（这家没报分叉能力）而 Agent 自己也没有这条：拦下说明，不当成一句话发出去。
      if (!host && /^\/fork$/i.test(bare)
        && !(history?.acpCommands ?? []).some((command) => command.name.replace(/^\//, "").toLowerCase() === "fork")) {
        setSendError(t.chat.chatSlashNoFork);
        return;
      }
    }
    // 手敲撤回命令（OpenCode `/undo`、Kimi `/undo 2`）和消息上的「撤回」走同一条路：先确认（会连带
    // 还原文件的说清楚），撤完把原文放回对话页输入框、清掉 CLI 输入框里那份。原样发出去的话没有
    // 确认，CLI 放回它自己输入框的原文也没人清（走查输入 A4）。
    const typedUndo = caps.terminal && attachments.length === 0 ? typedUndoTarget(bare, chatUi?.undo, itemsRef.current) : null;
    if (typedUndo) {
      clearSubmittedDraft();
      void undoFrom(typedUndo.id, typedUndo.text);
      return;
    }
    if (caps.terminal && attachments.length === 0 && (chatUi?.menu_slash_commands ?? []).includes(bare)) {
      // 回合在跑时菜单打不开：说的是补全里置灰的那同一句，草稿留着，回合结束后再回车。
      const menu = slashSendAvailability(t, chatUi, bare, toneRef.current);
      if (menu.state === "disabled") { setSendError(menu.reason); return; }
      if (await openTerminalMenu(bare)) clearSubmittedDraft();
      return;
    }
    // 侧问 `/btw <问题>`：裸发出去答案只出现在终端覆盖层，对话页一片空白，覆盖层还会吞掉
    // 下一条消息的按键。改走侧问通道：读下答案挂成卡片、收起覆盖层。运行中也可以问——
    // 这正是它的用处（2.1.314 实测：主任务照跑，侧问单独作答）。
    const sideSpec = chatUi?.side_question;
    const sideQuestion = sideSpec && caps.terminal && attachments.length === 0 && !history?.background ? sideQuestionText(bare, sideSpec) : null;
    if (sideSpec && sideQuestion) {
      await withSendGuard(async () => {
        if (!await leaveSubagentViewBeforeWrite()) return false;
        await nativeDraft.tidy();
        await submitToTerminal(sessionId, `${sideSpec.command} ${sideQuestion}`, attentionAbort);
        clearSubmittedDraft();
        sideSeqRef.current += 1;
        const id = sideSeqRef.current;
        setSideAnswers((prev) => [...prev, { id, question: sideQuestion, answer: null }]);
        const answer = await readSideAnswer({
          screen: () => managedTerminalScreen(sessionId),
          write: (data) => writeManagedTerminal(sessionId, data),
        }, sideSpec);
        if (!isCurrentOperation()) return false;
        setSideAnswers((prev) => prev.map((entry) => entry.id === id ? { ...entry, answer: answer ?? "", failed: answer === null } : entry));
        return true;
      });
      return;
    }
    // 对话界面（ACP）会话没有终端：整句经 session/prompt 发给宿主持有的 `<cli> acp` 进程，回复照常
    // 落进 CLI 自己的会话存储，本页的轮询照常显示。附件以路径附在正文后（agent 自己去读文件）。
    if (caps.hostSend) {
      // 回合在跑（或停止后还有排着的）：先进宿主队列，和终端会话同一张排队卡片，能看、能改、能撤，
      // 按先后在回合结束后发出（宿主排队投递的做法取自 Orca native-chat，MIT）。
      if (chatQueues && _queueId == null && (toneRef.current === "running" || journalTurnRunningRef.current || queueHeldByStop)) {
        try {
          // 停止后再发一句 = 接着来：扣下的先放回等待，再把这句排到队尾，按先后发出。先入队后放行的话，
          // 中间那一下这句已经能领、扣下的还领不走，别的窗口（手机页）会先把这句发出去（真机 jpause 实测）。
          if (queueHeldByStop) await promptQueueRelease(sessionId);
          const queued = await promptQueueEnqueue(sessionId, { prompt, attachments });
          upsertPromptQueue(queued);
          clearSubmittedDraft();
          await refreshPromptQueue();
        } catch (error) {
          if (isCurrentOperation()) setSendError(formatBackendError(error, t.locale));
        }
        return;
      }
      const text = [bare, ...attachments.map((file) => file.path)].filter(Boolean).join("\n");
      setSending(true);
      setSendError("");
      try {
        // 对话进程停了（应用重启、结束过）：先在对话里重新打开，再发。打不开就说原因，
        // 能分叉的家给「在终端中继续」（原对话不变）。
        try {
          await ensureChatOpen();
        } catch (error) {
          if (isCurrentOperation()) {
            setSendError(formatBackendError(error, t.locale), chatUi?.fork && !remoteUi()
              ? { actions: [{ label: t.chat.continueInTerminal, run: () => { setSendError(""); void forkToTerminal(); } }] }
              : null);
          }
          return;
        }
        await sendAcpPrompt(sessionId, text);
        onQueueSettled?.(true);
        clearSubmittedDraft();
      } catch (error) {
        if (isCurrentOperation()) setSendError(formatBackendError(error, t.locale));
      } finally {
        if (isCurrentOperation()) setSending(false);
      }
      return;
    }
    // 后台会话不消费 stdin,往它的 PTY 写按键石沉大海。送话走 Agent 守护进程的控制通道:
    // 发出后 agent 就开始干活,回复照常落进 transcript,本页的轮询照常显示。
    if (history?.background) {
      if (attachments.length > 0) { setSendError(t.chat.sendBackgroundNoAttachments); return; }
      setSending(true);
      setSendError("");
      try {
        await sendBackgroundPrompt(sessionId, bare);
        // 守护进程回的 ok 只代表**收下了这条投递**,不代表 agent 会处理它:处于手动模式
        // 或正在收尾的 worker 不消费投递,消息就此蒸发。而这类会话的 transcript 往往不
        // 落盘(见上面的说明),对话页也验证不了它到底有没有被消化。
        // 所以**不清空输入框**——宁可让用户自己按需清掉,也不要把一条没人处理的消息连同
        // 用户刚打的字一起吞掉(实测踩过:输入框一空,内容再也找不回来)。
        if (isCurrentOperation()) setSendError(t.chat.sendBackgroundQueued);
      } catch (error) {
        if (isCurrentOperation()) setSendError(formatBackendError(error, t.locale));
      } finally {
        if (isCurrentOperation()) setSending(false);
      }
      return;
    }
    // 手打 `/add-dir <path>`（7T-4 尾，用户实拍）：claude 的 /add-dir 取命令后整行原样
    // resolve，不剥引号——资源管理器「复制为路径」带来的成对引号进了路径字面量，还让它
    // 不再以盘符开头、被当相对路径拼到 cwd 后面（报 `…front"C:\…" was not found`）。
    // 这是唯一允许改写用户输入的 slash 命令：引号在这条命令里没有任何合法含义。
    // Meowo 不再替它落库或回放（附加目录功能已按用户要求去掉），只剥引号后原样交给 CLI。
    let outgoingPrompt = prompt;
    const addDirArg = attachments.length === 0 ? /^\/add-dir\s+(\S[\s\S]*)$/.exec(bare)?.[1] : undefined;
    if (addDirArg !== undefined) outgoingPrompt = `/add-dir ${unquotePath(addDirArg)}`;
    const outgoingBare = outgoingPrompt.trim();
    // 运行中先进入宿主队列；只有领取成功才用插件声明的键写 CLI。此后由 outgoingStore
    // 对账：正文出现在 transcript 里才算被读到，写入途中取消不再伪装成可行。
    // 临时负 id 在 hook 认领前没有 history；pending launch 是后端登记的在线事实，先持久入队，
    // 若其实已经空闲，下面的自动投递会立即领取，不会把第一句话卡在没有历史状态的占位里。
    const interjecting = _queueId == null && (toneRef.current === "running" || (sessionId < 0 && !history && launchInfo != null));
    const queuedText = outgoingBare || t.chat.queuedAttachmentOnly;
    // 纯附件消息的回执文本是占位「（附件）」,它永不落盘——打标让消解侧改认
    // 「水位线后任意新 user_text」而非文本包含(见 outgoingPrompts.reconcileOutgoing)。
    const attachmentOnly = bare === "" && attachments.length > 0;
    // 先上屏（用户要求，对照微信）：气泡/排队回执立刻出现并标「发送中」，输入框立刻清空可以
    // 接着打下一条；写进终端后转 pending，失败转 failed 留在原处给「重发 / 放回输入框」。
    // 水位线随消息一起登记：此刻已有的条目都算旧证据（见 outgoingPrompts.anchorFrom）。
    const sid = sessionId;
    if (interjecting) {
      if (interactionBlockedRef.current) {
        setSendError(blockedMessage());
        return;
      }
      try {
        if (!await leaveSubagentViewBeforeWrite()) return;
        const queued = await promptQueueEnqueue(sid, { prompt, attachments });
        upsertPromptQueue(queued);
        clearSubmittedDraft();
        await refreshPromptQueue();
      } catch (error) {
        if (isCurrentOperation()) setSendError(formatBackendError(error, t.locale));
      }
      return;
    }
    if (!submitInput) { setSendError(t.chat.busySendUnavailable); return; }
    const outgoingId = outgoingStore.add(sid, {
      kind: interjecting ? "queued" : "echo",
      text: queuedText,
      attachmentOnly,
      anchor: anchorFrom(items, history?.lastUserText),
      phase: "sending",
      draft: { prompt, attachments },
      queueId: _queueId,
    });
    clearSubmittedDraft();
    // 需要接管时，接管成功后重放的是这一条（输入框此刻已经空了）。
    retryRef.current = () => retryOutgoing(outgoingId);
    // 原生图片附加:仅当「附件全部是图片 + 插件声明 TUI 支持剪贴板图片粘贴」。逐张写
    // 剪贴板让 TUI 自己读。部分粘贴失败时先清残图,清干净才降级,避免重复附图或提交缺图消息。
    // 远程跳过:clipboard_set_image 是 /rpc 拒绝项,必 404 再回退——省掉每张图两发白请求。
    const clipMarker = !remoteUi() && chatUi?.clipboard_image_paste;
    let bodyWritten = false;
    const markBodyWritten = () => { bodyWritten = true; };
    const deliver = async (): Promise<boolean> => {
      // 第一句话还在等终端就绪时又发了一句：排在它后面，不然 agent 先收到第二句（做空复现）。
      // 设上限防第一句话卡死时把后面的消息一起拖住。
      const first = firstEchoRef.current;
      if (first && (sid === first.tempId || sid === first.realId)) {
        await Promise.race([first.done, new Promise((resolve) => window.setTimeout(resolve, 60_000))]);
      }
      const currentSubmit = async () => {
        // 临时负 id（Kimi 等首条消息前不建会话，hook 还没认领）库里没有会话行，读记录必报
        // 「Query returned no rows」，第一条消息永远发不出去（用户手机实拍）。它也没有回合可排队，
        // 状态只能看屏幕：发送守卫已按屏幕挡过等交互的情形，这里只按当前页的状态选提交键。
        if (sid <= 0) {
          const running = sid === activeSessionRef.current && toneRef.current === "running";
          const key = running ? chatUi?.queue_input : "\r";
          if (!key) throw new Error(t.chat.busySendUnavailable);
          outgoingStore.settle(outgoingId, { kind: running ? "queued" : "echo" });
          return key;
        }
        // 读发起会话而非当前页：排队期间可能切了会话，toneRef此时属于另一条会话。
        // 只要状态字段：同一会话用已知的尾部偏移做增量读，不整段重读（长会话 transcript 可达几十 MB，
        // 每次发送全量解析会卡住发送，做空指出）；排队期间切走了才退回整读。
        const latest = await getChatHistory(sid, sid === activeSessionRef.current ? offsetRef.current : 0);
        // 说明与卡片在场时的占位同一句（见 chat/composerCardLock）。
        if (latest.pendingReview && latest.pendingReview !== "gate") throw new Error(cardLockHint(lockForPendingReview(latest.pendingReview), t));
        if (latest.screenState === "blocked") throw new Error(t.chat.cardLockMenu);
        // 写终端前现查一次：只看主回合（后台子代理在跑时输入框照常可用，Enter 直接提交）。
        const currentTone = historyTurnTone(latest);
        const key = currentTone === "running" ? chatUi?.queue_input : "\r";
        if (!key) throw new Error(t.chat.busySendUnavailable);
        outgoingStore.settle(outgoingId, { kind: currentTone === "running" ? "queued" : "echo" });
        return key;
      };
      if (clipMarker && attachments.length > 0 && attachments.every((file) => file.image)) {
        const result = await sendWithClipboardImages(prompt.trim(), clipMarker, chatUi?.clipboard_paste_input ?? "\x16", attachments, currentSubmit, true, markBodyWritten);
        if (result === "sent") return true;
        if (result === "blocked") return false;
      }
      return sendText(promptWithAttachments(outgoingPrompt, attachments, t.chat.attachmentInstruction, chatUi?.attachment_mention ?? false), currentSubmit, true, markBodyWritten);
    };
    const sent = await sendQueueRef.current.enqueue(sid, deliver);
    // 按回执编号结算，不按发出时的会话 id：临时 id 下发的，写入途中认领成真 id，回执已随认领搬到
    // 真 id 下，按旧 id 找会落空，气泡永远停在「发送中」（实拍 2026-11-09，消息其实已送达）。
    outgoingStore.settle(outgoingId, sent ? { phase: "pending", at: Date.now() }
      : bodyWritten ? { phase: "uncertain", bodyWritten: true } : { phase: "failed" });
    onQueueSettled?.(sent || bodyWritten);
    // 失败时人还在这个会话、输入框也空着：直接退回输入框（原因在上方错误条里），不多留一个
    // 失败气泡让人再点一次。切走了或已经在写新内容，就留着失败气泡，由用户决定重发还是放回。
    if (!sent && !bodyWritten && isCurrentOperation() && !promptRef.current.trim() && attachmentsRef.current.length === 0) {
      restoreOutgoing(outgoingId);
      // 回执已收掉；接管成功后重放的是这段原文本身。
      retryRef.current = () => sendPrompt({ prompt, attachments });
    }
  };
  const deliverQueued = async (item: QueuedPromptDto) => {
    // sendPrompt 发往当前页的会话：不是这一会话的排队消息绝不能认领（会串到别的会话里发出去）。
    if (queueBusy || item.sessionId !== sessionId || !isCurrentOperation()) return;
    setQueueBusy(true);
    let claimed = false;
    let handedOff = false;
    try {
      // 停止时扣下的（paused）：点发送钮 = 接着来，先放回等待再领。
      if (item.state === "paused") await promptQueueRelease(item.sessionId);
      const current = await promptQueueClaim(item.sessionId, item.id);
      if (!current) return;
      claimed = true;
      await sendPrompt({
        prompt: current.draft.prompt,
        attachments: queueAttachments(current.draft),
      }, item.id, (value) => { handedOff = value; });
    } catch (error) {
      if (isCurrentOperation()) setSendError(formatBackendError(error, t.locale));
    } finally {
      if (claimed) {
        await promptQueueFinish(item.sessionId, item.id, handedOff).catch(() => {});
      }
      setQueueBusy(false);
      await refreshPromptQueue().catch(() => {});
    }
  };
  useEffect(() => {
    const connected = history?.connected ?? (sessionId < 0 && launchInfo != null);
    if (tone === "running" || queueBusy || loading || !connected || queueHeldByStop || (chatQueues && journalTurnRunning)) return;
    const next = persistedQueue.find((item) => item.state === "held");
    if (next) void deliverQueued(next);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- 投递函数读取当前会话快照；队列、忙闲与连接变化才触发
  }, [tone, persistedQueue, queueBusy, loading, history?.connected, sessionId, launchInfo, chatQueues, queueHeldByStop, journalTurnRunning]);
  /// 失败气泡的「重发」：收掉这条失败回执，用它当时的草稿重新走一遍发送。
  const retryOutgoing = (id: number) => {
    const entry = outgoingStore.get(sessionId).find((item) => item.id === id);
    if (!entry?.draft) return;
    if (entry.bodyWritten || entry.phase !== "failed") {
      setSendError(formatBackendError("terminal/composer_partial", t.locale));
      return;
    }
    outgoingStore.dismiss(sessionId, id);
    void sendPrompt({ prompt: entry.draft.prompt, attachments: [...entry.draft.attachments] });
  };
  /// 失败气泡的「放回输入框」：收掉回执，原文接在输入框已有内容前面，附件一并放回。
  const restoreOutgoing = (id: number) => {
    const entry = outgoingStore.get(sessionId).find((item) => item.id === id);
    if (!entry?.draft) return;
    // 放回网页输入框不能抹掉原生残稿的记账，否则再按发送又会拼接同一份正文。
    if (!entry.bodyWritten) outgoingStore.dismiss(sessionId, id);
    const { prompt: text, attachments: files } = entry.draft;
    setPrompt((current) => (current.trim() && text ? `${text}\n\n${current}` : current || text));
    setAttachments((current) => [...files.filter((file) => !current.some((kept) => kept.path === file.path)), ...current]);
    promptInputRef.current?.focus();
  };
  // 对账、计时、卡在输入框的探测与「提交」见 chat/useOutgoingUpkeep。
  const { stuck: stuckEchoes, submit: submitStuckEcho } = useOutgoingUpkeep({
    sessionId,
    outgoing,
    loading,
    items,
    acks: queueAcks,
    lastUserText: history?.lastUserText,
    ended: history?.status === "ended",
    chatUi,
    isActive: (sid) => activeSessionRef.current === sid,
    running: () => toneRef.current === "running",
    onError: (error) => setSendError(formatBackendError(error, t.locale)),
  });
  const echoActions = { retry: retryOutgoing, restore: restoreOutgoing, submit: submitStuckEcho, stuck: stuckEchoes };
  // 中断键的写法（按几次、隔多久）见 chat/terminalInput.writeInterruptKeys。
  // 对话界面（ACP）没有终端可写：中断键换成 session/cancel。
  const writeInterruptData = (data: string) => {
    if (caps.terminal) return writeManagedTerminal(sessionId, data);
    return cancelAcpTurn(sessionId);
  };
  const writeInterrupt = (input: string) =>
    writeInterruptKeys(writeInterruptData, input, chatUi?.interrupt_presses ?? 1);
  // 中断必须等状态确认回到可输入态；固定延时会把正文打进仍在收尾的 CLI。
  const interruptAndSend = async () => {
    const interrupt = chatUi?.interrupt_input;
    if (!interrupt || sending || sendLockRef.current || interruptLockRef.current || attentionAbort()) return;
    const token = Symbol();
    interruptLockRef.current = token;
    setSending(true);
    try {
      // 子代理视图里 Esc 中断的是被看的子代理（见 SubagentView）：先切回，切不回不发（横幅说明）。
      if (!await leaveSubagentViewBeforeWrite(true)) return;
      await writeInterrupt(interrupt);
      const deadline = Date.now() + 5_000;
      while (isCurrentOperation() && toneRef.current === "running" && Date.now() < deadline) {
        await new Promise((resolve) => window.setTimeout(resolve, 100));
      }
      if (!isCurrentOperation()) return;
      if (toneRef.current === "running") { setSendError(t.chat.interruptTimeout); return; }
      if (attentionAbort()) { setSendError(blockedMessage()); return; }
      interruptLockRef.current = null;
      await sendPrompt();
    } catch (error) {
      if (isCurrentOperation()) setSendError(formatBackendError(error, t.locale));
    } finally {
      if (interruptLockRef.current === token) interruptLockRef.current = null;
      if (isCurrentOperation()) setSending(false);
    }
  };
  /// 只发中断键,停掉当前回合、不发送任何内容。composer 上的裸「中断」与排队栈的
  /// 「中断并处理」是同一个动作,只是语境不同:后者停下当前回合后,CLI 自己会接着处理队列。
  /// 忙态与兜底解锁见 chat/terminalInput.useInterrupt。
  const { interrupting, interrupt: sendInterrupt } = useInterrupt({
    sessionId,
    running: tone === "running",
    write: writeInterruptData,
    input: chatUi?.interrupt_input,
    presses: chatUi?.interrupt_presses ?? 1,
    blocked: () => !!(sendLockRef.current || interruptLockRef.current || attentionAbort()),
    // 子代理视图里 Esc 中断的是被看的子代理：先切回，切不回不发（横幅说明）。
    prepare: () => leaveSubagentViewBeforeWrite(true),
    onError: (error) => setSendError(formatBackendError(error, t.locale)),
  });
  /// 手动移除一条排队回执。**只动 GUI 记账**:消息已经写进 PTY,CLI 队列里的它照常
  /// 在回合结束后执行——按钮文案与 tip 必须说清这点,否则用户会以为消息被撤回了。
  const dismissQueued = (id: number) => outgoingStore.dismiss(sessionId, id);
  /// 斜杠命令直通 PTY——CLI 的 composer 收到 "/xxx" + 回车会当命令执行，无需特殊协议。
  const sendSlash = (command: string) => {
    if (sending) return;
    retryRef.current = () => sendSlash(command);
    void sendText(command);
  };
  /// 发一条会弹出交互菜单的命令（如 `/model`），并在随后一小段时间里让屏幕识别去认那个菜单。
  ///
  /// 为什么不直接下发 `/model <id>`：除 claude 外几家的 `/model` 都是交互式菜单，内联参数
  /// 无效（实测 kimi 的命令描述就是 `/model: switch model`）。发命令再把 CLI 弹出的菜单
  /// 转成 GUI 按钮，模型清单由 CLI 现给——宿主不必维护一份会随用户配置过时的清单。
  const openTerminalMenu = async (command: string, forModelMenu = false) => {
    // `sending` 在写完就落回 false，而 TUI 的菜单要过一会儿才画出来。只看它的话，用户
    // 觉得「没反应」再点一次，第二遍命令就直接打进已经打开的菜单搜索框里——实测会变成
    // `Search: /model/model`、`No matches`，三个模型全被过滤掉，反而彻底选不了。
    // 故识别窗口开着期间一律不再重发。
    if (sending || menuWatching || !isCurrentOperation()) return false;
    if (toneRef.current === "running") { setSendError(t.chat.menuBusyOpen); return false; }
    modelPickerOpenPendingRef.current = forModelMenu;
    retryRef.current = () => { void openTerminalMenu(command); };
    // 菜单要靠屏幕识别，而识别跑在 ManagedTerminal 里——它可能还没挂载（用户从没开过终端页）。
    setTerminalMonitorNeeded(true);
    setMenuWatchUntil(Date.now() + 20_000);
    const sent = await sendText(command);
    if (!isCurrentOperation()) return false;
    if (!sent) { setMenuWatchUntil(0); modelPickerOpenPendingRef.current = false; }
    else {
      // 命令已提交但选择器尚未画出时也禁止正文提交，防止下一条消息进入菜单搜索框。
      terminalMenuOpenRef.current = true;
      terminalMenuSeenRef.current = !!terminalAttentionRef.current;
      setTerminalMenuOpen(true);
    }
    return sent;
  };
  /// 静默探测模型清单：让 CLI 弹一次 `/model` 菜单，识别到清单就立刻 Esc 收掉并打开 GUI 下拉。
  /// 整个过程不上屏——终端页不弹卡、compose 上方不出「正在识别」等待条。
  const probeModelMenu = async () => {
    if (!modelMenuCommand || modelProbing || sending || !isCurrentOperation()) return;
    if (toneRef.current === "running") { setSendError(t.chat.menuBusyOpen); return; }
    if (!chatUi?.model_select_command) {
      // 菜单型 CLI 必须保留真实选择器，学到标签也不能变成 /model id 内联操作。
      setModelPickerOpen(false);
      await openTerminalMenu(modelMenuCommand, true);
      return;
    }
    modelProbeConfirmedRef.current = false;
    silentProbeRef.current = true;
    setModelProbing(true);
    setTerminalMonitorNeeded(true); // 识别跑在 ManagedTerminal 里，它可能还没挂载
    setMenuWatchUntil(Date.now() + 12_000); // 驱动识别扫描；提示条已按静默标记隐藏
    const sent = await sendText(modelMenuCommand);
    if (!isCurrentOperation()) return;
    if (!sent) { endSilentProbe(); return; }
    // 超时兜底：识别不到就收掉菜单并**说清楚**——有些 CLI 的菜单形态尚未取证（见
    // docs/research/tui-menu-captures-2026-07.md 的结论表），读不到时不能只是悄悄
    // 转完 12 秒了事，那用户只会以为按钮坏了。给出真正能用的出路：去终端页自己切。
    window.clearTimeout(modelProbeTimerRef.current);
    modelProbeTimerRef.current = window.setTimeout(() => {
      endSilentProbe();
      setModelProbeFailed(true);
      // 读不到清单：CLI 自己的菜单还能用，桌面给去终端页，手机就地展开终端画面与按键。
      setSendError(t.chat.modelListUnavailable(modelMenuCommand), { terminal: true });
    }, 12_000);
  };
  /// 结束静默探测：收掉 CLI 菜单、关识别窗口、清忙态。
  const endSilentProbe = () => {
    window.clearTimeout(modelProbeTimerRef.current);
    silentProbeRef.current = false;
    modelPickerOpenPendingRef.current = false;
    setModelProbing(false);
    setMenuWatchUntil(0);
    // 幽灵按键防护。这个 Esc 会**打断 agent 正在跑的回合**,只有「这个会话此刻确实还归
    // 本窗口」才允许发。兜底 timer 那条路早有 [sessionId] cleanup 挡着(见 1290 行注释),
    // 但 probeModelMenu 里 `await sendText(...)` 之后的这条路没有:sendText 内含写后回显
    // 校验(最长 1.5s)与拉终端(最长 45s),期间用户完全可能关窗或切走,晚到的 endSilentProbe
    // 就会往早已离开的会话写 Esc。CI 实拍:该写入跨到了后面的用例里(sessionId 对不上)。
    const confirmed = modelProbeConfirmedRef.current;
    modelProbeConfirmedRef.current = false;
    // 只有亲眼识别到本次选择器才有权收尾；发送失败或超时不证明菜单存在。
    if (!isCurrentOperation() || !confirmed) return;
    void writeManagedTerminal(sessionId, "\x1b").catch(() => {});
  };
  finishSilentProbeRef.current = () => {
    endSilentProbe();
    setModeMenu(null);
    setModelPickerOpen(true); // 清单到手，直接把模型菜单打开：用户点的那一下就是为了看它
  };
  /// 放弃这次菜单交互：给 TUI 一个 Esc 收起菜单，并关掉识别窗口。
  const cancelTerminalMenu = () => {
    // 只在确知终端里开着菜单时才发 Esc（Esc 在回合中是中断）：识别出的卡片，或我们刚发出的
    // 菜单命令（terminalMenuOpenRef）。此前只认前者，「正在识别可选项…」横幅上的收起在没
    // 识别出来时恰好是空操作——手机上看不到终端，菜单就一直开着，后续消息全打进菜单搜索框。
    if (!isCurrentOperation() || (!terminalAttentionRef.current && !terminalMenuOpenRef.current)) return;
    setSendError("");
    terminalMenuOpenRef.current = false;
    terminalMenuSeenRef.current = false;
    setTerminalMenuOpen(false);
    setMenuWatchUntil(0);
    setTerminalAttention(null);
    void writeManagedTerminal(sessionId, "\x1b").catch(() => {});
  };
  // 模型/思考档位/模式的切换动作在 chat/useModelControls.ts；守卫、会话判定与 setter 由这里注入。
  const { selectModel, selectEffort, effortBusy, cycleToMode, changeMode } = useModelControls({
    sessionId, chatUi, model: history?.model, modelCatalog, sending, toneRef, retryRef,
    withSendGuard, attentionAbort, isCurrentOperation, setSendError, setHistory, setStoredSelections,
    tidyComposer: () => nativeDraft.tidy(),
    deferTerminal: (action, label) => deferTerminalRef.current(action, label),
  });
  // 这家 CLI 的单行正文要不要也走粘贴（前科：已移除的 gemini 插件吞半角问号）：随能力声明登记，见 chat/terminalSubmit。
  useEffect(() => { setSingleLinePaste(sessionId, chatUi?.single_line_paste_pattern); }, [sessionId, chatUi?.single_line_paste_pattern]);
  // 思考档入口只看能力声明（chat/availability 的 effortEntry）：打命令的两家照旧，经会话服务的
  // （Codex）随当前模型一起下发，回合中同样排到这一轮之后（走查输入 B7）。
  // 对话界面会话：档位来自 Agent（当前模型报的，没有就用会话级的思考档选项），选了存进会话，
  // 下一条消息前由宿主写给 Agent（见后端 acp::options）。Agent 一档都没报就不给菜单。
  const acpEffortLevels = acpCurrentModel?.efforts.length ? acpCurrentModel.efforts : acpOptions?.efforts ?? [];
  // Agent 没报（Codex 的模型清单走 model/list）时用清单里当前模型自带的档位。
  const catalogModel = modelCatalog.find((entry) => entry.id === currentPresetId(modelCatalog, history?.model)) ?? null;
  const effortMenu = caps.settingsViaHost
    ? acpEffortLevels.length > 0
      ? { via: "service" as const, levels: acpEffortLevels, model: { id: acpCurrentModel?.id ?? "", label: acpCurrentModel?.label ?? history?.model ?? "" } }
      : catalogModel && catalogModel.efforts.length > 1
        ? { via: "service" as const, levels: catalogModel.efforts, model: { id: catalogModel.id, label: catalogModel.label } }
        : null
    : effortEntry(chatUi, catalogModel);
  const shownEffort = caps.settingsViaHost ? acpOptions?.effort ?? history?.effort ?? null : history?.effort ?? null;
  const pickEffort = (level: string) => {
    if (effortMenu?.via === "service" && effortMenu.model) {
      sessionSettings.request({ model: { ...effortMenu.model, effort: level }, label: effortLabel(level) });
      return;
    }
    void selectEffort(level);
  };
  // 模型菜单此刻的状态：选模型会排队的先说明；只能靠 CLI 菜单选、此刻开不了的置灰；清单读取入口同理。
  const modelMenuAvailability = modelMenuState(t, chatUi, tone, effortMenu !== null);
  /// 移除一个附件。焦点交给下一个附件的「×」，没有了回输入框（走查 C-10）。
  const removeAttachment = (button: HTMLElement, path: string) => {
    focusAfterRemoval(button, { list: ".chat-attachments", item: "[data-attachment-remove]", fallback: () => promptInputRef.current });
    setAttachments((items) => items.filter((item) => item.path !== path));
  };
  // 排着的终端项回合结束时由 useSessionSettings 调回来执行（见 applyTerminal）。
  terminalRunnerRef.current = async (action) => {
    if (action.kind === "model") await selectModel(action.preset);
    else if (action.kind === "effort") await selectEffort(action.level);
    else if (action.inputs.length > 0) await changeMode(action.dimension, action.inputs, action.value, action.markers ?? []);
    else if (action.cycleInput) await cycleToMode(action.dimension, action.value, action.cycleInput, action.markers ?? []);
  };
  const chooseAttachments = async () => {
    if (remoteUi()) {
      // 手机没有系统文件对话框(plugin-dialog 也拿不到源路径):用原生 <input type=file> 取 File,
      // 再走与粘贴完全相同的 base64→savePastedAttachment 落盘通道(该 command 已在远程白名单)。
      const files = await pickFilesViaInput();
      if (files.length && isCurrentOperation()) await pasteAttachments(files);
      return;
    }
    const selected = await open({ multiple: true, directory: false, title: t.chat.chooseAttachments });
    if (!isCurrentOperation()) return;
    const paths = selected == null ? [] : Array.isArray(selected) ? selected : [selected];
    const fresh = (current: Attachment[]) => {
      const known = new Set(current.map((file) => file.path));
      return paths.filter((path) => !known.has(path)).map(attachmentOf);
    };
    // 超上限必须让用户看见——此前 .slice(0, 12) 之外的部分无声消失，用户以为全发出去了。
    // 提示按 ref 里的当前值预判；updater 内不做副作用。
    setAttachmentNotice(attachmentsRef.current.length + fresh(attachmentsRef.current).length > 12 ? t.chat.attachmentLimit(12) : "");
    setAttachments((current) => [...current, ...fresh(current)].slice(0, 12));
  };
  /// 粘贴文件/图片：webview 的剪贴板只给 File 内容、拿不到源路径，而附件协议是「路径列表
  /// 交给 CLI 自己读」——先经宿主落成临时文件拿到路径，再走与文件选择器完全相同的流程。
  /// 截图（剪贴板位图）与资源管理器里复制的文件都会出现在 clipboardData.files 里。
  const pasteAttachments = async (files: File[]) => {
    // 超过上限的那些不处理也不上传（之前先全部解码再截，多选的照片白白吃内存）。
    const results = await Promise.allSettled(files.slice(0, 12).map(async (picked) => {
      // 手机上：大照片先缩到 2048、HEIC 转 JPEG（prepareUpload.ts），模型收得下、传得动。
      const file = remoteUi() ? await prepareUploadQueued(picked) : picked;
      const data = base64OfBuffer(await file.arrayBuffer());
      // 剪贴板截图统一叫 image.png；名字进的是带时间戳的独立子目录，不会互踩。
      const path = await savePastedAttachment(file.name || "pasted.png", data);
      // 缩略图不留 data: URL 副本：粘贴目录在 asset 协议作用域内（tauri.conf.json），
      // ImageRef 按路径回读即可——base64 常驻 state 是每图 1.33 倍体积的白付内存（评审）。
      return { ...attachmentOf(path), size: file.size };
    }));
    const claimed = claimedRef.current;
    const claimedSelf = mountedRef.current && claimed?.from === sessionId && activeSessionRef.current === claimed.to;
    if (!isCurrentOperation() && !claimedSelf) return;
    const fresh = results
      .filter((entry): entry is PromiseFulfilledResult<Attachment & { size: number }> => entry.status === "fulfilled")
      .map((entry) => entry.value);
    const failed = results.find((entry) => entry.status === "rejected") as PromiseRejectedResult | undefined;
    // 失败原因（超限/落盘失败）必须可见；没失败再按数量上限给提示，与文件选择器同一套。
    // formatBackendError 与其余错误路径同一口径——String(reason) 会把英文技术串原样上屏。
    setAttachmentNotice(failed
      ? failed.reason instanceof UploadPrepareError ? t.chat.photoHeicUnsupported : formatBackendError(failed.reason, t.locale)
      : attachmentsRef.current.length + fresh.length > 12 || files.length > 12 ? t.chat.attachmentLimit(12) : "");
    setAttachments((current) => [...current, ...fresh].slice(0, 12));
  };
  /// 图片标注：path 是要标的附件；replace 非空时标完替换掉这张附件。
  const [annotating, setAnnotating] = useState<{ path: string; replace: string | null } | null>(null);
  // 大图里的「圈出来回复」（imageReply.ts）：标好的图作为新附件，不替换已有附件。
  const replyWithImage = useCallback((path: string) => setAnnotating({ path, replace: null }), []);
  const finishAnnotation = async ({ png, notes }: { png: Blob | null; notes: string[] }) => {
    const target = annotating;
    setAnnotating(null);
    if (!target) return;
    let path = target.path;
    if (png) {
      try {
        path = await savePastedAttachment("screenshot-annotated.png", base64OfBuffer(await png.arrayBuffer()));
      } catch (error) {
        setAttachmentNotice(formatBackendError(error, t.locale));
        return;
      }
    }
    if (!isCurrentOperation()) return;
    const next = attachmentOf(path);
    setAttachments((current) => {
      if (target.replace) return current.map((file) => (file.path === target.replace ? next : file));
      if (current.some((file) => file.path === path)) return current;
      return [...current, next].slice(0, 12);
    });
    // 编号与图上的红框一一对应;没写字的框不出现在文字里,但编号不重排。
    const lines = notes.map((note, index) => (note ? `${index + 1}. ${note}` : "")).filter(Boolean);
    if (lines.length > 0) {
      const block = `${t.chat.annotateNotesIntro}\n${lines.join("\n")}`;
      const current = promptRef.current.trimEnd();
      setPrompt(current ? `${current}\n\n${block}` : block);
    }
    requestAnimationFrame(() => promptInputRef.current?.focus());
  };
  // Esc=拒绝的两段式确认:焦点几乎总在输入框,空框时随手一个 Esc(常见意图是取消聚焦/
  // 收心流)不该直接替 agent 递出一个不可撤销的正式拒绝。第一下只把拒绝按钮点亮成
  // 「再按 Esc 确认」,3s 内第二下才真拒;点按钮拒绝不受影响(鼠标点击是明确意图)。
  const [escArmed, setEscArmed] = useState(false);
  useEffect(() => {
    if (!escArmed) return;
    const timer = window.setTimeout(() => setEscArmed(false), 3_000);
    return () => window.clearTimeout(timer);
  }, [escArmed]);
  // 审批对象换了就撤下确认态:上一张卡上武装的 Esc 不能拒掉下一张。
  useEffect(() => { setEscArmed(false); }, [approval?.requestId, terminalAttention?.id, sessionId]);
  // 空输入框 Esc 中断的两段式确认（走查 C-9），口径同上面的 Esc 拒绝：3 秒自动复位，
  // 一开口打字、回合结束、换会话都撤销。
  const [escInterruptArmed, setEscInterruptArmed] = useState(false);
  useEffect(() => {
    if (!escInterruptArmed) return;
    const timer = window.setTimeout(() => setEscInterruptArmed(false), 3_000);
    return () => window.clearTimeout(timer);
  }, [escInterruptArmed]);
  const denyViaEsc = (deny: () => void) => {
    if (!escArmed) { setEscArmed(true); return; }
    setEscArmed(false);
    deny();
  };
  // 文件拖入 = 添加附件(与粘贴/文件选择器同一条流程、同一个 12 上限)。Tauri 拦截了
  // webview 的原生 drop(DOM 拿不到 File),它的 drag-drop 事件反而直接带**源路径**,
  // 无需像粘贴那样先落临时文件。订阅一次(文案经 tRef 取新鲜值)。
  const [dragHover, setDragHover] = useState(false);
  // 终端页的落点动作经 ref 取新鲜闭包(订阅只挂一次);赋值在 composerGated 等门卡算出之后。
  const dropPathsToTerminalRef = useRef<(paths: string[]) => void>(() => {});
  useEffect(() => {
    let un: (() => void) | undefined;
    let cancelled = false;
    // 非 Tauri 环境(测试/浏览器)下 getCurrentWindow 会抛错,吞掉即可(同 setTitle 的写法)。
    // 挂在窗口上而不是 webview 上：面板开了浏览器页签后 chat 窗口里有两个 webview，
    // Tauri 就把拖放事件改发给窗口（tauri 2.12.5 manager/window.rs 的 emit_to_window），
    // webview 上的监听收不到。窗口上的监听在只有一个 webview 时也照样收得到。
    let webview: ReturnType<typeof getCurrentWindow>;
    try { webview = getCurrentWindow(); } catch { return; }
    webview.onDragDropEvent((event) => {
      if (event.payload.type === "over") return;
      // 新建页开着时对话主区是藏起来的：拖进来的东西不能暗挂到旧会话的 composer 上。
      // 对照 Kimi，拖文件夹进来就是选它当工作区（是不是文件夹由新建页去核实）。
      if (newSessionOpenRef.current) {
        if (event.payload.type === "drop") {
          setDragHover(false);
          const path = event.payload.paths?.[0];
          if (path) dropFolder(path);
          return;
        }
        setDragHover(event.payload.type === "enter");
        return;
      }
      // 终端页没有附件概念:拖入文件按终端惯例把**路径**打进输入行(含空白的加引号、
      // 多个以空格分隔),不把文件暗挂到对话页的 composer 上。遮罩文案随页面切换。
      if (viewRef.current === "terminal") {
        if (event.payload.type === "drop") {
          setDragHover(false);
          const paths = event.payload.paths ?? [];
          if (paths.length > 0) dropPathsToTerminalRef.current(paths);
          return;
        }
        setDragHover(event.payload.type === "enter");
        return;
      }
      if (event.payload.type === "drop") {
        setDragHover(false);
        const paths = event.payload.paths ?? [];
        if (paths.length === 0) return;
        const fresh = (current: Attachment[]) => {
          const known = new Set(current.map((file) => file.path));
          return paths.filter((path) => !known.has(path)).map(attachmentOf);
        };
        setAttachmentNotice(
          attachmentsRef.current.length + fresh(attachmentsRef.current).length > 12
            ? tRef.current.chat.attachmentLimit(12)
            : "",
        );
        setAttachments((current) => [...current, ...fresh(current)].slice(0, 12));
        return;
      }
      setDragHover(event.payload.type === "enter");
    }).then((fn) => { if (cancelled) fn(); else un = fn; }).catch(() => {});
    return () => { cancelled = true; un?.(); };
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 来自 useMainPages 的 ref 与 useCallback([])，引用稳定
  }, []);
  const decideApproval = async (choice: string) => {
    if (!approval || resolvingApproval) return;
    setBrokerOwnsReview(true);
    // 失败时卡片还在（请求未结算），原因由 broker.errorFor 写进卡内；下一次轮询会恢复
    // 仍有效的请求，hook 已结束则保持消失。
    answeringApprovalIdRef.current = approval.requestId;
    const result = await broker.respond(approval.requestId, choice);
    if (result?.ok) setApproval(null);
    else answeringApprovalIdRef.current = null;
  };


  // 输入框有没有东西,决定了 composer 右下角那颗圆钮的身份:空 + 回合运行中 = 停止键,
  // 否则 = 发送键。两个判定要用同一份口径,别在 JSX 里各算各的。
  const hasDraft = prompt.trim().length > 0 || attachments.length > 0;
  const canInterrupt = tone === "running" && !!chatUi?.interrupt_input;
  const stopMode = canInterrupt && !hasDraft;
  // 开口打字（不再是停止态）、回合结束、换会话：武装的 Esc 中断作废。
  useEffect(() => { setEscInterruptArmed(false); }, [stopMode, sessionId]);

  // 屏幕上的卡摆在眼前时（终端里正开着一个等按键的框），会往终端写按键的控件停用。
  // 输入框本身不因卡片禁用：草稿照常可写，发送由 cardLock.send 先拦并说明（见 chat/composerCardLock）。
  const composerLocked = cardLock.controls;
  // 会话不可直接对话(外部终端占用/已结束)时,composer 让位给「先接管/先恢复」门卡:
  // 输入框摆着也发不出去,placeholder 引导远不如把唯一可行的动作直接放在手边(用户反馈)。
  // ptyManaged 用**严格 === false**:它是 DTO 必填字段,真实后端总有值;宁可在信号缺失时
  // 退回旧路径(发送失败再给接管条),也不能把一个其实能对话的会话锁在门外。
  // background 例外:它没有终端可接管,composer 是唯一出口(发送时后端另有拒绝话术)。
  // 已停用的「Meowo 托管」会话不看 supported：没绑定原生 id 的读不到原生记录（supported=false），
  // 也得锁住输入框、给出停用说明——托管通道已删，消息发不出去。
  // 目录已删除同样锁住输入框，门卡换成只读说明（见 dirGone）。
  const composerGated = dirGone || (!!history && !history.background && caps.terminal && history.ptyManaged === false
    && (retiredManaged != null || (history.supported && (externalRunning || history.status === "ended"))));
  // CLI 意外退出（二期 #7）：已结束的会话问一次托管终端的定格快照，后端判定为意外退出
  //（退出码非 0、不是用户结束、不在重启窗口内）就把「会话已结束」换成退出码 + 最后几行输出。
  // since 给最大值：只要退出信息，不要整段 1MiB 的输出回放。
  const endedHere = composerGated && !dirGone && !externalRunning && sessionId > 0;
  // 停用说明只在门卡还挂着时生效：「用官方 CLI 打开」之后 ptyManaged 翻 true，它就是普通原生会话，
  // 占位文字与 + 菜单（附件/斜杠/@）必须恢复（做空 R4：此前恢复后仍显示「已停用」、+ 永久置灰）。
  const retiredGate = composerGated && !dirGone ? retiredManaged : null;
  const [crash, setCrash] = useState<{ id: number; code: number; tail: string | null } | null>(null);
  useEffect(() => {
    if (!endedHere) return;
    let cancelled = false;
    managedTerminalSnapshot(sessionId, Number.MAX_SAFE_INTEGER)
      .then((snap) => {
        if (cancelled || !snap.exited || !snap.exitUnexpected || snap.exitCode == null) return;
        const lines = (snap.exitTail ?? "").split(/\r?\n/).map((line) => line.trimEnd()).filter(Boolean);
        setCrash({ id: sessionId, code: snap.exitCode, tail: lines.length > 0 ? lines.slice(-CRASH_TAIL_LINES).join("\n") : null });
      })
      .catch(() => {});
    return () => { cancelled = true; };
  }, [endedHere, sessionId]);
  // 换了会话或会话恢复了就不再显示（id 对不上即作废，省一次清零的 effect）。
  // 对话进程自己报了失败（崩溃原因已在 acpFailure 里）：终端快照里那次退出是更早的一段，不再显示。
  const crashShown = endedHere && crash?.id === sessionId && !history?.acpFailure ? crash : null;
  // 已被跨 provider 切换接替的会话：只读回看。禁发优先于其它门卡——「恢复会话」对它
  // 是错误动作（会让接续链分叉，store 层也会拒绝再次接替），唯一正确的出口是去链尾。
  const supersededTo = history?.supersededBy ?? null;
  // gate 态(外部占用/已结束/已被接替)禁用而非卸载:卸载会把输入框草稿整个藏起来,
  // 禁用则草稿原样可见,门卡横幅在上方给出唯一可行的动作(接管/恢复/去链尾)。
  const composerDisabled = composerLocked || composerGated || supersededTo != null;
  // 同一条错误只显示一处：带按钮的（在终端打开、去登录、重试）在底部错误条，不带的在门卡里。
  const sendErrorHasExits = !!sendErrorExit && (!!sendErrorExit.retry || !!sendErrorExit.terminal || !!sendErrorExit.actions?.length);
  const gateShowsError = supersededTo == null && composerGated && !dirGone && !sendErrorHasExits && sendError !== t.chat.sendNeedsTakeover;
  // 终端页拖入文件 → 路径写进托管 PTY。后台/外部占用/已结束/已被接替的会话没有可写的
  // 终端,静默忽略(composer 同样被门卡锁着,此处不另起提示)。写失败走发送错误条,
  // 不许「拖了没反应」。
  dropPathsToTerminalRef.current = (paths) => {
    if (!history || history.background || composerGated || supersededTo) return;
    const text = paths.map((path) => (/\s/.test(path) ? `"${path}"` : path)).join(" ");
    writeManagedTerminal(sessionId, text).catch((e) => setSendError(formatBackendError(e, t.locale)));
  };
  // /clear 换代自动跟随：正开着的会话在眼前被同一 PTY 的新段接替（supersededBy 由空变有）
  // 时直接跳到新段——终端进程还是同一个，留在旧段只剩定格画面。冷打开旧段回看时首帧就带
  // supersededBy，不构成「由空变有」，不跳；门卡的「去链尾」仍是回看的出口。
  const supersededWatchRef = useRef({ sid: 0, had: false });
  useEffect(() => {
    if (!history || sessionId <= 0) return;
    const watch = supersededWatchRef.current;
    const had = history.supersededBy != null;
    if (watch.sid !== sessionId) {
      supersededWatchRef.current = { sid: sessionId, had };
      return;
    }
    if (!watch.had && history.supersededBy != null) resetTo(history.supersededBy);
    watch.had = had;
  }, [sessionId, history, resetTo]);
  // 门卡上的「恢复会话」:只拉起托管终端(withSendGuard 里的 ensureWritableTerminal),
  // 不发任何内容;成功后轮询把 ptyManaged 翻真,门卡自动让位给 composer。
  const resumeForChat = () => void withSendGuard(async () => true);
  // 门卡上的「恢复会话」只给终端会话（对话会话没有门卡，发消息时自动重新打开）。
  const resumeEnded = () => resumeForChat();
  // 对话会话的「在终端中继续」：用这段对话的副本分叉出一条新的终端会话并切过去，原对话不停、
  // 不变（CLI 原生分叉，见 fork_session；对话和终端不会同时写同一份记录）。
  const [forkingToTerminal, setForkingToTerminal] = useState(false);
  const forkToTerminal = async () => {
    if (sessionId <= 0 || forkingToTerminal) return;
    setForkingToTerminal(true);
    setSendError("");
    try {
      const grid = launchGrid(terminalGridRef.current);
      const next = await forkSession(sessionId, grid.cols, grid.rows);
      resetTo(next);
      // 落在新终端会话的终端画面上。不走 setView：它此刻还按原对话会话拦着终端视图；
      // 也不记成全局偏好，别的会话照旧从对话页进。
      setViewState("terminal");
    } catch (error) {
      setSendError(formatBackendError(error, t.locale));
    } finally {
      setForkingToTerminal(false);
    }
  };
  // 对话进程停着时重新打开它（幂等：在跑就直接返回）。同一条会话并发的几次共用一个请求；
  // 失败的不留，下次再试。
  const reopenRef = useRef<{ sid: number; promise: Promise<void> } | null>(null);
  const ensureChatOpen = (): Promise<void> => {
    if (!history || history.acp || !history.chatSession) return Promise.resolve();
    const current = reopenRef.current;
    if (current && current.sid === sessionId) return current.promise;
    const promise = reopenChatSession(sessionId).catch((error) => {
      if (reopenRef.current?.promise === promise) reopenRef.current = null;
      throw error;
    });
    reopenRef.current = { sid: sessionId, promise };
    return promise;
  };
  useEffect(() => { reopenRef.current = null; }, [sessionId]);
  // 对话界面的失败（回合出错、未登录、服务商拒绝）显示在输入框上方；同一条只上屏一次。
  // 未登录给去设置登录的入口（登录流程在设置 › Agent）。
  const shownFailureSeq = useRef<{ session: number; seq: number } | null>(null);
  const acpFailure = history?.acpFailure ?? null;
  useEffect(() => {
    // 等 agent 名单到了再上屏：名单没到时 agentName 只能退回 id（「claude 没接受…」）。
    if (!acpFailure || !agentsForOptions) return;
    const seen = shownFailureSeq.current;
    if (seen && seen.session === sessionId && seen.seq === acpFailure.seq) return;
    shownFailureSeq.current = { session: sessionId, seq: acpFailure.seq };
    setSendError(
      chatFailureText(acpFailure, agentName(agentsForOptions, provider ?? ""), t),
      acpFailure.kind === "auth" && !remoteUi()
        ? { actions: [{ label: t.chat.acpFailureLogin, run: () => { if (provider) openAgentSettings(provider); } }] }
        : null,
    );
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [acpFailure?.seq, sessionId, agentsForOptions]);
  const composeRef = useRef<HTMLElement>(null);

  // 「仅收起」：零副作用地把卡收走（不向 PTY 写任何字节），同时留一条可再展开的折叠条。
  const collapseAttention = () => {
    setDismissedAttention(terminalAttention);
    setTerminalAttention(null);
  };
  // 题面展示卡同规（7C-2 尾，复核指出上一版只覆盖了屏幕识别三卡）：收起后同样留折叠条，
  // 否则这张卡收掉就再也回不来——它的来源是 broker 挂起，不像屏幕识别那样会重新匹配。
  const collapseQuestion = () => {
    // 「仅收起」不是「了结」：下面那个 effect 一见 structuredQuestion 变 null 就会调
    // dismissInteractiveQuestion 把后端待处理表清掉，于是轮询立刻回 question:null、
    // liveQuestionId 变 null、判活逻辑把折叠条**自己秒杀**（复核实测：收起后 2.5s 内
    // 恢复入口就没了）。收起这一次要让它跳过——挂起还在，只是卡收起来了。
    collapsingQuestionRef.current = true;
    collapsedQuestionIdRef.current = structuredQuestion?.requestId ?? null;
    setDismissedQuestion(structuredQuestion);
    setStructuredQuestion(null);
  };
  // 折叠条判活：挂起在别处了结（终端答掉 / 300s 超时 / 换了新一轮）后，折叠条必须一起
  // 撤掉——否则它永远挂着，点开是一张已死的卡，去 resolve 一个不存在的请求（复核指出）。
  // 屏幕识别那条靠 revealTerminalAttention(null) 兜底，题面这条此前没有对应物。
  useEffect(() => {
    if (!dismissedQuestion) return;
    if (liveQuestionId !== dismissedQuestion.requestId) setDismissedQuestion(null);
  }, [liveQuestionId, dismissedQuestion]);
  // 折叠条没了（展开/了结/换会话），轮询就不必再替它挡同一个 requestId。
  useEffect(() => {
    if (!dismissedQuestion) collapsedQuestionIdRef.current = null;
  }, [dismissedQuestion, collapsedQuestionIdRef]);
  // 屏幕识别结果在卡片边界统一成 RuntimeRequest；原始按键仍随 terminal 载荷保留，
  // 回答只能写原生 TUI，不能因为与 broker 共用契约就转调 respond_runtime_request。
  const terminalRuntimeRequest = useMemo(
    () => terminalAttention ? asTerminalRuntimeRequest({
      sessionId,
      provider: provider ?? "unknown",
      attention: terminalAttention,
      writable: history?.ptyManaged !== false,
    }) : null,
    [terminalAttention, sessionId, provider, history?.ptyManaged],
  );
  const terminalResponseReady = runtimeRequestTerminalLive(terminalRuntimeRequest);
  // 屏幕上的请求按种类分三张卡：审批（与 broker 审批同一张 ApprovalRequestCard）、提问、其余提示。
  // 种类由规则声明，不看规则 id，也不看详情文法：认不出选项的审批框照样是审批卡，
  // 按钮名称不变，按键按「回车允许一次、Esc 拒绝」兜底（见 requestCard）。
  const commandAttention = terminalAttention?.kind === "approval" ? terminalAttention : null;
  const interactiveAttention = terminalAttention?.kind === "question" ? terminalAttention : null;
  // 屏幕识别就绪 → 可作答的交互选择器接管，结构化题面的展示卡藏起来（同一份题面不双卡）。
  // 题面本身留到表单从屏上消失才清：多问题表单靠它反查当前是第几题，排队的答案也跟着它
  // 存亡。此前一认出表单就清掉题面，第 2 题起的排队答案全被连带清空（只有第 1 题落得下），
  // 识别的开关也跟着关掉。消失要连续 3s 才算：答完一题切到下一题的那一下，画面会短暂
  // 认不出表单。
  const [questionFormSeen, setQuestionFormSeen] = useState(false);
  useEffect(() => {
    if (interactiveAttention) { setQuestionFormSeen(true); return; }
    if (!questionFormSeen) return;
    const timer = window.setTimeout(() => {
      setQuestionFormSeen(false);
      setStructuredQuestion(null);
    }, 3_000);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- setStructuredQuestion 来自 hook，稳定
  }, [interactiveAttention, questionFormSeen]);
  // 换会话 / 题面在别处了结：表单的「见过」标记一起归零。
  useEffect(() => { if (!structuredQuestion) setQuestionFormSeen(false); }, [structuredQuestion]);
  // 终端页的题面展示卡默认收成一条提示：卡片浮在 composer 上方，正好盖住终端底部的真表单。
  // 识别没接管时（卡还在），用户在终端里既看不到表单、卡上又答不了（用户实拍）。
  // 记的是用户在终端页点开过的那张卡，换一轮提问重新收起。对话页不受影响。
  const [questionOpenInTerminal, setQuestionOpenInTerminal] = useState<string | null>(null);
  const questionFoldedInTerminal = view === "terminal" && !!structuredQuestion
    && questionOpenInTerminal !== structuredQuestion.requestId;
  const structuredQuestions = useMemo(
    () => (structuredQuestion ? parseAskUserQuestions(structuredQuestion.input) : []),
    [structuredQuestion],
  );
  // 卡内点选排队的适用形态：至少一题带选项（单/多问题、单/多选皆可）。多问题按问题
  // keyed 排队，落键时先认屏幕上是第几题（见落键 effect 与 matchFocusedQuestion）；
  // 全无选项的纯开放问题没得点，保持纯展示 + 「去终端作答」。
  const queueableInCard = structuredQuestions.some((question) => question.options.length > 0);
  // 提示用的全量排队 label（跨题拍平，「已选…」一句话读完）。
  const queuedLabels = [...queuedAnswers.values()].flat();
  // 点选排队：按问题 keyed 累加/取消，单选点即换（至多一条）、多选勾选切换。
  const toggleQueuedAnswer = (questionIndex: number, label: string) => {
    const multi = structuredQuestions[questionIndex]?.multiSelect === true;
    setQueuedAnswers((current) => {
      const existing = current.get(questionIndex) ?? [];
      const selected = existing.includes(label)
        ? existing.filter((entry) => entry !== label)
        : multi ? [...existing, label] : [label];
      const next = new Map(current);
      if (selected.length === 0) next.delete(questionIndex);
      else next.set(questionIndex, selected);
      return next;
    });
  };
  // 作答卡（broker 挂起代答）：题面来自挂起路径且会话托管时，卡片就是作答面——
  // 多选/多问题/自定义输入全部可答，不再依赖屏幕识别与排队落键。
  // 对话界面会话没有托管终端（ptyManaged=false），提问由对话宿主收答案，同样可以在卡上答。
  const questionAnswerable = runtimeRequestBrokerLive(structuredQuestion) && (history?.ptyManaged !== false || !caps.terminal);
  // 展示形态的题面卡在等终端表单：除了 xterm 可视区，再读后端按 PTY 尺寸重建的屏幕认表单。
  // xterm 网格漂移、可视区不在底部、手机上没有终端时，原先的识别永远等不到表单（11-03 实拍），
  // 见 chat/useQuestionFormProbe。桌面与手机同一条路径。
  const questionFormProbe = useQuestionFormProbe({
    sessionId,
    active: !!structuredQuestion && !questionAnswerable && history?.ptyManaged === true,
    othersSeeForm: interactiveAttention != null,
    grammar: () => attentionGrammarRef.current,
    onAttention: revealTerminalAttention,
  });
  // 题面卡在场、终端表单 8s 还没被屏幕识别接管：写一条诊断，带上识别看到的屏幕末尾。
  // 用户实拍过卡在这一步（卡上答不了、终端表单被盖住），当时没留下任何现场，只能等复现。
  // 每道题只记一次；手机端不写（远程桥不放行，写的也是宿主磁盘）。
  const loggedQuestionRef = useRef<string | null>(null);
  const waitingForQuestionForm = !!structuredQuestion && !questionAnswerable && history?.ptyManaged === true
    && !questionFormSeen && !remoteUi();
  useEffect(() => {
    const requestId = structuredQuestion?.requestId;
    if (!waitingForQuestionForm || !requestId || loggedQuestionRef.current === requestId) return;
    const timer = window.setTimeout(() => {
      loggedQuestionRef.current = requestId;
      // 画面只记轮廓（文字换成 x）：认表单看的是结构，日志里不留消息正文与终端上的文字。
      const tail = lastScreenRef.current.split("\n").map((line) => line.trimEnd()).filter(Boolean)
        .slice(-12).map((line) => maskScreenLine(line.slice(0, 80)));
      logChatEvent(sessionId, {
        kind: "card_unrecognized",
        reason: "question_form_not_seen_8s",
        detail: { view, attention: terminalAttention?.id ?? "none", lines: tail.length, shape: tail.slice(-4).join(" ⏎ ") },
      });
    }, 8_000);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- 只按「是否在等」与题目切换重新计时
  }, [waitingForQuestionForm, structuredQuestion?.requestId]);
  // 全部题目都能在卡内表达（题面非空且不重复）时，终端视图下的卡本身就是作答面，
  // 「放行给终端」按钮藏掉；表达不了的题目（提交会错位）它仍是唯一出口，保留。
  const questionCardRepresentable = answersRepresentable(structuredQuestions);
  // 作答卡的逐题草稿操作：单选点即换（再点取消），多选勾选切换。
  const selectQuestionOption = (questionIndex: number, label: string) => {
    const multi = structuredQuestions[questionIndex]?.multiSelect === true;
    setQuestionAnswers((current) => {
      const next = new Map(current);
      const draft = next.get(questionIndex) ?? { selected: [], custom: "" };
      const selected = draft.selected.includes(label)
        ? draft.selected.filter((entry) => entry !== label)
        : multi ? [...draft.selected, label] : [label];
      next.set(questionIndex, { ...draft, selected });
      return next;
    });
  };
  const setQuestionCustom = (questionIndex: number, text: string) => {
    setQuestionAnswers((current) => {
      const next = new Map(current);
      const draft = next.get(questionIndex) ?? { selected: [], custom: "" };
      next.set(questionIndex, { ...draft, custom: text });
      return next;
    });
  };
  // 每题都有内容（点选或自定义）才可提交；映射即 answers: 的 payload。
  const answerMap = composeAnswers(structuredQuestions, questionAnswers);
  const unansweredCount = structuredQuestions.filter((_, index) => {
    const draft = questionAnswers.get(index);
    return !(draft && (draft.selected.length > 0 || draft.custom.trim()));
  }).length;
  // 提交：答案映射 → broker 以 Answer 回 hook（allow + updatedInput.answers），agent 直接继续。
  // 复用 resolvingApproval 在途锁（与审批同类的终止动作）。
  const submitQuestionAnswers = async () => {
    if (!questionAnswerable || !structuredQuestion || resolvingApproval || !answerMap) return;
    const result = await broker.respond(structuredQuestion.requestId, `answers:${JSON.stringify(answerMap)}`);
    if (result?.ok) setStructuredQuestion(null);
    // 挂起可能已在别处结算（超时/回合终止）：说明原因，卡随下一拍轮询降级或消失。
    else if (result) setSendError(result.message);
  };
  // 作答卡的「去终端作答」：把挂起交还终端（broker 回 Pass → 表单随权限流程出现在
  // 终端），切到终端页等它。
  const sendQuestionToTerminal = async () => {
    if (!questionAnswerable || !structuredQuestion || resolvingApproval) return;
    // 失败也照样切过去：已在别处结算时，表单要么已在终端，要么请求已了结。
    await broker.respond(structuredQuestion.requestId, "pass");
    // 远程没有终端视图：放行后终端表单出现，由屏幕识别的作答卡（interactiveAttention）
    // 接手，手机上逐题点选即可。
    if (!remoteUi()) setView("terminal");
  };
  // 审批卡的视图模型：broker 还扣着、没超时的审批优先，其次是屏幕上认出的审批框，两条通道
  // 归一成同一份模型交给同一张卡（见 chat/requestCard）。
  // broker 必须排在屏幕框前面：Claude 的审批框与 PermissionRequest hook 同时在场、谁先答算谁
  // （permission_prompt_races_hook）。以前屏幕框优先，卡片往终端里落键，Claude 放行了，可 broker
  // 扣着的那条 hook 请求没人结算，要等工具跑完 DB 清位才判「在别处处理」——命令跑多久，侧栏就挂多久
  // 「待批准」，结束时对话窗还冒一句「该审批已在别处处理或已过期」（2026-11-26 dev 实测：30 秒命令，
  // broker 请求在放行后又挂了 30.5 秒）。broker 一结算，Claude 自己收掉终端里的框。
  // 屏幕上是别的框（信任页、提问）时不抢，broker 卡超时交还终端后也让给屏幕框。
  const brokerApprovalFirst = !!approval && runtimeRequestBrokerLive(approval) && !approvalTimedOut
    && (!terminalAttention || !!commandAttention);
  const approvalRequest = brokerApprovalFirst
    ? approval
    : commandAttention && terminalRuntimeRequest
      ? terminalRuntimeRequest
      : !terminalAttention && approval ? approval : null;
  const approvalModel = useMemo(
    () => (approvalRequest ? approvalCardModel(approvalRequest, t, approvalTimedOut) : null),
    [approvalRequest, t, approvalTimedOut],
  );
  // 手机端 history.pendingReview 往往比 broker 结构化审批早到一拍。立即渲染 RemoteTerminalKeys
  // 会先闪一张终端按键卡，再换成正常审批卡（2026-11-16 用户两张实拍）。给接收通道一个短交接窗；
  // 超过窗口仍没有结构化卡，才展示真正的终端兜底。
  const terminalFallbackCandidate = view === "chat" && !terminalAttention && !approval && !brokerOwnsReview && !screenAnswered
    && !!terminalReview && history?.ptyManaged !== false;
  const terminalFallbackKey = terminalFallbackCandidate && remoteUi() ? `${sessionId}:${terminalReview}` : null;
  const [terminalFallbackReadyKey, setTerminalFallbackReadyKey] = useState<string | null>(null);
  useEffect(() => {
    if (!terminalFallbackKey) {
      setTerminalFallbackReadyKey(null);
      return;
    }
    const timer = window.setTimeout(() => setTerminalFallbackReadyKey(terminalFallbackKey), 800);
    return () => window.clearTimeout(timer);
  }, [terminalFallbackKey]);
  const terminalFallbackShown = terminalFallbackCandidate
    && (!remoteUi() || terminalFallbackReadyKey === terminalFallbackKey);

  // C-9：overlay 层是否有卡在场(供 wrapper 挂 is-active,消息列表底部淡出过渡随之启停)。
  // 条件镜像下方渲染分支:屏幕识别三卡互斥,题面两形态互斥,三类之间可并存(overlay 内纵向堆叠)。
  // 提问卡（屏幕识别选择器 + 题面两形态）用户要求两视图都出：broker 挂起时终端画面上
  // 什么都没有，终端视图看不到卡就不知道 agent 在等——状态在同一组件里，两边渲染天然同步。
  const hasOverlayCard = Boolean(
    interactiveAttention
    || (structuredQuestions.length > 0 && !terminalAttention && !approval)
    || (view === "chat" && (
      commandAttention
      || (terminalAttention && !commandAttention && !interactiveAttention)
      || (!terminalAttention && (approval || terminalFallbackShown))
    )),
  );
  // 屏幕菜单/审批「一次性作答」的在途去重(对应 broker 审批的 resolvingApproval):写 PTY
  // 到卡片随 .then 收起之间有窗口,期间极快双击会把 option.input 落键两次——命令审批场景
  // 等于替用户答两次。只锁**会收卡的终止动作**,多选勾选(卡片留驻)的连点不受影响。
  const optionResolvingRef = useRef(false);
  // 替用户在终端选择框里按键（带回车）之前现读一帧：Claude 输入框正显示着建议回复，说明选择框已经
  // 不在了（卡片过期：用户在终端里答过、或框自己关了，识别还没跟上）。这时的回车会落到输入框，
  // Claude 会把那句建议直接发出去（空框有建议时 Enter 即提交）——不按，收卡，说一句。
  // 只在这一家画建议、按键里有回车时才多读这一帧；读不到画面照常按（不比以前更差）。
  // 经这里的按键排成一条队按点击顺序落：多选连勾的「方向键+回车」是相对上一次焦点算的，先读帧再写
  // 会让读得快的那次插到前面，勾错项（独立审查：第 1 次读帧 80ms、第 2 次 5ms 时实测乱序）。
  const attentionKeysQueue = useRef<Promise<unknown>>(Promise.resolve());
  const writeAttentionKeys = (input: string): Promise<true | "gone"> => {
    const spec = chatUi?.composer;
    const target = sessionId;
    const run = async (): Promise<true | "gone"> => {
      if (spec?.suggestion_placeholder && /[\r\n]/.test(input)) {
        const frame = await terminalComposerIo(target).frame().catch(() => null);
        if (suggestionOnScreen(readComposerFrame(frame, spec), spec) !== null) {
          logChatEvent(target, { kind: "card_unrecognized", reason: "attention_gone_suggestion_shown", detail: { what: "terminal_keys" } });
          setTerminalAttention(null);
          // 菜单类卡片（/model）过期时也把菜单识别的状态复位，否则按钮会停在「菜单开着」。
          terminalMenuOpenRef.current = false;
          terminalMenuSeenRef.current = false;
          setTerminalMenuOpen(false);
          setSendError(t.chat.attentionGone, { terminal: true });
          return "gone";
        }
      }
      await writeManagedTerminal(target, input);
      return true;
    };
    const next = attentionKeysQueue.current.then(run, run);
    attentionKeysQueue.current = next.catch(() => {});
    return next;
  };
  const chooseTerminalOption = (option: { input: string; pointer?: boolean; label?: string } | undefined, responseReady = terminalResponseReady) => {
    if (!option || !responseReady || optionResolvingRef.current) return;
    // 选完这次菜单就结束了：关掉识别窗口，否则按钮会一直停在「收起」态。
    // 判据取 attention 本身的类型而不是识别窗口是否还开着——窗口会到点自灭，
    // 用户慢慢选的话就漏掉刷新了。
    const wasModelMenu = terminalAttention?.kind === "menu";
    setMenuWatchUntil(0);
    optionResolvingRef.current = true;
    // 要用鼠标点的选项（横排选项行，焦点在屏幕文字里看不出）：现读屏幕定位再点，找不到就什么都不发（见 chat/terminalPointer）。
    const answered = option.pointer && option.label
      ? clickOptionInTerminal(sessionId, option.label)
      : writeAttentionKeys(option.input);
    void answered
      .then((sent) => {
        if (!isCurrentOperation() || sent === "gone") return;
        if (!sent) { setSendError(t.chat.optionNotFound, { terminal: true }); return; }
        terminalMenuOpenRef.current = false;
        terminalMenuSeenRef.current = false;
        setTerminalMenuOpen(false);
        setTerminalAttention(null);
        setScreenAnswered(true);
        // 模型平时由 Stop hook 落库，而 `/model` 切换不产生 Stop——不主动刷一次的话，
        // 对话页和贴纸会一直挂着旧模型直到下一条消息跑完。CLI 要一会儿才把新模型写进
        // 会话日志，故稍等再读。
        if (wasModelMenu) window.setTimeout(() => void refreshSessionModel(sessionId).catch(() => {}), 600);
      })
      .catch((error) => setSendError(formatBackendError(error, t.locale)))
      .finally(() => { optionResolvingRef.current = false; });
  };
  // 审批卡上的决定。broker 请求回 broker；屏幕请求在适配层换成按键写进终端
  // （不能因为共用一张卡就转调 respond_runtime_request，终端里的框只认按键）。
  const decideCardApproval = (choice: ApprovalChoice) => {
    if (!approvalModel || !approvalModel.live || approvalModel.state !== "pending") return;
    if (approvalModel.channel === "broker") { void decideApproval(choice); return; }
    if (!commandAttention) return;
    // 说明并拒绝：不是一串按键，要先让那一项进入等输入的状态、认出来才打字（见 chat/terminalTypedAnswer）。
    const reason = denyReasonOf(choice);
    if (reason !== null) {
      const flow = terminalFeedbackFor(commandAttention);
      if (!flow || !terminalResponseReady || optionResolvingRef.current) return;
      optionResolvingRef.current = true;
      void typeAnswerIntoTerminal(sessionId, flow, reason)
        .then((outcome) => {
          if (!isCurrentOperation()) return;
          if (outcome === "sent") { setTerminalAttention(null); setScreenAnswered(true); return; }
          // 没进入等输入的状态：说明没有写进终端，审批框还在，卡片留着让用户重试或直接拒绝。
          logChatEvent(sessionId, { kind: "card_unrecognized", reason: "typed_answer_not_ready", detail: { what: "deny_reason" } });
          setSendError(t.chat.denyReasonNotSent, { terminal: true });
        })
        .catch((error) => setSendError(formatBackendError(error, t.locale)))
        .finally(() => { optionResolvingRef.current = false; });
      return;
    }
    const input = terminalInputForChoice(commandAttention, choice);
    if (input === null) return;
    // 持久放行在有的 CLI 上还要过一道确认页：记一笔，认出确认页时替用户确认。
    if (isPersistentChoice(choice)) followUpRef.current = { session: sessionId, rule: commandAttention.id, at: Date.now() };
    chooseTerminalOption(terminalOptionForChoice(commandAttention, choice) ?? { input });
  };
  /// 放弃这次静默选模型：收掉 CLI 菜单、停转圈、只报一句。kimi 菜单的 Esc 有搜索词时先清词，
  /// 第二下才关菜单（model-selector 的 handleInput），搜过就按两下；分两次写——合成一次写入
  /// 会被当成 Alt+Esc。
  const abandonModelPick = (wanted: { searched?: boolean }, message: string, exit: SendErrorExit | null = null) => {
    modelPickTimer.cancel();
    pendingModelPickRef.current = null;
    setModelPicking(false);
    setMenuWatchUntil(0);
    terminalMenuOpenRef.current = false;
    terminalMenuSeenRef.current = false;
    setTerminalMenuOpen(false);
    void writeInterruptKeys((data) => writeManagedTerminal(sessionId, data), "\x1b", wanted.searched ? 2 : 1).catch(() => {});
    logChatEvent(sessionId, { kind: "switch_unconfirmed", reason: "terminal_menu_pick_abandoned", detail: { what: "model", searched: !!wanted.searched } });
    setSendError(message, exit);
  };
  /// 菜单迟迟认不出（或搜索后没再画出来）：到点收尾并说清楚，不留一个永远转圈的按钮。
  const armModelPickTimeout = () => {
    modelPickTimer.start(() => {
      const wanted = pendingModelPickRef.current;
      // 搜过之后再没认出菜单，多半是搜索结果为空（kimi 画 No matches，不成菜单）：照实说没找到。
      // 菜单没认出（超时）可以再试一次；搜过仍没有的是菜单里真没这个名字，重试也一样，只给看终端画面。
      if (wanted) abandonModelPick(wanted, wanted.searched ? t.chat.modelPickNotFound(wanted.label) : t.chat.modelSwitchUnconfirmed,
        wanted.searched ? { terminal: true } : { retry: () => onModelPickRef.current(wanted.id), terminal: true });
    }, 12_000);
  };
  // 配置目录里点选的模型：CLI 菜单画出来后按显示名找到那一项替用户选中（kimi 的 /model 菜单
  // 列的正是 config 里的 display_name）。先比全名，再取「以它开头」里最短的——K3 不能落到
  // K3-256k 上。认不出就作罢，菜单卡照常上屏让用户自己选，不瞎按。
  autoPickModelRef.current = (options) => {
    const wanted = pendingModelPickRef.current;
    pendingModelPickRef.current = null;
    // 与菜单识别窗口同长（20s）：过期的待选不能落到之后用户自己打开的菜单上。
    if (!wanted || Date.now() - wanted.at > 20_000) return false;
    modelPickTimer.cancel();
    setModelPicking(false);
    // 只比第一列：kimi 的菜单行是「名称  provider  ← current」多列对齐（识别时已压成双空格）。
    const norm = (text: string) => text.toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");
    const nameOf = (label: string) => norm(label.split(/\s{2,}/)[0] ?? label);
    const target = norm(wanted.label);
    const option = options.find((candidate) => nameOf(candidate.label) === target)
      ?? options
        .filter((candidate) => nameOf(candidate.label).startsWith(target))
        .sort((a, b) => nameOf(a.label).length - nameOf(b.label).length)[0];
    if (!option?.input && !wanted.searched) {
      armModelPickTimeout();
      // 当前屏没有（kimi 的列表分页显示，All 页里的模型不一定在第一屏；2.4.0 起分 provider
      // 标签页）：菜单自带输入即搜索（SearchableList，按显示名过滤），把名字打进去，等过滤后
      // 的菜单重画再认一次。比按 Tab 逐页翻稳——不用猜分页与标签顺序。
      pendingModelPickRef.current = { ...wanted, searched: true, at: Date.now() };
      setModelPicking(true);
      void writeManagedTerminal(sessionId, wanted.label).catch(() => {});
      return true;
    }
    if (!option?.input) {
      // 搜过仍认不出（菜单改版、名字对不上）：收掉 CLI 菜单，只报一句。用户点的是 GUI
      // 菜单，把 CLI 的整张菜单卡甩到对话页上是另一种界面闯进来（用户实拍反馈）。
      abandonModelPick(wanted, t.chat.modelPickNotFound(wanted.label), { terminal: true });
      return true;
    }
    // 自动选择在 reveal 写卡之前执行，派生请求此刻还是上一帧；当前菜单事件本身就是实时证明，
    // 但会话是否可写仍必须独立成立。
    chooseTerminalOption(option, history?.ptyManaged !== false);
    // 模型平时由 Stop hook 落库，/model 切换不产生 Stop：稍等 CLI 写下新模型再刷一次。
    window.setTimeout(() => void refreshSessionModel(sessionId).catch(() => {}), 900);
    return true;
  };
  // Esc = 拒绝本次请求。审批卡上的 kbd 徽章得说话算话,键在这里真绑上。
  // Enter→允许没绑,也不打算绑——输入框外随手一个回车就放行一条命令,换不来那点快捷。
  // 数字键是明确意图（对照 Kimi 审批卡的 1/2/3）：1 = 允许一次，2.. = 依次的持久放行。
  // 焦点在输入框/终端/按钮上时让开,那里的键另有主人（收补全菜单、写进 PTY、按钮自身）。
  // 无依赖数组是有意的:每次渲染重绑一个 keydown,换闭包永远新鲜。
  // 两条通道同一套键：数字键与 Esc 只认审批卡的模型，不分请求来自 broker 还是屏幕。
  // 用 layout effect：监听要和卡片（连同卡上的数字徽标）在同一次提交里生效。被动 effect 晚一个调度任务才跑，
  // 那一小段时间里徽标已经亮着、按键却没人接（机器忙时测试稳定撞上：按键返回未处理、此后不再重试）。
  useLayoutEffect(() => {
    const model = !settingsOpen && view === "chat" && approvalModel?.live && approvalModel.state === "pending" ? approvalModel : null;
    if (!model) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      const active = document.activeElement;
      const editing = active instanceof HTMLElement && (active.tagName === "TEXTAREA" || active.tagName === "INPUT" || active.isContentEditable);
      if (/^[1-9]$/.test(event.key) && !event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey) {
        // 判据与卡上徽标的显隐同一份（digitKeysOwnedElsewhere）：徽标亮着时按下去就一定生效。
        if (digitKeysOwnedElsewhere(active) || hasEscLayers() || resolvingApproval) return;
        const choice = approvalChoiceForKey(event.key, model.actions.persistent.length);
        if (choice === "allow_once" && !model.actions.allowOnce) return;
        if (choice) { event.preventDefault(); decideCardApproval(choice); }
        return;
      }
      if (event.key !== "Escape" || !model.actions.deny) return;
      // 层栈让位（escLayers.ts）：任何浮层（菜单/弹层/灯箱/切换器/补全）开着时，
      // 这次 Esc 属于它们——统一判据，不再依赖各浮层「记得」用哪种截停约定。
      if (hasEscLayers()) return;
      if (editing) return;
      event.preventDefault();
      // 两段式:第一下点亮确认,第二下才真拒(见 denyViaEsc)。
      denyViaEsc(() => decideCardApproval("deny"));
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const chooseInteractiveOption = (option: TerminalAttentionOption) => {
    if (!option.input || !terminalResponseReady) return;
    // 终止动作在途时不再接受点选(见 optionResolvingRef):多选勾选不置位,故连勾不受影响。
    if (optionResolvingRef.current) return;
    if (option.kind === "choice") {
      setTerminalAttention((current) => current?.kind !== "question" ? current : current.absoluteKeys ? {
        // 数字键直选的表单（kimi）：按键与焦点无关，只就地翻转这一项的勾。
        ...current,
        options: current.options?.map((entry) => (
          entry.position === option.position ? { ...entry, selected: !entry.selected } : entry
        )),
      } : {
        ...current,
        options: current.options?.map((entry) => {
          const position = entry.position ?? 0;
          const target = option.position ?? 0;
          const delta = position - target;
          return {
            ...entry,
            selected: entry.position === option.position ? !entry.selected : entry.selected,
            focused: entry.position === option.position,
            input: delta < 0 ? "\x1b[A".repeat(-delta) + "\r" : "\x1b[B".repeat(delta) + "\r",
          };
        }),
      });
    }
    // 单选形态(无独立 submit 项,回车即提交)下 choice 落键就是作答完成:立即收卡。
    // 原来卡片停留到下一轮屏幕识别才消失,期间再点一下,第二串「方向键+回车」会打进
    // 已经翻页的终端画面,落点不可控。多选(有 submit 项)保持可交互,提交仍归用户。
    const soleChoice = option.kind === "choice"
      && !terminalAttentionRef.current?.options?.some((entry) => entry.kind === "submit");
    // 收卡的终止动作(提交/直答/单选即答)才上在途锁;多选勾选留驻,连勾自由。
    const terminates = option.kind === "submit" || option.kind === "chat" || soleChoice;
    if (terminates) optionResolvingRef.current = true;
    void writeAttentionKeys(option.input)
      .then(() => { if (terminates) setTerminalAttention(null); })
      .catch((error) => setSendError(formatBackendError(error, t.locale)))
      .finally(() => { if (terminates) optionResolvingRef.current = false; });
  };
  // 排队作答的落键时刻：屏幕识别接管（表单确认在屏）后，把题面卡上点选的答案自动写进
  // 表单。choice 的 input 是「方向键定位 + 回车」——单选即完成作答，多选是勾选该项、
  // 提交仍归用户。匹配不上（截断歧义/认不出第几题）就保持交互卡让用户手点，绝不猜。
  useEffect(() => {
    if (!interactiveAttention || queuedAnswers.size === 0) return;
    // 当前聚焦第几题：单问题恒为第 0 题；多问题用题面原文反查（matchFocusedQuestion）。
    // 认不出（歧义/题面折行断裂）→ 保留排队不盲写：跨题把答案落到错的题上，比不答糟得多。
    const focused = structuredQuestions.length <= 1
      ? 0
      : matchFocusedQuestion(structuredQuestions, interactiveAttention.text);
    if (focused == null) return;
    const labels = queuedAnswers.get(focused);
    // 聚焦题没排队答案（用户只点了别的题）→ 等它轮到再落，不动屏幕上的表单。
    if (!labels || labels.length === 0) return;
    const clearFocused = () => setQueuedAnswers((current) => {
      if (!current.has(focused)) return current;
      const next = new Map(current);
      next.delete(focused);
      return next;
    });
    const choices = (interactiveAttention.options ?? []).filter((option) => option.kind === "choice");
    // 单选形态（无独立 submit 项，回车即提交）：一次落键作答完成，沿用单发路径。
    if (!interactiveAttention.options?.some((option) => option.kind === "submit")) {
      const match = matchOptionByLabel(choices, labels[0]);
      // 匹配不上就**保留**排队状态：清掉的话用户的点击被静默吞掉，提示还从「已选…」
      // 变回「点选答案…」，什么解释都没有。留着等下一帧识别（表单可能还在渲染中），
      // 收卡或手动取消时自然清空。
      if (!match) return;
      clearFocused();
      chooseInteractiveOption(match);
      return;
    }
    // 多选形态：勾选序列一次性排好再逐条等待落键（每次勾选都是相对焦点的移动，并发
    // 乱序会把勾选打到错的项上）；提交仍归用户（卡保留，submit 项在屏）。
    // 数字键直选的表单（kimi）每项的按键是固定的，不用按焦点推算移动。
    const writes = interactiveAttention.absoluteKeys
      ? [...new Set(labels.map((label) => matchOptionByLabel(choices, label)))]
        .flatMap((match) => (match?.input ? [{ option: match, input: match.input }] : []))
      : planQueuedChoiceWrites(choices, labels);
    if (writes.length === 0) return; // 全部匹配不上：保留排队，等下一帧识别
    clearFocused();
    void (async () => {
      for (const write of writes) {
        if (!mountedRef.current) return;
        try {
          await writeManagedTerminal(sessionId, write.input);
        } catch (error) {
          setSendError(formatBackendError(error, t.locale));
          return;
        }
        // 与 chooseInteractiveOption 同规则的乐观镜像：勾选项翻转 selected、焦点跟进。
        setTerminalAttention((current) => current?.kind !== "question" ? current : {
          ...current,
          options: current.options?.map((entry) => ({
            ...entry,
            selected: entry.position === write.option.position ? !entry.selected : entry.selected,
            focused: current.absoluteKeys ? entry.focused : entry.position === write.option.position,
          })),
        });
      }
    })();
    // eslint-disable-next-line react-hooks/exhaustive-deps -- chooseInteractiveOption 每次渲染新建，按值依赖会空转
  }, [interactiveAttention, queuedAnswers, structuredQuestions]);

  const submitCustomAnswer = (option: TerminalAttentionOption) => {
    const value = questionCustomText.trim();
    if (!value || !option.input || !terminalResponseReady) return;
    // 插件给这一项声明了分步的打字流程（kimi 表单的 Other）：先进入编辑、认出来才打字（见 chat/terminalTypedAnswer）。
    if (option.typed) {
      if (optionResolvingRef.current) return;
      optionResolvingRef.current = true;
      void typeAnswerIntoTerminal(sessionId, option.typed, value)
        .then((outcome) => {
          if (!isCurrentOperation()) return;
          if (outcome === "sent") { setQuestionCustomText(""); return; }
          logChatEvent(sessionId, { kind: "card_unrecognized", reason: "typed_answer_not_ready", detail: { what: "custom_answer" } });
          setSendError(t.chat.customAnswerNotSent, { terminal: true });
        })
        .catch((error) => setSendError(formatBackendError(error, t.locale)))
        .finally(() => { optionResolvingRef.current = false; });
      return;
    }
    void writeAttentionKeys(option.input + value + "\r")
      .then((sent) => { if (sent === true) setQuestionCustomText(""); })
      .catch((error) => setSendError(formatBackendError(error, t.locale)));
  };

  const remoteListMode = remoteUi() && narrow && sessionId === 0;
  const remoteBackMode = remoteUi() && narrow && sessionId !== 0;
  const showRemoteSessions = useCallback(() => {
    restoredSessionId = 0;
    try { localStorage.removeItem(REMOTE_LAST_SESSION_KEY); } catch { /* 隐私模式退化为每次手选 */ }
    setOverlaySidebar(false);
    resetTo(0);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 来自 useSidebarLayout 的 useState setter，引用稳定
  }, [resetTo]);
  // 手机「列表 → 会话」接上浏览器历史（用户问「会话页向右滑能不能返回」）：进会话压一条
  // 历史记录，iPhone Safari 的左缘右滑、安卓返回键就回到会话列表——此前导航全在页内，
  // 历史里没有这一步，右滑直接退出了整个 Meowo 页面。顶栏返回钮也走 history.back()，
  // 两条路同一个出口，不会多出一条要按两次才退得掉的记录。
  useEffect(() => {
    if (!remoteBackMode) return;
    const marked = (window.history.state as { meowoChat?: boolean } | null)?.meowoChat === true;
    if (!marked) {
      try { window.history.pushState({ ...(window.history.state ?? {}), meowoChat: true }, ""); } catch { /* 沙箱化环境拿不到历史：退化为只有返回钮 */ }
    }
    const onPop = (event: PopStateEvent) => {
      if ((event.state as { meowoChat?: boolean } | null)?.meowoChat === true) return;
      showRemoteSessions();
    };
    window.addEventListener("popstate", onPop);
    return () => window.removeEventListener("popstate", onPop);
  }, [remoteBackMode, showRemoteSessions]);
  // 不经返回手势回到列表（如标记完成后无下一条可切）时，压的那条记录还在栈顶：列表页
  // 右滑会先「白退一步」毫无反应。回到列表即把它退掉；此时 onPop 已卸载，不会再触发一次。
  useEffect(() => {
    if (!remoteListMode) return;
    if ((window.history.state as { meowoChat?: boolean } | null)?.meowoChat === true) window.history.back();
  }, [remoteListMode]);
  // M-2（走查 2026-11-12）：手机上「更改」页（全屏右侧面板）也压一条历史，右滑先关它回到对话，
  // 原先一滑就连对话一起退回了会话列表。
  useHistoryLayer(remoteBackMode && panelState.visible, panelActions.hide);
  const goBackToRemoteList = useCallback(() => {
    const state = window.history.state as { meowoChat?: boolean; meowoLayer?: string } | null;
    // 栈顶是浮层记录（M-2）时退一步只会关掉浮层：直接回列表，浮层与对话两条记录由各自的收尾退掉。
    if (state?.meowoChat === true && !state.meowoLayer) window.history.back();
    else showRemoteSessions();
  }, [showRemoteSessions]);
  // 手机远程用「列表 ↔ 对话」导航；其余平台保留侧栏折叠/展开按钮。
  // 独立顶栏与标题行在手机合并为一行，避免窗口控制与刘海安全区吃掉过多高度。
  const compactChrome = remoteUi() && narrow;
  // 窗口左上角的应用 logo（用户要求）。只是标识，不可点；同样是拖拽区，按住它照样能拖窗。
  const appLogo = <img className="chat-app-logo" src={appLogoUrl} width={18} height={18} alt="" draggable={false} data-tauri-drag-region />;
  const sidebarToggleButton = (
    <button
      type="button"
      className={"chat-sidebar-open" + (remoteBackMode ? " is-back" : "")}
      aria-label={remoteBackMode ? t.remote.backToSessions : sidebarVisible ? t.chat.sidebarCollapse : t.chat.sidebarExpand}
      data-tip={remoteBackMode ? undefined : remoteUi() ? (sidebarVisible ? t.chat.sidebarCollapse : t.chat.sidebarExpand) : tipWithKeys(sidebarVisible ? t.chat.sidebarCollapse : t.chat.sidebarExpand, "Ctrl+B")}
      aria-expanded={remoteBackMode ? undefined : sidebarVisible}
      onClick={remoteBackMode ? goBackToRemoteList : toggleSidebar}
    >
      {remoteBackMode ? (
        <Icon glyph={icChevronLeft} size={16} />
      ) : (
        <Icon glyph={icSidebarLeft} size={16} />
      )}
    </button>
  );

  // 三栏宽度按 .chat-body 实测宽重新钳制（chat/paneLayout）：侧栏和面板互相扣、对话区保 320，
  // 窗口缩小时跟着回收；存储里用户拖的宽度不动，窗口拉回宽时原样恢复。
  const dockedSidebar = !narrow && !sidebarCollapsed;
  const dockedPanel = !!cwd && !remoteUi() && shownPanelState.visible && !panelState.expanded;
  const panes = fitPanes({ body: chatBodyWidth, sidebar: dockedSidebar ? sidebarWidth : null, panel: dockedPanel ? diffResize.width : null, ui: uiScale, gutter: remoteUi() ? 0 : surfaceGutter(dockedSidebar) });
  const shownSidebarWidth = panes.sidebar ?? sidebarWidth;
  const shownPanelWidth = panes.panel ?? diffResize.width;

  return (
    <div className={"chat-window" + (view === "terminal" ? " is-terminal" : "") + (compactChrome ? " is-remote-compact" : "") + (remoteListMode ? " is-remote-list" : "") + (narrow || sidebarCollapsed ? " is-sidebar-undocked" : "")}>
      {/* 网络图片的放行按会话记，手机桥解析本地路径也要带会话（remoteImageGate.ts）。面板、Dock 都在它下面。 */}
      <ChatSessionContext.Provider value={sessionId !== 0 ? sessionId : null}>
      <DevBadge />
      {/* 拖拽落点遮罩:文件悬在窗口上时给「松开以添加附件」的明确反馈（设置页开着时不弹出）。 */}
      {dragHover && !settingsOpen && (
        <div className="chat-drop-overlay" aria-hidden="true">
          <span>{newSessionOpen ? t.newSession.dropToWorkspace : view === "terminal" ? t.chat.dropToTerminal : t.chat.dropToAttach}</span>
        </div>
      )}
      {/* M-1（走查 2026-11-12）：进对话时列表只藏不卸载，返回时搜索词、页签、滚动位置都还在。
          原先只在列表模式挂载，从对话返回一切重置。 */}
      {remoteUi() && narrow && (
        <RemoteSessionList
          hidden={!remoteListMode}
          activeId={sessionId}
          approvalAwaitingIds={approvalAwaitingIds}
          visibleOrderRef={sidebarOrderRef}
          searchInputRef={sidebarSearchRef}
          onSelect={selectFromOverlay}
          onPrefetch={prefetchSession}
        />
      )}
      {/* Windows/Linux：独立顶栏（拖拽区 + 标准 − □ × 控制组），进入应用内设置页时切为 36px 顶栏（46×36 窗控钮）并隐去侧栏开关。 */}
      {!isMac() && !compactChrome && !remoteListMode && (
        <header className={"chat-topbar" + (settingsOpen ? " is-settings" : "")} data-tauri-drag-region>
          {appLogo}
          {!settingsOpen && sidebarToggleButton}
          {/* 最小化/最大化/关闭是桌面窗口能力,手机浏览器没有可控窗口——远程隐藏。 */}
          {!remoteUi() && <WindowControls onClose={close} layoutKey={settingsOpen ? "settings" : "main"} />}
        </header>
      )}
      {/* macOS：常态下红绿灯嵌在侧栏/标题行内，进入应用内设置页时给顶栏留 36px 拖拽条，避免红绿灯压住「返回应用」。 */}
      {isMac() && !compactChrome && !remoteListMode && settingsOpen && (
        <header className="chat-topbar is-settings is-mac" data-tauri-drag-region />
      )}
      {/* 窄窗浮窗形态（Kimi 式全高抽屉）：挂在窗口层级、从最顶盖到最底——锚在 chat-body
          会被顶栏截一刀（实拍反馈「被分割」）。scrim 点外关；抽屉自带头部行放开关钮，
          与顶栏同高同位，视觉上按钮原地不动、抽屉从它底下展开；选中会话即收（抽屉惯例）。 */}
      {narrow && drawerMounted && !settingsOpen && (
        <>
          <div className="chat-sidebar-scrim" hidden={!overlaySidebar} onClick={() => setOverlaySidebar(false)} />
          {/* 抽屉宽 = min(侧栏宽, 85vw)（CSS 读 --sidebar-w）：此前写死 244，宽窗拖宽过、调大缩放后
              进窄窗又变回窄的（调研 s14）。 */}
          <div className="chat-sidebar-overlay" hidden={!overlaySidebar} style={{ "--sidebar-w": `${Math.round(sidebarWidth)}px` } as CSSProperties}>
            {/* 与顶栏同样先摆 logo：开关钮才和顶栏里那颗对齐，抽屉展开时看起来原地不动。 */}
            <div className="chat-sidebar-overlay-head">{appLogo}{sidebarToggleButton}</div>
            <ChatSidebar
              activeId={newSessionOpen ? 0 : sessionId}
              newSessionActive={newSessionOpen != null}
              approvalAwaitingIds={approvalAwaitingIds}
              visibleOrderRef={sidebarOrderRef}
              attentionIdsRef={sidebarAttentionRef}
              searchInputRef={sidebarSearchRef}
              onSelect={selectFromOverlay}
              onPrefetch={prefetchSession}
              onCollapse={closeOverlaySidebar}
              onOpenAdmin={openAdminFromOverlay}
              onOpenSettings={openSettingsPage}
            />
          </div>
        </>
      )}
      {/* 应用内设置页：铺满顶栏下方整块区域；下方 .chat-body 仅 hidden 不卸载，完整保留会话与终端状态。 */}
      {settingsOpen && (
        <div className="chat-settings-page">
          <Suspense fallback={null}>
            <SettingsPage
              requestedSection={settingsRequest}
              onClose={closeSettingsPage}
              teamDirtyRef={settingsTeamDirtyRef}
              teamHoldRef={settingsTeamHoldRef}
              onOpenSessionAdmin={openAdminDone}
            />
          </Suspense>
        </div>
      )}
      <div
        ref={chatBodyRef}
        className={"chat-body" + (shownPanelState.visible && (panelState.expanded || remoteUi()) ? " is-diff-max" : "")}
        hidden={settingsOpen}
        // CSS 兜底（.side-panel 的 max-width）也要扣掉常驻侧栏，JS 还没量到的首帧就不会超。
        style={dockedSidebar ? { "--docked-sidebar-w": `${Math.round(shownSidebarWidth)}px` } as CSSProperties : undefined}
      >
      {/* 停靠侧栏 + 分栏柄：柄落在侧栏与主列的缝隙里，拖拽调宽（用户要求：侧栏可拖）。
          窄窗抽屉形态与收起态不渲染（柄在停靠布局里才有意义）。键盘同规：separator
          可聚焦，←/→ 步进 16px 调宽（柄在侧栏右缘，与拖拽方向一致）。 */}
      {!narrow && !sidebarCollapsed && <>
      <ChatSidebar
        activeId={newSessionOpen ? 0 : sessionId}
        newSessionActive={newSessionOpen != null}
        approvalAwaitingIds={approvalAwaitingIds}
        visibleOrderRef={sidebarOrderRef}
        attentionIdsRef={sidebarAttentionRef}
        searchInputRef={sidebarSearchRef}
        width={shownSidebarWidth}
        remoteSettings={remoteUi()}
        onSelect={selectSession}
        onPrefetch={prefetchSession}
        onCollapse={collapseSidebar}
        onOpenAdmin={openAdmin}
        onOpenSettings={openSettingsPage}
      />
      <div
        className="chat-sidebar-resizer"
        role="separator"
        aria-orientation="vertical"
        aria-label={t.chat.diffResize}
        tabIndex={0}
        aria-valuenow={Math.round(shownSidebarWidth)}
        aria-valuemin={sidebarMinWidth}
        onKeyDown={nudgeSidebarWidth}
        onPointerDown={startSidebarResize}
        onDoubleClick={resetSidebarWidth}
      />
      </>}
      {/* L1 内容面：对话列、会话信息栏、右侧面板合成一张圆角面，压在窗口底（L0）上；
          侧栏与顶栏留在面外。圆角、细线环和阴影都画在这一层，里面三栏只用细线分隔。 */}
      <div className="chat-surface">
      {/* 会话管理页占据主列（对照 Kimi）；对话主列不卸载只藏起来，终端、草稿等状态切回来都在。 */}
      {adminOpen && (
        <div className="chat-main chat-admin-main">
          <SessionAdmin key={`${adminStatus}:${adminWorkspaces.join("|")}`} initialWorkspaces={adminWorkspaces} initialStatus={adminStatus} onBack={closeAdmin} onOpen={selectSession} />
        </div>
      )}
      {newSessionOpen && !adminOpen && (
        <div className="chat-main chat-newsession-main">
          <NewSessionPage
            key={newSessionOpen.nonce}
            prefill={newSessionOpen}
            droppedPath={newSessionDrop}
            onOpenSession={selectSession}
            onMoreSessions={openAdminFor}
            onLaunched={(tempId, launchedProvider, message, files) => {
              // 对话界面（ACP）的新会话：后端已经建好真实会话（正数 id），没有终端要等，第一句话直接发。
              if (tempId > 0) {
                const text = [message, ...files.map((file) => file.path)].filter(Boolean).join("\n");
                selectSession(tempId);
                if (text) void sendAcpPrompt(tempId, text).catch((error) => setSendError(formatBackendError(error, t.locale)));
                return;
              }
              unclaimedTempsRef.current.add(tempId);
              abandonFirstPrompt();
              // 第一句话等新会话认领成真 id、终端就绪后发进去（与复制到其他引擎同一条注入路）。
              // 先上屏（用户要求）：跳过去就能看见自己发的话标着「发送中」，不再对着「正在启动…」
              // 干等终端起来；发不出去时收掉气泡、原文和附件退回输入框。
              if (message || files.length > 0) {
                const echoId = outgoingStore.add(tempId, {
                  kind: "echo",
                  text: message || t.chat.queuedAttachmentOnly,
                  attachmentOnly: !message,
                  anchor: freshAnchor(),
                  phase: "sending",
                  draft: { prompt: message, attachments: files },
                });
                handoffRef.current = { prompt: message, failMessage: t.newSession.firstPromptFailed, expectProvider: launchedProvider, at: Date.now(), tempId, realId: null, attachments: files, echoId };
                let release = () => {};
                const done = new Promise<void>((resolve) => { release = resolve; });
                firstEchoRef.current = { tempId, realId: null, echoId, done, release };
              }
              selectSession(tempId);
            }}
          />
        </div>
      )}
      <div className="chat-main" hidden={adminOpen || !!newSessionOpen}>
      <ChatTitleBar
        leading={((isMac() && !sidebarVisible) || compactChrome) && sidebarToggleButton}
        title={history ? (
          <ChatTitleMenu
            title={history.title || t.chat.title}
            provider={history.provider}
            cwd={history.cwd}
            archived={history.archived}
            archiving={archiving}
            starred={!!history.ccSessionId && starredSet.has(history.ccSessionId)}
            onToggleStar={toggleStar}
            onRename={() => setRenaming(true)}
            // 目录已删：分叉与恢复命令都要在原目录里跑，注定失败，不给入口。
            onFork={caps.fork && sessionId > 0 && !dirGone ? () => void forkCurrent() : undefined}
            onCopyResume={resumeCommand && !remoteUi() && !dirGone ? () => copyResumeCommand(resumeCommand) : undefined}
            onCopyConversation={conversationExport.hasContent ? conversationExport.copyConversation : undefined}
            onCopyFinalAnswer={conversationExport.hasFinalAnswer ? conversationExport.copyFinalAnswer : undefined}
            onExportConversation={conversationExport.hasContent ? () => void conversationExport.exportConversation() : undefined}
            forkDisabled={tone === "running" || sending}
            onToggleArchived={() => void toggleArchived()}
            archiveDisabledReason={history.archived && dirGone ? t.chat.dirGoneNoReopen : undefined}
            onSearch={() => { setView("chat"); setSearchOpen(true); }}
            t={t}
          />
        ) : (
          /* 历史未回时：会话列表认得这条会话就先摆它的真实标题（不可点，同版式免得回来时跳），
             认不得（直链打开、刚新建）才降级为通用占位。两者都仍是拖拽区。 */
          (() => {
            const meta = sessionId > 0 ? peekSessionMeta(sessionId) : undefined;
            return meta?.title
              ? <ChatTitlePlaceholder title={meta.title} provider={meta.provider} cwd={meta.cwd} />
              : <div className="chat-title-menu" data-tauri-drag-region>
                  <span className="chat-title" data-tauri-drag-region>{t.chat.title}</span>
                </div>;
          })()
        )}
        archive={history && !history.archived && sessionId > 0 ? { busy: archiving, onClick: () => void toggleArchived() } : null}
        end={history?.endable ? { busy: endingSession, onClick: () => void endSession() } : null}
        cwd={liveCwd}
        prCwd={gitSummary?.isRepo ? liveCwd : (repoChanges?.[0]?.root ?? liveCwd)}
        sessionPrUrl={sessionPrUrl}
        gitSummary={effectiveSummary}
        changesOpen={panelState.visible && panel.active?.type === "diff"}
        panelOpen={panelState.visible}
        terminalOn={view === "terminal"}
        // 改动胶囊：打开或切到改动页签（同 Kimi 的 Ctrl+Shift+G）。它是带按下态的开关，
        // 正在看改动时再点就收起面板。
        onToggleChanges={() => (panelState.visible && (remoteUi() || panel.active?.type === "diff") ? panelActions.hide() : panelActions.openDiff())}
        onTogglePanel={panelActions.toggle}
        panelAgentBusy={!panelState.visible && panel.agentBusy}
        panelWaiting={!panelState.visible && panel.permissionWaiting}
        info={!remoteUi() && liveCwd && !panelState.visible ? { open: infoWide ? infoOn : infoFloating, onToggle: toggleInfo } : null}
        onToggleTerminal={!caps.terminal ? undefined : () => { const next = view === "terminal" ? "chat" : "terminal"; rememberViewPref(next); setView(next); }}
        continueInTerminal={!caps.terminal && chatUi?.fork ? { busy: forkingToTerminal, run: () => void forkToTerminal() } : undefined}
        onError={setSendError}
        onPullRequest={setTitlePullRequest}
      />
      {/* 包 5：在新 worktree 里开的会话，setup 后台跑的进度（看日志、跳过、重跑）。 */}
      <WorktreeSetupBar cwd={sessionId !== 0 ? cwd ?? null : null} />
      {/* 两个视图都留在树上、用 CSS 切换可见性：此前三元表达式会在每次切 tab 时
          dispose + new Terminal()，还要把整个 backlog 重传并让 xterm 重放一遍 ANSI。
          终端侧懒挂载（terminalMounted），纯对话的用户不用白付 xterm 的创建成本。 */}
      {/* 工具行里落在会话目录下的路径显示成相对路径（见 ToolActivity 的 relativize）。 */}
      <ChatCwdContext.Provider value={cwd ?? null}>
      <ImageReplyContext.Provider value={replyWithImage}>
      <RevealChangeContext.Provider value={revealChange}>
      <ChatActionsContext.Provider value={chatActions}>
      <EchoPhaseContext.Provider value={echoPhases}>
      <EchoActionsContext.Provider value={echoActions}>
      <main className="chat-scroll" ref={scrollRef} onScroll={onScroll} hidden={view !== "chat"}>
        {sessionId !== 0 && view === "chat" && <QuoteSelection root={scrollRef} onQuote={quoteIntoPrompt} />}
        {/* 同步失败降级：已有内容时只挂顶部细横幅继续渲染缓存的对话——轮询周期性地发，
            一次瞬时 IPC 抖动就整屏换错误行，比不提示更吓人。整屏错误只留给「一条都没有」。
            连续失败（syncLost）升级为「同步中断」（C-18）：它只说窗口与后端的通道断了，
            与 tone 讲的「agent 进程没了」是两种事实，措辞与样式都分开。 */}
        {failed && items.length > 0 && (
          syncLost
            ? <div className="chat-sync-warn is-lost" role="alert">{t.chat.syncInterrupted}{retryNow}</div>
            : <div className="chat-sync-warn" role="status">{t.chat.loadError}{retryNow}</div>
        )}
        {sessionId === 0 ? <div className="chat-empty">{t.chat.pickSession}</div>
          : loading ? (loadingShown
            /* 对照 Kimi 的 chat-loading：居中一个小转圈 + 一句话（用户要求，替换此前的骨架屏）。
               看过的会话走快照、列表上又有预取，真走到这里的多是首次打开的长会话——骨架屏的
               灰条在手机上像「内容就这样」，明说「正在加载」更不会被误读。 */
            ? <div className="chat-loading" role="status"><span className="chat-model-spinner" aria-hidden="true" /><span>{t.chat.loadingConversation}</span></div>
            : null)
          : failed && items.length === 0 ? (
            /* 出错是所在画面里对比最强的元素（design.md 2）：错误色图标 + 标题 + 原因 + 主按钮成组，
               不是一行 12px 的小红字（做空审查）。 */
            <div className="chat-empty is-error">
              <Icon glyph={icAlert} size={20} className="chat-empty-error-icon" />
              <div className="chat-empty-error-title">{syncLost ? t.chat.syncInterrupted : t.chat.loadError}</div>
              {syncLost && loadReason && <div className="chat-load-reason">{formatBackendError(loadReason.error, t.locale)}</div>}
              {retryNow}
            </div>
          )
          : history && !history.supported ? (
            /* 不提供结构化 transcript 的 agent：hook 落库的最近往来仍然是真实数据，先渲染它，
               「暂未提供结构化对话记录」降为其下的注脚——有什么就展示什么，而不是只报没有。 */
            provisional.length > 0
              ? <><Transcript sessionId={sessionId} items={provisional} agent={transcriptAgent} /><div className="chat-empty is-note">{t.chat.unsupported}</div></>
              : <div className="chat-empty">{t.chat.unsupported}</div>
          )
          /* 空列表分两种事实：会话已在跑（transcript 尚未落第一条/尚未定位到）≠ 真的没有记录。
             hook 侧已知的最近往来（lastUserText / lastAiText）先顶上；连它也没有时，
             running 态也不能说「没有内容」——那与下面的运行指示互相打架。
             接续会话只看 timelineItems：当前段还没落字时，前序段历史已经撑起时间线。 */
          : timelineItems.length === 0 ? (
            provisional.length > 0
              ? <Transcript sessionId={sessionId} items={provisional} agent={transcriptAgent} />
              // 已在跑、只是还没落第一条：不放空态文案，下方的运行行（请求中…）就是这条信号。
              : sessionId > 0 && tone === "running" ? null
              /* 负数临时 id = 新会话认领前，CLI 正在冷启动：此时说「没有记录」是谎报。 */
              : <div className="chat-empty">{sessionId < 0
                  ? <div>
                      <div>{awaitingFirstMessage ? t.chat.awaitingFirstMessage : t.chat.emptyStarting}</div>
                      {/* 远程没有终端视图(setView 被无害化),不给死按钮。 */}
                      {startingSlow && !awaitingFirstMessage && !remoteUi() && (
                        /* 目的性跳转，不写视图偏好。 */
                        <button type="button" className="chat-empty-cta" onClick={() => setView("terminal")}>{t.chat.goTerminal}</button>
                      )}
                      {/* 7M-8 曾在这里写「请在桌面端确认」，违反「不推用户去桌面端」（UI 调研 m3）。
                          启动阻塞（信任目录询问/登录）就在 PTY 画面上，临时负 id 在后端能取屏、能写键
                          （pty.rs screen_probe_snapshot 走 lookup 解析临时 id，issue #72），
                          直接把终端画面和按键摆出来，手机上就地确认。 */}
                      {startingSlow && !awaitingFirstMessage && remoteUi() && (<>
                        <div className="chat-remote-hint">{t.chat.startingStuckRemote}</div>
                        <RemoteTerminalKeys sessionId={sessionId} />
                      </>)}
                    </div>
                  : welcomeInfo ? <WelcomePanel info={welcomeInfo} commands={welcomeCommands} mention={chatUi?.attachment_mention ?? false} onPick={pickStarter} />
                  : t.chat.empty}</div>
          )
          : <>
            {hasEarlier && <>
              {/* 顶部哨兵：零高度的观察条，滚到它附近就自动补一段更早的历史（见 effect）。 */}
              <div ref={earlierSentinelRef} className="chat-earlier-sentinel" aria-hidden="true" />
              <div className="chat-load-earlier">
                <button type="button" {...busyProps(loadingEarlier, () => void loadEarlier())}>
                  {loadingEarlier ? t.chat.loadingEarlier : t.chat.loadEarlier}
                </button>
                {/* 失败不静默：按钮本身即重试，旁边这句负责说清「刚才是失败了」。 */}
                {earlierError && <span className="chat-send-error" role="status">{t.chat.loadEarlierFailed}</span>}
              </div>
            </>}
            {/* 跨 provider 接续的新会话：前序历史没取到时的来历注脚（取到后由段间
                分隔条表达同一事实，见 timelineItems）。 */}
            {showHandoffNote && !hasEarlier && (
              <div className="chat-empty is-note">{t.chat.handoffContinued}</div>
            )}
            {/* 写日志的对话会话：只读日志条目的新时间线；其余会话照旧按 ChatItem 画。 */}
            {journalList
              ? <SessionAliveContext.Provider value={history?.connected ?? false}>
                <JournalTranscript sessionId={sessionId} items={journalList} activity={turnActivityOf(tone)} foldTurns={foldTurns} />
              </SessionAliveContext.Provider>
              : <Transcript sessionId={sessionId} items={timelineItems} agent={transcriptAgent} activity={turnActivityOf(tone)} alive={history?.connected ?? false} foldTurns={foldTurns} />}
            {/* 上翻后回到底部的悬浮出口：sticky 钉在滚动视口底缘，贴底时不渲染。
                附带未读计数——用户据此判断「值不值得现在跳下去」。 */}
            {!atBottom && (
              <button type="button" className={"chat-jump-latest" + (tone === "running" ? " is-running" : "")} onClick={jumpToLatest}>
                {tone === "running" ? <SnakeSpinner /> : <ChevronDownIcon />}{t.chat.jumpLatest}
                {unseenCount > 0 && <span className="chat-jump-latest-count" aria-live="polite">{unseenCount > 99 ? "99+" : unseenCount}</span>}
              </button>
            )}
          </>}
        {/* 运行行是对话的最后一行（对照 Kimi 的 WorkingIndicator）：它说的是「接下来会出现
            什么」，该待在视线所在的对话末尾，而不是输入框上方的一条常驻栏；对话还没有任何
            内容时也照样出现。上翻历史时由「回到最新」钮上的运行记号接住这条信号。 */}
        {/* 回合状态的读屏播报常驻在这里（运行条会随回合结束卸载）；loading 期间不算运行，
            切会话时旧 tone 还没换掉的那一帧不会被当成「回复完成」。 */}
        <TurnAnnouncer running={!loading && tone === "running"} sessionId={sessionId} />
        <CardAnnouncer />
        {!loading && sessionId !== 0 && !(failed && items.length === 0) && tone === "running" && (
          <RunningBar
            store={cliStatusStore}
            turnStartedAt={turnStartedAt}
            override={runningOverride}
            fallbackVerb={liveTurnHasOutput ? t.chat.working : t.chat.requesting}
            activity={runningActivity}
          />
        )}
        {/* 主回合停了、后台子代理还在跑：照常可以发消息，这里只交代后台还在干活；各个子代理的
            进度在停靠栏「子代理」里。不计时、不挂插话去向——那是主回合在跑时的说法。 */}
        {!loading && sessionId !== 0 && backgroundOnly && (
          <div className="chat-running is-background">
            <div className="chat-running-line">
              <SnakeSpinner />
              <span className="chat-running-verb">{t.chat.backgroundOnlyRunning}</span>
            </div>
          </div>
        )}
        {/* 已写进 CLI 的排队回执由 outgoingStore 对账；尚未交付的持久队列在下一组件，
            两者分界就是能否取消：领取后不再提供假取消。 */}
        {!loading && queuedShown.length > 0 && (
          <section className="chat-queued-stack" aria-label={t.chat.queueLabel}>
            <div className="chat-queued-head">
              <span>{runningReceipt(t, sendMode, queuedPending)}</span>
              {/* 中断是升级动作：只在还有没读到的消息时给，整个栈一个。 */}
              {canInterrupt && queuedPending > 0 && (
                <button type="button" className="chat-queued-interrupt" data-tip={t.chat.interjectNowTip} aria-disabled={interrupting || undefined}
                  onClick={() => {
                    if (interrupting) return;
                    // 中断后排队栈随之收起，这颗钮跟着卸载：焦点先交给输入框，不掉到 body。
                    if (!remoteUi()) promptInputRef.current?.focus();
                    sendInterrupt();
                  }}>
                  {interrupting ? t.chat.interrupting : t.chat.interjectNow}
                </button>
              )}
            </div>
            {queuedShown.map((item) => (
              // 与 Meowo 攒着的排队消息同一种长相（见 QueuedPrompts）：状态写在气泡里，动作是气泡里的小图标。
              <div key={item.id} className={"chat-queued-turn" + (item.phase === "failed" || item.phase === "uncertain" ? " is-failed" : "")}>
                <div className="chat-queued-bubble chat-queue-bubble">
                  <div className="chat-queue-text">
                    <div className="chat-queue-body">{item.text}</div>
                    {item.phase === "sending" && <span className="chat-queued-tag" role="status"><span className="chat-model-spinner" aria-hidden="true" />{deliveryStatusLabel(t, "sending")}</span>}
                    {/* CLI 回了送达回执：确实进了它的队列，只是还没轮到（对照 Kimi 的「等待前序步骤收尾」）。 */}
                    {item.phase === "accepted" && <span className="chat-queued-tag" data-tip={t.chat.echoQueuedTip}>{deliveryStatusLabel(t, "accepted")}</span>}
                    {item.phase === "uncertain" && <span className="chat-queued-tag is-warn" role="status" data-tip={t.chat.echoUncertainTip}>{deliveryStatusLabel(t, "uncertain")}</span>}
                    {item.phase === "failed" && <span className="chat-queued-tag is-warn" role="alert">{deliveryStatusLabel(t, "failed")}</span>}
                  </div>
                  <span className="chat-queue-tools">
                    {(item.phase === "uncertain" || item.phase === "failed") && <>
                      {/* 未确认的不给重发：CLI 可能已收下只是没轮到，retryOutgoing 对它一律拒绝，列出来点了只会报错（见 Message 的 EchoUncertainActions）。 */}
                      {item.phase === "failed" && <button type="button" className="chat-queue-tool" aria-label={t.chat.echoRetry} data-tip={t.chat.echoRetry} onClick={() => retryOutgoing(item.id)}><Icon glyph={icRefreshCw} size={14} /></button>}
                      <button type="button" className="chat-queue-tool" aria-label={t.chat.echoRestore} data-tip={t.chat.echoRestore} onClick={() => restoreOutgoing(item.id)}><Icon glyph={icUndo} size={14} /></button>
                    </>}
                    <button
                      type="button"
                      className="chat-queue-tool chat-queued-dismiss"
                      aria-label={t.chat.queuedDismiss}
                      data-tip={t.chat.queuedDismissTip}
                      onClick={(event) => {
                        // 同附件的「×」：这一条随之卸载，焦点交给下一条的「×」，没有了回输入框。
                        focusAfterRemoval(event.currentTarget, { list: ".chat-queued-stack", item: ".chat-queued-dismiss", fallback: () => promptInputRef.current });
                        dismissQueued(item.id);
                      }}
                    ><Icon glyph={icClose} size={14} /></button>
                  </span>
                </div>
              </div>
            ))}
          </section>
        )}
        <QueuedPrompts
          sessionId={sessionId}
          items={persistedQueueShown}
          busy={queueBusy}
          heldByStop={queueHeldByStop && tone !== "running" && !journalTurnRunning}
          // 交出去之后这家 CLI 怎么处理，就怎么说：下一步就读到 = 插进当前回合；运行中不收输入就不给钮。
          deliverLabel={(() => {
            // 对话会话没法插进正在跑的回合：回合在跑时不给钮，按停止后才给「现在交给 Agent」。
            if (chatQueues) return tone === "running" || journalTurnRunning ? null : t.chat.queueDeliver;
            return sendMode === "unavailable" ? null : sendMode === "insert" ? t.chat.queueInsertNow : t.chat.queueDeliver;
          })()}
          onDeliver={(item) => void deliverQueued(item)}
          onRetry={(item) => void promptQueueRetry(sessionId, item.id).then(() => refreshPromptQueue()).catch((error) => setSendError(formatBackendError(error, t.locale)))}
          onRestore={(item) => {
            const text = item.draft.prompt;
            const files = queueAttachments(item.draft);
            setPrompt((current) => (current.trim() && text ? `${text}\n\n${current}` : current || text));
            setAttachments((current) => [...files.filter((file) => !current.some((kept) => kept.path === file.path)), ...current]);
            promptInputRef.current?.focus();
          }}
          onChanged={() => void refreshPromptQueue().catch((error) => setSendError(formatBackendError(error, t.locale)))}
          onError={(error) => setSendError(formatBackendError(error, t.locale))}
        />
        {/* 审批卡的让位占位块（高度 = --chat-overlay-h，见 overlayRef 的观察者）：跟内容一起滚，
            不抬高滚动区的最小高度。必须是滚动内容的最后一个子块。 */}
        <div className="chat-overlay-spacer" aria-hidden="true" />
      </main>
      </EchoActionsContext.Provider>
      </EchoPhaseContext.Provider>
      </ChatActionsContext.Provider>
      </RevealChangeContext.Provider>
      </ImageReplyContext.Provider>
      </ChatCwdContext.Provider>
      {/* 区内搜索的叠层与胶囊：覆盖在滚动区之上，故与导航同样放在 main 之外。 */}
      {searchOpen && view === "chat" && !loading && timelineItems.length > 0 && (
        <TranscriptSearch scrollRef={scrollRef} onClose={() => setSearchOpen(false)} />
      )}
      {/* 选中正文后不再浮出「引用到输入框 / 复制」气泡：用户实拍「不要这个」——选中文字多半就是
          要复制，系统的 Ctrl+C 与右键已够，浮条只会盖住正在读的上一行。 */}
      {/* 右缘用户消息导航：悬浮在滚动区之上、不随内容滚动，故放在 main 之外。 */}
      {view === "chat" && !loading && timelineItems.length > 0 && (
        <UserMessageNav items={timelineItems} scrollRef={scrollRef} />
      )}
      {/* ── 审批/题面 overlay(C-9 彻底零位移):各类卡统一走 ApprovalCard 外壳(标题/徽章/
          正文/左右动作组一套视觉),全部渲染进这个零高度容器——容器自身不占文档流
          (flex 子项 height:0),卡片经 justify-content:flex-end 从锚点向上溢出,
          悬浮在 composer 上方,出现时不再下推 composer;多张并存时纵向堆叠,
          DOM 顺序即视觉顺序(屏幕识别三卡互斥 → 题面两形态互斥 → broker 审批,
          与旧文档流方案同序,最新的最靠近 composer)。
          「仅收起」不向 PTY 写任何字节:识别是启发式的,误报/过期的卡必须有不产生
          副作用的出口(同屏有签名去重不会复弹;真提示仍在终端页等)。
          提问卡（屏幕识别选择器 + 题面两形态）两视图都渲染（用户要求）：broker 挂起时
          终端画面上没有表单，终端视图不渲染卡就会对「agent 在等」毫无感知。状态在同
          一组件里，两边是同一张卡，操作天然同步。命令审批/通用提示卡仍只出对话页——
          终端视图里 TUI 提示框就在眼前，重复一张只会遮挡画面。is-active 的底部淡出
          渐变只作用于对话页（消息列表），终端视图不挂，免得在终端画面上糊一条底色。 ── */}
      <div ref={overlayRef} className={"chat-approval-overlay" + (hasOverlayCard && view === "chat" ? " is-active" : "")}>
      {interactiveAttention && <TerminalQuestionCard
        attention={interactiveAttention}
        kind={history?.pendingReview === "plan" ? "plan" : "question"}
        live={terminalResponseReady}
        customText={questionCustomText}
        returnFocusTo={promptInputRef}
        onChoose={chooseInteractiveOption}
        onCustomText={setQuestionCustomText}
        onCustomSubmit={submitCustomAnswer}
        onCollapse={collapseAttention}
      />}
      {/* 审批卡只有一张：屏幕上认出的审批框与 broker 挂起的审批都渲染 ApprovalRequestCard，
          差异在 approvalModel 里（见 chat/requestCard）。按 requestId 挂载：换请求即新卡，
          「说明并拒绝」的草稿不串卡。 */}
      {view === "chat" && approvalModel && (
        <ApprovalRequestCard
          key={approvalModel.requestId}
          model={approvalModel}
          countdown={approvalModel.channel === "broker" ? approvalCountdown : null}
          resolving={approvalModel.channel === "broker" && resolvingApproval}
          error={approvalModel.channel === "broker" ? broker.errorFor(approvalModel.requestId) : null}
          escArmed={escArmed}
          dirs={diffDirs}
          returnFocusTo={promptInputRef}
          onDecide={decideCardApproval}
          onCollapse={collapseAttention}
        />
      )}
      {view === "chat" && terminalAttention && !commandAttention && !interactiveAttention && <TerminalPromptCard
        attention={terminalAttention}
        live={terminalResponseReady}
        returnFocusTo={promptInputRef}
        // 走同一个 chooseTerminalOption：它还负责关掉菜单识别窗口、并在模型菜单
        // 选完后主动刷新模型（`/model` 切换不产生 Stop hook，不刷就一直显示旧值）。
        onChoose={chooseTerminalOption}
        onKey={(input) => {
          void writeAttentionKeys(input)
            .then(() => setTerminalAttention(null))
            .catch((error) => setSendError(formatBackendError(error, t.locale)));
        }}
        onCollapse={collapseAttention}
      />}
      {/* AskUserQuestion 的作答卡（broker 挂起代答）：表单尚未渲染，卡片就是作答面——
          多选/多问题/自定义输入全部可答，提交后答案经 hook 直达模型。刻意没有「仅收起」：
          收起等于让 hook 一直干等（与 broker 审批卡同理），出口只有提交与
          「去终端作答」（交还终端表单）。两视图都渲染（用户要求）：broker 挂起期间终端
          画面上没有表单，终端视图不渲染卡的话用户对「agent 在等」毫无感知。 */}
      {structuredQuestions.length > 0 && !terminalAttention && !approval && questionAnswerable && <ApprovalCard
        returnFocusTo={promptInputRef}
        className="chat-screen-approval"
        title={cardTitle("question", t)}
        badge={cardBadge("question", "pending", t)}
        actions={<>
          {/* 远程：卡本身就是作答面，直接提交。卡内答不了时放行挂起，终端表单经屏幕识别
              变成作答卡回到手机上（此前一律「请在桌面端作答」，手机答不了题）。 */}
          {/* 对话界面会话没有终端可交还：卡就是唯一的作答面，不给「去终端」（按了只会拒掉提问）。 */}
          {!caps.terminal ? null : remoteUi()
            ? !questionCardRepresentable && (
              <button type="button" aria-disabled={resolvingApproval || undefined} onClick={() => void sendQuestionToTerminal()}>
                {t.chat.questionAnswerStepwise}
              </button>
            )
            // 终端视图下卡本身就是作答面，「去终端作答」只在卡内答不了（题面无法表达）
            // 时保留——按下即放行挂起、终端表单随即出现在眼前，文案换成「在终端作答」。
            : (view === "chat" || !questionCardRepresentable) && (
              <button type="button" aria-disabled={resolvingApproval || undefined} onClick={() => void sendQuestionToTerminal()}>
                {view === "terminal" ? t.chat.questionAnswerInTerminal : t.chat.goTerminal}
              </button>
            )}
          {/* 结算在途用 aria-disabled（同 broker 审批卡，走查 C-3 的兄弟场景）：提交失败时焦点
              还在这颗钮上，可以原地重按；处理函数自己挡住在途的重复提交。 */}
          <button type="button" className="btn-primary" disabled={!answerMap} aria-disabled={resolvingApproval || undefined} onClick={() => void submitQuestionAnswers()}>{t.chat.submitAnswer}</button>
        </>}
      >
        <QuestionPanels
          mode="answer"
          items={structuredQuestions}
          answers={questionAnswers}
          onSelect={selectQuestionOption}
          onCustom={setQuestionCustom}
          onSubmit={() => { if (!resolvingApproval && answerMap) void submitQuestionAnswers(); }}
        />
        <span>{answerMap
          ? t.chat.questionAnswerReady
          : !questionCardRepresentable
            ? (remoteUi() ? t.chat.questionNeedsStepwiseRemote : t.chat.questionNeedsTerminal)
            : t.chat.questionAnswerIncomplete(unansweredCount)}</span>
      </ApprovalCard>}
      {/* AskUserQuestion 的同步题面卡（展示形态）：broker 自动放行后从结构化参数渲染，与
          终端表单同步出现（先于屏幕识别）。可点选排队——作答按键要等识别确认表单在屏
          （interactiveAttention 接管后此卡退场）；全无选项的纯开放问题没得点，走
          「去终端作答」。旧 reporter/降级（挂起超时）场景都落在这里。两视图都渲染：
          卡内点选排队写的按键落进终端表单，用户在终端画面里能直接看到同步效果。 */}
      {structuredQuestions.length > 0 && !terminalAttention && !questionFormSeen && !approval && !questionAnswerable && questionFoldedInTerminal && (
        <button
          type="button"
          className="chat-attention-collapsed"
          onClick={() => setQuestionOpenInTerminal(structuredQuestion?.requestId ?? null)}
        >{t.chat.questionFoldedInTerminal}</button>
      )}
      {structuredQuestions.length > 0 && !terminalAttention && !questionFormSeen && !approval && !questionAnswerable && !questionFoldedInTerminal && <ApprovalCard
        returnFocusTo={promptInputRef}
        className="chat-screen-approval"
        title={cardTitle("question", t)}
        badge={cardBadge("question", "pending", t)}
        sideActions={<button type="button" className="chat-attention-dismiss is-inline" data-tip={t.chat.attentionDismissTip} onClick={collapseQuestion}>{t.chat.attentionDismiss}</button>}
        actions={view === "chat" && !remoteUi() && history?.ptyManaged && <button type="button" className="btn-primary" onClick={() => setView("terminal")}>{t.chat.goTerminal}</button>}
      >
        {/* 可点选排队的条件：托管会话（GUI 持有 PTY 才写得进按键）+ 至少一题带选项。
            排队按问题 keyed：落键前先认屏幕上停的是第几题（题面原文反查，
            matchFocusedQuestion），只写那一题的排队答案；认不出就一字不写——
            跨题落错答案比「去终端作答」糟得多。 */}
        <QuestionPanels
          items={structuredQuestions}
          interactive={!!history?.ptyManaged && queueableInCard}
          queuedAnswers={queuedAnswers}
          onToggle={toggleQueuedAnswer}
        />
        <span>{!history?.ptyManaged
          ? (remoteUi() ? t.chat.answerOnDesktop : t.chat.questionExternalHint)
          // 后端屏幕上也认不出表单：照实说，不再一直写「就绪后自动作答」让人干等。
          : questionFormProbe.missing
          ? (remoteUi() ? t.chat.questionFormMissingRemote : t.chat.questionFormMissing)
          : !queueableInCard
          // 远程没有终端视图:托管会话的终端表单一就绪,屏幕识别的作答卡就会接替本卡出现在
          // 手机上(卡内有自定义输入),所以这里是「稍候」而不是「回桌面端」。
          ? (remoteUi() ? t.chat.questionFormPendingRemote : t.chat.questionMultiHint)
          : queuedLabels.length > 0
          ? t.chat.queuedAnswerHint(queuedLabels.join("、"))
          : t.chat.questionFormLoading}</span>
        {/* 手机上没有终端页：认不出表单时把终端画面和按键摆进卡里，就地作答（同降级审批卡）。 */}
        {remoteUi() && history?.ptyManaged && questionFormProbe.missing && <RemoteTerminalKeys sessionId={sessionId} />}
      </ApprovalCard>}
      {/* 「有 pendingReview 但 GUI 接不了」的降级态：只对 GUI 托管的会话渲染——外部终端
          会话的提问/审批一律留在终端处理（broker 同口径整段短路，见 pty.rs handle_approval），
          对着它弹一张只能「打开终端」的卡，和不弹相比只多一次打扰。ptyManaged 用严格
          === false（与 composerGated 同哲学）：DTO 必填，信号缺失只可能是错配，退回旧路径。 */}
      {terminalFallbackShown && <ApprovalCard
        returnFocusTo={promptInputRef}
        title={cardTitle(terminalReview, t)}
        badge={cardBadge(terminalReview, "pending", t)}
        // 远程没有终端页可去：直接把终端画面和按键摆进卡里（RemoteTerminalKeys），
        // 此前这里写「请在桌面端作答」，人在手机上等于死路（用户实拍反馈）。
        actions={remoteUi() ? undefined : <button type="button" onClick={() => setView("terminal")}>{t.chat.goTerminal}</button>}
      >
        {remoteUi()
          ? <><span>{t.chat.remoteKeysHint}</span><RemoteTerminalKeys sessionId={sessionId} /></>
          : <span>{t.chat.approvalReadingTerminal}</span>}
      </ApprovalCard>}
      {/* 收起后的折叠条(7C-2):卡走了但提示还在终端里等着,留一个能原样展开的入口。
          屏幕不再匹配时 revealTerminalAttention(null) 会把它一并撤掉。提问卡两视图都出，
          收起/恢复也得两视图都在，否则终端视图收起后没有任何入口。 */}
      {dismissedAttention && !terminalAttention && (
        <button
          type="button"
          className="chat-attention-collapsed"
          onClick={() => { setTerminalAttention(dismissedAttention); setDismissedAttention(null); }}
        >{t.chat.attentionCollapsedRestore}</button>
      )}
      {/* 两条折叠条可以同时在场（提示与题面各收起过一次）：文案必须分得开，否则是两个
          一模一样的药丸叠着，看不出点哪个（复核指出）。 */}
      {dismissedQuestion && !structuredQuestion && !terminalAttention && (
        <button
          type="button"
          className="chat-attention-collapsed"
          onClick={() => { setStructuredQuestion(dismissedQuestion); setDismissedQuestion(null); }}
        >{t.chat.questionCollapsedRestore}</button>
      )}
      </div>
      {terminalMounted && (
        // 对话视图下终端常驻在屏外，aria-hidden 只瞒得过读屏、瞒不过 Tab：xterm 的输入框仍在
        // Tab 序列里，Tab 掉进去就出不来，Shift+Tab 写进 PTY 的 ESC[Z 会切走 claude 的权限模式
        // （island-a11y trap.js 实测：6 次按键 5 次写进 write_managed_terminal）。inert 让整块
        // 不可聚焦、不可交互；经 ref 设置的理由同 composer（React 18 不认 inert 属性）。
        <div
          ref={(el) => { el?.toggleAttribute("inert", view !== "terminal"); }}
          className={`chat-terminal-pane${view !== "terminal" ? " is-background" : ""}`}
          aria-hidden={view !== "terminal"}
        >
          {/* broker 审批横幅——只给「hook 阻塞期间 TUI 不显示权限框」的 provider 挂
              （permission_prompt_races_hook=false，如 codex/未取证者）：那种终端视图下
              用户什么都看不到，agent 干等到 300s 超时，须领回对话页。claude 相反：官方
              hooks 文档明载 TUI 权限框与 hook 并行竞速（实测同现），授权框就在眼前，
              横幅只会误导，不挂。屏幕识别类提示（TUI 上真有表单的）同理不挂。 */}
          {view === "terminal" && approval && !chatUi?.permission_prompt_races_hook && (
            <div className="chat-terminal-approval" role="status">
              <span>{t.chat.terminalApprovalBanner}{approvalTimedOut ? ` · ${t.chat.approvalTimedOut}` : approvalCountdown ? ` · ${approvalCountdown}` : ""}</span>
              <button type="button" onClick={() => setView("chat")}>{t.chat.terminalApprovalGo}</button>
            </div>
          )}
          {/* 一次性提示（如 Alt+Shift+↓ 没有可跳的会话）：对话页的提示挂在输入框上方，终端视图没有输入框。 */}
          {view === "terminal" && copyNotice && (
            <div className="chat-terminal-approval" role="status"><span>{copyNotice.text}</span></div>
          )}
          <Suspense fallback={null}>
          <ManagedTerminal
            // 不换 key:临时 id→真实 id 的重绑与换会话都由组件内部 sessionChangedRef
            // 处理(同 PTY 平滑续接 / 异会话复位),换 key 会整只重挂 xterm、首屏清空重画。
            sessionId={sessionId}
            status={history?.status}
            cwd={cwd}
            // 停滞检测豁免:broker 审批/hook 落库的待批/屏幕识别的表单/结构化题面,任一
            // 在场都说明 TUI 静止是「在等人」——回合没结束 status 仍 running,不能报僵死。
            reviewPending={Boolean(approval || terminalReview || terminalAttention || structuredQuestion)}
            visible={view === "terminal"}
            background={history?.background ?? false}
            resumeOptions={resumeOptions}
            takeoverExtra={resumePermissionPicker}
            dirGone={dirGone}
            // 后台会话的按键注定无效。第一下就把用户领到对话页——那里的输入框走 daemon 的
            // 送话通道，是真能用的。原先的做法是让他打完一整句再弹错误，等于白打。
            onBackgroundInput={() => {
              setView("chat");
              setSendError(t.chat.sendBackgroundKeysMovedYou);
            }}
            attentionMarkers={chatUi?.startup_attention_markers ?? EMPTY_MARKERS}
            interactivePrompt={terminalInteractivePrompt}
            expectMenu={menuWatching}
            grammar={attentionGrammar}
            newlineInput={chatUi?.newline_input ?? null}
            imagePasteInput={chatUi?.clipboard_paste_input ?? "\x16"}
            onAttention={revealTerminalAttention}
            onScreen={handleScreen}
            rearmRef={terminalRearmRef}
            gridRef={terminalGridRef}
            // T-14：外部视图在线初值（快照回报）；实时增删走 pty-external-viewers 事件。
            onExternalViewers={setExternalViewersOnline}
            findRef={terminalFindRef}
          />
          </Suspense>
        </div>
      )}
      {/* Kimi ChatDock：workbar pill + 向上弹出的面板 + composer，整体作为底部 dock。 */}
      {view === "chat" && sessionId !== 0 && (
        <div className="chat-dock">
          {/* 停靠栏（计划/进度/后台任务）：状态、关闭规则与入口判定见 chat/DockWork。 */}
          <DockWork sessionId={sessionId} cwd={cwd} ccSessionId={history ? history.ccSessionId ?? null : undefined} lead={leadState} leadTab={leadTab} items={items} history={history} loading={loading} returnFocusTo={promptInputRef} live={{ activity: turnActivityOf(tone), alive: history?.connected ?? false }} />
          {sideAnswers.length > 0 && (
            <div className="chat-side-answers">
              {sideAnswers.map((entry) => (
                <section key={entry.id} className="chat-side-answer" aria-label={t.chat.sideQuestionTag}>
                  <div className="chat-side-answer-head">
                    <span className="chat-side-answer-tag" data-tip={t.chat.sideQuestionTip}>{t.chat.sideQuestionTag}</span>
                    <span className="chat-side-answer-q">{entry.question}</span>
                    <button
                      type="button"
                      className="chat-side-answer-close"
                      aria-label={t.chat.sideQuestionClose}
                      onClick={(event) => {
                        // 卡片随之卸载：焦点交给下一张侧问卡的关闭钮，没有了回输入框（同附件「×」，走查 C-10 同类）。
                        focusAfterRemoval(event.currentTarget, { list: ".chat-side-answers", item: ".chat-side-answer-close", fallback: () => promptInputRef.current });
                        setSideAnswers((prev) => prev.filter((item) => item.id !== entry.id));
                      }}
                    >
                      <Icon glyph={icClose} size={12} />
                    </button>
                  </div>
                  <div className={"chat-side-answer-body" + (entry.answer === null || entry.failed ? " is-muted" : "")} role="status">
                    {entry.answer === null ? t.chat.sideQuestionAnswering : entry.failed ? t.chat.sideQuestionFailed : entry.answer}
                  </div>
                  {/* 没读到：答案只活在 CLI 的覆盖层里，覆盖层已经关了（读取到点会收掉它），终端上也
                      找不回来——此前「请到终端查看」是一句空话。给「再问一次」：原样重发同一个侧问。 */}
                  {entry.failed && chatUi?.side_question && (
                    <button
                      type="button"
                      className="chat-send-takeover"
                      onClick={() => {
                        const command = chatUi.side_question?.command;
                        if (!command) return;
                        if (!remoteUi()) promptInputRef.current?.focus();
                        setSideAnswers((prev) => prev.filter((item) => item.id !== entry.id));
                        void sendPrompt({ prompt: `${command} ${entry.question}`, attachments: [] });
                      }}
                    >{t.chat.sideQuestionRetry}</button>
                  )}
                </section>
              ))}
            </div>
          )}
          {/* sessionId=0(远程未选会话)没有可发送的对象,composer 整体不渲染。 */}
          <footer ref={composeRef} className={"chat-compose" + (dirGone ? " is-dir-gone" : "") + (composerLocked ? " is-locked" : "") + (composerExpanded ? " is-expanded" : "")}>
          {(promptLong || composerExpanded) && !compactChrome && (
            <button
              type="button"
              className="chat-compose-expand"
              aria-label={composerExpanded ? t.chat.composerCollapse : t.chat.composerExpand}
              data-tip={composerExpanded ? t.chat.composerCollapse : t.chat.composerExpand}
              aria-pressed={composerExpanded}
              onClick={() => { setComposerExpanded((v) => !v); promptInputRef.current?.focus(); }}
            >
              {composerExpanded
                ? <Icon glyph={icCollapse} size={14} />
                : <Icon glyph={icExpand} size={14} />}
            </button>
          )}
        {/* T-14：外部终端连着同一 PTY 时输入无互斥——先把「可能交错」说在 composer
            上方，免得两边打字串行后用户以为是 agent 故障。只在确实可写的托管会话上挂。 */}
        {externalViewersOnline && history?.ptyManaged === true && supersededTo == null && !composerGated && (
          <div className="chat-compose-gate is-external-viewers" role="status">
            <span>{t.chat.externalViewerHint}</span>
          </div>
        )}
        {/* 门卡(已被接替/外部占用/已结束)是 composer 上方的横幅而非替身:composer 保持
            挂载、整体禁用,输入框里的草稿不被藏起(此前 gate 整卡换掉 composer,草稿凭空消失)。 */}
        {supersededTo != null && <div className="chat-compose-gate">
          <span>{t.chat.supersededBanner}</span>
          <div className="chat-compose-gate-actions">
            <button
              type="button"
              className="chat-send-takeover"
              onClick={() => resetTo(supersededTo)}
            >{t.chat.supersededGo}</button>
          </div>
        </div>}
        {supersededTo == null && dirGone && history && <div className="chat-compose-gate is-dir-gone" data-testid="compose-dir-gone">
          <span>{t.chat.dirGoneBanner}</span>
          <div className="chat-compose-gate-actions">
            <button
              type="button"
              className="sbtn"
              data-tip={dirGoneOrigin ? t.chat.dirGoneNewInTip(dirGoneOrigin) : undefined}
              onClick={() => void openNewSessionWindow({ cwd: dirGoneOrigin, provider: history.provider }).catch(() => {})}
            >{dirGoneOrigin ? t.chat.dirGoneNewIn(folderName(dirGoneOrigin) || dirGoneOrigin) : t.chat.dirGoneNew}</button>
          </div>
        </div>}
        {supersededTo == null && composerGated && !dirGone && <div className="chat-compose-gate">
          <span>{retiredManaged ? t.chat.managedRetired : externalRunning ? t.chat.sendNeedsTakeover : crashShown ? t.chat.agentCrashed(crashShown.code) : t.chat.composerGateEnded}</span>
          {!retiredManaged && crashShown?.tail && <pre className="chat-compose-gate-tail">{crashShown.tail}</pre>}
          {/* 恢复失败的原因就地可见（接管态的主文案已是同一句，不重复）。 */}
          {sendError && sendError !== t.chat.sendNeedsTakeover && !sendErrorHasExits && (
            <span className="chat-compose-gate-error" role="alert">{sendError}</span>
          )}
          {/* 恢复失败且这家 agent 没装（被卸载了）：给去设置装它的入口。手机上没有设置窗，不给。 */}
          {sendError && providerMissing && !remoteUi() && (
            <button
              type="button"
              className="sbtn"
              data-testid="chat-gate-install-agent"
              onClick={() => openAgentSettings(provider)}
            >{t.newSession.goInstall}</button>
          )}
          {/* 停用的托管会话没绑定过原生 id 时没有可恢复的 CLI 会话，只留说明。 */}
          {(!retiredManaged || retiredManaged.resumable) && <div className="chat-compose-gate-actions">
            {resumePermissionPicker}
            <button
              type="button"
              // 用官方 CLI 打开是正常主操作，用中性按钮（.sbtn）；红描边 .chat-send-takeover 留给接管这类破坏性动作。
              className={retiredManaged ? "sbtn" : "chat-send-takeover"}
              {...busyProps(sending, () => { if (externalRunning && !retiredManaged) void takeoverAndRetry(() => {}); else if (retiredManaged) resumeForChat(); else resumeEnded(); })}
            >{retiredManaged ? t.chat.managedRetiredOpenCli : externalRunning ? t.chat.terminalTakeover : t.chat.resumeSession}</button>
          </div>}
        </div>}
        {/* 目录已删：门卡就是整块输入区，不留锁住的输入框和那排用不了的控件（对照 Slack/Linear 的归档频道、
            GitHub 锁定的 issue：只读状态下不显示不能用的控件）。 */}
        {!dirGone && <>
        {/* 手机上斜杠命令走底部面板（对照 Kimi 的 slashSheet）：面板盖住输入框，所以自带一个搜索框，
            它直接绑在同一份 prompt 上——两边不用同步，选中命令即写回输入框、面板随之收起。
            还在敲 `/查询`、哪怕一条都没命中也不收，否则边打边消失的搜索框没法用。 */}
        {compactChrome && /^[/$]\S*$/.test(prompt) && !slashDismissed
          && (prompt.startsWith("/") || (chatSlash ?? []).some((command) => command.name.startsWith("$"))) && (
          <BottomSheet title={t.chat.slashSheetTitle} onClose={() => setSlashDismissed(true)}>
            <input
              className="chat-sheet-search"
              autoFocus
              value={prompt}
              placeholder={t.chat.slashSheetSearch}
              aria-label={t.chat.slashSheetSearch}
              aria-controls="chat-slash-sheet-list"
              onChange={(event) => { setPrompt(event.target.value); setSlashIndex(0); }}
              onKeyDown={(event) => {
                if (event.key === "ArrowDown" || event.key === "ArrowUp") {
                  event.preventDefault();
                  const step = event.key === "ArrowDown" ? 1 : -1;
                  setSlashIndex((slashActive + step + slashMatches.length) % Math.max(1, slashMatches.length));
                } else if (event.key === "Enter" && slashActive >= 0 && !imeComposing(event)) {
                  event.preventDefault();
                  if (slashBlocked(slashMatches[slashActive].name)) return;
                  setPrompt(slashMatches[slashActive].name + " ");
                  setSlashIndex(0);
                  requestAnimationFrame(() => promptInputRef.current?.focus());
                }
              }}
            />
            <div className="chat-sheet-list" role="listbox" id="chat-slash-sheet-list">
              {slashMatches.length === 0
                ? <div className="chat-sheet-empty">{t.chat.slashSheetEmpty}</div>
                : slashMatches.map((command, index) => (
                  <button type="button" key={command.name} role="option" aria-selected={index === slashActive} className="chat-slash-item"
                    aria-disabled={slashBlocked(command.name) ? true : undefined}
                    onClick={() => {
                      if (slashBlocked(command.name)) return;
                      setPrompt(command.name + " ");
                      setSlashIndex(0);
                      requestAnimationFrame(() => promptInputRef.current?.focus());
                    }}>
                    <code>{command.name}</code>
                    <span>{slashBlocked(command.name) ?? command.description ?? t.chat.slashDesc[command.name] ?? ""}</span>
                  </button>
                ))}
            </div>
          </BottomSheet>
        )}
        {!compactChrome && slashMatches.length > 0 && <div className="dd-menu chat-slash-menu" role="listbox" id="chat-slash-listbox" ref={slashMenuRef}>
          {slashMatches.map((command, index) => [
            // 对话界面会话的列表分「命令」「技能」两组，组头只在两组都有时出现。
            chatSlash && command.kind && command.kind !== slashMatches[index - 1]?.kind
              && slashMatches.some((other) => other.kind !== command.kind)
              ? <div key={`group:${command.kind}`} className="chat-slash-group" role="presentation">
                {command.kind === "skill" ? t.chat.chatSlashSkills : t.chat.chatSlashCommands}
              </div>
              : null,
            <button type="button" key={command.name} role="option" id={`chat-slash-option-${index}`} aria-selected={index === slashActive} className="chat-slash-item"
              // styles.css 不在本次改动范围：键盘高亮复用 hover 的同一条表面色变量。
              style={index === slashActive ? { background: "var(--fill-selected)" } : undefined}
              onMouseEnter={() => setSlashIndex(index)}
              // 点选后焦点留在输入框、光标停在命令后（走查 C-2：此前点完焦点在 BODY，接着按 Enter
              // 没反应）。mousedown 阻止默认：不让按钮先抢走焦点，输入框的选区与 IME 状态都不动；
              // 再在下一帧补一次聚焦兜住键盘激活（Enter/空格落在按钮上）的路径。同 @ 补全 pickAtFile。
              onMouseDown={(event) => event.preventDefault()}
              aria-disabled={slashBlocked(command.name) ? true : undefined}
              onClick={() => {
                // 置灰的项点了不动：菜单不关、输入框不变，原因就写在这一行上。
                if (slashBlocked(command.name)) return;
                const next = command.name + " ";
                setPrompt(next);
                setSlashIndex(0);
                requestAnimationFrame(() => {
                  const el = promptInputRef.current;
                  el?.focus();
                  el?.setSelectionRange(next.length, next.length);
                });
              }}>
              <code>{command.name}</code>
              {/* 自定义命令的描述从命令文件头里读出（后端下发）；内置命令的描述是翻译资产，走 i18n。 */}
              <span>{slashBlocked(command.name) ?? command.description ?? t.chat.slashDesc[command.name] ?? ""}</span>
            </button>,
          ])}
        </div>}
        {/* 参数提示行:命令已精确命中、正在输入参数时展示该命令的说明——
            此前菜单一带参数就整块消失,用户对着空命令行猜参数。 */}
        {slashArgHint && <div className="dd-menu chat-slash-menu chat-slash-arg-hint" role="note">
          <div className="chat-slash-item">
            <code>{slashArgHint.name}</code>
            <span>{slashArgHint.description ?? t.chat.slashDesc[slashArgHint.name] ?? ""}</span>
          </div>
        </div>}
        {/* `@` 文件补全菜单:复用斜杠菜单的外观;候选是项目内名称命中的文件(相对路径)。 */}
        {atFiles.length > 0 && atQuery !== null && <div className="dd-menu chat-slash-menu" role="listbox" id="chat-at-listbox">
          {atFiles.map((rel, index) => (
            <button type="button" key={rel} role="option" id={`chat-at-option-${index}`} aria-selected={index === atActive} className="chat-slash-item"
              style={index === atActive ? { background: "var(--fill-selected)" } : undefined}
              onMouseEnter={() => setAtIndex(index)}
              onClick={() => pickAtFile(rel)}>
              <code>@{rel}</code>
            </button>
          ))}
        </div>}
        {/* 「清空」可撤销（walkthrough P-7，见 ReviewBar.tsx）。key 按会话：撤销条不跟到别的会话去。 */}
        <ReviewBar key={sessionId} comments={sessionReviewComments} onClear={() => setSessionReviewComments(() => [])}
          onRestore={(list) => setSessionReviewComments(() => list)} onInsert={insertReviewComments}
          onDismissFocus={() => promptInputRef.current?.focus({ preventScroll: true })} />
        {attachments.length > 0 && <div className="chat-attachments">
          {attachments.map((file) => file.image ? (
            /* 图片附件给真缩略图（点开进灯箱，与 transcript 图片同一套 ImageRef）；
               拖进来、对话框选的任意目录不在 asset 白名单里：ImageRef 第一次读失败时请宿主只放行这一张再重试，
               仍读不到才回退成文件名 chip（这时不给标注按钮，见样式表）。 */
            <div className="chat-attachment is-image" key={file.path} data-tip={file.path}>
              <ImageRef path={file.path} />
              <button type="button" data-attachment-remove="" aria-label={`${t.chat.removeAttachment} ${file.name}`} onClick={(event) => removeAttachment(event.currentTarget, file.path)}>×</button>
              {/* 已有的图也能补标注(粘贴进来的截图最常见):标完换成带框的那张。 */}
              <button type="button" className="chat-attachment-annotate" aria-label={`${t.chat.annotate} ${file.name}`} data-tip={t.chat.annotate} onClick={() => setAnnotating({ path: file.path, replace: file.path })}>
                <Icon glyph={icPencil} size={12} />
              </button>
            </div>
          ) : (
            <div className="chat-attachment" key={file.path} data-tip={file.path}>
              <span className="chat-file-icon" role="img" aria-label={t.chat.attachmentFile}>
                <Icon glyph={icFile} size={16} />
              </span>
              {/* 两行：文件名 + 「扩展名 · 大小」（大小仅粘贴来源有，见 Attachment.size）。 */}
              <span className="chat-file-info">
                <span className="chat-file-name">{file.name}</span>
                <span className="chat-file-meta">
                  {[
                    file.name.includes(".") ? file.name.split(".").pop()!.toUpperCase() : t.chat.attachmentFile,
                    file.size != null ? formatBytes(file.size) : null,
                  ].filter(Boolean).join(" · ")}
                </span>
              </span>
              <button type="button" data-attachment-remove="" aria-label={`${t.chat.removeAttachment} ${file.name}`} onClick={(event) => removeAttachment(event.currentTarget, file.path)}>×</button>
            </div>
          ))}
        </div>}
        {attachmentNotice && <div className="chat-send-error" role="status"><span>{attachmentNotice}</span></div>}
        {/* 在跑或有待批审批时选的模型 / 模式：不写终端、不重启，这一轮结束后自动切（useSessionSettings）。 */}
        {/* 排着的切换是一件「待办」，不是出错：一行小字 + 时钟，能撤销；「关闭应用会取消」放进悬停提示，
            不再占一整条灰底提示框（2026-11-18 用户截图：「这个能不能优化一下」）。 */}
        {sessionSettings.notice && (sessionSettings.deferredRequest ? (
          <div className="chat-deferred" role="status" data-tip={t.chat.settingsDeferredTip}>
            <Icon glyph={icClock} size={12} className="chat-deferred-icon" />
            <span className="chat-deferred-text">{sessionSettings.notice}</span>
            <button type="button" className="chat-deferred-cancel" onClick={() => void sessionSettings.cancelDeferred()}>{t.chat.settingsDeferredCancel}</button>
          </div>
        ) : <div className="chat-send-error" role="status"><span>{sessionSettings.notice}</span></div>)}
        {composerSuggestion && tone !== "running" && !prompt.trim() && !composerGated && supersededTo == null && (
          // 对照 Claude 终端的灰字建议：那边按 Tab 接受；这里点按钮或在空输入框按 Tab，都只填不发。
          <div className="chat-suggest">
            <button type="button" className="chat-suggest-chip" data-tip={t.chat.suggestTip}
              onClick={() => acceptSuggestion(composerSuggestion)}>
              <span className="chat-suggest-label">{t.chat.suggestLabel}</span>
              <span className="chat-suggest-text">{composerSuggestion}</span>
              {!compactChrome && <kbd className="chat-suggest-key">Tab</kbd>}
            </button>
          </div>
        )}
        <textarea
          ref={promptInputRef}
          value={prompt}
          rows={1}
          aria-label={t.chat.inputLabel}
          // ARIA 1.2 combobox 模式:输入框即 combobox,两套补全菜单是同一套
          // listbox/option 语义——菜单开着时 expanded/controls/activedescendant 指过去,
          // 屏幕阅读器才能跟上键盘高亮。
          role="combobox"
          aria-autocomplete="list"
          aria-expanded={slashMatches.length > 0 || (atQuery !== null && atFiles.length > 0)}
          aria-controls={slashMatches.length > 0
            ? "chat-slash-listbox"
            : atQuery !== null && atFiles.length > 0 ? "chat-at-listbox" : undefined}
          aria-activedescendant={slashMatches.length > 0 && slashActive >= 0
            ? `chat-slash-option-${slashActive}`
            : atQuery !== null && atFiles.length > 0 && atActive >= 0 ? `chat-at-option-${atActive}` : undefined}
          // 卡片待处理不禁用输入框（草稿照常可写，见 chat/composerCardLock）；只有门卡才禁用。
          disabled={composerGated || supersededTo != null}
          // 后台会话不吃 inputUnavailable 那句：它说的是「尚未接管，请先切换到终端」，
          // 而后台会话恰恰相反——终端页是没用的那一页，这个输入框才是唯一能发出去的地方。
          // 「尚未接管」占位只随 needsTakeover 翻：其它发送错误各有 sendError 条说明真实
          // 原因，占位符再跟着换成同一句话只会误导（此前任何错误都变「尚未接管」）。
          placeholder={
            // Esc 中断的第一下：确认提示写在占位里——此刻输入框是空的，占位正是视线所在。
            escInterruptArmed && stopMode
              ? t.chat.escInterruptArmed
            // 停用的托管会话：输入框锁着，占位直接说清楚还能怎么继续，别让它看起来能输入。
            : retiredGate
              ? (retiredGate.resumable ? t.chat.managedRetiredInputResumable : t.chat.managedRetiredInputUnbound)
              // 有卡片待处理：发送被拦，占位先把原因说了（五家、两条通道同一句）。
              : cardLock.send
              ? cardLockHint(cardLock, t)
              : needsTakeover && !history?.background
                ? t.chat.inputUnavailable
                // 手机上 Enter/Shift+Enter 是不存在的键盘语义,占位只留一句短的。回合在跑时
                // 照样要说清发出去会怎样（插入/排队/发不了）——此前手机上一律「发消息给 Agent」，
                // 发完才知道是排队还是插进去了。停止另有圆钮，不在占位里讲。
                // 运行中把排队/插话语义写在占位里（对照 Kimi「输入会加入队列 · Ctrl+S 立即插入」），
                // 此前只藏在发送钮的 tooltip 里。去向按 Agent 能力定，与排队栈回执同一个说法（chat/sendCopy）。
                : tone === "running"
                  ? runningPlaceholder(t, sendMode, { canInterrupt, remote: remoteUi() })
                  : remoteUi() ? t.chat.inputPlaceholderRemote : t.chat.inputPlaceholder
          }
          onChange={(event) => {
            setPrompt(event.target.value);
            setSendError("");
            setSlashIndex(0);
            setSlashDismissed(false);
            // 手动编辑退出历史浏览态;@token 检测跟随光标(caret 在 onChange 时已是新值)。
            historyNavRef.current = null;
            setAtQuery(detectAtToken(event.target.value, event.target.selectionStart ?? event.target.value.length));
          }}
          onPaste={(event) => {
            const files = Array.from(event.clipboardData?.files ?? []);
            if (files.length === 0) return; // 纯文本粘贴照常走默认行为
            // 有文件就整次接管：默认行为会把文件名当正文粘进输入框。
            event.preventDefault();
            void pasteAttachments(files);
          }}
          onKeyDown={(event) => {
            // 输入框空着、有建议回复时 Tab 接受（同 Claude 终端）：只填不发。
            // 带修饰键的 Tab（Ctrl+Tab 切面板页签等）不算；输入法组字中也不算（独立审查第 3 条）。
            if (event.key === "Tab" && !event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey && !imeComposing(event)
              && composerSuggestion && tone !== "running" && !prompt.trim()) {
              event.preventDefault();
              acceptSuggestion(composerSuggestion);
              return;
            }
            // 补全菜单开着时按键先归菜单：↑↓ 移动高亮，Enter/Tab 把高亮项写进输入框
            // （不是发送——此前菜单展开时 Enter 直接把半截命令发出去了），Esc 收起。
            if (slashMatches.length > 0) {
              if (event.key === "ArrowDown" || event.key === "ArrowUp") {
                event.preventDefault();
                setSlashIndex((index) => (index + (event.key === "ArrowDown" ? 1 : slashMatches.length - 1)) % slashMatches.length);
                return;
              }
              if (event.key === "Escape") {
                event.preventDefault();
                setSlashDismissed(true);
                return;
              }
              // 对话界面会话：输入已经是完整命令名时回车直接发（`/plan` 不补成 `/planner`）。高亮停在默认
              // 第一项、而它只是说明里含这个词时（`/logout` 不补成说明里提到 logout 的 `/account`），
              // 也按输入原文处理。用方向键挪过的高亮是用户选的，回车补全它；Tab 总是补全。
              const highlighted = slashMatches[slashActive]?.name.toLowerCase() ?? "";
              const typed = prompt.toLowerCase();
              const exact = chatSlash != null && event.key === "Enter" && !event.shiftKey
                && (highlighted === typed || (slashActive === 0 && !highlighted.startsWith(typed)));
              if (!exact && (event.key === "Tab" || (event.key === "Enter" && !event.shiftKey && !imeComposing(event)))) {
                event.preventDefault();
                const command = slashMatches[slashActive];
                // 高亮的是置灰项：回车、Tab 都不动（也不落到发送，半截命令不该发出去）。
                if (command && slashBlocked(command.name)) return;
                if (command) setPrompt(command.name + " ");
                setSlashIndex(0);
                return;
              }
            }
            // `@` 文件补全菜单开着时按键先归它(与斜杠菜单同一套语义)。
            if (atFiles.length > 0 && atQuery !== null) {
              if (event.key === "ArrowDown" || event.key === "ArrowUp") {
                event.preventDefault();
                setAtIndex((index) => (index + (event.key === "ArrowDown" ? 1 : atFiles.length - 1)) % atFiles.length);
                return;
              }
              if (event.key === "Escape") {
                event.preventDefault();
                setAtQuery(null);
                setAtFiles([]);
                return;
              }
              if (event.key === "Tab" || (event.key === "Enter" && !event.shiftKey && !imeComposing(event))) {
                event.preventDefault();
                const rel = atFiles[atActive];
                if (rel) pickAtFile(rel);
                return;
              }
            }
            // ↑ 取回历史消息:空框(或已在浏览态)时 ↑ 往前翻,↓ 往回,翻回最新回到空框。
            // 有草稿时 ↑ 保持原生光标语义,不抢多行编辑。浏览态下也只在光标位于首行时才翻上一条、
            // 末行时才翻下一条（shell 与 Claude Code CLI 惯例）：召回一条多行提示词想改中间一行，
            // 按 ↑ 就被换成另一条（UI 调研 chat #12）。按逻辑行（换行符）判，不按软换行。
            const caret = event.currentTarget;
            const onFirstLine = !caret.value.slice(0, caret.selectionStart).includes("\n");
            const onLastLine = !caret.value.slice(caret.selectionEnd).includes("\n");
            if (event.key === "ArrowUp" && !imeComposing(event) && userHistory.length > 0
              && (historyNavRef.current !== null || !prompt.trim()) && onFirstLine) {
              const at = historyNavRef.current?.index ?? userHistory.length;
              if (at > 0) {
                event.preventDefault();
                const next = at - 1;
                historyNavRef.current = { index: next };
                setPrompt(userHistory[next]);
                requestAnimationFrame(() => {
                  const el = promptInputRef.current;
                  el?.setSelectionRange(el.value.length, el.value.length);
                });
              }
              return;
            }
            if (event.key === "ArrowDown" && historyNavRef.current !== null && !imeComposing(event) && onLastLine) {
              event.preventDefault();
              const next = historyNavRef.current.index + 1;
              if (next >= userHistory.length) {
                historyNavRef.current = null;
                setPrompt("");
              } else {
                historyNavRef.current = { index: next };
                setPrompt(userHistory[next]);
                requestAnimationFrame(() => {
                  const el = promptInputRef.current;
                  el?.setSelectionRange(el.value.length, el.value.length);
                });
              }
              return;
            }
            // 审批卡的 Esc 徽章要说话算话：窗口级「Esc=拒绝」监听按 activeElement 白名单
            // 让开了输入框，而默认焦点几乎总在这里——徽章几乎永远不生效。空输入框时在此
            // 放行同一语义；有草稿不动（Esc 另有清心流/收 IME 的含义，不能顺手拒了审批）。
            if (event.key === "Escape" && !prompt.trim() && !imeComposing(event) && view === "chat") {
              // 两条通道同一条规则：审批卡在场、能作答、有拒绝项，空输入框里的 Esc 就是两段式拒绝。
              if (approvalModel?.live && approvalModel.state === "pending" && approvalModel.actions.deny && !resolvingApproval) {
                event.preventDefault();
                denyViaEsc(() => decideCardApproval("deny"));
                return;
              }
              // 没有待审批时，空输入框里的 Esc = 中断当前回合（走查 C-9）。CLI 用户的肌肉记忆就是
              // Esc 中断，此前这里什么也不做，键盘用户得 Tab 四下才摸到停止钮。同审批拒绝的
              // 两段式：第一下只在占位里亮「再按 Esc 中断」，3 秒内第二下才中断——空框随手一个
              // Esc（收心流、想取消聚焦）不该直接打断 agent 的活。浮层开着时 Esc 归浮层。
              if (stopMode && !interrupting && !approval && !terminalAttention && !hasEscLayers()) {
                event.preventDefault();
                if (!escInterruptArmed) { setEscInterruptArmed(true); return; }
                setEscInterruptArmed(false);
                sendInterrupt();
                return;
              }
            }
            // Ctrl/⌘+Enter = 先中断当前回合再发送。原来这是 composer 上一颗常驻按钮，
            // 但它和右边的圆钮是两个「把话递出去」的入口，摆在一起只会让人先停下来
            // 分辨该按哪个。降成加速键：默认路径（Enter 排队、圆钮停止）各司其职，
            // 一步到位的组合动作留给知道自己要什么的人。
            if (event.key === "Enter" && (event.ctrlKey || event.metaKey) && !imeComposing(event)) {
              event.preventDefault();
              if (canInterrupt && hasDraft) void interruptAndSend();
              else void sendPrompt();
              return;
            }
            if (event.key === "Enter" && !event.shiftKey && !imeComposing(event)) {
              event.preventDefault();
              void sendPrompt();
            }
          }}
        />
        <div className="chat-compose-actions">
          <AddMenu
            phone={compactChrome}
            disabled={composerDisabled || retiredGate != null}
            onFiles={() => void chooseAttachments()}
            onCommand={(chatUi?.slash_commands?.length ?? 0) > 0 ? () => insertIntoPrompt("/", true) : undefined}
            commandBlocked={prompt.trim().length > 0}
            onMention={chatUi?.attachment_mention ? () => insertIntoPrompt("@") : undefined}
          />
          {(() => {
            // 对话界面会话：底栏按存档显示。对话进程空闲时不写会话记录，记录里的模式会落后于刚切的档；
            // 存档里的选择由宿主当场切过或照实提示了下次打开生效。
            const controls = new Map(modeControls.map((control) => [control.dimension, control]));
            // 插件声明在会话里能切、且带统一说法的栏（任务 20261114-tui-model-switch）：Codex 权限 / 协作模式经
            // 会话服务、Kimi 权限与 Antigravity 审批带参重启接回。菜单每档是统一说法 + 一句话说明 + CLI 原名小字。
            const switchable = (agentsForOptions?.find((agent) => agent.id === provider)?.launch_options ?? [])
              .filter((option) => option.switch !== "launch_only" && option.choices.some((choice) => choice.traits));
            const states = caps.settingsViaHost
              ? chatModeStates(
                history?.agentModes ?? [],
                storedSelections,
                [...modeControls.map((control) => control.dimension), ...switchable.map((option) => option.id)],
                modeControls.find((control) => (control.screen_markers ?? []).some((marker) => marker.value === "plan"))?.dimension,
              )
              : history?.agentModes ?? [];
            const dimensions = [...modeControls.map((control) => control.dimension)];
            for (const option of switchable) if (!dimensions.includes(option.id)) dimensions.push(option.id);
            for (const state of states) if (!dimensions.includes(state.dimension)) dimensions.push(state.dimension);
            // 对话里切不了的栏（ACP 家的计划开关）不显示：点了也只会报错。
            const fixed = new Set(caps.settingsViaHost ? history?.acpFixedModes ?? [] : []);
            return dimensions.filter((dimension) => !fixed.has(dimension)).map((dimension) => {
              const control = controls.get(dimension);
              const state = states.find((mode) => mode.dimension === dimension);
              const launchOption = switchable.find((option) => option.id === dimension);
              const views = launchOption ? modeChoiceViews(t, launchOption, null, dynamicModeChoices) : null;
              const viewOf = (value: string) => views?.find((view) => view.value === value);
              // 会话服务 / 带参重启的栏交给 useSessionSettings；Control 型（Kimi /plan、OpenCode Tab）仍用直达输入。
              const viaSettings = !!launchOption && launchOption.switch !== "control";
              // Kimi 2.2.0 的 auto/yolo 语义与通用模式名不同，运行中也须沿用启动项的校准文案。
              // 只认本 provider 启动项**声明过**的档位：Claude 运行时也有 auto，但启动项没有它，
              // 按维度名盲查会把它错标成 Kimi 的「永不询问」。
              const declaredOf = (value: string) => permissionOption?.id === dimension
                ? permissionOption.choices.find((choice) => choice.id === value) : undefined;
              const declaredChoice = (value: string) => {
                const choice = declaredOf(value);
                return choice && permissionOption ? launchChoiceName(t, permissionOption, choice) : undefined;
              };
              // 按钮上只显示一行短文案（对齐 Kimi 的「必要时询问」），完整说明留给菜单。
              const shortChoice = (value: string) => permissionOption?.id === dimension
                && permissionOption.choices.some((choice) => choice.id === value)
                ? t.chat.modeShortNames[`${dimension}.${value}`] : undefined;
              const modeName = (value: string) => viewOf(value)?.short ?? shortChoice(value) ?? declaredChoice(value) ?? t.chat.modeNames[value] ?? value;
              // 菜单项下的一行后果说明（对照 Kimi 权限菜单）：声明过的档用启动项说明，
              // Claude 运行中才有的 auto/dontAsk 按值补；其他维度不配。
              const modeDesc = (value: string) => viewOf(value) ? viewOf(value)?.desc : permissionOption?.id !== dimension ? undefined
                : declaredOf(value)
                  ? launchChoiceSub(t, permissionOption, declaredOf(value)!, false)
                  : t.chat.modeDesc[value];
              // 休眠态（connected=false，进程不在）的权限维度换一套语义：此时切「活进程的
              // 模式」意味着先把会话拉起来再循环按键，而且循环够不着 bypassPermissions 这类
              // 只能在启动参数里给的档位。故这颗胶囊改卖「下一次恢复用什么权限」——选择写进
              // resumePermission，随下一次发送经 ensureWritableTerminal 作为启动参数下发并
              // 由后端持久化，与终端封面、接管横幅里的改选共用同一个状态。后台会话除外
              //（daemon 托管，我们恢复不了它）。
              // 选项清单与 resumePermissionPicker 共用同一份构造（permissionChoiceOptions）。
              const resumeChoices = permissionOption && dimension === permissionOption.id
                && history && !history.connected && !history.background && !dirGone
                ? permissionChoiceOptions.map((option) => ({ ...option, inputs: [] }))
                : null;
              const resumePick = resumeChoices !== null;
              // 只有 cycle 键的维度（claude 权限模式）用**屏幕回显标记**派生下拉：那些标记
              // 是 provider 文档承诺的稳定文本，每条对应一个可达模式值——用户要选的是模式，
              // 不是按几次快捷键。选中后由 cycleToMode 循环按到位（见它的注释）。
              const derived = (control?.screen_markers ?? []).map((marker) => ({
                value: marker.value,
                label: viewOf(marker.value)?.label ?? t.chat.modeNames[marker.value] ?? marker.value,
                inputs: [],
              }));
              // 三个来源（恢复档位/插件直达项/回显标记派生）统一带 label，渲染处不再各自查表。
              const options = resumeChoices ?? (viaSettings && views
                ? views
                  // 经会话服务切的栏不列没有服务端片段的档（Codex「按配置」会话里做不到，做空 M6）。
                  .filter((view) => launchOption?.switch !== "server" || launchOption.choices.some((choice) => choice.id === view.value && choice.server))
                  .map((view) => ({ value: view.value, label: view.label, inputs: [] as { data: string; submit: boolean }[] }))
                : control?.options?.length
                  ? control.options.map((option) => ({ ...option, label: viewOf(option.value)?.label ?? modeName(option.value) }))
                  : control?.cycle_input ? derived : []);
              const canCycle = Boolean(control?.cycle_input);
              const interactive = options.length > 0 || canCycle || !!control?.menu_command;
              // 每一档此刻是 可用 / 排队 / 置灰（chat/availability）。休眠态的恢复改选只落状态、不碰终端，不参与。
              // 对话界面会话不按终端的切换机制判（排队、收紧要新建会话）：宿主当场切或照实说不行。
              const menuAvailability = modeMenuAvailability(t, {
                launchOption: resumePick ? null : launchOption, control, options, tone,
                currentValue: state?.value ?? null, skip: resumePick || caps.settingsViaHost,
              });
              const buttonAvailability = options.length === 0 && interactive
                ? controlAvailability(t, { mechanism: modeButtonMechanism(control), tone }) : null;
              const buttonBlocked = buttonAvailability?.state === "disabled" ? buttonAvailability.reason : null;
              const label = t.chat.modeDimensions[dimension] ?? dimension;
              // 按钮只显示当前值（「跳过权限检查」），维度名（「权限模式」）不再做前缀
              // ——它在 aria-label 与 tooltip 里，占位不解释（实拍反馈「多此一举」）。
              // 状态未知时退回维度名：孤零零一个「—」没人知道这颗按钮是干嘛的。
              // 休眠态显示「下一次恢复将生效的档」：用户改选 > 会话存的启动档 > transcript
              // 回读的旧模式。存档比回读值更权威——恢复回放的就是它。
              const nextResume = resumePermission || storedPermission?.id || "";
              const value = resumePick && nextResume && permissionOption
                ? (permissionOption.choices.some((choice) => choice.id === nextResume)
                  ? launchChoiceName(t, permissionOption, permissionOption.choices.find((choice) => choice.id === nextResume)!)
                  : nextResume)
                : state ? modeName(state.value) : label;
              // 高风险档（跳过权限确认一类，插件在启动选项里声明 risk）：按钮与菜单项用危险色
              // （对照 Kimi 的 perm-pill：完全放行=红）。权限给到多大，扫一眼底栏就该知道——
              // 与普通档同色的话，忘了自己开过「跳过权限检查」是常态。
              const riskOf = (id: string | undefined) => !!id && permissionOption?.id === dimension
                && !!permissionOption.choices.find((choice) => choice.id === id)?.risk;
              const risky = riskOf(resumePick ? nextResume : state?.value);
              // 图标按当前档变化（第四轮 L4）：手机上胶囊只剩图标，不点开也看得出现在是哪一档。
              const iconName = modeIconName(launchOption ?? (permissionOption?.id === dimension ? permissionOption : undefined), dimension, resumePick ? nextResume : state?.value);
              return <div className="chat-model" key={dimension} ref={modeMenu === dimension ? modeMenuUi.ref : undefined} onKeyDown={modeMenu === dimension ? modeMenuUi.onKeyDown : undefined}>
                <button
                  ref={(node) => {
                    if (modeMenu === dimension) assignRef(modeMenuUi.btnRef, node);
                    if (dimension === permissionDimension) permissionButtonRef.current = node;
                  }}
                  type="button"
                  className={"chat-model-button chat-mode-button" + (risky ? " is-risk" : "")}
                  // 输入框被锁（终端在等选择 / 外部占用 / 已结束 / 已被接替）时一并锁住：此时切模式
                  // 会把按键打进 CLI 的选择器，或替一个发不出消息的会话改档（backlog 仍存在第 3 条）。
                  // 休眠态的恢复改选例外：它只落状态不碰终端，门卡里「恢复会话」用的正是这个选择。
                  disabled={!interactive || (composerDisabled && !resumePick)}
                  // 发送在途用 aria-disabled 不用 disabled：刚从菜单选完、焦点正落回这颗钮时置 disabled，
                  // 焦点会被踢到 body（走查 C-1，p3-mode-kbd-pick 选完 activeElement=BODY）。
                  aria-disabled={sending || buttonBlocked !== null || undefined}
                  // aria-label 保持简短的动作名（屏幕阅读器要的是「做什么」，不是解释）；
                  // 轮换与下拉的差异放在下面的 tooltip 里说。
                  // 带上当前档的短名（第四轮 L4）：手机上按钮只剩图标，读屏要能报出现在是哪一档。
                  aria-label={interactive ? `${t.chat.switchMode}: ${label} · ${value}` : `${label} · ${value}`}
                  aria-expanded={options.length > 0 ? modeMenu === dimension : undefined}
                  // 两种交互要分开说：有 options 是「打开菜单挑一个」，只有 cycle_input 的
                  // （codex 的协作模式）是「按一次跳下一个」，没有直达某个值的办法。
                  // 休眠态的恢复改选另有一套说明（选了会记住，之后的恢复自动沿用）。
                  // 提示里带上当前值：窄主列下按钮只留图标（data-narrow），当前是哪个模式只能从这里看。
                  data-tip={buttonBlocked ?? (resumePick ? t.chat.resumePermissionTip : interactive ? `${options.length > 0 ? t.chat.switchMode : t.chat.cycleMode}: ${value}` : undefined)}
                  onClick={() => {
                    if (sending || buttonBlocked !== null) return;
                    // 与模型菜单互斥：同时只开一个。
                    if (options.length > 0) {
                      setModelPickerOpen(false);
                      setModeMenu((open) => open === dimension ? null : dimension);
                      // 打开菜单时读一次当前值：Antigravity 的审批模式只在底栏原文里
                      // （`auto · Gemini 4 Neon · high`），按插件声明的屏幕标记认。不轮询。
                      const markers = control?.screen_markers ?? [];
                      if (modeMenu !== dimension) void sessionSettings.syncLive();
                      if (markers.length > 0 && modeMenu !== dimension) {
                        void managedTerminalScreen(sessionId).then((lines) => {
                          const value = lines ? modeFromScreen(lines.join("\n"), markers) : null;
                          if (value) setHistory((current) => current ? { ...current, agentModes: [...current.agentModes.filter((mode) => mode.dimension !== dimension), { dimension, value }] } : current);
                        }).catch(() => {});
                      }
                    }
                    // 无 options 也无回显标记（纯盲切）时才退回「按一次跳下一个」。
                    else if (control?.menu_command) void openTerminalMenu(control.menu_command);
                    else if (control?.cycle_input) void changeMode(dimension, [{ data: control.cycle_input, submit: false }], undefined, control.screen_markers);
                  }}
                >
                  {/* 权限 pill 的图标与短文案（对齐 Kimi 的 perm-pill）。同模型按钮：标签套 span 防挤压竖排。 */}
                  {/* 图标按维度分：计划开关是灯泡、Agent 是 Agent 图标，只有权限一类用盾牌——两颗同样的盾牌看不出谁是谁（实拍）。 */}
                  <span className="chat-mode-icon" aria-hidden="true" data-icon={iconName}>
                    <Icon glyph={modeIconGlyph(iconName)} size={14} />
                  </span>
                  <span className="chat-model-label">{value}</span>
                  {options.length > 0
                    ? <Icon glyph={icChevronDown} size={12} className="chat-model-chevron" />
                    // 双向箭头而不是圆形箭头：后者在任何界面里都读作「刷新」，
                    // 而这里的语义是「在几个值之间轮换」。
                    : canCycle && <Icon glyph={icArrowLeftRight} size={12} />}
                </button>
                {/* 手机上换成底部面板（对照 Kimi 手机端的模式切换）：内容同一份，仍挂在 modeMenuUi.ref
                    容器里，点面板内不算「点外面」，Esc/点外关闭照旧由菜单负责。 */}
                {modeMenu === dimension && options.length > 0 && <SheetOnPhone phone={compactChrome} title={label} onClose={() => setModeMenu(null)} ownsEscape={false}><div className={compactChrome ? "chat-sheet-list" : "dd-menu chat-model-menu"} role="menu">
                  {/* 此刻点了会怎样由 chat/availability 统一定：会排到稍后自动执行的先在菜单顶上说明，
                      做不成的档置灰并把原因写在档名下面。只按键轮换的（claude 的 Shift+Tab）回合中照常可切。 */}
                  {menuAvailability.queuedNote && (
                    <div className="chat-model-quick-status" role="status">{menuAvailability.queuedNote}</div>
                  )}
                  {options.map((option, optionIndex) => {
                    // 休眠态未改选时高亮存的那档（「沿用」的具象化）；没存值高亮空占位项。
                    const active = resumePick
                      ? (resumePermission || storedPermission?.id || "") === option.value
                      : state?.value === option.value;
                    const availability = menuAvailability.items[optionIndex];
                    const blockedReason = !active && availability.state === "disabled" ? availability.reason : null;
                    const busyBlocked = blockedReason !== null;
                    // 置灰的档：说明行换成原因（什么时候能用、该去哪里做）。
                    const optionDesc = blockedReason ?? modeDesc(String(option.value));
                    // 权限档菜单：每档配统一图标，分区之间画分隔线（2026-12-01 用户要求）。
                    const optionView = viewOf(String(option.value));
                    const previousSection = optionIndex > 0 ? viewOf(String(options[optionIndex - 1].value))?.section : undefined;
                    const sep = optionIndex > 0 && optionView?.section !== undefined && optionView.section !== previousSection
                      ? <div className="chat-model-sep" role="separator" key={"sep:" + option.value} />
                      : null;
                    return [sep, <button
                      type="button"
                      key={option.value}
                      role="menuitem"
                      // aria-disabled 而不是 disabled：项仍可用方向键走到、读屏念得到，只是点了不动。
                      aria-disabled={busyBlocked || undefined}
                      // 说明行不进名字（同 Dropdown 的 dd-sub），读屏名字只报档名。
                      aria-label={optionDesc ? option.label : undefined}
                      aria-describedby={optionDesc ? `chat-mode-desc-${dimension}-${option.value}` : undefined}
                      className={"chat-model-item" + (active ? " is-active" : "") + (riskOf(String(option.value)) ? " is-risk" : "")}
                      onClick={() => {
                        if (busyBlocked) return;
                        // 选完把焦点还给触发钮：菜单项随菜单卸载，不接住焦点就掉到 body，
                        // 键盘用户得从窗口顶上重新 Tab（走查 C-1）。同 Dropdown/PillSelect 的做法。
                        // 手机是底部面板、触屏操作，程序化聚焦只会在 WebKit 上画出一圈焦点环，不做。
                        const trigger = modeMenuUi.btnRef.current;
                        if (!compactChrome) trigger?.focus();
                        setModeMenu(null);
                        // 恢复改选只落状态、不碰终端——生效点在下一次恢复的启动参数上。
                        // 选回存的那档 = 沿用（置空，不写覆盖）。
                        if (resumePick) {
                          setResumePermission(
                            storedPermission && String(option.value) === storedPermission.id ? "" : String(option.value),
                          );
                          return;
                        }
                        if (active) return; // 已经是这个模式，别白按一圈
                        // 对话界面会话：不按终端快捷键、不走会话服务，交给后端当场切，切不了当场的
                        // 照实说下次打开生效（acp::apply_selection_change）。
                        if (viaSettings || caps.settingsViaHost) {
                          sessionSettings.request({ modes: { [dimension]: String(option.value) }, label: viewOf(String(option.value))?.short ?? option.label });
                          return;
                        }
                        // 运行中 / 有待批审批：和会话服务、重启路线一样排到这一轮之后，同一套提示（SPEC 终态 2）。
                        // 只排要打字的直达输入（Kimi `/plan on` 等）；Claude 的循环快捷键回合中照常可按。
                        if (mustDefer(tone) && option.inputs.length > 0) {
                          sessionSettings.request({
                            modes: { [dimension]: String(option.value) },
                            label: modeName(String(option.value)),
                            terminal: [{ kind: "mode", dimension, value: String(option.value), inputs: option.inputs, cycleInput: control?.cycle_input ?? null, markers: control?.screen_markers ?? [] }],
                          });
                          return;
                        }
                        // 有直达输入的走它；只有 cycle 键的（派生项 inputs 为空）循环按到位。
                        if (option.inputs.length > 0) {
                          void changeMode(dimension, option.inputs, option.value, control?.screen_markers ?? []);
                        } else if (control?.cycle_input) {
                          void cycleToMode(dimension, option.value, control.cycle_input, control.screen_markers ?? []);
                        }
                      }}
                    >
                      {optionView?.tier && <span className="chat-model-icon" aria-hidden="true"><Icon glyph={permissionTierGlyph(optionView.tier)} size={14} /></span>}
                      <span className="chat-model-item-text">
                        <span className="chat-model-item-name">{option.label}</span>
                        {optionDesc && <span className="chat-model-item-desc" id={`chat-mode-desc-${dimension}-${option.value}`}>{optionDesc}</span>}
                      </span>
                      {!resumePick && viewOf(String(option.value))?.detail && <span className="chat-model-item-detail">{viewOf(String(option.value))?.detail}</span>}
                      {/* 对勾占固定槽位（未选中行也占），右侧 CLI 原名列各行右缘对齐（第三轮 C5）。 */}
                      <span className="chat-model-check-slot" aria-hidden="true">{active && <Icon glyph={icCheck} size={16} className="chat-model-check" />}</span>
                    </button>];
                  })}
                </div></SheetOnPhone>}
              </div>;
            });
          })()}
          {(history?.contextPct != null || currentAgentDescriptor?.supports_context === false) && (
            // 这家 CLI 不上报上下文（后端声明）时 pct=null：圆环留在原位置灰并说明，不整个消失。
            // 账号额度照 Orca 的分工在窗口底部状态条（ChatStatusBar），圆环只管上下文。
            <ContextMeter
              pct={history?.contextPct ?? null}
              window={history?.contextWindow ?? null}
              t={t}
            />
          )}
          {(modelPresets.length > 0 || modelMenuCommand || history?.model || switchTargets.length > 0 || acpModels.length > 0) && <div className="chat-model chat-model-select" ref={modelPickerOpenUi.ref} onKeyDown={modelPickerOpenUi.onKeyDown}>
            <button
              ref={(node) => { assignRef(modelPickerOpenUi.btnRef, node); modelButtonRef.current = node; }}
              type="button"
              className="chat-model-button"
              // 输入框被锁时一并锁（backlog 仍存在第 3 条）：切模型要往终端写命令，终端在等选择时
              // 会打进选择器，外部占用 / 已结束 / 已被接替时则会替一个发不出消息的会话改模型。
              disabled={(modelPresets.length === 0 && !modelMenuCommand && switchTargets.length === 0 && acpModels.length === 0 && !effortMenu) || composerDisabled}
              aria-label={t.chat.switchModel}
              aria-expanded={modelPickerOpen}
              // 同权限按钮：提示里带上当前模型，窄主列只留图标时靠它看。
              data-tip={menuWatching && !modelProbing ? t.chat.modelMenuOpen : modelPresets.length > 0 || modelMenuCommand || switchTargets.length > 0 ? (history?.model ? `${t.chat.switchModel}: ${history.model}` : t.chat.switchModel) : undefined}
              // 单一点击语义：恒为开/关菜单。探测中（转圈+取消）、读不到清单（去终端页）
              // 都改在菜单条目里表达——此前同一颗按钮隐形承担「开菜单/取消探测/跳终端/
              // 发起探测」四种动作，用户无从预判点下去会发生什么。
              // 清单未学到时开菜单顺带发起静默探测：CLI 自己弹一次菜单，屏幕识别转成 GUI
              // 选项并把真实标签学下来——清单始终是 CLI 现给的，宿主不维护会过时的那份。
              onClick={() => {
                // 与模式菜单互斥：同时只开一个。
                setModeMenu(null);
                const opening = !modelPickerOpen;
                setModelPickerOpen(opening);
                // 打开时重读 CLI 配置里的清单与会话此刻的模型（用户在终端里改了，打开就跟上）。
                if (opening) { reloadCatalog(); void sessionSettings.syncLive(); }
                // 关菜单时若探测在途,一并取消(给 TUI 发 Esc 收掉菜单)——识别窗口开着时
                // 绝不能重发命令,否则会打进菜单搜索框把候选全过滤掉。
                if (!opening && modelProbing) { endSilentProbe(); return; }
                // 开菜单顺带发起静默探测学清单;有「切换引擎」分组时不自动探测(跨 provider
                // 切换不该被探测门槛拖住),菜单里保留显式的探测入口。
                // 配置目录已列出模型（kimi）就不探测：清单现成，弹 CLI 菜单只会把就地菜单换掉。
                if (opening && !caps.settingsViaHost && !modelDropdownReady && !modelProbing && !modelProbeFailed
                  && modelMenuCommand && switchTargets.length === 0 && modelCatalog.length === 0
                  && controlAvailability(t, { mechanism: modelListMechanism(chatUi), tone }).state === "available") {
                  void probeModelMenu();
                }
              }}
            >
              {/* 模型 pill（对齐 Kimi 现版的 model-pill）：模型名 · 档位 + 箭头，不再带图标——
                  Kimi 2026-10 版已去掉，名字本身就说明了这颗钮是什么（用户对照实拍）。
                  标签套 span 才能省略号收尾：text-overflow 只作用于块容器，裸文本在
                  inline-flex 里挤压时会按 min-content（CJK=单字）竖排溢出（实拍）。 */}
              {/* 只在窄主列（data-narrow）显示，顶替被收掉的模型名。 */}
              <span className="chat-model-narrow-icon" aria-hidden="true"><Icon glyph={icSparkles} size={14} /></span>
              {/* data-short：名字不超过 8 个字符，手机上不收缩、按钮贴合内容（mobile.css）；更长的才省略号截断。 */}
              <span className="chat-model-label" data-short={[...(acpCurrentModel?.label || history?.model || t.chat.model)].length <= 8 ? "" : undefined}>
                {acpCurrentModel?.label || history?.model || t.chat.model}
                {/* 「模型 · 档位」（对照 Kimi 的 K3.1 Pro · Max）：档位影响回答深度与耗时，常看常换。 */}
                {effortMenu && shownEffort && <span className="chat-model-pill-effort"> · {effortLabel(shownEffort)}</span>}
              </span>
              {/* 静默探测时把箭头换成转圈：这一下点击确实在做事，但做的事不在屏幕上。 */}
              {modelProbing || modelPicking || sessionSettings.applying
                ? <span className="chat-model-spinner" aria-hidden="true" />
                : (modelPresets.length > 0 || modelMenuCommand || acpModels.length > 0) && <Icon glyph={icChevronDown} size={12} className="chat-model-chevron" />}
            </button>
            {modelPickerOpen && (
              <ModelMenu
                title={agentDisplayName ?? t.chat.model}
                items={acpModels.length > 0
                  ? acpModels.map((model) => ({ id: model.id, label: model.label }))
                  : modelPresets.length > 0
                    ? modelPresets.map((preset) => ({ id: preset.id, label: preset.label, desc: t.chat.modelDesc[preset.id] ?? undefined }))
                    : modelCatalog.map((entry) => ({ id: entry.id, label: entry.label, group: entry.group, desc: entry.uncertain ? t.modes.uncertain : undefined }))}
                currentId={acpModels.length > 0
                  ? acpOptions?.model ?? null
                  : currentPresetId(modelPresets.length > 0 ? modelPresets : modelCatalog, history?.model, history?.contextWindow)}
                effort={effortMenu ? {
                  levels: effortMenu.levels,
                  current: shownEffort ?? "",
                  busy: effortBusy || (effortMenu.via === "service" && sessionSettings.applying),
                  onPick: pickEffort,
                } : undefined}
                {...modelMenuAvailability}
                // 对话界面会话切模型、思考档走协议请求，不改 CLI 的默认配置，不提示。
                savesDefault={caps.settingsViaHost ? undefined : savesDefaultHint(t, chatUi, { model: modelPresets.length > 0, effort: effortMenu?.via === "command" })}
                // 模型市场里收藏过的其他引擎（对照 Kimi 菜单顶部的「已收藏」）：常用的跨引擎切换不必每次进市场找。
                starred={(() => {
                  const marks = readStarred();
                  return switchTargets
                    .filter((agent) => marks.has(`provider:${agent.id}`))
                    .map((agent) => ({ id: `provider:${agent.id}`, label: t.chat.switchProvider, detail: agent.display_name }));
                })()}
                probing={modelProbing}
                unavailable={modelProbeFailed ? (remoteUi() ? t.chat.modelListUnavailable(modelMenuCommand ?? "/model") : t.chat.modelListUnavailableShort) : null}
                cacheHint={timelineContentCount > 0}
                // 选完把焦点还给模型钮（走查 C-1：p3-model-kbd-pick 选完 activeElement=BODY）。
                // 手机是底部面板，程序化聚焦只会在 WebKit 上画焦点环，不做。
                onSelect={(id) => { if (!compactChrome) modelButtonRef.current?.focus(); onModelPick(id); }}
                // 有切换目标时不自动探测（会往终端写 /model、弹 TUI 菜单），清单没学到就给显式入口：
                // 点一次学会，按 CLI 版本缓存，之后打开即是现成清单（Kimi 同款体验）。
                onLoad={!caps.settingsViaHost && modelMenuCommand && modelCatalog.length === 0 && !modelDropdownReady && !modelProbeFailed ? () => void probeModelMenu() : undefined}
                // 其他引擎、或清单长到需要搜索时，才值得进模型市场；否则「更多」和眼前这份一模一样。
                onMore={switchTargets.length > 0 || modelPresets.length > 8
                  ? () => { setModelPickerOpen(false); setModelMarketOpen(true); }
                  : undefined}
                // 对话会话没有终端画面可去（远程同理），不给死按钮。
                onGoTerminal={remoteUi() || !caps.terminal ? undefined : () => { setModelPickerOpen(false); setView("terminal"); }}
                phone={compactChrome}
                onClose={() => { if (!compactChrome) modelButtonRef.current?.focus(); setModelPickerOpen(false); }}
              />
            )}
          </div>}
          {/* 「Enter ↵」提示已按用户要求取消(占位提示里写着 Enter 发送,按钮旁再标一遍是重复)。
              它留下的空占位也去掉了：夹在模型钮与发送钮之间，flex gap 两边各算一次，两钮隔开
              16px 还多（用户实拍「这个间隔很奇怪」）。圆钮靠右改由 CSS 负责（见 .chat-compose-actions）。
              Ctrl+Enter=打断并发送的说明挂在发送圆钮的 data-tip 上(回合在跑且有草稿时)。 */}
          {/* 触屏没有 Ctrl+Enter:有草稿时主圆钮已是发送,回合还在跑的话停止另给一颗——
              否则手机上必须先清空输入框才能叫停。桌面有快捷键与空框停止,不渲染。 */}
          {remoteUi() && canInterrupt && hasDraft && (
            <button
              type="button"
              className="chat-send-button is-stop chat-stop-secondary"
              aria-label={interrupting ? t.chat.interrupting : t.chat.interruptNow}
              {...busyProps(interrupting, () => sendInterrupt())}
            >
              {interrupting
                ? <span className="chat-model-spinner" aria-hidden="true" />
                : <Icon glyph={icStop} size={16} />}
            </button>
          )}
          {/* 主圆钮双身份:回合运行中且输入框是空的 → 它就是停止键(黑圆方块,一按停当前
              回合)。发出去的消息撤不回,能叫停的只有这个键,它不该藏在草稿或次级按钮后面。
              一旦开始打字,身份让回「发送」——那时用户要的是把话递进去,停回合走左边的
              「打断并发送」。sending 只可能发生在有草稿时,与 stopMode 天然互斥。 */}
          <button
            type="button"
            className={"chat-send-button" + (stopMode ? " is-stop" : "")}
            aria-label={stopMode ? (interrupting ? t.chat.interrupting : t.chat.interruptNow) : sending ? t.chat.sending : t.chat.send}
            // 回合跑着且已有草稿时,圆钮虽是「发送」,Ctrl+Enter 仍是「打断并发送」——
            // 这句提示就挂在这里(此前的挂点随「Enter ↵」文字一起删掉后成了孤儿文案)。
            // 7M-12：触屏上长按会弹这条 tip（G-15 给的长按提示），可它说的是 Ctrl+Enter——
            // 手机上根本没有这组键。远程不给 tip。
            data-tip={!stopMode && cardLock.send ? cardLockHint(cardLock, t)
              : remoteUi() ? undefined : stopMode ? t.chat.interruptNowTip : canInterrupt ? t.chat.interruptAndSendTip : undefined}
            onClick={() => {
              if (stopMode) {
                if (interrupting) return;
                // 停下回合后这颗钮会变回「发送」，输入框空着它就是禁用的，焦点留在上面会被踢到 body。
                // 停下来多半是要接着说话：把焦点交给输入框（走查 C-3 同类：在途动作把焦点踢走）。
                if (!remoteUi()) promptInputRef.current?.focus();
                sendInterrupt();
              } else if (!sending) void sendPrompt();
            }}
            // 在途（中断中 / 发送中）用 aria-disabled：disabled 会把正聚焦的这颗钮的焦点踢到 body。
            // 有卡片待处理时发送键先置灰并带提示（同样用 aria-disabled：卡片可能在这颗钮聚焦时出现）；
            // 点下去不发消息，只把同一句说明摆到提示条上。
            aria-disabled={(stopMode ? interrupting : sending || cardLock.send) || undefined}
            disabled={composerDisabled || (!stopMode && !sending && !prompt.trim() && attachments.length === 0)}
          >
            {/* sending 不再借停止方块——一个「点不动的停止键」读不出是正在发送,转圈才是。
                中断在途同理:方块换转圈,直到回合真的停下来。 */}
            {stopMode
              ? interrupting
                ? <span className="chat-model-spinner" aria-hidden="true" />
                : <Icon glyph={icStop} size={16} />
              : sending
                ? <span className="chat-model-spinner" aria-hidden="true" />
                : <Icon glyph={icArrowUp} size={16} />}
          </button>
        </div>
        {/* 整条横幅的显隐挂 needsTakeover 而不是 sendError：打字会清掉 sendError（见
            textarea 的 onChange），但外部进程还活着，接管入口不能跟着一起消失——此前
            一敲键盘「接管」按钮就没了，needsTakeover 还悬着。错误文本被清掉时回落到
            接管原因本身。 */}
        {(sendError || needsTakeover) && !(gateShowsError && !needsTakeover && !terminalMenuOpen) && <div className="chat-send-error">
          {/* role=alert 只罩文本部分：alert 容器内嵌交互按钮会让读屏把按钮一并当通报
              内容播报（G-16 同款教训），动作按钮留在容器里但在 alert 外。 */}
          <span role="alert">{sendError || t.chat.sendNeedsTakeover}</span>
          {/* 会话确实活在外部终端里：就地给接管入口。此前这里只有一句「请切到终端页接管」，
              用户得自己跨页找按钮，回来还要重打一遍刚才的消息。 */}
          {terminalMenuOpen && !terminalAttention && <>
            {!remoteUi() && <button type="button" className="chat-send-takeover" onClick={() => setView("terminal")}>{t.chat.goTerminal}</button>}
            {/* 远程看不到终端，「已在终端完成选择」无从谈起：改给直接关掉菜单的出口。 */}
            {remoteUi() ? <button type="button" className="chat-send-takeover" onClick={cancelTerminalMenu}>{t.chat.closeTerminalMenu}</button>
            : <button type="button" className="chat-send-takeover" onClick={() => {
              terminalMenuOpenRef.current = false;
              terminalMenuSeenRef.current = false;
              setTerminalMenuOpen(false);
              setMenuWatchUntil(0);
              setSendError("");
            }}>{t.chat.terminalMenuCleared}</button>}
          </>}
          {/* 残图拦截：这个 Agent 的输入框 Meowo 认不出，没法替用户清（能认出的在发送前已自动清掉，
              见 withSendGuard）。给看终端画面的出口（手机就地展开画面与按键，此前手机上也给「去终端页」，
              点了没反应），清完点「已清理」解除拦截。 */}
          {imageDraftBlocked && <SendErrorExits
            exit={{ terminal: true }}
            sessionId={sessionId}
            onGoTerminal={() => setView("terminal")}
            dismissLabel={t.chat.imageDraftCleared}
            onDismiss={() => {
              partialImageDraftsRef.current.delete(sessionId);
              setImageDraftBlocked(false);
              setSendError("");
            }}
            focusComposer={() => promptInputRef.current?.focus()}
          />}
          {/* 其余错误：带出路的给出路（重试 / 看终端画面），一律给「收起」——此前大多数错误
              既没按钮也没关闭钮，只能靠打字清掉（走查 C-4）。key 跟着文案走，换一条错误终端画面收起。 */}
          {sendError && !imageDraftBlocked && !needsTakeover && !(terminalMenuOpen && !terminalAttention) && !(gateShowsError) && <SendErrorExits
            key={sendError}
            exit={sendErrorExit ?? {}}
            sessionId={sessionId}
            onGoTerminal={() => setView("terminal")}
            onDismiss={() => setSendError("")}
            focusComposer={() => promptInputRef.current?.focus()}
          />}
          {needsTakeover && <>
            {resumePermissionPicker}
            <button
              type="button"
              className="chat-send-takeover"
              {...busyProps(sending, () => { const retry = retryRef.current; void takeoverAndRetry(() => retry?.()); })}
            >{t.chat.terminalTakeover}</button>
          </>}
        </div>}
        {/* 终端就绪等待（恢复/接管拉起新 PTY，最长 45s）的进度：只转圈没有下文时
            用户分不清「还在启动」还是「卡死了」。显示已等秒数，并给「去终端页看」
            的出口——启动交互（目录信任等）与报错都画在那边。
            正常启动 5–15 秒，那段时间发送钮的转圈就够了，逢恢复必出一条横幅是噪声（用户
            实拍「能不能不要显示」）；过了 TERMINAL_WAIT_NOTICE_S 才多半是真卡住，再给出口。
            需要用户操作的启动交互不等这个阈值，由就绪等待直接转成卡片。 */}
        {terminalWaitSeconds != null && terminalWaitSeconds >= TERMINAL_WAIT_NOTICE_S && !sendError && <div className="chat-send-error" role="status">
          <span>{t.chat.terminalWaitingReady(terminalWaitSeconds)}</span>
          {!remoteUi() && <button type="button" className="chat-send-takeover" onClick={() => setView("terminal")}>{t.chat.goTerminal}</button>}
          {/* 手机没有终端页：就地展开启动画面与按键（启动卡在信任/登录询问时能当场按掉），
              此前远程只有一句「可去终端页查看」，是死路。 */}
          {remoteUi() && <button type="button" className="chat-send-takeover" aria-expanded={remoteKeysOpen} onClick={() => setRemoteKeysOpen((open) => !open)}>{t.chat.remoteOpenKeys}</button>}
          {remoteUi() && remoteKeysOpen && <RemoteTerminalKeys sessionId={sessionId} />}
        </div>}
        {/* 静默探测（问模型清单）期间不出这条等待条：那次交互对用户是不可见的，
            忙态只体现在模型按钮上。用户主动发的斜杠菜单命令照旧显示。 */}
        {menuWatching && !modelProbing && !modelPicking && !terminalAttention && <div className="chat-send-error" role="status">
          <span>{t.chat.slashMenuOpened}</span>
          {!remoteUi() && <button type="button" className="chat-send-takeover" onClick={() => setView("terminal")}>{t.chat.goTerminal}</button>}
          <button type="button" className="chat-send-takeover" onClick={cancelTerminalMenu}>{t.chat.slashMenuDismiss}</button>
        </div>}
        {/* 题面未知时不提交普通消息，给跳终端/收起两个出口。
            terminalAttention 出现说明识别成功变成了卡片,此横幅即让位。 */}
        {softPromptNotice && !terminalAttention && <div className="chat-send-error" role="status">
          <span>{unrecognizedPromptNotice(t)}</span>
          {!remoteUi() && <button type="button" className="chat-send-takeover" onClick={() => setView("terminal")}>{t.chat.goTerminal}</button>}
          {/* 远程的「去终端」：就地展开终端画面与按键（同降级审批卡）。 */}
          {remoteUi() && <button type="button" className="chat-send-takeover" aria-expanded={remoteKeysOpen} onClick={() => setRemoteKeysOpen((open) => !open)}>{t.chat.remoteOpenKeys}</button>}
          <button type="button" className="chat-send-takeover" onClick={() => { setSoftPromptNotice(false); setRemoteKeysOpen(false); }}>{t.chat.slashMenuDismiss}</button>
          {remoteUi() && remoteKeysOpen && <RemoteTerminalKeys sessionId={sessionId} />}
        </div>}
        {subagentStuck?.sid === sessionId && <SubagentViewNotice name={subagentStuck.name} busy={sending} onBack={() => void retryLeaveSubagentView()} />}
        {nativeDraft.moved && <div className="chat-send-error" role="status">
          <span>{t.chat.nativeDraftMoved}</span>
          <button type="button" className="chat-send-takeover" onClick={nativeDraft.dismiss}>{t.chat.slashMenuDismiss}</button>
        </div>}
        {undoNotice && <div className="chat-send-error" role="status">
          <span>{t.chat.undoDone}</span>
          <button type="button" className="chat-send-takeover" onClick={() => setUndoNotice(false)}>{t.chat.slashMenuDismiss}</button>
        </div>}
        {copyNotice && <div className="chat-send-error" role="status"><span>{copyNotice.text}</span></div>}
        </>}
      </footer>
        </div>
      )}
      </div>
      {/* 「查看改动」停靠面板：与 .chat-main 并列的右列，对话区收缩让位（非覆盖层）。
          折叠只加 is-collapsed（display:none）不卸载，面板状态原样保留。
          分栏柄落在两张卡之间的缝隙里，拖拽调宽（折叠/最大化时隐藏）。 */}
      {/* 会话信息栏：面板收起时露出来（同 Kimi Code）。够宽停靠，窄了从标题栏按钮弹浮层。 */}
      {!remoteUi() && liveCwd && !pageCovered && !panelState.visible && (infoWide ? infoOn : infoFloating) && (
        <SessionInfo
          mode={infoWide ? "docked" : "floating"}
          state={panelState}
          actions={panelActions}
          shells={panel.shells}
          panes={panel.panes}
          summary={effectiveSummary}
          onClose={infoWide ? undefined : () => setInfoFloating(false)}
        />
      )}
      {liveCwd && (panelState.visible || panelState.tabs.length > 0) && (
        <>
          {!remoteUi() && <div
            className={"chat-diff-resizer" + (shownPanelState.visible && !panelState.expanded ? "" : " is-hidden")}
            role="separator"
            aria-orientation="vertical"
            aria-label={t.chat.diffResize}
            // 可聚焦：← 变宽、→ 变窄（见 useDiffPanelWidth）。
            tabIndex={0}
            aria-valuenow={Math.round(shownPanelWidth)}
            aria-valuemin={DIFF_PANEL_MIN_WIDTH}
            onKeyDown={diffResize.onKeyDown}
            onPointerDown={diffResize.onPointerDown}
            onDoubleClick={diffResize.reset}
          />}
          {/* fallback=null:桌面端已在挂载时预取 chunk,点开即到;真等到的话面板位置
              短暂空着比塞一个骨架更安静(分栏柄已经先渲染出来占位了)。 */}
          {/* 「更改」面板里按仓库列出这个会话建过的 PR（见 chat/sessionPrs）。 */}
          <SessionPrsContext.Provider value={sessionPrUrls}>
          <Suspense fallback={null}>
          {remoteUi()
            ? (
              // 手机上只有改动一页、恒铺满全屏，收起即回到对话（远程不给文件、终端、浏览器）。
              <GitDiffView
                cwd={liveCwd}
                summary={gitSummary}
                repos={repoChanges}
                width={diffResize.width}
                collapsed={!shownPanelState.visible}
                maximized
                onCollapse={panelActions.hide}
                onToggleMaximize={panelActions.toggleExpanded}
                comments={sessionReviewComments}
                onAddComment={addReviewComment}
                onRemoveComment={removeReviewComment}
                touchedPaths={touchedPaths}
                turnTouchedPaths={turnTouchedPaths}
                activeTab="changes"
                selectedRoot={scmRoot}
                onSelectRoot={setScmRoot}
                onChanged={refreshChanges}
                sessionId={sessionId}
              />
            )
            : (
              <SidePanel
                state={shownPanelState}
                actions={panelActions}
                shells={panel.shells}
                panes={panel.panes}
                cwd={liveCwd}
                summary={gitSummary}
                repos={repoChanges}
                width={shownPanelWidth}
                comments={sessionReviewComments}
                onAddComment={addReviewComment}
                onRemoveComment={removeReviewComment}
                touchedPaths={touchedPaths}
                turnTouchedPaths={turnTouchedPaths}
                browserSuggestions={browserSuggestions}
                onMention={mentionPath}
                onInsertPrompt={insertPanelPrompt}
                selectedRoot={scmRoot}
                onSelectRoot={setScmRoot}
                onChanged={refreshChanges}
                sessionId={sessionId}
                lead={leadState}
              />
            )}
          </Suspense>
          </SessionPrsContext.Provider>
        </>
      )}
      </div>
      </div>
      {/* 窗口底部常驻状态条（照 Orca 的 StatusBar）：当前对话所用账号的额度。手机远程页、
          会话管理页、新建会话页不放——没有「当前对话」；设置页打开时仅隐藏不卸载，保留已加载用量与轮询状态。 */}
      {!remoteUi() && !adminOpen && !newSessionOpen && history && provider && (
        <div className="chat-statusbar-wrap" hidden={settingsOpen}>
          <ChatStatusBar
            provider={provider}
            profile={history.profile ?? null}
            agentName={agentDisplayName ?? provider}
            supportsAccount={currentAgentDescriptor?.supports_account === true}
          />
        </div>
      )}
      {annotating && (
        <ImageAnnotator
          path={annotating.path}
          onDone={(result) => void finishAnnotation(result)}
          onClose={() => setAnnotating(null)}
        />
      )}
      {renaming && history && (
        <RenameModal
          initial={history.title || ""}
          onSubmit={renameSession}
          onClose={() => setRenaming(false)}
          t={t}
        />
      )}
      {switcherOpen && (
        <QuickSwitcher
          activeId={sessionId}
          commands={paletteCommands}
          onPick={selectSession}
          onCommand={runPaletteCommand}
          onClose={() => setSwitcherOpen(false)}
        />
      )}
      {shortcutsOpen && <ShortcutSheet onClose={() => setShortcutsOpen(false)} />}
      {modelMarketOpen && (
        <ModelPicker
          items={modelPickerItems}
          current={history?.model ?? undefined}
          currentProvider={provider ?? undefined}
          onSelect={onModelPick}
          onClose={() => setModelMarketOpen(false)}
        />
      )}
    </ChatSessionContext.Provider>
    </div>
  );
}
