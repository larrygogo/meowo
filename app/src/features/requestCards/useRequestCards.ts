// 卡片作答：审批卡（broker 与屏幕两条通道归一）、提问卡（作答卡/展示卡/屏幕识别选择器）、
// 终端兜底卡与折叠、审批卡的数字键/Esc、排队答案的落键。
// 在 ChatWindow 原来那段代码的位置调用，effect（含 keydown 的 layout effect）注册先后不变。
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type Dispatch, type MutableRefObject, type SetStateAction } from "react";
import { refreshSessionModel, type ChatHistory, type ChatUi } from "../../api";
import { hasEscLayers } from "../../escLayers";
import type { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { remoteUi } from "../../remoteMode";
import type { AttentionGrammar, TerminalAttentionOption } from "../../terminalAttention";
import { markApprovalSettled, type ApprovalFold } from "../../views/chat/ApprovalCard";
import { answersRepresentable, composeAnswers, matchFocusedQuestion, matchOptionByLabel, parseAskUserQuestions, planQueuedChoiceWrites } from "../../views/chat/askUserQuestion";
import { approvalChoiceForKey, digitKeysOwnedElsewhere } from "../../views/chat/BrokerApprovalCard";
import { logChatEvent, maskScreenLine } from "../../views/chat/chatDiag";
import { composerSuggestion as suggestionOnScreen, readComposerFrame, terminalComposerIo } from "../../views/chat/composer";
import { approvalCardModel, denyReasonOf, isPersistentChoice, terminalFeedbackFor, terminalInputForChoice, terminalOptionForChoice, type ApprovalChoice } from "../../views/chat/requestCard";
import { asTerminalRuntimeRequest, runtimeRequestBrokerLive, runtimeRequestTerminalLive } from "../../views/chat/runtimeRequest";
import { clickOptionInTerminal, pointerDeps } from "../../views/chat/terminalPointer";
import { typeAnswerIntoTerminal, typedAnswerDeps } from "../../views/chat/terminalTypedAnswer";
import { useQuestionFormProbe } from "../../views/chat/useQuestionFormProbe";
import type { SetSendError, TerminalIo } from "../terminalIo/useTerminalIo";
import type { CardLifecycle } from "./useCardLifecycle";
import type { CardChannel, QuestionDrafts, RequestCardState } from "./useRequestCardState";

type T = ReturnType<typeof useT>;

export type RequestCardsDeps = {
  sessionId: number;
  t: T;
  history: ChatHistory | null;
  provider: string | undefined;
  chatUi: ChatUi | null;
  chatShown: boolean;
  view: "chat" | "terminal";
  setView: Dispatch<SetStateAction<"chat" | "terminal">>;
  settingsOpen: boolean;
  terminalReview: string | null;
  isCurrentOperation: () => boolean;
  setSendError: SetSendError;
  /** 写原始按键（useTerminalIo 的 writeKeys：直写，不拉起终端、不等就绪）。 */
  writeKeys: TerminalIo["writeKeys"];
  mountedRef: MutableRefObject<boolean>;
  lastScreenRef: MutableRefObject<string>;
  attentionGrammarRef: MutableRefObject<AttentionGrammar>;
  // 模型菜单识别窗口（ChatWindow 持有）：选完菜单、卡片过期时一并复位。
  setMenuWatchUntil: Dispatch<SetStateAction<number>>;
  terminalMenuOpenRef: MutableRefObject<boolean>;
  terminalMenuSeenRef: MutableRefObject<boolean>;
  setTerminalMenuOpen: Dispatch<SetStateAction<boolean>>;
  cards: RequestCardState;
  channel: CardChannel;
  drafts: QuestionDrafts;
  life: CardLifecycle;
  denyViaEsc: (deny: () => void) => void;
};

export type RequestCards = ReturnType<typeof useRequestCards>;

export function useRequestCards({
  sessionId, t, history, provider, chatUi, chatShown, view, setView, settingsOpen, terminalReview,
  isCurrentOperation, setSendError, writeKeys, mountedRef, lastScreenRef, attentionGrammarRef,
  setMenuWatchUntil, terminalMenuOpenRef, terminalMenuSeenRef, setTerminalMenuOpen,
  cards, channel, drafts, life, denyViaEsc,
}: RequestCardsDeps) {
  const {
    terminalAttention, setTerminalAttention, setDismissedAttention, dismissedQuestion, setDismissedQuestion,
    questionCustomText, setQuestionCustomText, terminalAttentionRef, followUpRef, revealTerminalAttention,
  } = cards;
  const {
    approval, setApproval, approvalTimedOut, structuredQuestion, setStructuredQuestion, liveQuestionId,
    brokerOwnsReview, setBrokerOwnsReview, collapsedQuestionIdRef, answeringApprovalIdRef, broker, resolvingApproval,
  } = channel;
  const { queuedAnswers, setQueuedAnswers, questionAnswers, setQuestionAnswers } = drafts;
  const { screenAnswered, setScreenAnswered, collapsingQuestionRef } = life;
  const decideApproval = async (choice: string) => {
    if (!approval || resolvingApproval) return;
    setBrokerOwnsReview(true);
    // 失败时卡片还在（请求未结算），原因由 broker.errorFor 写进卡内；下一次轮询会恢复
    // 仍有效的请求，hook 已结束则保持消失。
    answeringApprovalIdRef.current = approval.requestId;
    const result = await broker.respond(approval.requestId, choice);
    if (result?.ok) { markApprovalSettled(); setApproval(null); }
    else answeringApprovalIdRef.current = null;
  };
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
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 会话级状态（sessionScope 的 useSessionState / useSessionRef）的 setter 与 ref 引用稳定，依赖同原来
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
  const questionAnswerable = runtimeRequestBrokerLive(structuredQuestion) && history?.ptyManaged !== false;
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
  const terminalFallbackCandidate = chatShown && !terminalAttention && !approval && !brokerOwnsReview && !screenAnswered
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
  // 暂时收起的卡（ApprovalCard 的 fold，用户 2026-12-04：卡片总挡住对话）。只给没有「仅收起」的几张：
  // broker 审批、提问作答卡、终端兜底卡——它们背后是 agent 挂起在等，卸卡会丢入口，所以只藏不卸。
  // 记卡的身份而不是布尔：换了请求自动展开，新的决定不会被旧的收起藏掉；卡退场即从表里清掉。
  const [foldedCards, setFoldedCards] = useState<string[]>([]);
  const approvalFoldKey = approvalModel && !approvalModel.actions.collapse ? `approval:${approvalModel.requestId}` : null;
  const questionFoldKey = structuredQuestions.length > 0 ? `question:${structuredQuestion?.requestId ?? ""}` : null;
  const fallbackFoldKey = terminalFallbackShown ? `fallback:${sessionId}:${terminalReview}` : null;
  useEffect(() => {
    const live = [approvalFoldKey, questionFoldKey, fallbackFoldKey];
    setFoldedCards((cards) => (cards.every((card) => live.includes(card)) ? cards : cards.filter((card) => live.includes(card))));
  }, [approvalFoldKey, questionFoldKey, fallbackFoldKey]);
  // 收起的审批卡不接 Esc/数字键（窗口级与输入框里两处）：用户看不见卡，Esc 本意多半是别的事，不能替他递出拒绝。
  const approvalFolded = !!approvalFoldKey && foldedCards.includes(approvalFoldKey);
  const foldFor = (key: string | null): ApprovalFold | undefined => key ? {
    folded: foldedCards.includes(key),
    onFold: () => setFoldedCards((cards) => (cards.includes(key) ? cards : [...cards, key])),
    onUnfold: () => setFoldedCards((cards) => cards.filter((card) => card !== key)),
  } : undefined;

  // C-9：overlay 层是否有卡在场(供 wrapper 挂 is-active,消息列表底部淡出过渡随之启停)。
  // 条件镜像下方渲染分支:屏幕识别三卡互斥,题面两形态互斥,三类之间可并存(overlay 内纵向堆叠)。
  // 提问卡（屏幕识别选择器 + 题面两形态）用户要求两视图都出：broker 挂起时终端画面上
  // 什么都没有，终端视图看不到卡就不知道 agent 在等——状态在同一组件里，两边渲染天然同步。
  const hasOverlayCard = Boolean(
    interactiveAttention
    || (structuredQuestions.length > 0 && !terminalAttention && !approval)
    || (chatShown && (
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
      await writeKeys(target, input);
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
      ? clickOptionInTerminal(sessionId, option.label, { ...pointerDeps, write: writeKeys })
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
      void typeAnswerIntoTerminal(sessionId, flow, reason, { ...typedAnswerDeps, write: writeKeys })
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
  // Esc = 拒绝本次请求。审批卡上的 kbd 徽章得说话算话,键在这里真绑上。
  // Enter→允许没绑,也不打算绑——输入框外随手一个回车就放行一条命令,换不来那点快捷。
  // 数字键是明确意图（对照 Kimi 审批卡的 1/2/3）：1 = 允许一次，2.. = 依次的持久放行。
  // 焦点在输入框/终端/按钮上时让开,那里的键另有主人（收补全菜单、写进 PTY、按钮自身）。
  // 无依赖数组是有意的:每次渲染重绑一个 keydown,换闭包永远新鲜。
  // 两条通道同一套键：数字键与 Esc 只认审批卡的模型，不分请求来自 broker 还是屏幕。
  // 用 layout effect：监听要和卡片（连同卡上的数字徽标）在同一次提交里生效。被动 effect 晚一个调度任务才跑，
  // 那一小段时间里徽标已经亮着、按键却没人接（机器忙时测试稳定撞上：按键返回未处理、此后不再重试）。
  useLayoutEffect(() => {
    const model = !settingsOpen && chatShown && !approvalFolded && approvalModel?.live && approvalModel.state === "pending" ? approvalModel : null;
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
          await writeKeys(sessionId, write.input);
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
      void typeAnswerIntoTerminal(sessionId, option.typed, value, { ...typedAnswerDeps, write: writeKeys })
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
  return {
    collapseAttention,
    collapseQuestion,
    terminalResponseReady,
    commandAttention,
    interactiveAttention,
    questionFormSeen,
    setQuestionOpenInTerminal,
    questionFoldedInTerminal,
    structuredQuestions,
    queueableInCard,
    queuedLabels,
    toggleQueuedAnswer,
    questionAnswerable,
    questionFormProbe,
    questionCardRepresentable,
    selectQuestionOption,
    setQuestionCustom,
    answerMap,
    unansweredCount,
    submitQuestionAnswers,
    sendQuestionToTerminal,
    approvalModel,
    terminalFallbackShown,
    approvalFoldKey,
    questionFoldKey,
    fallbackFoldKey,
    approvalFolded,
    foldFor,
    hasOverlayCard,
    writeAttentionKeys,
    chooseTerminalOption,
    decideCardApproval,
    chooseInteractiveOption,
    submitCustomAnswer,
  };
}
