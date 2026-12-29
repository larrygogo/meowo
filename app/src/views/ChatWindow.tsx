import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState, type Dispatch, type SetStateAction, useLayoutEffect } from "react";
import { FEEDBACK_MS } from "../hooks/useFlash";
import { invoke } from "@tauri-apps/api/core";
// 文件拖入走 Tauri 的 drag-drop 事件(webview 原生 drop 被拦截,DOM 拿不到 File;
// Tauri 事件反而直接给**源路径**,附件协议正好只要路径)。
import { folderName, pathKey } from "../paths";
import { COMPACTING_ACTIVITY } from "../activity";
import { agentChatUi, attachBackgroundSession, getLiveSessionsPage, itemLinkSession, promptQueueRetry, sendAcpPrompt, stopAcpSession, CHAT_SESSION_MARKER, isExternallyHeld, managedTerminalBinding, managedTerminalPendingLaunch, managedTerminalScreen, managedTerminalSnapshot, openNewSessionWindow, refreshSessionModel, refreshSessionTodos, sessionLaunchSelections, historyTone, historyTurnTone, writeManagedTerminal, type BrowserPaneInfo, type ChatHistory, type ChatItem, type ChatUi, type ItemDto, type ItemLedgerEntryDto, type LiveSession, type PendingApproval } from "../api";
import { useTauriEvent } from "../hooks/useTauriEvent";
import { useT } from "../i18n";
import { runningSendMode } from "./chat/sendCopy";
import { logShownError, useOutgoingDiag } from "./chat/chatDiag";
import { requestSidebarAgentFilter } from "./chat/sidebarAgentFilter";
import { rememberViewPref } from "./chat/viewPref";
import { formatBackendError } from "../i18n/errors";
import { useShowWhenReady } from "../useShowWhenReady";
import { journalCalls } from "./chatsession/journalFacts";
import { useJournal } from "./chatsession/useJournal";
import { isApprovalEndedNotice } from "./chat/requestCard";
import { useModelControls } from "./chat/useModelControls";
import { ChatStatusBar } from "./chat/ChatStatusBar";
import "./chat/macFloatingPanes.css";
import { splitUserText } from "./chat/Message";
import { parseUserText } from "./chat/localCommand";
import { outgoingStore } from "./chat/outgoingPrompts";
import { DockWork } from "./chat/DockWork";
import { QueuedPrompts, queueAttachments } from "./chat/QueuedPrompts";
import { countsAsUnseen, unseenKind, useStickToBottom } from "./chat/useStickToBottom";
import { useDismissKeyboardOnDrag } from "./chat/useDismissKeyboardOnDrag";
import { useNewRowsMarker } from "./chat/newRows";
import { useOverlayMetrics } from "./chat/useOverlayMetrics";
import { setSingleLinePaste, terminalInput } from "./chat/terminalSubmit";
import { useNativeDraft } from "./chat/nativeDraft";
import { useSessionRef, useSessionScope, useSessionState } from "./chat/sessionScope";
import { useSessionTimeline } from "../features/timeline/useSessionTimeline";
import { useTimelineItems } from "../features/timeline/useTimelineItems";
import { useTimelineSync } from "../features/timeline/useTimelineSync";
import { initialSessionId, REMOTE_LAST_SESSION_KEY } from "../features/timeline/restoredSession";
import { agentDynamicModeChoices, type DynamicModeChoice } from "../api";
import { useTypingRedirect } from "./chat/typingRedirect";
import { pullRequestUrlsOfSteps, sessionPullRequestUrls } from "./chat/sessionPrs";
import { liveToolActivity, runningActivityView, useCliStatusStore } from "./chat/RunningBar";
import { currentPresetId, modelDisplayLabel } from "./chat/modelLabels";
import { requestRestarts, useSessionSettings, type TerminalAction } from "./chat/useSessionSettings";
import { launchChoiceName, launchChoiceSub, screenShowsAny } from "./chat/modeChoices";
import { peekSessionMeta } from "./chat/historyCache";
import { ChatTitleMenu, ChatTitlePlaceholder } from "./chat/TitleMenus";
import { WorkspaceEditorHost } from "./chat/WorkspaceEditor";
import { displayKeys, type PaletteCommand } from "./chat/WindowModals";
import { ChatWindowDialogs } from "../features/dialogs/ChatWindowDialogs";
import { buildPaletteCommands } from "./chat/paletteCommands";
import { runPaletteCommand } from "../features/commands/runPaletteCommand";
import { useSessionSwitchShortcuts, useWindowShortcuts } from "../features/commands/useWindowShortcuts";
import { useSessionTitleActions } from "../features/sessionActions/useSessionTitleActions";
import { useFolderOpeners } from "./chat/TitleBarTools";
import { isBackgroundShell, isSubagentDelegation } from "./chat/shared";
import type { TranscriptAgent } from "./chat/Transcript";
import { turnActivityOf } from "./chat/toolState";
import { sessionCapabilities } from "./session/capabilities";
import type { JournalItem } from "../generated/contracts/JournalItem";
import { useSidePanelHost } from "../features/sidePanel/useSidePanelHost";
import { useTerminalIo } from "../features/terminalIo/useTerminalIo";
import { useSendPipeline } from "../features/send/useSendPipeline";
import { sendButtonsComposeItem } from "../features/send/composeBarItems";
import { useRemoteKeysToggle } from "../features/send/SendErrorBar";
import { useApprovalEscConfirm, useCardLifecycle } from "../features/requestCards/useCardLifecycle";
import { useRequestCards } from "../features/requestCards/useRequestCards";
import { RequestCards } from "../features/requestCards/RequestCards";
import { useCardChannel, useQuestionDrafts, useRequestCardState } from "../features/requestCards/useRequestCardState";
import { useFirstPrompt } from "../features/send/useFirstPrompt";
import { useOutgoingQueue } from "../features/send/useOutgoingQueue";
import { useComposerDraft, useComposerHeight } from "../features/composer/useComposerDraft";
import { terminalDropText, useAttachmentDrop, useComposerAttachments } from "../features/composer/useComposerAttachments";
import { chatPageDraftOf } from "../features/composer/chatPageDraft";
import { ComposerFrame } from "../features/composer/ComposerFrame";
import { useComposerCompletion } from "../features/composer/useComposerCompletion";
import { useSideQuestions } from "../features/sideQuestion/useSideQuestions";
import { SideAnswers } from "../features/sideQuestion/SideAnswers";
import { useSessionGates } from "../features/sessionGate/useSessionGates";
import { DirGoneGate, SupersededGate } from "../features/sessionGate/ComposeGate";
import { contextMeterComposeItem, modelSelectComposeItem, modeSwitcherComposeItem } from "../features/modelMode/composeBarItems";
import { useModelMenuOrchestration, useModelMenuRefs, useModelModeData, useModelModeMenus, useModelProbe } from "../features/modelMode/useModelMenuOrchestration";
import { SidePanelHost } from "../features/sidePanel/SidePanelHost";
import { changedFileCount } from "./chat/gitDiff";
import { useGuardedWindowClose } from "./chat/windowClose";
import { ChatSessionContext } from "./chat/remoteImageGate";
import { WelcomePanel, type WelcomeInfo } from "./chat/WelcomePanel";
import { parseCliRetry, parseCliStatus } from "./chat/cliStatus";
const SettingsPage = lazy(() => import("./About").then((m) => ({ default: m.SettingsPage })));
import { isMac, isWindows } from "../platform";
import { remoteUi, SELECT_SESSION_EVENT } from "../remoteMode";
import { legacyTerminalChatPage } from "./legacyTerminalPage";
import { cliTerminalOnly } from "./cliSurface";
import { openAgentUsage } from "../settingsNav";
import { useComposerSuggestion } from "./chat/useComposerSuggestion";
import { SessionAdmin } from "./chat/SessionAdmin";
import { NewSessionPage } from "./chat/NewSessionPage";
import { ChatTitleBar } from "./chat/ChatTitleBar";
import { useGitTitleItems } from "../features/changes/titleBarItems";
import { useOpenWithTitleItems } from "../features/openWith/titleBarItems";
import { useSessionActionTitleItems } from "../features/sessionActions/titleBarItems";
import { usePanelTitleItems } from "../features/sidePanel/titleBarItems";
import { useTerminalViewTitleItems } from "../features/terminalView/titleBarItems";
import { useSessionView } from "../features/terminalView/useSessionView";
import { useMainPages } from "./chat/useMainPages";
import { ConversationView } from "../features/conversation/ConversationView";
import { MainSessionDock, SubagentFocusProvider } from "./chat/SubagentFocus";
import { DelegationEditors } from "../features/delegation/DelegationEditors";
import { useSessionTasks } from "../features/delegation/useSessionTasks";
import { ChatSidebarToggle, ChatWindowShell } from "../features/chatShell/ChatWindowShell";
import { resolveChatPanes, useChatShellLayout, useRemoteSessionHistory } from "../features/chatShell/useChatShell";
import { addMenuComposeItem } from "../features/composer/composeBarItems";
import { addCommandEntry, addFilesEntry, addMentionEntry } from "../features/composer/addMenuEntries";
import { focusAfterRemoval } from "./chat/focusAfterRemoval";
import type { SendErrorExit } from "./chat/SendErrorExits";
import { appendTerminalText, modeFromScreen, terminalAttention as detectTerminalAttention, visibleTerminalText, type AttentionGrammar } from "../terminalAttention";
import { Dropdown } from "./menu";
// 恢复时的权限改选需要 agent 的启动选项声明表（与新建会话面板同源）。
import { listAgents, type AgentDescriptor } from "../api";
// 「切换引擎」分组的目标 agent 图标（前端资产表，未知 id 走中性兜底）。
import { agentAssets, tintStyle } from "../providers";
import { useItems } from "../features/items/useItems";
import { OpenItemContext } from "../features/items/ItemEventLine";
import { ImageReplyContext } from "./chat/imageReply";
import { buildChildSessionPrompt, buildStartItemPrompt, itemContextBlock, itemHasRichProgress } from "../features/items/itemPrompt";
import { icChevronLeft } from "../icons/glyphs.chat";
import { icClose } from "../icons/glyphs";
import { Icon } from "../icons/Icon";


// 稳定的空数组：`?? []` 每次渲染都是新引用，作为 props/依赖会让下游 memo/effect 空转
// （chatUi 未就绪时每轮历史轮询都渲染一次，ManagedTerminal 的标记 key 就白算一次）。
const EMPTY_MARKERS: string[] = [];


const chatItemId = (item: ChatItem) => item.id;
// 时间线条目的时间戳是 ISO 字符串；乐观回显没有，不按时间戳认（见 newRows.tsx）。
const chatItemStamp = (item: ChatItem) => {
  const at = Date.parse(item.timestamp ?? "");
  return Number.isNaN(at) ? null : at;
};

export function ChatWindow() {
  const t = useT();
  // 窗口以 visible:false 创建（window.rs），首帧渲染后再显示，消除打开瞬间的白框闪烁。
  useShowWhenReady();
  // 会话级状态的归零登记处（见 chat/sessionScope）：用 useSession* 声明的状态（含各功能模块里登记的），
  // 换会话时由 resetTo 里的一次 sessionScope.reset() 一并归零。
  const sessionScope = useSessionScope();
  const [sessionId, setSessionId] = useState(initialSessionId);
  const [history, setHistory] = useSessionState<ChatHistory | null>(sessionScope, null);
  // 插件声明的对话页能力（斜杠命令、撤回、分叉等），按 provider 取；会话能力（下面 caps）也读它。
  const [chatUi, setChatUi] = useSessionState<ChatUi | null>(sessionScope, null);
  // 对话会话的日志（chatsession/useJournal）：只读日志的新时间线画它；等待中的审批/提问卡也按它出不出。
  // 终端会话为 null。页面级功能（导航、停靠栏、外壳的 PR 链接与改过的文件）同样直接读它，不再换算成 ChatItem。
  const journal = useJournal({
    sessionId,
    live: !!history?.journal && history.sessionId === sessionId,
    cursorHint: history?.journal ? history.offset : 0,
    onLoaded: (hasMore) => { setHasEarlier(hasMore); setLoading(false); },
  });
  // 对话会话（在对话里开的，进程停了也是）：没有终端画面可切，结束后不出恢复门卡，发消息时自动重新打开。
  // 会话能做什么（session/capabilities）：下面按能力决定行为，不按会话种类分支。
  const caps = sessionCapabilities(history, chatUi);
  // 路由点：对话会话（宿主驱动）的主区域由 chatsession/ChatSessionPage 渲染，下面这套终端会话的主区域不出场。
  const chatPage = !caps.terminal;
  const chatPageRef = useRef(chatPage);
  chatPageRef.current = chatPage;
  // 外壳的审批通道只给终端会话：对话会话的审批由 ChatSessionPage 的 RequestDock 作答，外壳这边看到
  // 「卡片之外了结」会误报「该审批已在别处处理或已过期」（regreal5 claude-live 实测），它的提示不上屏。
  const shellChannelError = useCallback<Dispatch<SetStateAction<string>>>((value) => {
    if (chatPageRef.current) return;
    // CLI 画面里在终端答掉审批是正常路径，不是「卡片去哪了」：不留「已在别处处理」的提示，免得点「在对话中继续」
    // 后带进对话页（2026-12-04 真机：终端里批准写文件、转对话后输入框下挂着这一句）。
    if (cliViewRef.current && typeof value === "string" && isApprovalEndedNotice(value, tRef.current)) return;
    setSendError(value);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- setSendError 是稳定的 state setter
  }, []);
  // 用 CLI 打开的会话（终端会话）在桌面上只有终端画面：不再把对话记录和屏幕识别画成对话页，也没有
  // 「对话 / 终端」切换（2026-12-04 用户决定取消「终端会话套对话页」，做法取自 Orca：CLI 打开的就是 xterm，
  // 想用对话就点「在对话中继续」）。history 取到之前还不知道是哪种会话，先不定；临时 id（负数）只会是 CLI
  // 会话，对话会话一建出来就是正数 id。手机上没有 xterm，CLI 会话是终端画面 + 按键（RemoteCliView）。
  // 没托管终端、又恢复不了的几种 CLI 会话（目录已删、外部在跑、后台、已接替、已停用）照旧走只读回看，见 cliTerminalOnly。
  // 记下这个窗口见过哪个会话由 Meowo 托管终端（只增不减，换会话自然不命中）。
  const managedSeenRef = useRef<number | null>(null);
  if (history?.ptyManaged && sessionId > 0) managedSeenRef.current = sessionId;
  const cliView = !legacyTerminalChatPage() && caps.terminal && sessionId !== 0
    && cliTerminalOnly(history, sessionId, managedSeenRef.current === sessionId);
  const cliViewRef = useRef(cliView);
  cliViewRef.current = cliView;
  // 已停用的「Meowo 托管」会话（托管路线已删，旧库里的只读保留）：门卡换成停用说明，
  // 有原生会话 id 时给「用官方 CLI 打开」（走原生恢复路径）。
  const retiredManaged = history?.retiredManaged ?? null;
  // 目录已删除（worktree 被清理、目录被手动删了）且进程不在：只读回看历史。输入区换成说明与「新开会话」，
  // 不给「恢复会话」——agent 按目录找会话记录，换个目录续不上，原目录又没了，恢复注定失败。
  const dirGone = !!history?.cwdMissing && !history.connected && !history.background;
  // 「新开会话」的去处：推得出原项目就预填它；推不出不预填（不拿已经没了的目录去预填）。
  const dirGoneOrigin = dirGone ? history?.originRoot ?? null : null;
  // 时间线（消息列表与归属、加载/失败/同步中断、加载更早、读取位置）：features/timeline/useSessionTimeline。
  // 列表的归属守卫与加载占位两个 effect 就在这里注册（同原来的位置）；会话级的几项登记在 sessionScope。
  const timeline = useSessionTimeline({ sessionId, scope: sessionScope });
  const {
    items, itemsRef, setItemsFor, enter: enterTimeline, queueAcks, loading, setLoading, loadingShown, failed, syncLost, loadReason,
    hasEarlier, setHasEarlier, loadingEarlier, earlierError, offsetRef, tailGrowthRef,
  } = timeline;
  // 视图切换、远程/无终端守卫与终端常驻状态统一归 features/terminalView。
  const {
    view, setView, viewRef, chatShown,
    terminalEverShownRef, setTerminalMonitorNeeded, terminalMounted,
  } = useSessionView({ sessionId, scope: sessionScope, hasTerminal: caps.terminal, cliView });
  const [sending, setSending] = useSessionState(sessionScope, false);
  const [sendError, setSendErrorText] = useSessionState(sessionScope, "");
  // 草稿保存失败走独立轻提示，避免覆盖当前会话的发送错误。
  const [draftSaveNotice, setDraftSaveNotice] = useState<string | null>(null);
  useEffect(() => {
    const warn = (event: Event) => {
      const title = (event as CustomEvent<{ draftTitle?: string }>).detail?.draftTitle;
      setDraftSaveNotice(title ? `${title} · ${t.chat.saveDraftFailed}` : t.chat.saveDraftFailed);
    };
    window.addEventListener("draft-save-error", warn);
    return () => window.removeEventListener("draft-save-error", warn);
  }, [t]);
  useEffect(() => {
    if (!draftSaveNotice) return;
    const timer = window.setTimeout(() => setDraftSaveNotice(null), 6000);
    return () => window.clearTimeout(timer);
  }, [draftSaveNotice]);
  // 错误条上的出路（重试 / 看终端画面，见 chat/SendErrorExits）。和错误文案一起写、一起清：
  // 任何一次 setSendError（换成别的错误、打字清空、发送前复位）都把上一条的出路作废，
  // 「重试」不会挂到不相干的下一条错误上。
  const [sendErrorExit, setSendErrorExit] = useSessionState<SendErrorExit | null>(sessionScope, null);
  const shownErrorRef = useRef({ sessionId, t });
  shownErrorRef.current = { sessionId, t };
  const setSendError = useCallback((value: SetStateAction<string>, exit: SendErrorExit | null = null) => {
    setSendErrorText(value);
    setSendErrorExit(exit);
    // 上屏的每一句都留一行运行日志（见 chatDiag 的 logShownError）。
    if (typeof value === "string") logShownError(shownErrorRef.current.sessionId, value, shownErrorRef.current.t);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 会话级状态（sessionScope 的 useSessionState / useSessionRef）的 setter 与 ref 引用稳定，依赖同原来
  }, []);
  // 桌面端预取终端 chunk（本地文件，几毫秒）：终端页是一等页签，不让首次切换看到空白。
  // 远程不预取：那边切不到终端页，需要时（屏幕识别）Suspense 按需拉。
  useEffect(() => {
    if (remoteUi()) return;
    void import("./ManagedTerminal");
    // 改动面板同理:本地文件几毫秒,预取掉首次点开「查看改动」的白屏。
    void import("./chat/GitDiffView");
    void import("./chat/SidePanel");
  }, []);
  // 远程：软拦横幅里就地展开的终端画面与按键的开合，归 features/send/SendErrorBar；仍在这个位置调用，
  // 生命期同 ChatWindow、不随会话归零（同改前的 useState）。
  const remoteKeys = useRemoteKeysToggle();
  // 侧问（对照 Kimi「侧边聊天」）的问答卡：features/sideQuestion。只存本页内存，换会话即清。
  const sideQuestions = useSideQuestions(sessionScope);
  // 「复制恢复命令」的回执：菜单点完即收，没有它用户不知道复制成没成；2.5s 自动消失。
  // 会话还在跑时回执换成「先结束」的提醒，多读一会儿，留 5s。
  const [copyNotice, setCopyNotice] = useSessionState<{ text: string; long?: boolean } | null>(sessionScope, null);
  useEffect(() => {
    if (!copyNotice) return;
    const timer = window.setTimeout(() => setCopyNotice(null), copyNotice.long ? 5000 : FEEDBACK_MS);
    return () => window.clearTimeout(timer);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 会话级状态（sessionScope 的 useSessionState / useSessionRef）的 setter 与 ref 引用稳定，依赖同原来
  }, [copyNotice]);
  // 发出的消息与排队（回显、插话回执、宿主持久队列、投递在途、停止时扣下的、排队栈视图）：features/send/useOutgoingQueue。
  const queue = useOutgoingQueue(sessionId);
  const { outgoing, refreshPromptQueue, queueBusy, queueHeldByStop, pendingEchoes, queuedPending, persistedQueueShown, queuedShown, echoPhases } = queue;
  const promptInputRef = useRef<HTMLTextAreaElement>(null);
  // 模型 / 模式菜单编排的会话级 ref 与状态（识别窗口、静默探测、替用户选中）：features/modelMode/useModelMenuOrchestration。
  // 没有 effect；卡片作答读写其中九项，经参数注入。
  const menuRefs = useModelMenuRefs(sessionScope);
  const {
    modelPickerOpenPendingRef, terminalMenuOpenRef, terminalMenuSeenRef, terminalMenuOpen, setTerminalMenuOpen,
    silentProbeRef, modelProbeConfirmedRef, learnModelLabelsRef, modelPicking, autoPickModelRef, finishSilentProbeRef,
  } = menuRefs;
  const activeSessionRef = useRef(sessionId);
  // 卡片作答的状态与识别入口（当前卡、收起条、revealTerminalAttention）：features/requestCards/useRequestCardState。
  const cards = useRequestCardState({
    scope: sessionScope, activeSessionRef, terminalEverShownRef,
    modelPickerOpenPendingRef, terminalMenuOpenRef, terminalMenuSeenRef, setTerminalMenuOpen,
    silentProbeRef, modelProbeConfirmedRef, learnModelLabelsRef, autoPickModelRef, finishSilentProbeRef,
  });
  const {
    terminalAttention, setTerminalAttention, dismissedAttention, setDismissedAttention, dismissedQuestion, setDismissedQuestion,
    questionCustomText, setQuestionCustomText, terminalAttentionRef, revealTerminalAttention,
  } = cards;
  // 输入框草稿（正文、附件、按会话的草稿表与落盘、各种插入、↑ 召回）：features/composer/useComposerDraft。
  // 草稿的挂载恢复与落盘两个 effect 就在这里注册（同原来的位置）。
  const composer = useComposerDraft({ sessionId, items, mention: chatUi?.attachment_mention ?? false, t, promptInputRef });
  const { prompt, setPrompt, promptRef, attachments, setAttachments, attachmentsRef } = composer;
  // 会话 A→B→A 也必须作废 A 的旧操作；只比 id 会让旧发送清掉返回 A 后的新草稿。
  const sessionEpochRef = useRef(0);
  const operationEpoch = sessionEpochRef.current;
  const partialImageDraftsRef = useRef(new Set<number>());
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
  // broker 审批/题面的接收通道、输入框的卡片锁、broker 结算：features/requestCards/useCardChannel（通道的 effect 在这里注册，同原来的位置）。
  const channel = useCardChannel({
    scope: sessionScope, sessionId, t, history, chatPage, activeSessionRef, viewRef, setView, shellChannelError, terminalMenuOpenRef, cards,
  });
  const {
    approval, approvalCountdown, approvalTimedOut, structuredQuestion, setStructuredQuestion,
    approvalAwaitingIds, setApprovalAwaitingIds, brokerOwnsReview,
    cardLock, interactionBlockedRef, blockedMessage, broker, resolvingApproval,
  } = channel;
  const isCurrentOperation = () => mountedRef.current && activeSessionRef.current === sessionId
    && sessionEpochRef.current === operationEpoch;
  /// 最近一次认领(临时 id → 真 id)。在途的粘贴落盘回来时,本会话若已被认领,结果仍归它。
  const claimedRef = useRef<{ from: number; to: number } | null>(null);
  // 附件（选择、粘贴、标注、上限提示、残图拦截）：features/composer/useComposerAttachments。拖放在下方 useAttachmentDrop。
  const composerFiles = useComposerAttachments({
    sessionId, t, setAttachments, attachmentsRef, promptRef, setPrompt, promptInputRef,
    isCurrentOperation, claimedRef, mountedRef, activeSessionRef, partialImageDraftsRef, scope: sessionScope,
  });
  const {
    attachmentNotice, setAttachmentNotice, imageDraftBlocked, setImageDraftBlocked,
    pasteAttachments, chooseAttachments, removeAttachment, replyWithImage,
  } = composerFiles;
  // 题面卡排队的点选答案与作答卡的逐题草稿（新一轮提问清草稿的 effect 在这里注册）：features/requestCards/useQuestionDrafts。
  const drafts = useQuestionDrafts(structuredQuestion);
  const { queuedAnswers, questionAnswers } = drafts;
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
  // shellOnly：只剩后台命令（sessionWideTone = background）——同一条后台提示，但不转圈，词也换成「后台命令」。
  const shellOnly = sessionWideTone === "background" && tone === "waiting";
  const backgroundOnly = (sessionWideTone === "running" && tone === "waiting") || shellOnly;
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
  // 「每个会话判一次」的一次性闸门，换会话必须重开（登记在 sessionScope）：不重置的话落页判断只对本窗口
  // 加载的第一个会话生效过。（后台旁路的 attach 已无门闩——background 翻真即接,
  // 幂等由后端保证,无需在这里重置。）
  const autoTerminalRef = useSessionRef(sessionScope, false);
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
  // 侧栏当前显示顺序的镜像（ChatSidebar 写入）：归档当前会话后跳「用户看到的下一条」,
  // 与侧栏入口的归档同一取序（useSessionActions 的 pickNextAfterArchive）。侧栏收起时
  // 镜像为空,退回后端现查（toggleArchived 的 fallbackNext）。Alt+↑/↓ 也按它走。
  const sidebarOrderRef = useRef<number[]>([]);
  // 同一份镜像里「待处理或出错」的会话（侧栏按 sessionTone 判定写入），Alt+Shift+↓ 跳转用。
  const sidebarAttentionRef = useRef<Set<number>>(new Set());
  // 页面骨架的侧栏布局、实测宽度与手机列表模式归 features/chatShell。
  const resetToRef = useRef<(id: number, claim?: boolean) => void>(() => {});
  const chatShell = useChatShellLayout({ sessionId, resetToRef });
  const {
    sidebarCollapsed, narrow, sidebarVisible, setOverlaySidebar, chatBodyRef,
    toggleSidebar, compactChrome, remoteListMode, remoteBackMode, showRemoteSessions,
  } = chatShell;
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
  // 对话页按会话保留阅读位置。ChatSessionPage 按 sessionId 重建，子会话往返不能依赖
  // DOM 自己保存 scrollTop，因此由窗口级 ref 记录并传入每个页面实例。
  const chatSessionScrollPositionsRef = useRef(new Map<number, number>());
  // 窗口级快捷键与它们开合的弹层（区内搜索、命令面板、快捷键速查表）：features/commands/useWindowShortcuts。
  // 两个监听必须排在下方 useTypingRedirect 之前注册（? 先被速查表拦下，不当正文）。
  const {
    searchOpen, setSearchOpen, switcherOpen, setSwitcherOpen, shortcutsOpen, setShortcutsOpen, terminalFindRef,
  } = useWindowShortcuts({
    settingsOpenRef, openSettingsRef, closeSettingsRef, settingsTeamDirtyRef, settingsTeamHoldRef,
    viewRef, toggleSidebarRef, setView,
  });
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
  // 焦点不在输入控件上时直接打字，字进输入框（终端会话的对话页、对话会话共用 promptInputRef）。
  // 终端视图、设置页让位；手机页没有物理键盘，聚焦还会弹出软键盘，不接。
  const chatMainRef = useRef<HTMLDivElement>(null);
  useTypingRedirect(chatMainRef, promptInputRef, () =>
    !remoteUi() && !settingsOpenRef.current && !cliViewRef.current && (chatPageRef.current || viewRef.current === "chat"));
  // 模型菜单、模型市场、模式菜单的开合与 popup（useMenuPopup 的 layout effect 在这里注册），两颗底栏按钮的 ref：features/modelMode。
  const menus = useModelModeMenus(sessionScope);
  const { modelPickerOpen, setModelPickerOpen, modelMarketOpen, setModelMarketOpen, setMenuWatchUntil, setModeMenu, modelButtonRef, permissionButtonRef } = menus;
  // 会话里 agent 最近用 gh 建过、动过的 PR：标题栏先看它，不看目录分支（见 chat/sessionPrs）。
  // 对话会话读日志条目（每条调用带着回执，见 chatsession/journalFacts），终端会话读 ChatItem。
  const journalList = chatPage ? journal.list : null;
  const journalSteps = useMemo(() => (journalList ? journalCalls(journalList) : null), [journalList]);
  const sessionPrUrls = useMemo(
    () => (journalSteps ? pullRequestUrlsOfSteps(journalSteps) : sessionPullRequestUrls(items)),
    [journalSteps, items],
  );
  const sessionPrUrl = sessionPrUrls[sessionPrUrls.length - 1] ?? null;
  // 对话页能力由安装实况组装（基础命令 ∪ 用户/项目命令 ∪ 当前会话 runtime skill 清单），
  // 按 provider+cwd 查询——换会话、换项目都重取，装了新命令下次打开就见。
  // 未知 provider / 查询未回时为空：不补全、不给菜单，宁缺毋滥。
  // 回合在跑时发出的话去哪（插入当前回合 / CLI 排队 / 发不了），按插件声明（chat/sendCopy）。
  const sendMode = runningSendMode(chatUi);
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
  // 往终端写东西之前收拾它的输入框（有草稿就收起或搬进对话页，见 chat/nativeDraft）。
  const nativeDraft = useNativeDraft({
    scope: sessionScope, sessionId, spec: chatUi?.composer, newline: chatUi?.newline_input, setPrompt,
    isCurrent: () => isCurrentOperation(),
    running: () => toneRef.current === "running",
    storeDraft: composer.mergeStoredPrompt,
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
  const [capabilityOffset, setCapabilityOffset] = useSessionState(sessionScope, 0);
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
  // 会话已结束（库里 ended 且进程不在了）：右侧面板不再补开它旧的终端和浏览器。
  const sessionEnded = history?.status === "ended" && !history?.connected;
  // 会话可访问的目录（审批卡的范围标签用）。memo 稳住引用，审批卡不必每帧重算。
  const diffDirs = useMemo(() => (cwd ? [cwd] : []), [cwd]);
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
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 会话级状态（sessionScope 的 useSessionState / useSessionRef）的 setter 与 ref 引用稳定，依赖同原来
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
  // `@` 文件补全与 `/` 斜杠补全（状态与取数、置灰原因、归菜单的按键、combobox 属性）：features/composer/useComposerCompletion。
  // 两个补全 hook 的 effect 在这里按原来的先后注册；菜单渲染是 SlashMenu / AtMenu。
  const completion = useComposerCompletion({ cwd, prompt, setPrompt, promptInputRef, scope: sessionScope, chatUi, t, tone });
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
  // 模型清单（useModelPresets）与静默探测的忙态、兜底计时器、读不到的标记：features/modelMode/useModelProbe。
  // 清单的 effect 与「换会话取消探测计时器」「复位读不到」「菜单关了收起切换目标」在这里按原来的先后注册。
  const probe = useModelProbe({
    scope: sessionScope, sessionId, provider, chatUi, historyProvider: history?.provider, modelPickerOpen, learnModelLabelsRef,
  });
  const { modelPresets, modelCatalog, modelMenuCommand, modelProbing } = probe;
  // 待注入的第一句话与交接记账（新建会话页的第一句话、复制到其他引擎的交接提示）：features/send/useFirstPrompt。
  // 没有 effect；注入的两个 effect 在发送管线里原来的位置注册。
  const firstPrompt = useFirstPrompt(t);
  const { firstEchoRef, unclaimedTempsRef, handoffRef, abandonFirstPrompt } = firstPrompt;
  // 当前会话 provider 的 descriptor：切换入口的可见性由后端下发的能力位决定
  //（supports_chat_export），前端不判 id——守卫测试盯着。
  const currentAgentDescriptor = provider
    ? agentsForOptions?.find((agent) => agent.id === provider) ?? null
    : null;
  // 回合头署名。useMemo 保引用稳定:Transcript 是 memo 组件,每次渲染换新对象会让它白 memo。
  const agentDisplayName = currentAgentDescriptor?.display_name ?? provider ?? null;
  const transcriptAgent = useMemo<TranscriptAgent | null>(
    () => (provider && agentDisplayName ? {
      provider,
      name: agentDisplayName,
      model: modelDisplayLabel(history?.model,
        modelCatalog.find((entry) => entry.id === history?.model)?.label
          ?? modelPresets.find((preset) => preset.id === history?.model)?.label) || null,
    } : null),
    [provider, agentDisplayName, history?.model, modelCatalog, modelPresets],
  );
  const welcomeCommands = (chatUi?.slash_commands ?? []).map((command) => command.name);
  // 往输入框里插东西的入口（「+」菜单、面板「添加到对话」「交给 agent」、引用、建议回复、检查卡、起手句）见 useComposerDraft。
  const { insertIntoPrompt, mentionPath, quoteIntoPrompt, acceptSuggestion, fillPromptText, insertPanelPrompt, pickStarter } = composer;
  // 渲染序列（乐观回显、接续会话的前序段与分隔条）：features/timeline/useTimelineItems，前序段的拉取 effect 在这里注册。
  const { timelineItems, showHandoffNote } = useTimelineItems({
    scope: sessionScope, sessionId, history, items, pendingEchoes, agentsForOptions, provider,
  });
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
  // 时间线里有没有人能认出来的一条消息（handoff 分隔条这类 meta 行不算）。
  const timelineHasContent = useMemo(() => timelineItems.some(countsAsUnseen), [timelineItems]);
  // 切模型 / 模式前从 TUI 搬进对话页的草稿（没重启时撤回用）。
  const rescuedRef = useRef<string | null>(null);
  // 终端项（Kimi /plan、Claude /model、循环快捷键）运行中排队与回合结束执行：动作函数在下面
  // useModelControls 才有，经 ref 接上。
  const terminalRunnerRef = useRef<(action: TerminalAction) => Promise<void>>(async () => {});
  const deferTerminalRef = useRef<(action: TerminalAction, label: string) => void>(() => {});
  // 切模型 / 模式（清单预先列好、选中按机制生效、在跑时排到这一轮之后，见 useSessionSettings）。
  const sessionSettings = useSessionSettings({
    // 对话会话的设置由 ChatSessionPage 自己的实例管；它在场时这个实例不读不写（chatHost 的语义正是不回写）。
    chatHost: chatPage,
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
    restarts: (request) => requestRestarts(request, {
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
    firstTurnPending: sessionId < 0 && timelineHasContent,
    // 兜底选模型走 CLI 菜单（下方 useModelMenuOrchestration 的 pickViaTerminalMenu，用这一次渲染的那份）。
    fallbackModel: (id) => modelMenu.pickViaTerminalMenu(id),
    // 够不着 TUI 服务时（外部终端、服务没起来），OpenCode agent 退回 Tab 循环到位。
    fallbackMode: (dimension, value) => {
      const control = modeControls.find((candidate) => candidate.dimension === dimension);
      if (!control?.cycle_input) return false;
      void cycleToMode(dimension, value, control.cycle_input, control.screen_markers ?? []);
      return true;
    },
    modelLabel: (id) => modelDisplayLabel(id,
      modelCatalog.find((entry) => entry.id === id)?.label
        ?? modelPresets.find((preset) => preset.id === id)?.label),
  });
  deferTerminalRef.current = (action, label) => sessionSettings.request({
    label,
    terminal: [action],
    ...(action.kind === "mode" ? { modes: { [action.dimension]: action.value } } : {}),
  });
  // 识别窗口到点自灭、模式维度与权限维度、可切换的引擎、清不可达档、记住进计划之前那档：features/modelMode/useModelModeData。
  // 三个 effect 在这里按原来的先后注册。
  const modeData = useModelModeData({
    sessionId, chatPage, history, chatUi, provider, agentsForOptions, currentAgentDescriptor, permissionOption,
    menuWatchUntil: menus.menuWatchUntil, setUnreachableModes: menus.setUnreachableModes, beforePlanRef: menus.beforePlanRef,
  });
  const { switchTargets, menuWatching, modeControls, permissionDimension } = modeData;
  const scrollRef = useRef<HTMLDivElement>(null);
  // 跟着最新消息（吸底、让路、视图往返恢复、回到最新与未读数）：规则见 chat/useStickToBottom。
  // 时间线视图：吸底、未读数、新消息分隔线共用。未读按回复数（chat/unseen.ts），handoff 分隔条这类 meta 行不算。
  const rowsView = useMemo(() => ({ items: timelineItems, idOf: chatItemId, kind: unseenKind, stampOf: chatItemStamp }), [timelineItems]);
  const {
    followRef, touchingRef, atBottom, setAtBottom,
    onScroll, jumpToLatest, revealAt, unseenCount,
  } = useStickToBottom({ scrollRef, visible: chatShown, view: rowsView, scope: sessionScope, sessionId });
  // 手机上键盘弹着时拖动对话就收键盘。
  useDismissKeyboardOnDrag(scrollRef);

  // 卡片区尺寸回写（--chat-overlay-h / room、data-short / narrow / slim）：规则见 chat/useOverlayMetrics。
  const overlayRef = useRef<HTMLDivElement>(null);
  useOverlayMetrics({ overlayRef, scrollRef, followRef, touchingRef });

  /// claim=true:临时负 id 被认领成真 id。这不是换会话——同一个 PTY、同一个 CLI 进程,只是
  /// 换了编号。原先一律按换会话处理:输入框的字和已粘的图存进临时 id 名下、换上真 id 的
  /// 空草稿,认领那一刻全部消失(用户反馈「新会话无法粘贴图片」即此)。
  // 切模型重开未建会话时要切到新的临时 id；resetTo 定义在后面，经 ref 取。
  // 上一次换会话是从哪个会话换过来的：串内容的日志里拿它当「残留可能来自谁」的线索。
  const switchedFromRef = useRef(0);
  /// 撤回等待期间为 true：refresh 据此采信「撤掉唯一一轮」的空重灌（useTimelineSync 读，下方 undoFrom 写）。
  const undoPendingRef = useRef(false);
  const resetTo = useCallback((id: number, claim = false) => {
    // 远程窄屏的 0 是真实的「会话列表」页面；桌面保留旧守卫，不会误入无会话空态。
    if (!Number.isSafeInteger(id) || (id === 0 && !remoteUi())) return;
    if (id === activeSessionRef.current) return;
    const from = activeSessionRef.current;
    // 草稿：认领时原样跟过去，换会话时存旧取新（useComposerDraft）。
    const draft = composer.takeDraft(from, id, claim);
    if (claim) {
      // 终端输入框里残留的图片占位也属于同一个 PTY,跟着换编号。
      if (partialImageDraftsRef.current.delete(from)) partialImageDraftsRef.current.add(id);
      outgoingStore.move(from, id);
      unclaimedTempsRef.current.delete(from);
      if (firstEchoRef.current?.tempId === from) firstEchoRef.current.realId = id;
      claimedRef.current = { from, to: id };
    }
    // 常驻只为省下同一会话内来回切 tab 的 dispose/new Terminal。换会话时 ManagedTerminal
    // 内部按会话复位（sessionChangedRef），不再随 key 重挂——继续记着「显示过」只会让
    // 每次切换都在后台白挂一个终端（xterm 创建 + 两个 listen + 一次全量 backlog 拉取）。
    // 终端模式下 view 仍是 terminal，常驻照旧生效，不影响「切会话保持终端模式」。
    terminalEverShownRef.current = viewRef.current === "terminal";
    leftBlockedRef.current.set(from, interactionBlockedRef.current);
    // 切归属：之后哪个在途流程还拿着旧会话的 id / 纪元，都落不到这个会话上。
    activeSessionRef.current = id;
    switchedFromRef.current = from;
    sessionEpochRef.current += 1;
    // 带值迁移：新会话自己有没有残留的图片占位（认领时上面已把它搬到新 id 名下）。
    setImageDraftBlocked(partialImageDraftsRef.current.has(id));
    // 人已经切过来了，授权徽标的使命完成——接下来的审批卡由本会话轮询接管。
    setApprovalAwaitingIds((prev) => {
      if (!prev.has(id)) return prev;
      const next = new Set(prev);
      next.delete(id);
      return next;
    });
    // 换上取出的草稿（正文与附件），↑ 召回的浏览态一并作废。
    composer.applyDraft(draft);
    // 会话级状态一并归零：用 useSession* 声明的都在这里回到初值——加载/失败/加载更早与读取位置、前序段、
    // history 与 chatUi、发送态与错误条、接管卡与软提示、各种卡片与收起条、选模型与静默探测、菜单开合、
    // 附件提示、补全、侧问卡、吸底与未读（声明处各自登记，见 chat/sessionScope）。
    // 认领（claim）也照样归零：原先这串 set 本来就不分认领与换会话，认领要留下的只有上面草稿与 claim 分支里那几项。
    // 新增的会话级状态一律在声明处登记，不要再往 resetTo 里加行。
    sessionScope.reset();
    // 切会话一律保持当前视图：用户在终端就显示终端，在对话就显示对话。负 id（尚未
    // 认领的新会话）也不再强制进终端——对话页有「启动中」占位，claim 成真 id 时
    // 同样走这里，视图原地不动。
    setView(viewRef.current);
    // 列表归属切到新会话；看过的会话直接用快照出画面（对照 Kimi 的会话池），不清屏、不出骨架屏；
    // 随后的增量轮询从快照的 offset 续读。必须排在上面的归零之后，同一批更新里后写的生效。
    const snapshot = enterTimeline(id);
    if (snapshot) {
      setHistory(snapshot.history);
      setCapabilityOffset(snapshot.offset);
    }
    setSessionId(id);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 这些都是拆出去的 hook 里的 useState setter 或 useCallback，引用稳定
  }, []);
  resetToRef.current = resetTo;
  // Alt+↑/↓ 上一条/下一条、Alt+Shift+↓ 下一个待处理的会话：features/commands/useWindowShortcuts。
  // leavePages 来自下方的 useMainPages，这里包一层箭头函数，按键时才读（同原来的闭包）。
  useSessionSwitchShortcuts({
    settingsOpenRef, sidebarOrderRef, sidebarAttentionRef, activeSessionRef,
    leavePages: () => leavePages(),
    resetTo, setCopyNotice, tRef,
  });
  // 窄窗抽屉里的选中:先收抽屉再切(resetTo 自带同 id 守卫)。稳定引用给 memo 的
  // ChatSidebar 用,理由见 collapseSidebar。
  // 主区的新建会话页 / 会话管理页 / 应用内设置页：开合、入口事件、选会话时让位（chat/useMainPages）。
  const {
    adminOpen, adminStatus, adminWorkspaces, newSessionOpen, newSessionDrop, newSessionOpenRef,
    openNewSessionForItem,
    settingsOpen, settingsRequest, openSettingsPage, closeSettingsPage,
    openAdmin, openAdminDone, openAdminFromOverlay, openAdminFor, closeAdmin, leavePages, selectSession, selectFromOverlay, dropPaths,
    closeNewSession, handOffToChat,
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
  }, [settingsOpen, viewRef, chatBodyRef]);
  // 新建会话页 / 会话管理页 / 应用内设置页盖住主区时，右侧面板跟着让位（用户实拍 2026-11-09：新建页还挂着上一个
  // 会话的「更改」）。只把可见性压成收起、不卸载：回到会话时终端、浏览器、打开的文件原样还在；
  // 走 visible=false 而不是藏 DOM，面板里的浏览器是原生 webview，只有收起态才会把它藏掉。
  const pageCovered = adminOpen || !!newSessionOpen || settingsOpen;

  // 工作区「事项」（主线）状态：与侧栏、新建页草稿、右侧「进展」面板共用同一份数据。
  const itemsState = useItems();
  const activeDraftItemId = newSessionOpen?.draftItem && newSessionOpen.itemId != null ? newSessionOpen.itemId : null;
  const currentSessionItemLink = sessionId !== 0 ? (itemsState.bySessionId.get(sessionId) ?? null) : null;
  const currentItem = currentSessionItemLink?.item ?? null;
  const [itemSessionsIndex, setItemSessionsIndex] = useState<ReadonlyMap<number, LiveSession>>(() => new Map());
  useEffect(() => {
    if (!currentItem) return;
    let alive = true;
    getLiveSessionsPage("all", null, null, 200, currentItem.workspaceCwd, false, false, "activity")
      .then((page) => {
        if (!alive) return;
        const map = new Map<number, LiveSession>();
        for (const s of page.items) map.set(s.session.id, s);
        setItemSessionsIndex(map);
      })
      .catch(() => {});
    return () => { alive = false; };
  }, [currentItem]);

  // 点击未开始的草稿（或拆分出的独立事项）：直接带着文字和截图打开新建页，改完按发送就原地开聊，不设中转页。
  const openDraftItem = useCallback((itemId: number) => {
    const item = itemsState.byId.get(itemId);
    if (!item) return;
    const main = item.sessions.find((s) => s.role === "main") ?? item.sessions[0] ?? null;
    if (main) {
      selectSession(main.sessionId);
      return;
    }
    const { prompt: initPrompt, attachments: initAtts } = buildStartItemPrompt(item, t.items.promptLabels);
    openNewSessionForItem({
      cwd: item.workspaceCwd,
      itemId: item.id,
      itemRole: "main",
      itemTitle: item.title,
      itemSourceLabel: item.sourceLabel || null,
      draftItem: true,
      itemContext: itemContextBlock(item, t.items.promptLabels),
      initialPrompt: initPrompt,
      initialAttachments: initAtts,
    });
  }, [itemsState.byId, openNewSessionForItem, selectSession, t.items.promptLabels]);

  const spawnChildForItem = useCallback((item: ItemDto, entry?: ItemLedgerEntryDto | null) => {
    const { prompt: initPrompt, attachments: initAtts } = buildChildSessionPrompt(item, entry, t.items.promptLabels);
    openNewSessionForItem({
      cwd: item.workspaceCwd,
      itemId: item.id,
      itemRole: "child",
      itemTitle: item.title,
      initialPrompt: initPrompt,
      initialAttachments: initAtts,
    });
  }, [openNewSessionForItem, t.items.promptLabels]);

  const itemPanelData = useMemo(() => {
    if (!currentItem) return null;
    const mainSessionId = currentItem.sessions.find((s) => s.role === "main")?.sessionId ?? null;
    return {
      item: currentItem,
      allItems: itemsState.items,
      sessionMap: itemSessionsIndex,
      actions: {
        onInsertComment: (text: string) => {
          insertPanelPrompt(text);
          promptInputRef.current?.focus();
        },
        onSpawnChild: spawnChildForItem,
        onSelectSession: selectSession,
        onOpenItem: openDraftItem,
        onMerged: () => { itemsState.refresh(); },
        onInsertResultToParent: mainSessionId != null && mainSessionId !== sessionId
          ? (text: string) => {
            selectSession(mainSessionId);
            window.setTimeout(() => {
              insertPanelPrompt(text);
              promptInputRef.current?.focus({ preventScroll: true });
            }, 0);
          }
          : (text: string) => {
            insertPanelPrompt(text);
            promptInputRef.current?.focus({ preventScroll: true });
          },
      },
    };
  }, [currentItem, itemsState, itemSessionsIndex, insertPanelPrompt, spawnChildForItem, selectSession, openDraftItem, sessionId]);
  useEffect(() => {
    if (remoteUi() || pageCovered || sessionId <= 0) return;
    // 快速切走时后台轮询可能看不到这次打开，前台直接确认已读。
    const markRead = () => {
      if (document.hasFocus() && !document.hidden) {
        void invoke("mark_session_read", { sessionId }).catch(console.error);
      }
    };
    markRead();
    window.addEventListener("focus", markRead);
    return () => window.removeEventListener("focus", markRead);
  }, [sessionId, pageCovered]);

  // 右侧面板整块（页签状态、宽度、信息栏、快捷键、reveal、Lead、「更改」数据、面板模型）见 features/sidePanel。
  // 标题栏、命令面板、ReviewBar、停靠区、对话会话页读它的结果，<SidePanelHost> 渲染面板本身。
  // 子任务只在 Windows 的对话会话里有（宿主同一条件）。手机不知道宿主平台，照常读，读到空就不显示。
  const tasks = useSessionTasks({
    sessionId,
    enabled: chatPage && (isWindows() || remoteUi()) && sessionId > 0 && history?.sessionId === sessionId && !!provider,
    agents: agentsForOptions,
    onSelectSession: selectSession,
  });
  const insertCommentsRef = useRef<(() => void) | null>(null);
  const onInsertCommentsAndReveal = useCallback(() => { insertCommentsRef.current?.(); }, []);
  const panelHost = useSidePanelHost({
    tasks: remoteUi() ? null : tasks,
    sessionId,
    cwd,
    liveCwd,
    sessionEnded,
    dirGone,
    setSendError,
    journalSteps,
    journalList,
    items,
    chatShown,
    ccSessionId: history ? history.ccSessionId ?? null : undefined,
    settingsOpen,
    pageCovered,
    compact: compactChrome,
    onMention: mentionPath,
    onInsertPrompt: insertPanelPrompt,
    onInsertCommentsAndReveal,
    itemData: itemPanelData,
  });
  insertCommentsRef.current = () => {
    if (panelHost.diffMax) panelHost.panelActions.hide();
    composer.insertReviewComments(panelHost.reviewComments, cwd);
    promptInputRef.current?.focus({ preventScroll: true });
  };
  const { panelState, panelActions, effectiveSummary } = panelHost;
  const { leadState, leadTab } = panelHost.lead;
  // 空会话欢迎面板的事实条与起手入口。git 摘要是改动面板已在拉的同一份，不额外查询。
  const welcomeInfo: WelcomeInfo | null = transcriptAgent && {
    provider: transcriptAgent.provider,
    name: transcriptAgent.name,
    version: chatUi?.version ?? null,
    model: transcriptAgent.model,
    branch: effectiveSummary?.isRepo ? effectiveSummary.branch : null,
    changes: effectiveSummary?.isRepo ? changedFileCount(effectiveSummary.files) : 0,
  };
  // 离开期间（切去别的会话、窗口失焦）的新消息：回来停在第一条上并画分隔线（chat/newRows.tsx），口径同未读数。
  // 切去终端视图不算离开：终端里同样看得到新输出。对话会话（chatPage）由 ChatSessionPage 自己的那份管。
  const newRows = useNewRowsMarker({ memoryKey: `term:${sessionId}`, view: rowsView, visible: !chatPage && !pageCovered, scrollRef, reveal: revealAt });

  // 与后端同步（快照回写、读取、兜底轮询、事件合流、预取、向上翻页与顶部哨兵）：features/timeline/useTimelineSync。
  // 各 effect 在这里注册；和撤回、卡片了结、吸底共用的 ref 从参数传进去。
  const { refresh, refreshRef, prefetchSession, loadEarlier, earlierSentinelRef } = useTimelineSync({
    sessionId, setSessionId, timeline, history, setHistory, setCapabilityOffset,
    activeSessionRef, switchedFromRef, undoPendingRef,
    scrollRef, followRef, setAtBottom,
    onPtyOutput: () => { for (const onOutput of ptyOutputListenersRef.current) onOutput(); },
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
  // eslint-disable-next-line react-hooks/exhaustive-deps -- handoffRef 是 useFirstPrompt 里的 useRef，引用稳定，依赖同原来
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

  // QuickSwitcher 与侧栏搜索 Enter 后把焦点交回输入框；跨 webview 浏览器交还（browser-pane-state
  // 的 agentPaused 由 true -> false）同样把焦点交回主对话窗输入框。
  useEffect(() => {
    if (remoteUi()) return;
    const onFocusComposer = () => {
      if (viewRef.current !== "chat") return;
      promptInputRef.current?.focus({ preventScroll: true });
    };
    window.addEventListener("meowo-focus-composer", onFocusComposer);
    return () => window.removeEventListener("meowo-focus-composer", onFocusComposer);
  }, [viewRef]);
  const browserPausedRef = useRef(new Map<number, boolean>());
  useTauriEvent<BrowserPaneInfo>("browser-pane-state", ({ payload }) => {
    const prev = browserPausedRef.current.get(payload.id) ?? false;
    const next = !!payload.agentPaused;
    browserPausedRef.current.set(payload.id, next);
    if (!remoteUi() && prev && !next && payload.owner === activeSessionRef.current && viewRef.current === "chat") {
      promptInputRef.current?.focus({ preventScroll: true });
    }
  });

  // 被带去某个会话（点卡片、通知、新会话 reveal）时新建页 / 管理页让位。
  useTauriEvent<number>("chat-session-changed", (event) => {
    leavePages();
    resetTo(event.payload);
  });

  // 卡片生命周期（进程换代清卡、题面过期与消解、屏幕卡刚答完压住兜底卡）：features/requestCards/useCardLifecycle。
  const life = useCardLifecycle({
    sessionId, t, tRef, history, items, tailGrowthRef, activeSessionRef, setSendError, setSendErrorText, cards, channel, drafts,
  });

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
  }, [sessionId, viewRef]);
  const prevViewRef = useRef(view);
  useEffect(() => {
    const prev = prevViewRef.current;
    prevViewRef.current = view;
    if (view === "chat" && prev === "terminal") promptInputRef.current?.focus();
  }, [view]);

  // 输入框随内容长高与展开编辑：两个 effect 在 useComposerHeight 里，就在这个位置注册。
  const { composerExpanded, setComposerExpanded, promptLong } = useComposerHeight({ prompt, view, promptInputRef });


  // 面板终端里有程序在跑或设置页团队子页有未保存改动时先拦截（标题栏按钮与系统原生关闭都经过这里，见 windowClose.ts）。
  const close = useGuardedWindowClose(t, {
    active: settingsOpen,
    canClose: () => {
      if (!settingsTeamDirtyRef.current) return true;
      settingsTeamHoldRef.current?.();
      return false;
    },
  });
  // 写终端的共同底座（写入、等就绪、拉起 / 接管、终端网格与复位口、就绪等待秒数、接管卡）：features/terminalIo。
  // 没有 effect，调用位置不影响 effect 先后；发送管线、卡片作答、门卡、标题栏操作都从这里取。
  const io = useTerminalIo({
    scope: sessionScope, sessionId, t, history, chatUi, provider, cwd, resumeOptions, attentionGrammar, externalRunning,
    isCurrentOperation, setSendError, setSending, setTerminalAttention, terminalEverShownRef, dismissSuggestion, nativeDraft,
  });
  const { terminalWaitSeconds, needsTakeover, retryRef, terminalRearmRef, terminalGridRef, takeoverAndRetry } = io;
  // 标题栏与标题菜单的会话操作（窗口标题、结束、归档、置顶、重命名、PR、复制到其他引擎、恢复命令、
  // 导出、分叉）：features/sessionActions/useSessionTitleActions。
  const titleActions = useSessionTitleActions({
    sessionId, history, setHistory, t, sessionWideTone, tone, chatUi, chatPage,
    canFork: caps.fork, dirGone, sending, setSending, setSendError, setCopyNotice, resetTo,
    activeSessionRef, sidebarOrderRef, handoffRef, abandonFirstPrompt,
    closeModelMenus: () => { setModelPickerOpen(false); setModelMarketOpen(false); },
    terminalGridRef, timelineItems, journalList, provider, agents: agentsForOptions,
  });
  const { titlePullRequest, startProviderCopy, forkCurrent } = titleActions;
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
    terminal: !chatPage && !cliView,
    pullRequest: titlePullRequest,
    openers: folderOpeners,
  });
  // 选中命令后的分发（面板类先交给面板宿主）：features/commands/runPaletteCommand。
  const onPaletteCommand = (id: string) => runPaletteCommand(id, {
    runPanelCommand: panelHost.runPanelCommand,
    setView,
    toggleSidebar: () => toggleSidebarRef.current(),
    focusSidebarSearch,
    openTranscriptSearch: () => setSearchOpen(true),
    jumpToLatest,
    showShortcuts: () => setShortcutsOpen(true),
    openSettings: () => openSettingsPage(),
    modelButtonRef,
    permissionButtonRef,
    pullRequest: titlePullRequest,
    cwd,
    setSendError,
    locale: t.locale,
  });
  // 发送管线（发送守卫与锁、正文消息、原生贴图、排队投递与自动投递、重发 / 放回、中断后发送、只中断、撤回、
  // 第一句话与交接注入）：features/send/useSendPipeline。它的 effect（补认领、注入、自动投递、回执对账、中断兜底）
  // 在这里按原来的先后注册。会弹菜单的斜杠命令改走下方的菜单编排（openTerminalMenu，按下发送那一刻才读）。
  const send = useSendPipeline({
    uploading: composerFiles.uploading,
    scope: sessionScope, sessionId, t, history, chatUi, provider, cwd, dirGone, dirGoneOrigin, launchInfo, chatPage, chatShown, tone, toneRef, loading,
    items, itemsRef, setItemsFor, offsetRef, queueAcks, refreshRef, undoPendingRef, sending, setSending, setSendError,
    isCurrentOperation, activeSessionRef, leftBlockedRef, interactionBlockedRef, blockedMessage,
    terminalAttention, setTerminalAttention, terminalReview, approval, brokerOwnsReview, terminalEverShownRef, attentionGrammar,
    partialImageDraftsRef, setImageDraftBlocked, setAttachmentNotice,
    // 发送链路读写拼好引用的原文（useComposerDraft 的 outgoing），输入框本身只有自己写的话。
    prompt: composer.outgoing, attachments, promptRef: composer.outgoingRef, attachmentsRef, setPrompt: composer.setOutgoing, setAttachments,
    fillPromptText, promptInputRef, nativeDraft, sideQuestions,
    io, queue, firstPrompt,
    openTerminalMenu: (command) => modelMenu.openTerminalMenu(command),
  });
  const {
    softPromptNotice, setSoftPromptNotice, undoNotice, setUndoNotice, subagentStuck, retryLeaveSubagentView,
    withSendGuard, attentionAbort, sendText, sendPrompt, deliverQueued, retryOutgoing, restoreOutgoing, echoActions,
    interruptAndSend, interrupting, sendInterrupt, dismissQueued, chatActions,
  } = send;
  // 模型/思考档位/模式的切换动作在 chat/useModelControls.ts；守卫、会话判定与 setter 由这里注入。
  const { selectModel, selectEffort, effortBusy, cycleToMode, changeMode } = useModelControls({
    sessionId, chatUi, model: history?.model, modelCatalog, sending, toneRef, retryRef,
    withSendGuard, attentionAbort, isCurrentOperation, setSendError, setHistory, setStoredSelections,
    tidyComposer: () => nativeDraft.tidy(),
    deferTerminal: (action, label) => deferTerminalRef.current(action, label),
  });
  // 这家 CLI 的单行正文要不要也走粘贴（前科：已移除的 gemini 插件吞半角问号）：随能力声明登记，见 chat/terminalSubmit。
  useEffect(() => { setSingleLinePaste(sessionId, chatUi?.single_line_paste_pattern); }, [sessionId, chatUi?.single_line_paste_pattern]);
  // 排着的终端项回合结束时由 useSessionSettings 调回来执行（见 applyTerminal）。
  terminalRunnerRef.current = async (action) => {
    if (action.kind === "model") await selectModel(action.preset);
    else if (action.kind === "effort") await selectEffort(action.level);
    else if (action.inputs.length > 0) await changeMode(action.dimension, action.inputs, action.value, action.markers ?? []);
    else if (action.cycleInput) await cycleToMode(action.dimension, action.value, action.cycleInput, action.markers ?? []);
  };
  // 审批卡 Esc=拒绝的两段式确认：features/requestCards/useApprovalEscConfirm。
  const { escArmed, denyViaEsc } = useApprovalEscConfirm({ approval, terminalAttention, sessionId });
  // 空输入框 Esc 中断的两段式确认（走查 C-9），口径同上面的 Esc 拒绝：3 秒自动复位，
  // 一开口打字、回合结束、换会话都撤销。
  const [escInterruptArmed, setEscInterruptArmed] = useState(false);
  useEffect(() => {
    if (!escInterruptArmed) return;
    const timer = window.setTimeout(() => setEscInterruptArmed(false), 3_000);
    return () => window.clearTimeout(timer);
  }, [escInterruptArmed]);
  // 文件拖入（新建页 / 终端页 / 附件三种落点）：features/composer/useAttachmentDrop，订阅仍在这个位置注册。
  // 终端页的落点动作（dropToTerminalRef）在门卡算出之后赋值。
  const { dragHover, dropToTerminalRef: dropPathsToTerminalRef } = useAttachmentDrop({
    addPaths: composerFiles.addPaths, newSessionOpenRef, dropToNewSession: dropPaths, viewRef, tRef,
  });


  // 输入框有没有东西,决定了 composer 右下角那颗圆钮的身份:空 + 回合运行中 = 停止键,
  // 否则 = 发送键。两个判定要用同一份口径,别在 JSX 里各算各的。
  const hasDraft = composer.outgoing.trim().length > 0 || attachments.length > 0;
  const canInterrupt = tone === "running" && !!chatUi?.interrupt_input;
  const stopMode = canInterrupt && !hasDraft;
  // 开口打字（不再是停止态）、回合结束、换会话：武装的 Esc 中断作废。
  useEffect(() => { setEscInterruptArmed(false); }, [stopMode, sessionId]);

  // 屏幕上的卡摆在眼前时（终端里正开着一个等按键的框），会往终端写按键的控件停用。
  // 输入框本身不因卡片禁用：草稿照常可写，发送由 cardLock.send 先拦并说明（见 chat/composerCardLock）。
  const composerLocked = cardLock.controls;
  // 门卡与会话生命周期出口（外部占用、已结束 / 意外退出、已停用、已被接替、目录已删、在终端 / 对话中继续）：
  // features/sessionGate/useSessionGates。它的三个 effect（意外退出快照、清「在原项目继续」的报错、/clear 换代跟随）
  // 在这里注册，先后同原来。
  const gates = useSessionGates({
    sessionId, history, t, dirGone, dirGoneOrigin, retiredManaged, externalRunning, composerLocked,
    provider, agents: agentsForOptions, sendError, sendErrorExit, setSendError, setCopyNotice, activeSessionRef, terminalGridRef,
    resetTo, refresh, withSendGuard, takeoverAndRetry,
  });
  const { composerGated, retiredGate, supersededTo, composerDisabled, gateShowsError } = gates;
  const { forkingToTerminal, forkToTerminal, continuingInChat, supportsChat, runContinueInChat } = gates;
  // 两张门卡两种会话共用：已被接替（去链尾）、目录已删（新开会话）。
  const supersededGate = supersededTo != null ? <SupersededGate onGo={gates.goSuperseded} /> : null;
  // 对话会话页的输入框读写的是同一份草稿（引用、面板「添加到对话」、审查评论都写这里）。
  const chatPageDraft = chatPageDraftOf(composer, composerFiles);
  const dirGoneGate = <DirGoneGate gates={gates} />;
  // 终端页拖入文件 → 路径写进托管 PTY。后台/外部占用/已结束/已被接替的会话没有可写的
  // 终端,静默忽略(composer 同样被门卡锁着,此处不另起提示)。写失败走发送错误条,
  // 不许「拖了没反应」。
  dropPathsToTerminalRef.current = (paths) => {
    if (!history || history.background || composerGated || supersededTo) return;
    const text = terminalDropText(paths);
    writeManagedTerminal(sessionId, text).catch((e) => setSendError(formatBackendError(e, t.locale)));
  };
  const composeRef = useRef<HTMLElement>(null);

  // 卡片作答（审批、提问、终端兜底卡、折叠、数字键/Esc、排队答案落键）：features/requestCards/useRequestCards。
  const requestCards = useRequestCards({
    sessionId, t, history, provider, chatUi, chatShown, view, setView, settingsOpen, terminalReview,
    isCurrentOperation, setSendError, writeKeys: io.writeKeys, mountedRef, lastScreenRef, attentionGrammarRef,
    setMenuWatchUntil, terminalMenuOpenRef, terminalMenuSeenRef, setTerminalMenuOpen,
    cards, channel, drafts, life, denyViaEsc,
  });
  const {
    collapseAttention, collapseQuestion, terminalResponseReady, commandAttention, interactiveAttention, questionFormSeen,
    setQuestionOpenInTerminal, questionFoldedInTerminal, structuredQuestions, queueableInCard, queuedLabels, toggleQueuedAnswer,
    questionAnswerable, questionFormProbe, questionCardRepresentable, selectQuestionOption, setQuestionCustom, answerMap,
    unansweredCount, submitQuestionAnswers, sendQuestionToTerminal, approvalModel, terminalFallbackShown,
    approvalFoldKey, questionFoldKey, fallbackFoldKey, approvalFolded, foldFor, hasOverlayCard, writeAttentionKeys,
    chooseTerminalOption, decideCardApproval, chooseInteractiveOption, submitCustomAnswer,
  } = requestCards;
  // 模型 / 模式菜单的编排（开 CLI 菜单、静默探测、取消菜单、选模型与超时放弃、替用户自动选中、思考档）与
  // 模式胶囊 / 模型按钮 / 模型市场的数据装配：features/modelMode/useModelMenuOrchestration。没有 effect；
  // 排在卡片作答之后，自动选中用它的 chooseTerminalOption，发命令用发送管线的 sendText，都以参数注入。
  const modelMenu = useModelMenuOrchestration({
    t, sessionId, history, chatUi, provider, chatPage, tone, toneRef, sending, isCurrentOperation, setSendError, retryRef,
    setTerminalMonitorNeeded, sendText, terminalAttentionRef, setTerminalAttention, sessionSettings, startProviderCopy,
    setSourceBusy: setSending,
    saveBeforeSwitch: composer.saveBeforeSwitch,
    refreshSource: () => {
      void refresh();
      void sessionLaunchSelections(sessionId).then((map) => {
        if (isCurrentOperation()) setStoredSelections(map);
      }).catch(() => {});
    },
    selectModel, selectEffort, chooseTerminalOption, refs: menuRefs, menus, probe, data: modeData,
  });
  const { modelPickerItems, chatPagePickModelRef, onModelPick, cancelTerminalMenu, starredTargets } = modelMenu;

  // 手机列表/会话与面板共用浏览器历史，返回手势和顶栏返回钮同一条出口。
  const goBackToRemoteList = useRemoteSessionHistory({
    remoteListMode, remoteBackMode, showRemoteSessions,
    panelVisible: panelState.visible, onHidePanel: panelActions.hide,
  });
  // 手机远程用「列表 ↔ 对话」导航；其余平台保留侧栏折叠/展开按钮。
  const sidebarToggleButton = <ChatSidebarToggle
    remoteBackMode={remoteBackMode}
    sidebarVisible={sidebarVisible}
    onBack={goBackToRemoteList}
    onToggle={toggleSidebar}
    t={t}
  />;
  const panes = resolveChatPanes(chatShell, panelHost.dockedPanelWidth, panelHost.diffResize.width);
  const { shownPanelWidth } = panes;

  // 标题栏插槽的贡献（D10，同 VS Code 的 editor/title 贡献点）：各功能的 hook 自己产出 ToolbarItem[]，
  // 这里只汇总交给 ChatTitleBar，标题栏不认识贡献者。栏上先后由各项的 group / order 决定，与这里的排列无关；
  // 调用顺序沿用搬家前在 ChatTitleBar 里的先后（打开方式的编辑器列表、PR 查询各自的 effect 次序不变）。
  const titleItems = [
    ...useSessionActionTitleItems({ archive: titleActions.titleBar.archive, end: titleActions.titleBar.end }),
    ...useOpenWithTitleItems({ cwd: liveCwd, onError: setSendError }),
    ...useGitTitleItems({
      cwd: liveCwd,
      prCwd: panelHost.prCwd,
      gitSummary: effectiveSummary,
      changesOpen: panelHost.titleBar.changesOpen,
      panelOpen: panelHost.titleBar.panelOpen,
      onToggleChanges: panelHost.titleBar.onToggleChanges,
      sessionPrUrl,
      // 查到的 PR 报给会话操作：Ctrl+K 的「打开 PR」用同一份。
      onPullRequest: titleActions.titleBar.onPullRequest,
    }),
    ...useTerminalViewTitleItems({
      terminalOn: view === "terminal",
      onToggleTerminal: chatPage || cliView ? undefined : () => { const next = view === "terminal" ? "chat" : "terminal"; rememberViewPref(next); setView(next); },
      continueInTerminal: chatPage && !history?.coordinator && chatUi?.fork ? { busy: forkingToTerminal, run: () => void forkToTerminal() } : undefined,
      continueInChat: cliView && supportsChat && sessionId > 0 ? { busy: continuingInChat, run: () => void runContinueInChat() } : undefined,
    }),
    ...usePanelTitleItems({
      cwd: liveCwd,
      info: panelHost.titleBar.info,
      panelOpen: panelHost.titleBar.panelOpen,
      onTogglePanel: panelHost.titleBar.onTogglePanel,
      panelAgentBusy: panelHost.titleBar.panelAgentBusy,
      panelWaiting: panelHost.titleBar.panelWaiting,
      itemProgress: currentItem
        ? {
          open: panelHost.titleBar.itemOpen,
          badge: itemHasRichProgress(currentItem) && currentItem.ledger.length > 0
            ? `${currentItem.ledger.filter((e) => e.status === "done").length}/${currentItem.ledger.filter((e) => e.status !== "dropped").length}`
            : null,
          onToggle: panelHost.titleBar.onToggleItem,
        }
        : null,
    }),
  ];

  // 抽屉收起或切到设置时，侧栏会隐藏。用量入口随之回到窗口底部。
  // 固定节点引用，避免输入框每次击键都让 memo 过的侧栏重绘。
  const usageInSidebar = isMac() && panes.dockedSidebar && !settingsOpen;
  const statusBar = useMemo(() => !remoteUi() ? (
    <div className="chat-statusbar-wrap">
      <ChatStatusBar inSidebar={usageInSidebar} sessionId={sessionId} />
    </div>
  ) : null, [usageInSidebar, sessionId]);
  const dialogMounts = <ChatWindowDialogs
    annotation={composerFiles.annotating ? {
      path: composerFiles.annotating.path,
      label: composerFiles.annotating.label,
      initialBoxes: composerFiles.annotating.initialBoxes,
      onDone: (result) => void composerFiles.finishAnnotation(result),
      onClose: composerFiles.closeAnnotation,
    } : null}
    rename={titleActions.renaming && history ? {
      initial: history.title || "", onSubmit: titleActions.renameSession, onClose: titleActions.closeRename, t,
    } : null}
    quickSwitcher={switcherOpen ? {
      activeId: sessionId, commands: paletteCommands, onPick: selectSession, onCommand: onPaletteCommand,
      onClose: () => setSwitcherOpen(false),
    } : null}
    shortcuts={shortcutsOpen ? { onClose: () => setShortcutsOpen(false) } : null}
    modelMarket={modelMarketOpen ? {
      items: modelPickerItems,
      current: modelDisplayLabel(history?.model, modelPickerItems.find((item) => item.id === history?.model)?.label) || undefined,
      currentProvider: provider ?? undefined,
      onSelect: onModelPick, onClose: () => setModelMarketOpen(false),
    } : null}
  >
    <WorkspaceEditorHost />
  </ChatWindowDialogs>;

  return (
    <DelegationEditors>
    <ChatSessionContext.Provider value={sessionId !== 0 ? sessionId : null}>
    <ImageReplyContext.Provider value={replyWithImage}>
    <OpenItemContext.Provider value={openDraftItem}>
    <ChatWindowShell
      layout={chatShell}
      panes={panes}
      view={view}
      t={t}
      onClose={close}
      sidebarToggle={sidebarToggleButton}
      remoteSessions={remoteUi() && narrow ? {
        hidden: !remoteListMode || newSessionOpen != null,
        activeId: sessionId,
        activeItemId: activeDraftItemId,
        itemsState,
        approvalAwaitingIds,
        visibleOrderRef: sidebarOrderRef,
        searchInputRef: sidebarSearchRef,
        onSelect: selectFromOverlay,
        onSelectItem: openDraftItem,
        onPrefetch: prefetchSession,
      } : null}
      sidebar={{
        statusBar: usageInSidebar ? statusBar : null,
        activeId: newSessionOpen ? 0 : sessionId,
        activeItemId: activeDraftItemId,
        itemsState,
        newSessionActive: newSessionOpen != null && !newSessionOpen.draftItem,
        approvalAwaitingIds,
        visibleOrderRef: sidebarOrderRef,
        attentionIdsRef: sidebarAttentionRef,
        searchInputRef: sidebarSearchRef,
        onSelectItem: openDraftItem,
        onPrefetch: prefetchSession,
        onOpenSettings: openSettingsPage,
      }}
      onSelectDocked={selectSession}
      onSelectOverlay={selectFromOverlay}
      onCollapseDocked={collapseSidebar}
      closeOverlay={closeOverlaySidebar}
      onOpenAdminDocked={openAdmin}
      onOpenAdminOverlay={openAdminFromOverlay}
      settingsOpen={settingsOpen}
      diffMax={panelHost.diffMax}
      settingsContent={<Suspense fallback={null}>
        <SettingsPage
          requestedSection={settingsRequest}
          onClose={closeSettingsPage}
          teamDirtyRef={settingsTeamDirtyRef}
          teamHoldRef={settingsTeamHoldRef}
          onOpenSessionAdmin={openAdminDone}
        />
      </Suspense>}
      dragHover={dragHover}
      newSessionOpen={newSessionOpen != null}
      mainRef={chatMainRef}
      mainHidden={adminOpen || !!newSessionOpen}
      panel={<SidePanelHost host={panelHost} width={shownPanelWidth} sessionPrUrls={sessionPrUrls} />}
      statusBar={usageInSidebar ? null : statusBar}
      dialogs={dialogMounts}
      pages={<>
      {adminOpen && (
        <div className="chat-main chat-admin-main">
          <SessionAdmin key={`${adminStatus}:${adminWorkspaces.join("|")}`} initialWorkspaces={adminWorkspaces} initialStatus={adminStatus} onBack={closeAdmin} onOpen={selectSession} />
        </div>
      )}
      {newSessionOpen && !adminOpen && (
        <div className={"chat-main chat-newsession-main" + (compactChrome ? " is-remote" : "")}>
          <NewSessionPage
            key={newSessionOpen.nonce}
            prefill={newSessionOpen}
            dropped={newSessionDrop}
            onOpenSession={selectSession}
            onMoreSessions={openAdminFor}
            onDraftDeleted={() => {
              itemsState.refresh();
              closeNewSession();
            }}
            // 手机是盖在列表上的整页，要有自己的关闭钮；桌面与宽屏网页靠侧栏选会话让位，不传。
            onClose={compactChrome ? closeNewSession : undefined}
            onLaunched={(tempId, launchedProvider, message, files, itemId) => {
              // 若是由某条事项发起的主线或子会话：把会话绑定到事项（临时负 id 在认领时自动迁移到真实 id）。
              if (itemId != null) {
                void itemLinkSession(
                  itemId,
                  tempId,
                  newSessionOpen.itemRole ?? "main",
                  null,
                )
                  .then(() => itemsState.refresh())
                  .catch((error) => setSendError(formatBackendError(error, t.locale)));
              }
              // 手机：新建页那条历史原地换成对话记录，右滑从新会话直接回列表，不先「白退一步」。
              handOffToChat();
              // 对话界面（ACP）的新会话：后端已经建好真实会话（正数 id），没有终端要等，第一句话直接发。
              if (tempId > 0) {
                const prompt = message.trim();
                const attachmentPaths = files.map((file) => file.path).filter(Boolean);
                selectSession(tempId);
                if (prompt || attachmentPaths.length > 0) {
                  const call = attachmentPaths.length > 0
                    ? sendAcpPrompt(tempId, prompt, attachmentPaths)
                    : sendAcpPrompt(tempId, prompt);
                  void call.catch((error) => {
                    if (activeSessionRef.current !== tempId) {
                      composer.restoreFailedPrompt(tempId, message, files);
                      return;
                    }
                    composer.setOutgoing((current) => [message, current].filter(Boolean).join("\n\n"));
                    setAttachments((current) => [...files.filter((file) => !current.some((kept) => kept.path === file.path)), ...current]);
                    setSendError(formatBackendError(error, t.locale));
                  });
                }
                return;
              }
              // 第一句话：记下临时 id、先上屏「发送中」，等新会话终端就绪后注入（features/send/useFirstPrompt）。
              firstPrompt.launchFirstPrompt(tempId, launchedProvider, message, files);
              selectSession(tempId);
            }}
          />
        </div>
      )}
      </>}
    >
      <ChatTitleBar
        leading={((isMac() && !sidebarVisible) || compactChrome) && sidebarToggleButton}
        title={history ? (
          <ChatTitleMenu
            title={history.title || t.chat.title}
            provider={history.provider}
            cwd={history.cwd}
            archived={history.archived}
            {...titleActions.titleMenu}
            onSearch={() => { setView("chat"); setSearchOpen(true); }}
            // 手机标题下的小字：在哪个项目、哪条分支上（取自 Orca 手机顶栏第二行）。桌面不用。
            subtitle={compactChrome ? [history.cwd ? folderName(history.cwd) : null, effectiveSummary?.isRepo ? effectiveSummary.branch : null].filter(Boolean).join(" · ") || undefined : undefined}
            t={t}
          />
        ) : (
          /* 历史未回时：会话列表认得这条会话就先摆它的真实标题（不可点，同版式免得回来时跳），
             认不得（直链打开、刚新建）才降级为通用占位。两者都仍是拖拽区。 */
          (() => {
            const meta = sessionId > 0 ? peekSessionMeta(sessionId) : undefined;
            return meta?.title
              ? <ChatTitlePlaceholder title={meta.title} provider={meta.provider} cwd={meta.cwd} phone={compactChrome} />
              : <div className={"chat-title-menu" + (compactChrome ? " is-phone" : "")} data-tauri-drag-region>
                  <span className="chat-title" data-tauri-drag-region>{t.chat.title}</span>
                </div>;
          })()
        )}
        items={titleItems}
      />
      {/* 子会话面包屑：清楚标出「隶属于哪条主线」，一键返回主线对话或打开进展面板。 */}
      {currentSessionItemLink && currentSessionItemLink.mainSessionId != null && currentSessionItemLink.mainSessionId !== sessionId && (
        <div className="chat-item-breadcrumb" data-testid="chat-item-breadcrumb">
          <button
            type="button"
            className="chat-item-breadcrumb-back"
            onClick={() => selectSession(currentSessionItemLink.mainSessionId!)}
          >
            <Icon glyph={icChevronLeft} size={14} />
            <span>{t.items.parentBreadcrumb(currentSessionItemLink.item.title)}</span>
          </button>
          <span className="chat-item-breadcrumb-tag">{t.items.childRoleTag}</span>
          <button
            type="button"
            className="chat-item-breadcrumb-progress"
            onClick={panelHost.titleBar.onToggleItem}
          >
            {t.items.tabLabel}
          </button>
        </div>
      )}
      <SubagentFocusProvider sessionId={sessionId} active={chatShown} enabled={!chatPage && !compactChrome}>
      <ConversationView
        chatPage={chatPage}
        chatPageProps={{
          sessionId, history, setHistory, journal, tone, chatUi,
          provider: provider ?? null,
          cwd: cwd ?? null,
          agents: agentsForOptions,
          agentName: agentDisplayName,
          draft: chatPageDraft,
          sendError, sendErrorExit, setSendError,
          phone: compactChrome,
          active: view === "chat" && !settingsOpen && !adminOpen && !newSessionOpen,
          searchOpen,
          onCloseSearch: () => setSearchOpen(false),
          lead: leadState, leadTab,
          tasks, tasksLink: panelHost.tasksLink, onInsertPrompt: insertPanelPrompt,
          dirGone: dirGone && history ? <footer className="chat-compose is-dir-gone">{supersededGate ?? dirGoneGate}</footer> : null,
          superseded: dirGone ? null : supersededGate,
          onReset: (id) => resetTo(id),
          scrollPositions: chatSessionScrollPositionsRef,
          onFork: forkCurrent,
          onForkToTerminal: history?.coordinator ? undefined : () => void forkToTerminal(),
          onResume: () => { if (provider) requestSidebarAgentFilter({ provider, name: agentDisplayName ?? provider }); focusSidebarSearch(); },
          onUsage: () => { if (provider) openAgentUsage(provider); },
          onNewSession: () => void openNewSessionWindow({ cwd: dirGone ? dirGoneOrigin : cwd, provider }).catch(() => {}),
          modelButtonRef, permissionButtonRef,
          starred: starredTargets, switcher: modelMenu.modelSelect.switcher,
          onPickOther: onModelPick,
          pickModelRef: chatPagePickModelRef,
          welcome: welcomeInfo,
          onPickStarter: pickStarter,
          review: {
            comments: panelHost.reviewComments.list,
            onClear: panelHost.reviewComments.clear,
            onRestore: panelHost.reviewComments.restore,
            onInsert: () => composer.insertReviewComments(panelHost.reviewComments, cwd),
          },
        }}
        contexts={{
          cwd: cwd ?? null, replyWithImage,
          revealChange: panelHost.revealChange, revealFile: panelHost.revealFile,
          chatActions, echoPhases, echoActions,
        }}
        sessionId={sessionId}
        history={history}
        chatUi={chatUi}
        t={t}
        view={view}
        setView={setView}
        cliView={cliView}
        chatShown={chatShown}
        terminalMounted={terminalMounted}
        timeline={timeline}
        timelineItems={timelineItems}
        provisional={provisional}
        transcriptAgent={transcriptAgent}
        awaitingFirstMessage={awaitingFirstMessage}
        welcomeInfo={welcomeInfo}
        welcomeCommands={welcomeCommands}
        pickStarter={pickStarter}
        quoteIntoPrompt={quoteIntoPrompt}
        scroll={{ scrollRef, onScroll, atBottom, jumpToLatest, unseenCount }}
        newRowsId={newRows.id}
        searchOpen={searchOpen}
        onCloseSearch={() => setSearchOpen(false)}
        running={{ tone, liveTurnHasOutput, runningActivity, runningOverride, turnStartedAt, backgroundOnly, shellOnly, cliStatusStore }}
        queue={queue}
        send={send}
        sendMode={sendMode}
        canInterrupt={canInterrupt}
        promptInputRef={promptInputRef}
        onRetry={() => void refresh()}
        earlierSentinelRef={earlierSentinelRef}
        loadEarlier={loadEarlier}
        showHandoffNote={showHandoffNote}
        cardProps={{
          requestCards, cards, channel, drafts, escArmed, sessionId, history, chatUi, chatShown, cliView,
          view, setView, terminalReview, diffDirs, promptInputRef, setSendError, t,
        }}
        hasOverlayCard={hasOverlayCard}
        overlayRef={overlayRef}
        remoteCliProps={{
          sessionId,
          live: sessionId < 0 || !!history?.ptyManaged,
          resumeOptions,
          continueInChat: supportsChat && sessionId > 0 ? { busy: continuingInChat, run: () => void runContinueInChat() } : undefined,
          backgroundNote: !loading && backgroundOnly ? (shellOnly ? t.chat.backgroundShellOnlyRunning : t.chat.backgroundOnlyRunning) : null,
        }}
        terminalProps={{
          status: history?.status,
          cwd,
          reviewPending: Boolean(approval || terminalReview || terminalAttention || structuredQuestion),
          background: history?.background ?? false,
          resumeOptions,
          takeoverExtra: resumePermissionPicker,
          dirGone,
          onBackgroundInput: () => {
            setView("chat");
            setSendError(t.chat.sendBackgroundKeysMovedYou);
          },
          attentionMarkers: chatUi?.startup_attention_markers ?? EMPTY_MARKERS,
          interactivePrompt: terminalInteractivePrompt,
          expectMenu: menuWatching,
          grammar: attentionGrammar,
          newlineInput: chatUi?.newline_input ?? null,
          imagePasteInput: chatUi?.clipboard_paste_input ?? "\x16",
          onAttention: revealTerminalAttention,
          onScreen: handleScreen,
          rearmRef: terminalRearmRef,
          gridRef: terminalGridRef,
          onExternalViewers: setExternalViewersOnline,
          findRef: terminalFindRef,
          onOpenAdmin: openAdmin,
        }}
        terminalApproval={{ present: !!approval, timedOut: approvalTimedOut, countdown: approvalCountdown }}
        copyNotice={copyNotice}
      />
      {/* Kimi ChatDock：workbar pill + 向上弹出的面板 + composer，整体作为底部 dock。 */}
      {!chatPage && chatShown && sessionId !== 0 && (
        <MainSessionDock>
          {/* 停靠栏（计划/进度/后台任务）：状态、关闭规则与入口判定见 chat/DockWork。 */}
          <DockWork sessionId={sessionId} cwd={cwd} ccSessionId={history ? history.ccSessionId ?? null : undefined} lead={leadState} leadTab={leadTab} items={items} history={history} loading={loading} returnFocusTo={promptInputRef} live={{ activity: turnActivityOf(tone), alive: history?.connected ?? false }} />
          <SideAnswers
            answers={sideQuestions.answers}
            spec={chatUi?.side_question}
            onRemove={sideQuestions.remove}
            onRetry={(text) => void sendPrompt({ prompt: text, attachments: [] })}
            promptInputRef={promptInputRef}
          />
          {/* 排队面板贴在输入框正上方（照 Orca）：排着的是还没发出的草稿，不放进对话流。 */}
          <QueuedPrompts
            sessionId={sessionId}
            items={queue.persistedQueueShown}
            busy={queue.queueBusy}
            heldByStop={queue.queueHeldByStop && tone !== "running"}
            // 交出去之后这家 CLI 怎么处理，就怎么说：下一步就读到 = 插进当前回合；运行中不收输入就不给钮。
            deliverLabel={sendMode === "unavailable" ? null : sendMode === "insert" ? t.chat.queueInsertNow : t.chat.queueDeliver}
            onDeliver={(item) => void send.deliverQueued(item)}
            onRetry={(item) => void promptQueueRetry(sessionId, item.id).then(() => queue.refreshPromptQueue()).catch((error) => setSendError(formatBackendError(error, t.locale)))}
            onRestore={(item) => {
              const text = item.draft.prompt;
              const files = queueAttachments(item.draft);
              composer.setOutgoing((current) => (current.trim() && text ? `${text}\n\n${current}` : current || text));
              setAttachments((current) => [...files.filter((file) => !current.some((kept) => kept.path === file.path)), ...current]);
              promptInputRef.current?.focus();
            }}
            onChanged={() => void queue.refreshPromptQueue().catch((error) => setSendError(formatBackendError(error, t.locale)))}
            onError={(error) => setSendError(formatBackendError(error, t.locale))}
          />
          {/* sessionId=0(远程未选会话)没有可发送的对象,composer 整体不渲染。 */}
          <ComposerFrame
            sessionId={sessionId}
            composeRef={composeRef}
            dirGone={dirGone}
            locked={composerLocked}
            expanded={composerExpanded}
            setExpanded={setComposerExpanded}
            promptLong={promptLong}
            compactChrome={compactChrome}
            showExternalViewerHint={externalViewersOnline && history?.ptyManaged === true && supersededTo == null && !composerGated}
            gates={{
              gates, superseded: supersededGate, dirGone: dirGoneGate, hasHistory: !!history,
              sendError, sending, provider, resumePicker: resumePermissionPicker,
            }}
            composerGated={composerGated}
            superseded={supersededTo != null}
            composer={composer}
            completion={completion}
            composerFiles={composerFiles}
            review={{
              comments: panelHost.reviewComments.list,
              onClear: panelHost.reviewComments.clear,
              onRestore: panelHost.reviewComments.restore,
              onInsert: () => composer.insertReviewComments(panelHost.reviewComments, cwd),
              onDismissFocus: () => promptInputRef.current?.focus({ preventScroll: true }),
            }}
            settingsNotice={{
              notice: sessionSettings.notice,
              deferred: !!sessionSettings.deferredRequest,
              cancel: () => void sessionSettings.cancelDeferred(),
            }}
            suggestion={composerSuggestion}
            running={tone === "running"}
            acceptSuggestion={acceptSuggestion}
            input={{
              composer, completion, promptInputRef, setSendError, pasteAttachments,
              disabled: composerGated || supersededTo != null,
              retiredGate, cardLock, needsTakeover,
              background: history?.background ?? false,
              running: tone === "running", sendMode, canInterrupt, hasDraft, sendPrompt, interruptAndSend,
              suggestion: composerSuggestion, acceptSuggestion, chatShown,
              approval: {
                folded: approvalFolded,
                canDeny: !!approvalModel?.live && approvalModel.state === "pending" && !!approvalModel.actions.deny && !resolvingApproval,
                confirmDeny: denyViaEsc,
                deny: () => decideCardApproval("deny"),
              },
              stop: {
                mode: stopMode, interrupting, approvalPresent: !!approval, terminalAttentionPresent: !!terminalAttention,
                armed: escInterruptArmed, setArmed: setEscInterruptArmed, interrupt: sendInterrupt,
              },
              t,
            }}
            actions={{ items: [
              addMenuComposeItem({
                phone: compactChrome,
                disabled: composerDisabled || retiredGate != null,
                entries: [
                  addFilesEntry(t, () => void chooseAttachments()),
                  addCommandEntry(t, { available: (chatUi?.slash_commands?.length ?? 0) > 0, blocked: prompt.trim().length > 0, run: () => insertIntoPrompt("/", true) }),
                  addMentionEntry(t, { available: !!chatUi?.attachment_mention, run: () => insertIntoPrompt("@") }),
                ],
              }),
              modeSwitcherComposeItem({
                ...modelMenu.modeSwitcher,
                sessionId, history, setHistory, provider, agentsForOptions, dynamicModeChoices,
                permissionOption, permissionChoiceOptions, resumePermission, setResumePermission, storedPermission,
                tone, dirGone, composerDisabled, sending, compactChrome, sessionSettings, changeMode, cycleToMode,
              }),
              contextMeterComposeItem({
                show: history?.contextPct != null || currentAgentDescriptor?.supports_context === false,
                pct: history?.contextPct ?? null, window: history?.contextWindow ?? null, t,
                usage: history?.tokenUsage ?? null,
                usageSupported: currentAgentDescriptor?.supports_token_usage !== false,
                onCompact: chatUi?.compact_command ? () => send.sendSlash(chatUi.compact_command!) : null,
                compactBlocked: tone === "running" || sending || composerDisabled,
              }),
              modelSelectComposeItem({
                ...modelMenu.modelSelect,
                history, chatUi, tone, agentDisplayName, effortBusy,
                cacheHint: timelineHasContent,
                composerDisabled, sessionSettings,
                goTerminal: () => setView("terminal"), compactChrome,
              }),
              sendButtonsComposeItem({
                send, composer, sending, canInterrupt, hasDraft, stopMode, cardLock, composerDisabled, promptInputRef, t,
              }),
            ] }}
            errorBar={{
              sessionId, sendError, sendErrorExit, setSendError, sending, gateShowsError,
              terminalAttention, terminalMenuOpen, menuWatching, modelProbing, modelPicking,
              io, send, modelMenu, composerFiles, remoteKeys, resumePermissionPicker, setView, promptInputRef, t,
            }}
            subagent={{
              shown: subagentStuck?.sid === sessionId,
              name: subagentStuck?.name ?? null,
              busy: sending,
              onBack: () => void retryLeaveSubagentView(),
            }}
            nativeDraftMoved={nativeDraft.moved}
            dismissNativeDraft={nativeDraft.dismiss}
            undoNotice={undoNotice}
            dismissUndo={() => setUndoNotice(false)}
            copyNotice={copyNotice?.text ?? null}
            t={t}
          />
        </MainSessionDock>
      )}
      </SubagentFocusProvider>
    </ChatWindowShell>
    {draftSaveNotice && (
      <div className="draft-save-toast" role="alert">
        <span>{draftSaveNotice}</span>
        <button type="button" className="icon-btn" aria-label={t.dialog.gotIt} onClick={() => setDraftSaveNotice(null)}>
          <Icon glyph={icClose} size={12} />
        </button>
      </div>
    )}
    </OpenItemContext.Provider>
    </ImageReplyContext.Provider>
    </ChatSessionContext.Provider>
    </DelegationEditors>
  );
}
