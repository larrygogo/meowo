// 发送管线：发送守卫与发送锁 / 中断锁、正文消息（先上屏再按会话串行写进终端）、原生贴图、排队投递与自动投递、
// 失败气泡的重发 / 放回、中断后发送、只中断、撤回（useUndo）、第一句话与交接注入（useHandoffInjection）。
// 代码原样搬自 ChatWindow，行为不变；写终端、等就绪、接管来自 features/terminalIo。
// 在 ChatWindow 原来 withSendGuard 那段的位置调用：中间的 effect（补认领、注入、自动投递、回执对账、中断兜底）
// 与原来一样按这个顺序注册，前后都没有夹别的 effect。
// 发送锁、中断锁登记在 sessionScope：换会话时随 sessionScope.reset() 作废（原来在 resetTo 里紧挨着手工置空）。
import { useMemo, useRef, type Dispatch, type MutableRefObject, type RefObject, type SetStateAction } from "react";
import { settleDelivery, useAutoDelivery } from "./queueDelivery";
import {
  clipboardRestore, clipboardSetImage, getChatHistory, historyTurnTone, managedTerminalSnapshot, openNewSessionWindow,
  managedTerminalScreen, promptQueueClaim, promptQueueEnqueue, promptQueueRelease, sendBackgroundPrompt, writeManagedTerminal,
  type ChatHistory, type ChatItem, type ChatUi, type PendingApproval, type QueuedPromptDto, type RuntimeRequest,
} from "../../api";
import type { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { unquotePath } from "../../paths";
import { remoteUi } from "../../remoteMode";
import type { AttentionGrammar, TerminalAttention } from "../../terminalAttention";
import type { ChatActions } from "../../views/chat/chatActions";
import { logChatEvent } from "../../views/chat/chatDiag";
import { cardLockHint, lockForPendingReview } from "../../views/chat/composerCardLock";
import { promptWithAttachments, type Attachment } from "../../views/chat/drafts";
import type { useNativeDraft } from "../../views/chat/nativeDraft";
import { anchorFrom, outgoingStore, type PromptAck } from "../../views/chat/outgoingPrompts";
import { queueAttachments } from "../../views/chat/QueuedPrompts";
import { slashSendAvailability } from "../../views/chat/availability";
import { useSessionRef, useSessionState, type SessionScope } from "../../views/chat/sessionScope";
import { leaveSubagentView } from "../../views/chat/subagentView";
import { pasteImagesNatively, useInterrupt, writeInterruptKeys } from "../../views/chat/terminalInput";
import { clearPartialImageDraft, createSendQueue, IMAGE_PASTE_LANDING_POLLS, LATE_IMAGE_GRACE_MS, RESUME_VERIFY_WINDOW_MS, type SubmitInput } from "../../views/chat/terminalSubmit";
import { typedUndoTarget } from "../../views/chat/undoTerminal";
import { useOutgoingUpkeep } from "../../views/chat/useOutgoingUpkeep";
import { askSideQuestion, sideQuestionRequest, type SideQuestions } from "../sideQuestion/useSideQuestions";
import type { SetSendError, TerminalIo } from "../terminalIo/useTerminalIo";
import { useHandoffInjection, type FirstPrompt } from "./useFirstPrompt";
import type { OutgoingQueue } from "./useOutgoingQueue";
import { useUndo } from "./useUndo";

type T = ReturnType<typeof useT>;

export type SendPipelineDeps = {
  scope: SessionScope;
  sessionId: number;
  uploading?: boolean;
  t: T;
  history: ChatHistory | null;
  chatUi: ChatUi | null;
  provider: string | null | undefined;
  cwd: string | null;
  dirGone: boolean;
  dirGoneOrigin: string | null;
  /** 临时负 id 认领前后端登记的启动（在线事实）。 */
  launchInfo: { sessionId: number; provider: string; cwd: string | null } | null;
  chatPage: boolean;
  chatShown: boolean;
  tone: string;
  toneRef: MutableRefObject<string>;
  loading: boolean;
  items: ChatItem[];
  itemsRef: MutableRefObject<ChatItem[]>;
  setItemsFor: (sessionId: number, update: (current: ChatItem[]) => ChatItem[]) => void;
  offsetRef: MutableRefObject<number>;
  queueAcks: readonly PromptAck[];
  refreshRef: MutableRefObject<(() => Promise<void>) | null>;
  undoPendingRef: MutableRefObject<boolean>;
  /** 装配层的共用状态：输入框的发送在途态与错误条。 */
  sending: boolean;
  setSending: Dispatch<SetStateAction<boolean>>;
  setSendError: SetSendError;
  /** 会话身份（装配层）：发起会话是否仍在看、正在看的会话、切走那一刻各会话的「终端在等交互」判定。 */
  isCurrentOperation: () => boolean;
  activeSessionRef: MutableRefObject<number>;
  leftBlockedRef: MutableRefObject<Map<number, boolean>>;
  /** 卡片注入：此刻终端在等交互（发送被拦）与拦下时的那一句说明。 */
  interactionBlockedRef: MutableRefObject<boolean>;
  blockedMessage: () => string;
  terminalAttention: TerminalAttention | null;
  setTerminalAttention: Dispatch<SetStateAction<TerminalAttention | null>>;
  terminalReview: string | null;
  approval: PendingApproval | RuntimeRequest | null;
  brokerOwnsReview: boolean;
  terminalEverShownRef: MutableRefObject<boolean>;
  attentionGrammar: AttentionGrammar;
  /** 附件：残图记账与拦截、附件提示。 */
  partialImageDraftsRef: MutableRefObject<Set<number>>;
  setImageDraftBlocked: Dispatch<SetStateAction<boolean>>;
  setAttachmentNotice: Dispatch<SetStateAction<string>>;
  /** 草稿（features/composer/useComposerDraft）。 */
  prompt: string;
  attachments: Attachment[];
  promptRef: MutableRefObject<string>;
  attachmentsRef: MutableRefObject<Attachment[]>;
  setPrompt: Dispatch<SetStateAction<string>>;
  setAttachments: Dispatch<SetStateAction<Attachment[]>>;
  fillPromptText: ChatActions["fillPrompt"];
  promptInputRef: RefObject<HTMLTextAreaElement | null>;
  nativeDraft: ReturnType<typeof useNativeDraft>;
  sideQuestions: SideQuestions;
  io: TerminalIo;
  queue: OutgoingQueue;
  firstPrompt: FirstPrompt;
  /** 模型菜单编排注入（features/modelMode）：命中「会弹菜单的斜杠命令」时改走菜单识别通道。 */
  openTerminalMenu: (command: string) => Promise<boolean>;
};

export type SendPipeline = ReturnType<typeof useSendPipeline>;

export function useSendPipeline({
  uploading,
  scope, sessionId, t, history, chatUi, provider, cwd, dirGone, dirGoneOrigin, launchInfo, chatPage, chatShown, tone, toneRef, loading,
  items, itemsRef, setItemsFor, offsetRef, queueAcks, refreshRef, undoPendingRef, sending, setSending, setSendError,
  isCurrentOperation, activeSessionRef, leftBlockedRef, interactionBlockedRef, blockedMessage,
  terminalAttention, setTerminalAttention, terminalReview, approval, brokerOwnsReview, terminalEverShownRef, attentionGrammar,
  partialImageDraftsRef, setImageDraftBlocked, setAttachmentNotice,
  prompt, attachments, promptRef, attachmentsRef, setPrompt, setAttachments, fillPromptText, promptInputRef, nativeDraft, sideQuestions,
  io, queue, firstPrompt, openTerminalMenu,
}: SendPipelineDeps) {
  const {
    setNeedsTakeover, retryRef, rememberStartupFailure, terminalReadyMessages, failWithError, submitToTerminal, resumedAtRef, ensureWritableTerminal,
  } = io;
  const { persistedQueue, refreshPromptQueue, upsertPromptQueue, queueBusy, setQueueBusy, queueHeldByStop, outgoing } = queue;
  const { firstEchoRef } = firstPrompt;
  // 已知交互但题面未知时保留原稿，并提供就地查看原生终端的入口。
  const [softPromptNotice, setSoftPromptNotice] = useSessionState(scope, false);
  // 撤回成功的回执（「已撤回，原文已放回输入框」）：下一次发送或换会话即收。
  const [undoNotice, setUndoNotice] = useSessionState(scope, false);
  // 终端停在子代理视图、自动切不回主会话(见 chat/subagentView):提示这条横幅给一键切回。
  // 同一会话同一子代理提示过之后用户仍点发送 = 明知去向,照发(横幅文案已说明会交给它)。
  const [subagentStuck, setSubagentStuck] = useSessionState<{ sid: number; name: string | null } | null>(scope, null);
  const subagentStuckRef = useSessionRef<{ sid: number; name: string | null } | null>(scope, null);
  // 发送与中断的锁：换会话（含认领）随 sessionScope.reset() 一起作废，原来在 resetTo 里紧跟纪元自增手工置空。
  const sendLockRef = useSessionRef<symbol | null>(scope, null);
  const interruptLockRef = useSessionRef<symbol | null>(scope, null);
  // 先上屏再发送（用户要求，对照微信）：正文消息不再占住输入框的 sending，而是按会话串成
  // 一条链依次写进终端——连发几条按顺序落，不会互相插键；切走会话也不中断。
  const enqueuing = useRef(new Set<number>());
  const sendQueueRef = useRef(createSendQueue());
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
  const { undoFrom, undoFromRef, undoableIds, rejectedUndo } = useUndo({
    sessionId, t, chatUi, tone, toneRef, chatShown, items, itemsRef, setItemsFor, refreshRef, undoPendingRef,
    setPrompt, promptInputRef, isCurrentOperation, setSendError, setUndoNotice, withSendGuard, leaveSubagentViewBeforeWrite, attentionAbort,
  });
  const sendTextRef = useRef(sendText);
  sendTextRef.current = sendText;
  // 给对话流里消息用的动作（出错卡「继续」、用户消息「撤回」）。引用保持稳定：用户消息
  // 也读这个 context，每次渲染都换新对象会让所有消息跟着重渲染。
  const chatActions = useMemo<ChatActions>(() => ({
    sendText: (text) => sendTextRef.current(text),
    undoFrom: undoableIds ? (id, text) => void undoFromRef.current(id, text) : undefined,
    undoableIds,
    newSession: () => void openNewSessionWindow({ cwd: dirGone ? dirGoneOrigin : cwd, provider }).catch(() => {}),
    undoRejected: rejectedUndo ? () => void undoFromRef.current(rejectedUndo.id, rejectedUndo.text) : undefined,
    fillPrompt: fillPromptText,
  // eslint-disable-next-line react-hooks/exhaustive-deps -- undoFromRef 是 useUndo 里的 useRef，引用稳定，依赖同原来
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
  // 第一句话与交接注入的两个 effect（补认领、注入），在这个位置注册（同原来）。
  useHandoffInjection({
    sessionId, t, provider, history, chatUi, terminalAttention, setTerminalAttention, terminalEverShownRef, attentionGrammar,
    terminalReadyMessages, submitToTerminal, activeSessionRef, isCurrentOperation, setSendError, setPrompt, setAttachments,
    promptRef, attachmentsRef, partialImageDraftsRef, setImageDraftBlocked, firstPrompt,
    sendWithClipboardImages, preserveNativeDraftBeforeWrite, detachedAbort,
  });

  const composerDraft = { prompt, attachments };
  /// override：重发一条失败的消息（气泡上的「重发」），内容取自它当时的草稿而不是输入框。
  const sendPrompt = async (
    override?: { prompt: string; attachments: Attachment[] },
    _queueId?: number,
    onQueueSettled?: (handedOff: boolean) => void,
  ) => {
    const { prompt, attachments } = override ?? composerDraft;
    if (!override && uploading) return setSendError(t.chat.uploadPending);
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
    // 手敲撤回命令（OpenCode `/undo`、Kimi `/undo 2`）和消息上的「撤回」走同一条路：先确认（会连带
    // 还原文件的说清楚），撤完把原文放回对话页输入框、清掉 CLI 输入框里那份。原样发出去的话没有
    // 确认，CLI 放回它自己输入框的原文也没人清（走查输入 A4）。
    const typedUndo = attachments.length === 0 ? typedUndoTarget(bare, chatUi?.undo, itemsRef.current) : null;
    if (typedUndo) {
      clearSubmittedDraft();
      void undoFrom(typedUndo.id, typedUndo.text);
      return;
    }
    if (attachments.length === 0 && (chatUi?.menu_slash_commands ?? []).includes(bare)) {
      // 回合在跑时菜单打不开：说的是补全里置灰的那同一句，草稿留着，回合结束后再回车。
      const menu = slashSendAvailability(t, chatUi, bare, toneRef.current);
      if (menu.state === "disabled") { setSendError(menu.reason); return; }
      if (await openTerminalMenu(bare)) clearSubmittedDraft();
      return;
    }
    // 侧问 `/btw <问题>`：改走侧问通道（读下答案挂成卡片、收起覆盖层），见 features/sideQuestion。
    const sideRequest = sideQuestionRequest(chatUi?.side_question, bare, { attachments: attachments.length, background: !!history?.background });
    if (sideRequest) {
      await withSendGuard(() => askSideQuestion({
        sessionId,
        request: sideRequest,
        side: sideQuestions,
        leaveSubagentView: () => leaveSubagentViewBeforeWrite(),
        tidy: () => nativeDraft.tidy(),
        submit: (text) => submitToTerminal(sessionId, text, attentionAbort),
        onSubmitted: clearSubmittedDraft,
        isCurrent: isCurrentOperation,
      }));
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
      if (enqueuing.current.has(sid)) return;
      enqueuing.current.add(sid);
      let cleared = false;
      try {
        if (!await leaveSubagentViewBeforeWrite()) return;
        // 乐观清空并防连击重复入队；入队失败或中途切会话时再回填草稿（不覆盖期间新打的字）。
        clearSubmittedDraft();
        cleared = true;
        const queued = await promptQueueEnqueue(sid, { prompt, attachments });
        if (!isCurrentOperation()) return;
        upsertPromptQueue(queued);
        await refreshPromptQueue();
      } catch (error) {
        if (cleared && activeSessionRef.current === sid) {
          setPrompt((cur) => (cur.trim() ? `${prompt}\n\n${cur}` : prompt));
          if (attachments.length > 0) {
            setAttachments((cur) => {
              const seen = new Set(cur.map((entry) => entry.path));
              return [...attachments.filter((entry) => !seen.has(entry.path)), ...cur];
            });
          }
        }
        if (isCurrentOperation()) setSendError(formatBackendError(error, t.locale));
      } finally {
        enqueuing.current.delete(sid);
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
    let claimed: QueuedPromptDto | null = null;
    let handedOff = false;
    try {
      // 停止时扣下的（paused）：点发送钮 = 接着来，先放回等待再领。
      if (item.state === "paused") await promptQueueRelease(item.sessionId);
      const current = await promptQueueClaim(item.sessionId, item.id);
      if (!current) return;
      claimed = current;
      await sendPrompt({
        prompt: current.draft.prompt,
        attachments: queueAttachments(current.draft),
      }, item.id, (value) => { handedOff = value; });
    } catch (error) {
      if (isCurrentOperation()) setSendError(formatBackendError(error, t.locale));
    } finally {
      if (claimed) {
        await settleDelivery(item.sessionId, item.id, handedOff, claimed.updatedAt).catch(error => {
          if (isCurrentOperation()) setSendError(formatBackendError(error, t.locale));
        });
      }
      setQueueBusy(false);
      await refreshPromptQueue().catch(() => {});
    }
  };
  const queueConnected = history?.connected ?? (sessionId < 0 && launchInfo != null);
  useAutoDelivery(persistedQueue, !chatPage && tone !== "running" && !queueBusy && !loading && queueConnected && !queueHeldByStop, deliverQueued);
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
  const writeInterruptData = (data: string) => writeManagedTerminal(sessionId, data);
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
  return {
    softPromptNotice, setSoftPromptNotice, undoNotice, setUndoNotice, subagentStuck, retryLeaveSubagentView,
    withSendGuard, attentionAbort, sendText, sendPrompt, deliverQueued, retryOutgoing, restoreOutgoing, echoActions,
    interruptAndSend, interrupting, sendInterrupt, dismissQueued, sendSlash, chatActions, undoFrom,
  };
}
