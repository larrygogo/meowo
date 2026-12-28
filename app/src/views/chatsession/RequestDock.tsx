// 对话会话的卡片停靠区：等待中的审批卡、提问卡。卡出不出看日志里这条请求还等不等（journalAdmits），
// 作答经 broker 回给宿主（宿主在 acp::requests::hold 里扣着 Agent 的请求）。对话会话没有终端画面，
// 屏幕识别、往终端落键、「去终端作答」都不在这里。

import { forwardRef, useCallback, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type Dispatch, type RefObject, type SetStateAction } from "react";
import { hasEscLayers } from "../../escLayers";
import type { JournalItem } from "../../generated/contracts/JournalItem";
import { useT } from "../../i18n";
import { ApprovalCard, markApprovalSettled } from "../chat/ApprovalCard";
import { ApprovalRequestCard } from "../chat/ApprovalRequestCard";
import { approvalChoiceForKey, digitKeysOwnedElsewhere, useBrokerResolver } from "../chat/BrokerApprovalCard";
import { QuestionPanels } from "../chat/QuestionPanels";
import { answersRepresentable, composeAnswers, parseAskUserQuestions, type QuestionAnswerDraft } from "../chat/askUserQuestion";
import { approvalCardModel, cardBadge, cardTitle, type ApprovalChoice } from "../chat/requestCard";
import { runtimeRequestBrokerLive } from "../chat/runtimeRequest";
import { useApprovalChannel } from "../chat/useApprovalChannel";
import { useSessionScope } from "../chat/sessionScope";
import { journalAdmits } from "./projection";

export type RequestDockState = {
  /** 有等待作答的审批卡。 */
  approval: boolean;
  /** 有等待作答的提问卡。 */
  question: boolean;
};

export type RequestDockHandle = {
  /** 输入框是空的时按了 Esc：有能拒绝的审批卡就按两段式拒绝，返回 true 表示这一下归卡片。 */
  escFromComposer: () => boolean;
};

type Props = {
  sessionId: number;
  journal: JournalItem[] | null;
  /** 卡片收起或作答后焦点回到哪里（输入框）。 */
  returnFocusTo: RefObject<HTMLTextAreaElement | null>;
  /** 卡片区可见（设置页开着时不抢数字键和 Esc）。 */
  active: boolean;
  /** 工作区目录：审批卡里的路径按它显示成相对路径。 */
  dirs: readonly string[];
  onError: (message: string) => void;
  onState?: (state: RequestDockState) => void;
  /** 从别的会话里代看时，读屏念卡片会说明属于谁。不接数字键和 Esc，那些归正在看的主会话，这里只认按钮。 */
  owner?: string;
  /** 审批或提问成功作答后的钩子（供外壳提示「下一条待处理」等）。 */
  onAfterSettle?: () => void;
};

export const RequestDock = forwardRef<RequestDockHandle, Props>(function RequestDock(
  { sessionId, journal, returnFocusTo, active, dirs, onError, onState, owner, onAfterSettle },
  ref,
) {
  const t = useT();
  const activeSessionRef = useRef(sessionId);
  activeSessionRef.current = sessionId;
  // 对话会话只有对话视图：审批通道要的视图开关在这里恒为对话。
  const viewRef = useRef<"chat" | "terminal">("chat");
  // 直接通过 ref 转发错误，不留粘滞本地状态：父组件每次重渲染传新的 onError 箭头函数，留着本地
  // sendError + effect 会把已经关闭的错误反复灌回父组件。
  const onErrorRef = useRef(onError);
  onErrorRef.current = onError;
  const forwardError = useCallback<Dispatch<SetStateAction<string>>>((next) => {
    const message = typeof next === "function" ? next("") : next;
    if (message) onErrorRef.current(message);
  }, []);
  const scope = useSessionScope();
  const prevSessionRef = useRef(sessionId);
  useEffect(() => {
    if (prevSessionRef.current === sessionId) return;
    prevSessionRef.current = sessionId;
    scope.reset();
  }, [sessionId, scope]);
  const {
    approval: liveApproval, setApproval, approvalCountdown, approvalTimedOut,
    structuredQuestion: liveQuestion, setStructuredQuestion, answeringApprovalIdRef,
  } = useApprovalChannel({ sessionId, activeSessionRef, viewRef, setView: () => {}, setSendError: forwardError, scope });
  const approval = liveApproval && journalAdmits(journal, liveApproval.requestId) ? liveApproval : null;
  const question = liveQuestion && journalAdmits(journal, liveQuestion.requestId) ? liveQuestion : null;
  const broker = useBrokerResolver(sessionId);
  const resolving = broker.resolving;

  const approvalModel = useMemo(
    () => (approval ? approvalCardModel(approval, t, approvalTimedOut) : null),
    [approval, t, approvalTimedOut],
  );
  const decide = async (choice: ApprovalChoice) => {
    if (!approval || resolving || !approvalModel?.live || approvalModel.state !== "pending") return;
    answeringApprovalIdRef.current = approval.requestId;
    const result = await broker.respond(approval.requestId, choice);
    if (result?.ok) {
      markApprovalSettled();
      setApproval((current) => current?.requestId === approval.requestId ? null : current);
      onAfterSettle?.();
    } else answeringApprovalIdRef.current = null;
  };

  // Esc 拒绝两段式：第一下点亮卡上的确认，3 秒内第二下才拒；换了卡就撤下。
  const [escArmed, setEscArmed] = useState(false);
  useEffect(() => {
    if (!escArmed) return;
    const timer = window.setTimeout(() => setEscArmed(false), 3_000);
    return () => window.clearTimeout(timer);
  }, [escArmed]);
  useEffect(() => { setEscArmed(false); }, [approval?.requestId, sessionId]);
  const denyViaEsc = () => {
    if (!escArmed) { setEscArmed(true); return; }
    setEscArmed(false);
    void decide("deny");
  };
  const pendingModel = active && !owner && approvalModel?.live && approvalModel.state === "pending" ? approvalModel : null;
  useImperativeHandle(ref, () => ({
    escFromComposer: () => {
      if (!pendingModel?.actions.deny || resolving) return false;
      denyViaEsc();
      return true;
    },
  }));
  // 数字键选项、Esc 拒绝（输入框以外）：判据与卡上徽标的显隐同一份（digitKeysOwnedElsewhere）。
  useLayoutEffect(() => {
    const model = pendingModel;
    if (!model) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      const focused = document.activeElement;
      const editing = focused instanceof HTMLElement && (focused.tagName === "TEXTAREA" || focused.tagName === "INPUT" || focused.isContentEditable);
      if (/^[1-9]$/.test(event.key) && !event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey) {
        if (digitKeysOwnedElsewhere(focused) || hasEscLayers() || resolving) return;
        const choice = approvalChoiceForKey(event.key, model.actions.persistent.length);
        if (choice === "allow_once" && !model.actions.allowOnce) return;
        if (choice) { event.preventDefault(); void decide(choice); }
        return;
      }
      if (event.key !== "Escape" || !model.actions.deny || hasEscLayers() || editing) return;
      event.preventDefault();
      denyViaEsc();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  // 提问卡：卡就是唯一的作答面，逐题点选或自定义，提交后答案经 broker 回给 Agent。
  const questions = useMemo(() => (question ? parseAskUserQuestions(question.input) : []), [question]);
  const [answers, setAnswers] = useState<ReadonlyMap<number, QuestionAnswerDraft>>(new Map());
  useEffect(() => { setAnswers(new Map()); }, [question?.requestId]);
  const answerable = runtimeRequestBrokerLive(question);
  const answerMap = composeAnswers(questions, answers);
  const unanswered = questions.filter((_, index) => {
    const draft = answers.get(index);
    return !(draft && (draft.selected.length > 0 || draft.custom.trim()));
  }).length;
  const select = (index: number, label: string) => {
    const multi = questions[index]?.multiSelect === true;
    setAnswers((current) => {
      const next = new Map(current);
      const draft = next.get(index) ?? { selected: [], custom: "" };
      const selected = draft.selected.includes(label) ? draft.selected.filter((entry) => entry !== label) : multi ? [...draft.selected, label] : [label];
      next.set(index, { ...draft, selected });
      return next;
    });
  };
  const setCustom = (index: number, text: string) => {
    setAnswers((current) => {
      const next = new Map(current);
      next.set(index, { ...(next.get(index) ?? { selected: [], custom: "" }), custom: text });
      return next;
    });
  };
  const submit = async () => {
    if (!answerable || !question || resolving || !answerMap) return;
    const result = await broker.respond(question.requestId, `answers:${JSON.stringify(answerMap)}`);
    if (result?.ok) {
      markApprovalSettled();
      setStructuredQuestion((current) => current?.requestId === question.requestId ? null : current);
      onAfterSettle?.();
    } else if (result) onError(result.message);
  };

  const showQuestion = questions.length > 0 && !approval && answerable;
  const onStateRef = useRef(onState);
  onStateRef.current = onState;
  useEffect(() => { onStateRef.current?.({ approval: !!approvalModel, question: showQuestion }); }, [approvalModel, showQuestion]);

  return <>
    {approvalModel && (
      <ApprovalRequestCard
        key={approvalModel.requestId}
        model={approvalModel}
        owner={owner}
        countdown={approvalCountdown}
        resolving={resolving}
        error={broker.errorFor(approvalModel.requestId)}
        escArmed={escArmed}
        dirs={dirs}
        returnFocusTo={returnFocusTo}
        onDecide={(choice) => void decide(choice)}
      />
    )}
    {showQuestion && (
      <ApprovalCard
        returnFocusTo={returnFocusTo}
        className="chat-screen-approval"
        title={cardTitle("question", t)}
        label={owner && t.delegation.ownedCard(owner, cardTitle("question", t))}
        badge={cardBadge("question", "pending", t)}
        actions={<button type="button" className="btn-primary" disabled={!answerMap} aria-disabled={resolving || undefined} onClick={() => void submit()}>{t.chat.submitAnswer}</button>}
      >
        <QuestionPanels
          mode="answer"
          items={questions}
          answers={answers}
          onSelect={select}
          onCustom={setCustom}
          onSubmit={() => { if (!resolving && answerMap) void submit(); }}
        />
        <span>{answerMap
          ? t.chat.questionAnswerReady
          : !answersRepresentable(questions)
            ? t.chat.questionNeedsStepwiseRemote
            : t.chat.questionAnswerIncomplete(unanswered)}</span>
      </ApprovalCard>
    )}
  </>;
});
