// 卡片的生命周期：进程换代清卡、题面过期与消解、屏幕卡刚答完的兜底压制、审批卡 Esc 两段式确认。
// 两个 hook 各在 ChatWindow 原来那段代码的位置调用，effect 注册先后不变。
import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState, type Dispatch, type MutableRefObject, type SetStateAction } from "react";
import { dismissInteractiveQuestion, type ChatHistory, type ChatItem, type RuntimeRequest } from "../../api";
import type { useT } from "../../i18n";
import { remoteUi } from "../../remoteMode";
import type { TerminalAttention } from "../../terminalAttention";
import { observeTranscriptForDismiss, type QuestionDismissTracker } from "../../views/chat/askUserQuestion";
import { isApprovalEndedNotice } from "../../views/chat/requestCard";
import { runtimeRequestBrokerLive } from "../../views/chat/runtimeRequest";
import type { SetSendError } from "../terminalIo/useTerminalIo";
import type { CardChannel, QuestionDrafts, RequestCardState } from "./useRequestCardState";

type T = ReturnType<typeof useT>;

/// 屏幕卡答完后压住「去终端处理」兜底卡的最长时间（见 screenAnswered）。transcript 推送一般 1 秒内
/// 就把 pendingReview 清掉；过了这个时间还没清，多半是终端真的还在等，放出兜底卡。
const SCREEN_ANSWER_GRACE_MS = 4_000;

export type CardLifecycleDeps = {
  sessionId: number;
  t: T;
  tRef: MutableRefObject<T>;
  history: ChatHistory | null;
  items: ChatItem[];
  tailGrowthRef: MutableRefObject<number>;
  activeSessionRef: MutableRefObject<number>;
  setSendError: SetSendError;
  setSendErrorText: Dispatch<SetStateAction<string>>;
  cards: RequestCardState;
  channel: CardChannel;
  drafts: QuestionDrafts;
};

export function useCardLifecycle({
  sessionId, t, tRef, history, items, tailGrowthRef, activeSessionRef, setSendError, setSendErrorText, cards, channel, drafts,
}: CardLifecycleDeps) {
  const { setTerminalAttention, setDismissedAttention, dismissedQuestion, setDismissedQuestion, clearEndedNoticeRef, processRestartedRef } = cards;
  const { structuredQuestion, setStructuredQuestion, lastInteractiveQuestionRef, setBrokerOwnsReview } = channel;
  const { setQueuedAnswers } = drafts;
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
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 两个 ref 由 ChatWindow 传入、引用稳定，mount-once 同原来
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
  return {
    screenAnswered,
    setScreenAnswered,
    collapsingQuestionRef,
  };
}

export type CardLifecycle = ReturnType<typeof useCardLifecycle>;

/// 审批卡的 Esc=拒绝两段式确认。
export function useApprovalEscConfirm({ approval, terminalAttention, sessionId }: {
  approval: RuntimeRequest | null;
  terminalAttention: TerminalAttention | null;
  sessionId: number;
}) {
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
  const denyViaEsc = (deny: () => void) => {
    if (!escArmed) { setEscArmed(true); return; }
    setEscArmed(false);
    deny();
  };
  return {
    escArmed,
    denyViaEsc,
  };
}
