// 卡片渲染（RequestCards）：作答卡、同步题面卡、终端兜底卡、折叠条，桌面与手机两种形态。
// 卡片作答 hook 的返回换成桩对象，只看渲染与按钮回调；终端画面与按键（RemoteTerminalKeys）换成占位。
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { createRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ChatHistory } from "../../api";
import { zh } from "../../i18n/zh";
import type { TerminalAttention } from "../../terminalAttention";
import { parseAskUserQuestions } from "../../views/chat/askUserQuestion";
import type { RequestCardsProps } from "./RequestCards";

const remote = vi.hoisted(() => ({ on: false }));
vi.mock("../../remoteMode", async (importActual) => ({
  ...(await importActual<typeof import("../../remoteMode")>()),
  remoteUi: () => remote.on,
}));
vi.mock("../../views/chat/RemoteTerminalKeys", () => ({
  RemoteTerminalKeys: ({ sessionId }: { sessionId: number }) => <div data-testid="remote-keys" data-session={sessionId} />,
}));

const { RequestCards } = await import("./RequestCards");

const QUESTIONS = parseAskUserQuestions(JSON.stringify({
  questions: [{ header: "仓库名", question: "新仓库叫什么？", multiSelect: false, options: [{ label: "A" }, { label: "B" }] }],
}));

function requestCardsStub(extra: Record<string, unknown> = {}) {
  return {
    collapseAttention: vi.fn(), collapseQuestion: vi.fn(), terminalResponseReady: true,
    commandAttention: null, interactiveAttention: null, questionFormSeen: false,
    setQuestionOpenInTerminal: vi.fn(), questionFoldedInTerminal: false, structuredQuestions: [],
    queueableInCard: false, queuedLabels: [], toggleQueuedAnswer: vi.fn(),
    questionAnswerable: false, questionFormProbe: { missing: false }, questionCardRepresentable: true,
    selectQuestionOption: vi.fn(), setQuestionCustom: vi.fn(), answerMap: null, unansweredCount: 1,
    submitQuestionAnswers: vi.fn(async () => {}), sendQuestionToTerminal: vi.fn(async () => {}),
    approvalModel: null, terminalFallbackShown: false,
    approvalFoldKey: null, questionFoldKey: null, fallbackFoldKey: null, foldFor: () => undefined,
    writeAttentionKeys: vi.fn(async () => true), chooseTerminalOption: vi.fn(), decideCardApproval: vi.fn(),
    chooseInteractiveOption: vi.fn(), submitCustomAnswer: vi.fn(),
    ...extra,
  } as unknown as RequestCardsProps["requestCards"];
}

function renderCards(overrides: Partial<RequestCardsProps> = {}) {
  const props: RequestCardsProps = {
    requestCards: requestCardsStub(),
    cards: {
      terminalAttention: null, setTerminalAttention: vi.fn(), dismissedAttention: null, setDismissedAttention: vi.fn(),
      dismissedQuestion: null, setDismissedQuestion: vi.fn(), questionCustomText: "", setQuestionCustomText: vi.fn(),
    },
    channel: {
      approval: null, approvalCountdown: null, resolvingApproval: false, broker: { errorFor: () => null } as never,
      structuredQuestion: null, setStructuredQuestion: vi.fn(),
    },
    drafts: { questionAnswers: new Map(), queuedAnswers: new Map() },
    escArmed: false,
    sessionId: 7,
    history: { sessionId: 7, provider: "claude", ptyManaged: true, pendingReview: null } as unknown as ChatHistory,
    chatUi: null,
    chatShown: true,
    cliView: false,
    view: "chat",
    setView: vi.fn(),
    terminalReview: null,
    diffDirs: [],
    promptInputRef: createRef<HTMLTextAreaElement>(),
    setSendError: vi.fn(),
    t: zh,
    ...overrides,
  };
  return { ...render(<RequestCards {...props} />), props };
}

afterEach(() => { cleanup(); remote.on = false; });

describe("作答卡（broker 挂起代答）", () => {
  const answerable = (extra: Record<string, unknown> = {}) => requestCardsStub({
    structuredQuestions: QUESTIONS, questionAnswerable: true, ...extra,
  });

  it("桌面：给「去终端」和「提交答案」，答全后提交走 submitQuestionAnswers，去终端走 sendQuestionToTerminal", () => {
    const requestCards = answerable({ answerMap: { q: "A" } });
    renderCards({ requestCards });
    expect(screen.getByText(zh.chat.questionAnswerReady)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: zh.chat.submitAnswer }));
    expect(requestCards.submitQuestionAnswers).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: zh.chat.goTerminal }));
    expect(requestCards.sendQuestionToTerminal).toHaveBeenCalledTimes(1);
  });

  it("桌面终端视图、卡内答得了：不给「去终端作答」；答不全时提交钮禁用并提示还差几题", () => {
    renderCards({ requestCards: answerable(), view: "terminal", chatShown: false });
    expect(screen.queryByRole("button", { name: zh.chat.questionAnswerInTerminal })).toBeNull();
    expect((screen.getByRole("button", { name: zh.chat.submitAnswer }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText(zh.chat.questionAnswerIncomplete(1))).toBeTruthy();
  });

  it("手机：卡内答得了只给提交；答不了给「分步作答」并说手机上的那一句", () => {
    remote.on = true;
    const { unmount } = renderCards({ requestCards: answerable() });
    expect(screen.queryByRole("button", { name: zh.chat.goTerminal })).toBeNull();
    expect(screen.queryByRole("button", { name: zh.chat.questionAnswerStepwise })).toBeNull();
    unmount();
    const requestCards = answerable({ questionCardRepresentable: false });
    renderCards({ requestCards });
    expect(screen.getByText(zh.chat.questionNeedsStepwiseRemote)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: zh.chat.questionAnswerStepwise }));
    expect(requestCards.sendQuestionToTerminal).toHaveBeenCalledTimes(1);
  });
});

describe("同步题面卡", () => {
  const syncCard = (extra: Record<string, unknown> = {}) => requestCardsStub({
    structuredQuestions: QUESTIONS, questionAnswerable: false, questionFormProbe: { missing: true }, ...extra,
  });

  it("桌面：认不出表单照实说，给「去终端」主按钮（切终端页）和「仅收起」，没有手机按键", () => {
    const requestCards = syncCard();
    const { props } = renderCards({ requestCards });
    expect(screen.getByText(zh.chat.questionFormMissing)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: zh.chat.goTerminal }));
    expect(props.setView).toHaveBeenCalledWith("terminal");
    fireEvent.click(screen.getByRole("button", { name: zh.chat.attentionDismiss }));
    expect(requestCards.collapseQuestion).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("remote-keys")).toBeNull();
  });

  it("手机：没有「去终端」，说手机上的那一句，就地摆出终端画面与按键", () => {
    remote.on = true;
    renderCards({ requestCards: syncCard() });
    expect(screen.getByText(zh.chat.questionFormMissingRemote)).toBeTruthy();
    expect(screen.queryByRole("button", { name: zh.chat.goTerminal })).toBeNull();
    expect(screen.getByTestId("remote-keys").getAttribute("data-session")).toBe("7");
  });

  it("终端视图里收起后只留折叠条，点开交回 setQuestionOpenInTerminal", () => {
    const requestCards = syncCard({ questionFoldedInTerminal: true });
    renderCards({ requestCards, channel: {
      approval: null, approvalCountdown: null, resolvingApproval: false, broker: { errorFor: () => null } as never,
      structuredQuestion: { requestId: "q1" } as never, setStructuredQuestion: vi.fn(),
    } });
    expect(screen.queryByText(zh.chat.questionFormMissing)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: zh.chat.questionFoldedInTerminal }));
    expect(requestCards.setQuestionOpenInTerminal).toHaveBeenCalledWith("q1");
  });
});

describe("终端兜底卡", () => {
  const fallback = () => requestCardsStub({ terminalFallbackShown: true });

  it("桌面：说正在读终端，给「去终端」", () => {
    const { props } = renderCards({ requestCards: fallback(), terminalReview: "approval" });
    expect(screen.getByText(zh.chat.approvalReadingTerminal)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: zh.chat.goTerminal }));
    expect(props.setView).toHaveBeenCalledWith("terminal");
    expect(screen.queryByTestId("remote-keys")).toBeNull();
  });

  it("手机：没有按钮，把终端画面与按键摆进卡里", () => {
    remote.on = true;
    renderCards({ requestCards: fallback(), terminalReview: "approval" });
    expect(screen.getByText(zh.chat.remoteKeysHint)).toBeTruthy();
    expect(screen.getByTestId("remote-keys")).toBeTruthy();
    expect(screen.queryByRole("button", { name: zh.chat.goTerminal })).toBeNull();
  });

  it("没有 terminalReview 时不渲染", () => {
    renderCards({ requestCards: fallback(), terminalReview: null });
    expect(screen.queryByText(zh.chat.approvalReadingTerminal)).toBeNull();
  });
});

describe("折叠条", () => {
  it("收起的屏幕提示与收起的题面各一条，点开原样恢复", () => {
    const dismissedAttention = { id: "p", kind: "approval", text: "Continue?" } as TerminalAttention;
    const dismissedQuestion = { requestId: "q9" } as never;
    const cards = {
      terminalAttention: null, setTerminalAttention: vi.fn(), dismissedAttention, setDismissedAttention: vi.fn(),
      dismissedQuestion, setDismissedQuestion: vi.fn(), questionCustomText: "", setQuestionCustomText: vi.fn(),
    };
    const setStructuredQuestion = vi.fn();
    renderCards({ cards, channel: {
      approval: null, approvalCountdown: null, resolvingApproval: false, broker: { errorFor: () => null } as never,
      structuredQuestion: null, setStructuredQuestion,
    } });
    fireEvent.click(screen.getByRole("button", { name: zh.chat.attentionCollapsedRestore }));
    expect(cards.setTerminalAttention).toHaveBeenCalledWith(dismissedAttention);
    expect(cards.setDismissedAttention).toHaveBeenCalledWith(null);
    fireEvent.click(screen.getByRole("button", { name: zh.chat.questionCollapsedRestore }));
    expect(setStructuredQuestion).toHaveBeenCalledWith(dismissedQuestion);
    expect(cards.setDismissedQuestion).toHaveBeenCalledWith(null);
  });
});
