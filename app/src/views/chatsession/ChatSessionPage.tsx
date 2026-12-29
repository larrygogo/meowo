// 对话会话的主区域：只读日志条目的时间线、运行条、排队卡片、审批提问卡、计划与待办停靠栏、输入框。
// 分法取自 Orca NativeChatStructuredSession（MIT）：页面自己持有发送、排队、请求卡与设置的状态，
// 只读日志条目与会话事实，动作经 api.ts。窗口外壳（标题栏、侧栏、右侧面板、设置页）与草稿留在 ChatWindow，
// 两种会话共用；终端会话的主区域不经过这里。
// 渲染成片段挂在 .chat-main 下：卡片区的尺寸变量写在 overlay 的父容器上（useOverlayMetrics）。

import { useEffect, useLayoutEffect, useMemo, useRef, useState, type Dispatch, type MutableRefObject, type ReactNode, type SetStateAction, type UIEvent } from "react";
import { COMPACTING_ACTIVITY } from "../../activity";
import type { ModelSwitcher } from "../../features/modelMode/ModelSources";
import { agentName as apiAgentName, clearChatContext, continueChatTurn, historyTone, takeoverChatSession, undoChatTurn, type AgentDescriptor, type ChatHistory, type ChatUi, type SessionTone } from "../../api";
import { formatBackendError } from "../../i18n/errors";
import { useEarlierSentinel } from "../../features/timeline/useEarlierSentinel";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icClock } from "../../icons/glyphs.chat";
import { remoteUi } from "../../remoteMode";
import { openAgentUsage } from "../../settingsNav";
import { CardAnnouncer } from "../chat/cardAnnouncer";
import { chatFailureText } from "../chat/chatFailure";
import { WelcomePanel, type WelcomeInfo } from "../chat/WelcomePanel";
import { ChatActionsContext, type ChatActions } from "../chat/chatActions";
import { chatHostCommand, chatSlashRows, matchEffort, type ChatHostCommand, type ChatSlashRow } from "../chat/chatSlashCommands";
import { cardLockHint, composerCardLock } from "../chat/composerCardLock";
import { DockWork, type LeadTabLink } from "../chat/DockWork";
import { DelegationDock, type TasksLink } from "../../features/delegation/DelegationDock";
import type { SessionTasks } from "../../features/delegation/useSessionTasks";
import type { LeadTaskState } from "../chat/LeadPanel";
import { QueuedPrompts, queueAttachments } from "../chat/QueuedPrompts";
import { QuoteSelection } from "../chat/QuoteSelection";
import { ReviewBar } from "../chat/ReviewBar";
import type { ReviewComment } from "../chat/diffComments";
import { runningActivityView, RunningBar, SnakeSpinner, TurnAnnouncer, useCliStatusStore } from "../chat/RunningBar";
import { SendErrorExits, type SendErrorExit } from "../chat/SendErrorExits";
import { appConfirm } from "../../confirm";
import { runningPlaceholder } from "../chat/sendCopy";
import { SessionAliveContext, turnActivityOf } from "../chat/toolState";
import { TranscriptSearch } from "../chat/TranscriptSearch";
import { useOverlayMetrics } from "../chat/useOverlayMetrics";
import { bottomState, useStickToBottom } from "../chat/useStickToBottom";
import { useDismissKeyboardOnDrag } from "../chat/useDismissKeyboardOnDrag";
import { NewRowsContext, useNewRowsMarker } from "../chat/newRows";
import { UserMessageNav } from "../chat/UserMessageNav";
import { JumpToLatest } from "../chat/JumpToLatest";
import { ChatComposer, type ComposerDraft } from "./ChatComposer";
import { chatSettingsComposeItem } from "../../features/modelMode/composeBarItems";
import {
  journalCompacting, journalUnseenKind, journalDockFacts, journalHasOutput, journalLiveTool, journalNavEntries,
  journalPromptHistory, journalShowsAnything, journalTurnStartedAt,
} from "./journalFacts";
import { JournalTranscript } from "./JournalTranscript";
import type { TaskUpdateCache } from "../../chat/transcriptTodos";
import type { JournalItem } from "../../generated/contracts/JournalItem";
import { RequestDock, type RequestDockHandle, type RequestDockState } from "./RequestDock";
import { ChatTextZoom } from "../chat/ChatTextZoom";
import { SubagentFocusContext, SubagentFocusedPane, SubagentViewBar, useSubagentFocusState } from "../chat/SubagentFocus";
import { useChatSend } from "./useChatSend";
import { useChatSettings } from "./useChatSettings";
import type { JournalState } from "./useJournal";

export type ChatPageDraft = ComposerDraft & {
  uploading?: boolean;
  /** 发出去的原文：引用小框拼成 `> ` 引用块放在正文前面（joinComposerQuotes）。 */
  outgoing: string;
  /** 发出去了：清掉这份草稿（期间又改过的不动）。 */
  clearSent: (sent: { prompt: string; attachments: ComposerDraft["attachments"] }) => void;
  /** 排队卡片的「放回输入框」。 */
  restore: (prompt: string, attachments: ComposerDraft["attachments"]) => void;
  quote: (text: string) => void;
  fill: (text: string) => void;
};

type Props = {
  sessionId: number;
  history: ChatHistory | null;
  setHistory: Dispatch<SetStateAction<ChatHistory | null>>;
  journal: JournalState;
  /** 会话主回合的状态（historyTurnTone）。 */
  tone: SessionTone;
  chatUi: ChatUi | null;
  provider: string | null;
  cwd: string | null;
  agents: AgentDescriptor[] | null;
  agentName: string | null;
  draft: ChatPageDraft;
  sendError: string;
  sendErrorExit: SendErrorExit | null;
  setSendError: (message: string, exit?: SendErrorExit | null) => void;
  phone: boolean;
  /** 设置页、新建会话页盖在上面时为 false：卡片不抢数字键和 Esc。 */
  active: boolean;
  foldTurns: boolean;
  searchOpen: boolean;
  onCloseSearch: () => void;
  /** 一条都没有时的欢迎面板（起手提示、命令）；没有就只说一句还没有内容。 */
  welcome: WelcomeInfo | null;
  onPickStarter: (text: string) => void;
  lead: LeadTaskState;
  leadTab: LeadTabLink | null;
  tasks: SessionTasks | null;
  tasksLink: TasksLink;
  /** 把一句话写进输入框，由用户自己发。 */
  onInsertPrompt: (text: string) => void;
  /** 目录已删：只读回看，输入区换成说明。 */
  dirGone: ReactNode | null;
  /** 已被接替：只读，给去链尾的出口。 */
  superseded: ReactNode | null;
  /** 换到另一条会话（/clear 后的新会话、分叉）。 */
  onReset: (sessionId: number) => void;
  /** 对话会话之间切换时保留各自的阅读位置（子会话往返也走同一张表）。 */
  scrollPositions?: MutableRefObject<Map<number, number>>;
  onFork: () => Promise<boolean>;
  /** 对话进程打不开时能分叉的家给「在终端中继续」。 */
  onForkToTerminal?: () => void;
  onResume: () => void;
  onUsage: () => void;
  onNewSession: () => void;
  modelButtonRef: MutableRefObject<HTMLButtonElement | null>;
  permissionButtonRef: MutableRefObject<HTMLButtonElement | null>;
  starred?: { id: string; label: string; detail: string }[];
  switcher?: ModelSwitcher;
  onPickOther?: (id: string) => void;
  /** 外壳的模型市场选中了这家的模型：交给这里的设置。 */
  pickModelRef: MutableRefObject<((id: string) => void) | null>;
  /** Diff 行评论条（可选：接入后在输入框上方展示清空/撤销/插入，补齐有写无发闭环）。 */
  review?: {
    comments: readonly ReviewComment[];
    onClear: () => void;
    onRestore: (list: readonly ReviewComment[]) => void;
    onInsert: () => void;
  };
};

/** 还没有日志时的空列表：引用固定，滚动跟随不至于每次渲染都当成换了内容。 */
const journalRowId = (item: JournalItem) => item.id;
const journalRowStamp = (item: JournalItem) => item.createdAt;
const NO_JOURNAL: JournalItem[] = [];

export function ChatSessionPage(props: Props) {
  const {
    sessionId, history, setHistory, journal, tone, chatUi, provider, cwd, agents, agentName, draft,
    sendError, sendErrorExit, setSendError, phone, active, foldTurns, searchOpen, onCloseSearch,
  } = props;
  const t = useT();
  const list = journal.list;
  // 没有日志的对话会话（读日志游标失败等少见情形）按空会话显示，不一直转圈。
  const ready = (journal.ready && list !== null) || (history !== null && !history.journal);
  // 页面级功能（滚动跟随、运行条、导航、停靠栏）和时间线一样直接读日志条目（见 journalFacts）。
  const entries = list ?? NO_JOURNAL;
  const shown = entries;
  const showsAnything = useMemo(() => journalShowsAnything(entries), [entries]);
  const running = tone === "running" || journal.turnRunning;
  const switching = props.switcher?.switching === true;

  const sessionRef = useRef(sessionId);
  sessionRef.current = sessionId;

  const send = useChatSend({
    sessionId,
    history,
    running,
    turnRunning: journal.turnRunning,
    turnRunningRef: journal.turnRunningRef,
    onError: (message, fallback) => setSendError(message, fallback ? { actions: [fallback] } : null),
    // 手机上同样给：远程桥已放行 continue_in_terminal，转过去是手机的终端画面（2026-12-05）。
    reopenFallback: props.onForkToTerminal && chatUi?.fork
      ? { label: t.chat.continueInTerminal, run: () => { setSendError(""); props.onForkToTerminal?.(); } }
      : null,
  });
  const settings = useChatSettings({
    switching,
    sessionId, history, setHistory, tone, chatUi, provider, cwd, agents,
    setSendError: (message) => setSendError(message),
    moveTo: props.onReset,
  });

  props.pickModelRef.current = settings.pickModel;

  // 对话进程报的失败（回合出错、未登录、服务商拒绝、会话占用）显示在输入框下的错误条；同一条只上屏一次。
  // 动作按钮严格按协议声明的能力（chatContinue / chatTakeover）与失败类型提供，不按 Agent 名字分支。
  const shownFailureRef = useRef<{ session: number; seq: number } | null>(null);
  const failure = history?.acpFailure ?? null;
  useEffect(() => {
    if (!failure || !agents) return;
    const seen = shownFailureRef.current;
    if (seen && seen.session === sessionId && seen.seq === failure.seq) return;
    shownFailureRef.current = { session: sessionId, seq: failure.seq };
    const actions: { label: string; run: () => void }[] = [];
    if (failure.kind === "auth" && !remoteUi()) {
      // 登录与多账号都在 accounts 页；openAgentSettings 落到无登录钮的 account 页。
      actions.push({ label: t.chat.acpFailureLogin, run: () => { if (provider) openAgentUsage(provider); } });
    }
    if (history?.chatTakeover && /40931|占用|occupied/i.test(failure.message)) {
      actions.push({
        label: t.chat.acpFailureTakeover,
        run: () => {
          void takeoverChatSession(sessionId)
            .then(() => {
              setSendError("");
              if (history?.chatContinue) return continueChatTurn(sessionId);
            })
            .catch((error) => setSendError(formatBackendError(error, t.locale)));
        },
      });
    }
    if (history?.chatContinue && failure.kind !== "auth") {
      actions.push({
        label: t.chat.acpFailureContinue,
        run: () => {
          void continueChatTurn(sessionId)
            .then(() => setSendError(""))
            .catch((error) => setSendError(formatBackendError(error, t.locale)));
        },
      });
    }
    setSendError(
      chatFailureText(failure, apiAgentName(agents, provider ?? ""), t),
      actions.length > 0 ? { actions } : null,
    );
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 按失败序号上屏一次，文案取当下
  }, [failure?.seq, sessionId, agents]);

  // 斜杠列表：Meowo 自己执行的几条 + Agent 报的目录。切模式的命令由插件声明；把那一栏固定在启动时的不列。
  const slash: ChatSlashRow[] | null = history
    ? chatSlashRows(history.acpCommands, {
      modes: history.coordinator ? [] : (chatUi?.chat_host_commands.modes ?? []).filter((mode) => !(history.acpFixedModes ?? []).includes(mode.option)),
      fork: history.acpFork && !history.coordinator,
      effort: !!settings.effortMenu,
      compact: chatUi?.compact_command === "/compact",
      undo: history.chatUndo,
      usage: !remoteUi() && (chatUi?.chat_host_commands.usage ?? false),
      fallback: chatUi?.slash_commands,
      text: {
        model: t.chat.chatSlashModel,
        effort: t.chat.chatSlashEffort,
        modes: { plan: t.chat.chatSlashPlan, default: t.chat.chatSlashDefault },
        clear: t.chat.chatSlashClear,
        compact: t.chat.chatSlashCompact,
        fork: t.chat.chatSlashFork,
        undo: history.chatUndoScope === "workspace" ? t.chat.chatSlashUndoFiles : t.chat.chatSlashUndo,
        resume: t.chat.chatSlashResume,
        usage: t.chat.chatSlashUsage,
      },
    })
    : null;

  // 卡片区：等待中的审批、提问卡（日志驱动，见 RequestDock）。有卡在等时发送先拦并说明（chat/composerCardLock）。
  const dockRef = useRef<RequestDockHandle>(null);
  const [dockState, setDockState] = useState<RequestDockState>({ approval: false, question: false });
  useEffect(() => { setDockState({ approval: false, question: false }); }, [sessionId]);
  const cardLock = composerCardLock({
    terminalCard: null,
    brokerApproval: dockState.approval,
    brokerQuestion: dockState.question,
    pendingReview: history?.pendingReview && history.pendingReview !== "gate" ? history.pendingReview : null,
    terminalMenuOpen: false,
    reportedBlocked: history?.screenBlockedKind ?? null,
  });
  const sendBlocked = draft.uploading ? t.chat.uploadPending : cardLock.send ? cardLockHint(cardLock, t) || t.chat.cardLockPrompt : null;

  const runHostCommand = async (host: { command: ChatHostCommand; name: string; args: string; mode?: { option: string; choice: string } }): Promise<"handled" | "failed" | "none"> => {
    const { name } = host;
    const sid = sessionId;
    switch (host.command) {
      case "model": {
        // Agent 还没报模型（进程刚起、清单还在拉）时不开空菜单，留着草稿说明一句。
        if (settings.models.length === 0) { setSendError(t.chat.chatSlashNoModels); return "failed"; }
        if (!host.args) { setSendError(""); props.modelButtonRef.current?.click(); return "handled"; }
        const wanted = host.args.toLowerCase();
        const entry = settings.models.find((model) => model.id.toLowerCase() === wanted || model.label.toLowerCase() === wanted);
        if (!entry) { setSendError(t.chat.chatSlashNoModel(host.args)); return "failed"; }
        setSendError("");
        settings.pickModel(entry.id);
        return "handled";
      }
      case "effort": {
        if (!settings.effortMenu) { setSendError(t.chat.chatSlashNoEffort); return "failed"; }
        if (!host.args) { setSendError(""); props.modelButtonRef.current?.click(); return "handled"; }
        const level = matchEffort(settings.effortMenu.levels, host.args);
        if (!level) { setSendError(t.chat.chatSlashNoEffortLevel(host.args, settings.effortMenu.levels.join(", "))); return "failed"; }
        setSendError("");
        settings.pickEffort(level);
        return "handled";
      }
      case "mode": {
        // 带参数的 `/plan 说明` 不归 Meowo：原样发给 Agent。
        if (host.args || !host.mode) return "none";
        setSendError("");
        settings.settings.request({ modes: { [host.mode.option]: host.mode.choice }, label: name });
        return "handled";
      }
      case "fork":
      case "resume":
      case "usage": {
        if (host.args) { setSendError(t.chat.chatSlashNoArgs(name)); return "failed"; }
        if (host.command === "fork") {
          if (running) { setSendError(t.chat.chatSlashBusy(name)); return "failed"; }
          setSendError("");
          if (!await props.onFork()) return "failed";
        } else if (host.command === "resume") {
          setSendError("");
          props.onResume();
        } else {
          if (remoteUi()) return "none";
          setSendError("");
          props.onUsage();
        }
        return "handled";
      }
      case "clear": {
        if (host.args) { setSendError(t.chat.chatSlashNoArgs(name)); return "failed"; }
        if (running) { setSendError(t.chat.chatSlashBusy(name)); return "failed"; }
        send.setSending(true);
        setSendError("");
        try {
          const next = await clearChatContext(sid);
          if (sessionRef.current !== sid) return "failed";
          props.onReset(next);
        } catch (error) {
          if (sessionRef.current === sid) setSendError(formatBackendError(error, t.locale));
          return "failed";
        } finally {
          if (sessionRef.current === sid) send.setSending(false);
        }
        return "handled";
      }
      case "undo": {
        if (host.args) { setSendError(t.chat.chatSlashNoArgs(name)); return "failed"; }
        if (running) { setSendError(t.chat.chatSlashBusy(name)); return "failed"; }
        send.setSending(true);
        setSendError("");
        try {
          // 老宿主只声明能撤回，影响范围不明时也先确认。取消不唤醒已停止的进程。
          if (history?.chatUndoScope !== "conversation") {
            const confirmed = await appConfirm(t.chat.chatUndoFilesConfirm, {
              title: t.chat.undoTitle, danger: true, confirmLabel: t.chat.undoConfirmLabel,
            });
            if (!confirmed || sessionRef.current !== sid) return "failed";
          }
          await send.ensureOpen(sid);
          if (sessionRef.current !== sid) return "failed";
          await undoChatTurn(sid);
        } catch (error) {
          if (sessionRef.current === sid) setSendError(formatBackendError(error, t.locale));
          return "failed";
        } finally {
          if (sessionRef.current === sid) send.setSending(false);
        }
        return "handled";
      }
      case "compact": {
        if (running) { setSendError(t.chat.chatSlashBusy(name)); return "failed"; }
        return "none";
      }
    }
  };

  const submit = async (interrupt = false) => {
    const sent = { prompt: draft.outgoing, attachments: draft.attachments };
    const bare = sent.prompt.trim();
    if ((!bare && sent.attachments.length === 0) || send.sending || switching) return;
    if (sendBlocked) { setSendError(sendBlocked); return; }
    if (sent.attachments.length === 0 && slash) {
      const host = chatHostCommand(bare, slash);
      // 手敲和菜单看同一份目录。保留 Agent 上报的原生命令，未开放的入口不偷发成普通提示。
      const command = bare.split(/\s+/, 1)[0].toLowerCase();
      if (!host && !slash.some((row) => row.name.toLowerCase() === command)) {
        if (command === "/undo") { setSendError(t.chat.chatSlashNoUndo); return; }
        if (command === "/fork") { setSendError(t.chat.chatSlashNoFork); return; }
        if (command === "/compact" || command === "/effort") {
          if (!history?.acp) void send.ensureOpen().catch(() => {});
          const loading = !history?.acp || !chatUi;
          setSendError(loading ? t.chat.chatSlashAwaiting
            : command === "/compact" ? t.chat.chatSlashNoCompact : t.chat.chatSlashNoEffort);
          return;
        }
      }
      // 分叉、清空自己启动新进程，重开原会话会抢占同一个原生会话。
      if (!history?.acp && host?.command !== "undo" && host?.command !== "fork" && host?.command !== "clear") {
        void send.ensureOpen().catch(() => {});
      }
      if (host) {
        // 用返回值而不是 sendErrorRef 判成败：同一微任务里 React 尚未重渲染，读 ref 会拿到旧错误态。
        const outcome = await runHostCommand(host);
        if (outcome !== "none") {
          // 出错时草稿留着（错误条上说原因），做成了才清。
          if (outcome === "handled") draft.clearSent(sent);
          return;
        }
      }
    }
    setSendError("");
    const handed = interrupt && running ? await send.interruptAndSend(sent) : await send.send(sent);
    if (handed) draft.clearSent(sent);
  };

  // 出错卡「继续」、检查卡「让 AI 重跑」这些消息里的动作。对话撤回由上面的 /undo 处理。
  const sendRef = useRef(send.send);
  sendRef.current = send.send;
  const fillRef = useRef(draft.fill);
  fillRef.current = draft.fill;
  const newSessionRef = useRef(props.onNewSession);
  newSessionRef.current = props.onNewSession;
  const chatActions = useMemo<ChatActions>(() => ({
    sendText: (text) => sendRef.current({ prompt: text, attachments: [] }),
    newSession: () => newSessionRef.current(),
    fillPrompt: (text) => fillRef.current(text),
  }), []);

  // 滚动：跟着最新消息、回到最新与未读数（chat/useStickToBottom），卡片区尺寸回写（chat/useOverlayMetrics）。
  const subagentFocus = useSubagentFocusState({ sessionId, active, enabled: !phone });
  const viewingSubagent = !!subagentFocus?.activeId;
  const mainVisible = active && !viewingSubagent;
  const scrollRef = useRef<HTMLDivElement>(null);
  const restoringScrollRef = useRef(false);
  const overlayRef = useRef<HTMLDivElement>(null);
  // 时间线视图：吸底、未读数、新消息分隔线共用（未读按回复数，见 chat/unseen.ts）。
  const rowsView = useMemo(() => ({ items: entries, idOf: journalRowId, kind: journalUnseenKind, stampOf: journalRowStamp }), [entries]);
  const { followRef, touchingRef, atBottom, setAtBottom, onScroll, jumpToLatest, resetForSession, revealAt, unseenCount } =
    useStickToBottom({ scrollRef, visible: mainVisible, view: rowsView });
  // 手机上键盘弹着时拖动对话就收键盘。
  useDismissKeyboardOnDrag(scrollRef);
  // layout 而不是普通 effect：下面的「新消息」分隔线要在复位之后才把视口停到线上，普通 effect 晚于它，
  // 会把刚停好的位置重新打开跟随、钉回底部。
  useLayoutEffect(() => {
    resetForSession();
    if (!active || !ready) return;
    const saved = props.scrollPositions?.current.get(sessionId);
    const node = scrollRef.current;
    if (saved === undefined || !node) return;
    const restore = () => {
      const current = scrollRef.current;
      if (!current) return;
      const max = Math.max(0, current.scrollHeight - current.clientHeight);
      const top = Math.min(saved, max);
      const behavior = current.style.scrollBehavior;
      current.style.scrollBehavior = "auto";
      current.scrollTop = top;
      current.style.scrollBehavior = behavior;
      // 让吸底 hook 同步 follow / lastScrollTop，避免返回父会话后下一条回复把用户
      // 从原来的阅读位置拉回末尾。第二帧处理日志异步补齐后的内容高度。
      current.dispatchEvent(new Event("scroll", { bubbles: true }));
      // onScroll 会把当前（可能因内容尚未补齐而被 clamp 的）值写回记忆表。
      // 保留用户原来的目标值，后续帧才能在内容高度稳定后再次落回原位。
      props.scrollPositions?.current.set(sessionId, saved);
    };
    let frames = 0;
    let frame = 0;
    restoringScrollRef.current = true;
    const keepPosition = () => {
      // 用户在恢复期间主动滚动时，onScroll 会改写记忆值，立即让路。
      if (!restoringScrollRef.current || props.scrollPositions?.current.get(sessionId) !== saved) return;
      restore();
      if (frames++ < 40) frame = requestAnimationFrame(keepPosition);
    };
    keepPosition();
    const settle = window.setTimeout(() => {
      if (props.scrollPositions?.current.get(sessionId) === saved) restore();
      restoringScrollRef.current = false;
    }, 800);
    return () => { cancelAnimationFrame(frame); window.clearTimeout(settle); restoringScrollRef.current = false; };
  }, [active, ready, props.scrollPositions, resetForSession, sessionId]);
  // 离开期间的新消息：回来停在第一条上并画分隔线（chat/newRows.tsx），口径同未读数。
  const newRows = useNewRowsMarker({ memoryKey: `chat:${sessionId}`, view: rowsView, visible: active, scrollRef, reveal: revealAt });
  useOverlayMetrics({ overlayRef, scrollRef, followRef, touchingRef });

  // 前插历史后保持当前看的那一行不动；加载失败时在顶部露出重试。
  const [loadingEarlier, setLoadingEarlier] = useState(false);
  const [earlierError, setEarlierError] = useState(false);
  useEffect(() => {
    setLoadingEarlier(false);
    setEarlierError(false);
  }, [sessionId]);
  const loadEarlier = async () => {
    if (loadingEarlier) return;
    const sid = sessionId;
    setLoadingEarlier(true);
    setEarlierError(false);
    try {
      await journal.loadEarlier();
      if (sessionRef.current !== sid) return;
      // 等历史返回再量，保留请求期间从目录跳转后的阅读位置。
      const el = scrollRef.current;
      const distance = el ? el.scrollHeight - el.scrollTop : 0;
      // 只有原本贴底时才放宽误差，否则短首屏刚上翻就会被拉回底部。
      const wasFollowing = followRef.current;
      // 跳过一次自动吸底，否则用户会被弹回最新消息；落位后按位置重算吸底状态（同终端会话的做法）。
      followRef.current = false;
      requestAnimationFrame(() => {
        if (sessionRef.current !== sid) return;
        const node = scrollRef.current;
        if (!node || node !== el) return;
        // 保位是程序化定位：必须瞬移，smooth 会把「保持原位」动画成一次上下滑动。
        const behavior = node.style.scrollBehavior;
        node.style.scrollBehavior = "auto";
        node.scrollTop = node.scrollHeight - distance;
        node.style.scrollBehavior = behavior;
        const { near, follow } = bottomState(node, wasFollowing, true);
        followRef.current = follow;
        setAtBottom(near);
      });
    } catch {
      if (sessionRef.current === sid) setEarlierError(true);
    } finally {
      if (sessionRef.current === sid) setLoadingEarlier(false);
    }
  };
  const sentinelRef = useEarlierSentinel({
    scrollRef, followRef, loadEarlier, enabled: active && journal.hasMore && !loadingEarlier && !earlierError,
  });

  // 运行条：压缩中的说法顶替首行；次行是还没回执的那一步工具调用。
  const cliStatusStore = useCliStatusStore();
  const compacting = useMemo(() => journalCompacting(entries), [entries]) || history?.currentActivity === COMPACTING_ACTIVITY;
  const liveTool = useMemo(() => journalLiveTool(entries, t), [entries, t]);
  const runningActivity = compacting ? null
    : liveTool ?? (history?.currentActivity ? runningActivityView(history.currentActivity, t.chat.compacting, t.chat.running) : null);
  const hasOutput = useMemo(() => journalHasOutput(entries), [entries]);
  // 主回合停了、后台还有活（后台子代理，或只剩后台命令）：时间线末尾交代一句，口径同终端会话那条
  // （ChatWindow 的 backgroundOnly / shellOnly）。此前对话会话页没有这一句，回合一停看上去就像全都结束了，
  // 只能切去终端才看得出后台还在跑（2026-12-05 手机实拍）。
  const sessionWideTone = historyTone(history);
  const shellOnly = sessionWideTone === "background" && tone === "waiting";
  const backgroundOnly = !running && ((sessionWideTone === "running" && tone === "waiting") || shellOnly);
  const runningSinceRef = useRef<number | null>(null);
  if (!running) runningSinceRef.current = null;
  else runningSinceRef.current ??= Date.now();
  const turnStartedAt = useMemo(() => journalTurnStartedAt(entries), [entries]);
  const navEntries = useMemo(() => journalNavEntries(entries), [entries]);
  // 停靠栏：任务清单的 TaskUpdate 解析按条目 id 缓存（同终端会话 DockWork 里那份的理由），换会话整只丢。
  const dockActivity = turnActivityOf(tone);
  const dockAlive = history?.connected ?? false;
  const dockLive = useMemo(() => ({ activity: dockActivity, alive: dockAlive }), [dockActivity, dockAlive]);
  const taskUpdateCacheRef = useRef<TaskUpdateCache>(new Map());
  useEffect(() => { taskUpdateCacheRef.current = new Map(); }, [sessionId]);
  const dockEntries = journal.dockList ?? entries;
  const dockFacts = useMemo(() => journalDockFacts(dockEntries, dockLive, taskUpdateCacheRef.current), [dockEntries, dockLive]);

  // ↑ 取回的历史：自己发过的消息正文（规则见 journalPromptHistory）。
  const userHistory = useMemo(() => journalPromptHistory(entries), [entries]);

  const sendMode = send.queuesMidTurn ? "queue"
    : history?.chatMidTurnDelivery === "currentTurn" ? "insert" : "handoff";
  const placeholder = running
    ? runningPlaceholder(t, sendMode, { canInterrupt: true, remote: remoteUi() })
    : remoteUi() ? t.chat.inputPlaceholderRemote : t.chat.inputPlaceholder;
  const queueHeld = send.heldByStop && !running;
  const gated = props.dirGone !== null || props.superseded !== null;
  const notice = settings.settings.notice;

  return (
    <SubagentFocusContext.Provider value={subagentFocus}>
    <ChatActionsContext.Provider value={chatActions}>
      <SubagentViewBar />
      <main className="chat-scroll" ref={scrollRef}
        onWheel={() => { restoringScrollRef.current = false; }}
        onTouchStart={() => { restoringScrollRef.current = false; }}
        // Scrollbar dragging does not reliably emit wheel/touch events. Any pointer
        // interaction is an explicit handoff to the user, so the restore loop must
        // stop before a native scrollbar move can be pulled back.
        onPointerDown={() => { restoringScrollRef.current = false; }}
        onScroll={(event: UIEvent<HTMLDivElement>) => {
        if (!event.currentTarget.hidden && !restoringScrollRef.current) props.scrollPositions?.current.set(sessionId, event.currentTarget.scrollTop);
        onScroll();
      }} hidden={!mainVisible}>
        {mainVisible && <QuoteSelection root={scrollRef} onQuote={draft.quote} />}
        {!ready ? (
          <div className="chat-loading" role="status"><span className="chat-model-spinner" aria-hidden="true" /><span>{t.chat.loadingConversation}</span></div>
        ) : shown.length === 0 && !running ? (
          <div className="chat-empty">{props.welcome
            ? <WelcomePanel info={props.welcome} commands={(slash ?? []).map((command) => command.name)} mention={chatUi?.attachment_mention ?? false} onPick={props.onPickStarter} />
            : t.chat.empty}</div>
        ) : <>
          {journal.hasMore && <>
            <div ref={sentinelRef} className="chat-earlier-sentinel" aria-hidden="true" />
            {loadingEarlier && <div className="chat-load-earlier is-loading" role="status">{t.chat.loadingEarlier}</div>}
            {earlierError && !loadingEarlier && (
              <div className="chat-load-earlier" role="status">
                <span className="chat-send-error">{t.chat.loadEarlierFailed}</span>
                <button type="button" onClick={() => void loadEarlier()}>{t.chat.retryNow}</button>
              </div>
            )}
          </>}
          <SessionAliveContext.Provider value={history?.connected ?? false}>
            <NewRowsContext.Provider value={newRows.id}>
              <JournalTranscript sessionId={sessionId} items={shown} activity={turnActivityOf(tone)} foldTurns={foldTurns} />
            </NewRowsContext.Provider>
          </SessionAliveContext.Provider>
          <JumpToLatest atBottom={atBottom} running={running} unseenCount={unseenCount} onJump={jumpToLatest} />
        </>}
        <TurnAnnouncer running={ready && running} sessionId={sessionId} compacting={compacting} />
        <CardAnnouncer />
        {ready && running && (
          <RunningBar
            store={cliStatusStore}
            turnStartedAt={turnStartedAt ?? runningSinceRef.current}
            override={compacting ? t.chat.compacting : null}
            fallbackVerb={hasOutput ? t.chat.working : t.chat.requesting}
            activity={runningActivity}
          />
        )}
        {ready && backgroundOnly && (
          <div className="chat-running is-background">
            <div className="chat-running-line">
              {/* 只剩后台命令时不转圈、不计时：模型没在干活。 */}
              {!shellOnly && <SnakeSpinner />}
              <span className="chat-running-verb">{shellOnly ? t.chat.backgroundShellOnlyRunning : t.chat.backgroundOnlyRunning}</span>
            </div>
          </div>
        )}
        <div className="chat-overlay-spacer" aria-hidden="true" />
      </main>
      <SubagentFocusedPane active={active} />
      <ChatTextZoom scrollRef={scrollRef} active={mainVisible} />
      {searchOpen && mainVisible && ready && showsAnything && <TranscriptSearch scrollRef={scrollRef} onClose={onCloseSearch} />}
      {mainVisible && ready && showsAnything && (
        <UserMessageNav entries={navEntries} scrollRef={scrollRef}
          history={{ hasEarlier: journal.hasMore, loadingEarlier, earlierError, loadEarlier }} />
      )}
      <div ref={overlayRef} className={"chat-approval-overlay" + ((dockState.approval || dockState.question) && active ? " is-active" : "")}>
        <RequestDock
          ref={dockRef}
          sessionId={sessionId}
          journal={list}
          returnFocusTo={draft.inputRef}
          active={active}
          dirs={cwd ? [cwd] : []}
          onError={(message) => setSendError(message)}
          onState={setDockState}
        />
      </div>
      {/* 主会话底栏（停靠条/排队/输入）在子任务视图下整块隐藏：避免主会话的「N 个子任务」被误看成子任务的子任务。 */}
      <div className="chat-dock" hidden={viewingSubagent}>
        {active && <DelegationDock tasks={props.tasks} link={props.tasksLink} coordinator={!!history?.coordinator} />}
        <DockWork sessionId={sessionId} cwd={cwd} ccSessionId={history ? history.ccSessionId ?? null : undefined} lead={props.lead} leadTab={props.leadTab}
          facts={dockFacts} history={history} loading={!ready} returnFocusTo={draft.inputRef}
          live={dockLive} workers={active ? props.tasks : null} onOpenWorker={props.tasksLink.onOpen} onInsertPrompt={props.onInsertPrompt} />
        {/* 排队面板贴在输入框正上方（照 Orca）：排着的是还没发出的草稿，不放进对话流。 */}
        <QueuedPrompts
          sessionId={sessionId}
          items={send.queue}
          busy={send.queueBusy}
          heldByStop={queueHeld}
          // 回合在跑、Agent 不收回合中途的输入（Kimi、Antigravity 等走 ACP 的）：钮是「中断并处理」，
          // 停掉当前回合后排着的按先后发出；其余时候直接交给 Agent。
          deliverLabel={send.queuesMidTurn && running ? t.chat.interjectNow : t.chat.queueDeliver}
          onDeliver={(item) => void (send.queuesMidTurn && running ? send.interruptAndRelease() : send.deliver(item))}
          onRetry={send.retryQueued}
          onRestore={(item) => { draft.restore(item.draft.prompt, queueAttachments(item.draft)); draft.inputRef.current?.focus(); }}
          onChanged={() => void send.refreshQueue().catch((error) => setSendError(formatBackendError(error, t.locale)))}
          onError={(error) => setSendError(formatBackendError(error, t.locale))}
        />
        {props.dirGone ?? <ChatComposer
          sessionId={sessionId}
          draft={draft}
          slash={slash}
          cwd={cwd}
          mention={chatUi?.attachment_mention ?? false}
          history={userHistory}
          placeholder={placeholder}
          disabled={gated}
          sending={send.sending || switching}
          canInterrupt={running}
          interrupting={send.interrupting}
          sendBlocked={sendBlocked}
          phone={phone}
          onSubmit={() => void submit()}
          onInterrupt={() => void send.interrupt()}
          onInterruptSubmit={() => void submit(true)}
          onEscEmpty={() => dockRef.current?.escFromComposer() ?? false}
          onTyping={() => { if (sendError) setSendError(""); }}
          above={<>
            {props.review && (
              <ReviewBar
                key={sessionId}
                comments={props.review.comments}
                onClear={props.review.onClear}
                onRestore={props.review.onRestore}
                onInsert={props.review.onInsert}
                onDismissFocus={() => draft.inputRef.current?.focus()}
              />
            )}
            {props.superseded}
            {notice && (settings.settings.deferredRequest ? (
              <div className="chat-deferred" role="status" data-tip={t.chat.settingsDeferredTip}>
                <Icon glyph={icClock} size={12} className="chat-deferred-icon" />
                <span className="chat-deferred-text">{notice}</span>
                <button type="button" className="chat-deferred-cancel" onClick={() => void settings.settings.cancelDeferred()}>{t.chat.settingsDeferredCancel}</button>
              </div>
            ) : <div className="chat-send-error" role="status"><span>{notice}</span></div>)}
          </>}
          barItems={[chatSettingsComposeItem({
            settings,
            history,
            chatUi,
            tone,
            agentName,
            disabled: gated,
            sending: send.sending || switching,
            phone,
            modelButtonRef: props.modelButtonRef,
            permissionButtonRef: props.permissionButtonRef,
            starred: props.starred,
            switcher: props.switcher,
            onPickOther: props.onPickOther,
            onCompact: chatUi?.compact_command
              ? () => { setSendError(""); void send.send({ prompt: chatUi.compact_command!, attachments: [] }); }
              : null,
          })]}
          below={sendError ? <div className="chat-send-error">
            <span role="alert">{sendError}</span>
            <SendErrorExits
              key={sendError}
              // 对话会话没有终端视图：剥掉 terminal 标记，避免渲染注定无效的「去终端」按钮。
              exit={sendErrorExit?.terminal ? { ...sendErrorExit, terminal: false } : (sendErrorExit ?? {})}
              sessionId={sessionId}
              onGoTerminal={() => {}}
              onDismiss={() => setSendError("")}
              focusComposer={() => draft.inputRef.current?.focus()}
            />
          </div> : null}
        />}
      </div>
    </ChatActionsContext.Provider>
    </SubagentFocusContext.Provider>
  );
}
