// 卡片作答的状态底座：屏幕识别卡（终端里的审批框/菜单/提问表单）的当前卡与收起条、
// broker 审批与题面的接收通道、输入框的卡片锁、题面的排队/作答草稿。
// 拆成三个 hook，各自在 ChatWindow 里原来那段代码的位置调用，effect 注册先后不变。
import { useCallback, useEffect, useRef, useState, type Dispatch, type MutableRefObject, type SetStateAction } from "react";
import { type ChatHistory, type RuntimeRequest } from "../../api";
import { writeTerminalKeys } from "../terminalIo/useTerminalIo";
import type { useT } from "../../i18n";
import type { TerminalAttention, TerminalAttentionOption } from "../../terminalAttention";
import type { QuestionAnswerDraft } from "../../views/chat/askUserQuestion";
import { useBrokerResolver } from "../../views/chat/BrokerApprovalCard";
import { cardLockHint, composerCardLock, screenCardLockKind } from "../../views/chat/composerCardLock";
import { useSessionState, type SessionScope } from "../../views/chat/sessionScope";
import { holdSwitchDialog } from "../../views/chat/switchConfirm";
import { followUpInput, type PendingFollowUp } from "../../views/chat/terminalFollowUp";
import { useApprovalChannel } from "../../views/chat/useApprovalChannel";

type T = ReturnType<typeof useT>;

export type RequestCardStateDeps = {
  scope: SessionScope;
  activeSessionRef: MutableRefObject<number>;
  terminalEverShownRef: MutableRefObject<boolean>;
  // 模型菜单编排（features/modelMode/useModelMenuRefs，由装配层注入）：识别到菜单时学清单、静默探测收尾、替用户自动选中。
  modelPickerOpenPendingRef: MutableRefObject<boolean>;
  terminalMenuOpenRef: MutableRefObject<boolean>;
  terminalMenuSeenRef: MutableRefObject<boolean>;
  setTerminalMenuOpen: Dispatch<SetStateAction<boolean>>;
  silentProbeRef: MutableRefObject<boolean>;
  modelProbeConfirmedRef: MutableRefObject<boolean>;
  learnModelLabelsRef: MutableRefObject<(options: TerminalAttentionOption[]) => void>;
  autoPickModelRef: MutableRefObject<(options: TerminalAttentionOption[]) => boolean>;
  finishSilentProbeRef: MutableRefObject<() => void>;
};

/// 屏幕识别卡的状态与 revealTerminalAttention（识别结果进来的唯一入口）。没有 effect。
export function useRequestCardState({
  scope: sessionScope, activeSessionRef, terminalEverShownRef,
  modelPickerOpenPendingRef, terminalMenuOpenRef, terminalMenuSeenRef, setTerminalMenuOpen,
  silentProbeRef, modelProbeConfirmedRef, learnModelLabelsRef, autoPickModelRef, finishSilentProbeRef,
}: RequestCardStateDeps) {
  const [terminalAttention, setTerminalAttention] = useSessionState<TerminalAttention | null>(sessionScope, null);
  // 7C-2：「仅收起」此前是单向门——收完屏幕签名没变，ManagedTerminal 的去重不会再报同一张卡，
  // 用户想回看只剩终端页。收起的卡先留在这里，overlay 底部换成一条可再展开的折叠条；
  // 收起后可继续编辑草稿；提交仍检查尚未了结的交互，防 Enter 意外确认选项。
  const [dismissedAttention, setDismissedAttention] = useSessionState<TerminalAttention | null>(sessionScope, null);
  // 收起的题面卡（同上，见 collapseQuestion）。类型与 structuredQuestion 同源。
  const [dismissedQuestion, setDismissedQuestion] = useSessionState<RuntimeRequest | null>(sessionScope, null);
  const [questionCustomText, setQuestionCustomText] = useSessionState(sessionScope, "");
  // submitToTerminal 回车前复核用的实时镜像:闭包里读 state 会拿到过期值。
  const terminalAttentionRef = useRef<TerminalAttention | null>(null);
  terminalAttentionRef.current = terminalAttention;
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
      void writeTerminalKeys(activeSessionRef.current, followUp).catch(() => setTerminalAttention(attention));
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
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 会话级状态（sessionScope 的 useSessionState / useSessionRef）的 setter 与 ref 引用稳定，依赖同原来
  }, []);
  return {
    terminalAttention,
    setTerminalAttention,
    dismissedAttention,
    setDismissedAttention,
    dismissedQuestion,
    setDismissedQuestion,
    questionCustomText,
    setQuestionCustomText,
    terminalAttentionRef,
    followUpRef,
    clearEndedNoticeRef,
    processRestartedRef,
    revealTerminalAttention,
  };
}

export type RequestCardState = ReturnType<typeof useRequestCardState>;

export type CardChannelDeps = {
  scope: SessionScope;
  sessionId: number;
  t: T;
  history: ChatHistory | null;
  chatPage: boolean;
  activeSessionRef: MutableRefObject<number>;
  viewRef: MutableRefObject<"chat" | "terminal">;
  setView: Dispatch<SetStateAction<"chat" | "terminal">>;
  shellChannelError: Dispatch<SetStateAction<string>>;
  terminalMenuOpenRef: MutableRefObject<boolean>;
  cards: RequestCardState;
};

/// broker 审批/题面的接收通道（effect 都在 useApprovalChannel 里）、输入框的卡片锁、broker 结算。
export function useCardChannel({
  scope: sessionScope, sessionId, t, history, chatPage, activeSessionRef, viewRef, setView, shellChannelError,
  terminalMenuOpenRef, cards,
}: CardChannelDeps) {
  const { terminalAttention, dismissedAttention, dismissedQuestion, processRestartedRef } = cards;
  const interactionBlockedRef = useRef(false);
  // broker 审批/题面的接收通道（租约注册、push 监听、轮询兜底、领养、倒计时）抽在
  // useApprovalChannel.ts;本组件保留「回应」侧——queuedAnswers 的排队作答（点选的答案
  // 先记下,等屏幕识别确认表单在屏后才落键,绝不向未确认就绪的表单盲写）与 decideApproval。
  const {
    approval: liveApproval, setApproval, approvalCountdown, approvalTimedOut,
    structuredQuestion: liveStructuredQuestion, setStructuredQuestion, liveQuestionId,
    approvalAwaitingIds, setApprovalAwaitingIds,
    brokerOwnsReview, setBrokerOwnsReview,
    lastInteractiveQuestionRef, collapsedQuestionIdRef, answeringApprovalIdRef,
  } = useApprovalChannel({ sessionId, activeSessionRef, viewRef, setView, setSendError: shellChannelError, onProcessRestart: () => processRestartedRef.current(), scope: sessionScope });
  // 对话会话的审批、提问卡由 ChatSessionPage 自己的通道出（日志驱动），这里的通道只给终端会话。
  const approval = !chatPage ? liveApproval : null;
  const structuredQuestion = !chatPage ? liveStructuredQuestion : null;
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
  // broker 挂起请求的结算（审批与结构化提问共用一把锁、失败原因按 requestId 绑定），
  // 见 chat/BrokerApprovalCard.useBrokerResolver。
  const broker = useBrokerResolver(sessionId);
  const resolvingApproval = broker.resolving;
  return {
    approval,
    setApproval,
    approvalCountdown,
    approvalTimedOut,
    structuredQuestion,
    setStructuredQuestion,
    liveQuestionId,
    approvalAwaitingIds,
    setApprovalAwaitingIds,
    brokerOwnsReview,
    setBrokerOwnsReview,
    lastInteractiveQuestionRef,
    collapsedQuestionIdRef,
    answeringApprovalIdRef,
    cardLock,
    interactionBlockedRef,
    cardLockRef,
    blockedMessage,
    broker,
    resolvingApproval,
  };
}

export type CardChannel = ReturnType<typeof useCardChannel>;

/// 题面卡上排队的点选答案与作答卡的逐题草稿；新一轮提问（requestId 变）清草稿的 effect 在这里。
export function useQuestionDrafts(structuredQuestion: RuntimeRequest | null) {
  // 排队中的点选答案，按问题 keyed（键=问题下标，值=label 列表）：单选至多一条（点即换）、
  // 多选可攒多条，屏幕识别确认该题在屏后才落键（多问题先认第几题，见落键 effect 注释）。
  const [queuedAnswers, setQueuedAnswers] = useState<ReadonlyMap<number, readonly string[]>>(new Map());
  // 作答卡（broker 挂起代答）上的逐题草稿。按 requestId 整体重置：新一轮提问不继承
  // 上一轮的选择。
  const [questionAnswers, setQuestionAnswers] = useState<ReadonlyMap<number, QuestionAnswerDraft>>(new Map());
  useEffect(() => {
    setQuestionAnswers(new Map());
  }, [structuredQuestion?.requestId]);
  return {
    queuedAnswers,
    setQueuedAnswers,
    questionAnswers,
    setQuestionAnswers,
  };
}

export type QuestionDrafts = ReturnType<typeof useQuestionDrafts>;
