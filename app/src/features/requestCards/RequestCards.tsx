// 卡片的渲染：审批 / 题面 overlay 里的全部卡片与收起条（屏幕识别的提问选择器、审批卡、通用提示卡、
// AskUserQuestion 的作答卡与同步题面卡、终端兜底卡、两条折叠条），连同其中的手机分支（remoteUi()）。
// JSX 逐字搬自 ChatWindow，DOM 结构、条件与顺序不变；外层零高度容器（overlayRef、is-active）仍由 ChatWindow 放。
// 状态与动作都来自卡片作答的几个 hook（useRequestCardState / useCardChannel / useQuestionDrafts / useRequestCards），
// 这里只读它们的返回对象，不另起状态；没有 effect。
import type { Dispatch, RefObject, SetStateAction } from "react";
import type { ChatHistory, ChatUi } from "../../api";
import type { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { remoteUi } from "../../remoteMode";
import { ApprovalCard } from "../../views/chat/ApprovalCard";
import { ApprovalRequestCard } from "../../views/chat/ApprovalRequestCard";
import { QuestionPanels } from "../../views/chat/QuestionPanels";
import { RemoteTerminalKeys } from "../../views/chat/RemoteTerminalKeys";
import { cardBadge, cardTitle } from "../../views/chat/requestCard";
import { TerminalPromptCard, TerminalQuestionCard } from "../../views/chat/TerminalRequestCards";
import type { SetSendError } from "../terminalIo/useTerminalIo";
import type { RequestCards as RequestCardsModel } from "./useRequestCards";
import type { CardChannel, QuestionDrafts, RequestCardState } from "./useRequestCardState";

type T = ReturnType<typeof useT>;

export type RequestCardsProps = {
  /** useRequestCards 的返回：可见性判定、作答 / 收起动作、折叠键。 */
  requestCards: RequestCardsModel;
  /** useRequestCardState 的返回：当前屏幕卡、收起条、自定义答案草稿。 */
  cards: Pick<RequestCardState, "terminalAttention" | "setTerminalAttention" | "dismissedAttention" | "setDismissedAttention" | "dismissedQuestion" | "setDismissedQuestion" | "questionCustomText" | "setQuestionCustomText">;
  /** useCardChannel 的返回：broker 审批 / 题面、倒计时、结算在途。 */
  channel: Pick<CardChannel, "approval" | "approvalCountdown" | "resolvingApproval" | "broker" | "structuredQuestion" | "setStructuredQuestion">;
  /** useQuestionDrafts 的返回：作答卡的逐题草稿与题面卡的排队答案。 */
  drafts: Pick<QuestionDrafts, "questionAnswers" | "queuedAnswers">;
  /** 审批卡 Esc=拒绝的两段式确认已武装（useApprovalEscConfirm）。 */
  escArmed: boolean;
  sessionId: number;
  history: ChatHistory | null;
  chatUi: ChatUi | null;
  chatShown: boolean;
  cliView: boolean;
  view: "chat" | "terminal";
  setView: Dispatch<SetStateAction<"chat" | "terminal">>;
  /** 后端 pendingReview（gate 以外）：终端兜底卡的标题与徽章。 */
  terminalReview: Exclude<ChatHistory["pendingReview"], "gate">;
  diffDirs: string[];
  promptInputRef: RefObject<HTMLTextAreaElement>;
  setSendError: SetSendError;
  t: T;
};

export function RequestCards({
  requestCards, cards, channel, drafts, escArmed,
  sessionId, history, chatUi, chatShown, cliView, view, setView, terminalReview, diffDirs, promptInputRef, setSendError, t,
}: RequestCardsProps) {
  const {
    collapseAttention, collapseQuestion, terminalResponseReady, commandAttention, interactiveAttention, questionFormSeen,
    setQuestionOpenInTerminal, questionFoldedInTerminal, structuredQuestions, queueableInCard, queuedLabels, toggleQueuedAnswer,
    questionAnswerable, questionFormProbe, questionCardRepresentable, selectQuestionOption, setQuestionCustom, answerMap,
    unansweredCount, submitQuestionAnswers, sendQuestionToTerminal, approvalModel, terminalFallbackShown,
    approvalFoldKey, questionFoldKey, fallbackFoldKey, foldFor, writeAttentionKeys,
    chooseTerminalOption, decideCardApproval, chooseInteractiveOption, submitCustomAnswer,
  } = requestCards;
  const {
    terminalAttention, setTerminalAttention, dismissedAttention, setDismissedAttention, dismissedQuestion, setDismissedQuestion,
    questionCustomText, setQuestionCustomText,
  } = cards;
  const { approval, approvalCountdown, resolvingApproval, broker, structuredQuestion, setStructuredQuestion } = channel;
  const { questionAnswers, queuedAnswers } = drafts;
  return (
    <>
      {interactiveAttention && !cliView && <TerminalQuestionCard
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
      {/* CLI 会话没有对话页：hook 挂起期间 TUI 不显示权限框的那几家（permission_prompt_races_hook=false），
          把审批卡直接叠在终端上，不然用户什么都看不到、agent 干等到超时。屏幕认出来的审批不叠，TUI 上本来就有。 */}
      {approvalModel && (chatShown || (cliView && approvalModel.channel === "broker" && !chatUi?.permission_prompt_races_hook)) && (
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
          fold={foldFor(approvalFoldKey)}
        />
      )}
      {chatShown && terminalAttention && !commandAttention && !interactiveAttention && <TerminalPromptCard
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
        fold={foldFor(questionFoldKey)}
        className="chat-screen-approval"
        title={cardTitle("question", t)}
        badge={cardBadge("question", "pending", t)}
        actions={<>
          {/* 远程：卡本身就是作答面，直接提交。卡内答不了时放行挂起，终端表单经屏幕识别
              变成作答卡回到手机上（此前一律「请在桌面端作答」，手机答不了题）。 */}
          {remoteUi()
            ? !questionCardRepresentable && (
              <button type="button" aria-disabled={resolvingApproval || undefined} onClick={() => void sendQuestionToTerminal()}>
                {t.chat.questionAnswerStepwise}
              </button>
            )
            // 终端视图下卡本身就是作答面，「去终端作答」只在卡内答不了（题面无法表达）
            // 时保留——按下即放行挂起、终端表单随即出现在眼前，文案换成「在终端作答」。
            : (chatShown || !questionCardRepresentable) && (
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
        actions={chatShown && !remoteUi() && history?.ptyManaged && <button type="button" className="btn-primary" onClick={() => setView("terminal")}>{t.chat.goTerminal}</button>}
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
      {/* terminalFallbackShown 已蕴含 terminalReview 非空；判定搬进 useRequestCards 后类型收窄跟不过来，这里补写一次（渲染结果不变）。 */}
      {terminalFallbackShown && terminalReview && <ApprovalCard
        returnFocusTo={promptInputRef}
        fold={foldFor(fallbackFoldKey)}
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
    </>
  );
}
