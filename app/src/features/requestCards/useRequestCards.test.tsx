// 卡片作答（features/requestCards）：broker 审批与屏幕审批的作答、作答卡提交、展示卡 180s 过期、
// 终端兜底卡的出现与压制、审批卡 Esc 两段式确认、题面卡排队答案的落键。
// broker 的接收通道（useApprovalChannel）换成可控的桩，结算（useBrokerResolver）与写终端换成 mock。
import { act, renderHook, waitFor } from "@testing-library/react";
import { useRef, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ChatHistory, ChatItem, RuntimeRequest } from "../../api";
import { zh } from "../../i18n/zh";
import type { TerminalAttention } from "../../terminalAttention";
import { useSessionScope } from "../../views/chat/sessionScope";

const api = vi.hoisted(() => ({
  writeManagedTerminal: vi.fn(),
  dismissInteractiveQuestion: vi.fn(),
  refreshSessionModel: vi.fn(),
}));
vi.mock("../../api", async (importActual) => ({ ...(await importActual<typeof import("../../api")>()), ...api }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock("../../views/chat/chatDiag", async (importActual) => ({
  ...(await importActual<typeof import("../../views/chat/chatDiag")>()),
  logChatEvent: vi.fn(),
}));
vi.mock("../../views/chat/useQuestionFormProbe", () => ({ useQuestionFormProbe: () => null }));
const broker = vi.hoisted(() => ({ respond: vi.fn() }));
vi.mock("../../views/chat/BrokerApprovalCard", async (importActual) => ({
  ...(await importActual<typeof import("../../views/chat/BrokerApprovalCard")>()),
  useBrokerResolver: () => ({ resolving: false, respond: broker.respond, errorFor: () => null }),
}));
// 接收通道的桩：只留卡片作答要读写的那几样状态。
vi.mock("../../views/chat/useApprovalChannel", () => ({
  useApprovalChannel: () => {
    const [approval, setApproval] = useState<RuntimeRequest | null>(null);
    const [structuredQuestion, setStructuredQuestion] = useState<RuntimeRequest | null>(null);
    const [approvalAwaitingIds, setApprovalAwaitingIds] = useState<string[]>([]);
    const [brokerOwnsReview, setBrokerOwnsReview] = useState(false);
    return {
      approval, setApproval, approvalCountdown: null, approvalTimedOut: false,
      structuredQuestion, setStructuredQuestion, liveQuestionId: structuredQuestion?.requestId ?? null,
      approvalAwaitingIds, setApprovalAwaitingIds, brokerOwnsReview, setBrokerOwnsReview,
      lastInteractiveQuestionRef: { current: null },
      collapsedQuestionIdRef: { current: null },
      answeringApprovalIdRef: { current: null },
    };
  },
}));

const { useRequestCardState, useCardChannel, useQuestionDrafts } = await import("./useRequestCardState");
const { useCardLifecycle, useApprovalEscConfirm } = await import("./useCardLifecycle");
const { useRequestCards } = await import("./useRequestCards");
// 走真实的薄口：它内部调的是上面 mock 掉的 api.writeManagedTerminal，断言照旧看那里。
const { writeTerminalKeys } = await import("../terminalIo/useTerminalIo");

let nextSid = 900;

type Props = { history: ChatHistory | null; items: ChatItem[] };

function harness(sessionId: number) {
  const setSendError = vi.fn();
  // 按 ChatWindow 的顺序装配：状态 → 通道 → 草稿 → 生命周期 → Esc 确认 → 作答。
  const hook = renderHook(({ history, items }: Props) => {
    const scope = useSessionScope();
    const activeSessionRef = useRef(sessionId);
    const terminalMenuOpenRef = useRef(false);
    const terminalMenuSeenRef = useRef(false);
    const [, setTerminalMenuOpen] = useState(false);
    const viewRef = useRef<"chat" | "terminal">("chat");
    const cards = useRequestCardState({
      scope, activeSessionRef, terminalEverShownRef: useRef(false),
      modelPickerOpenPendingRef: useRef(false), terminalMenuOpenRef, terminalMenuSeenRef, setTerminalMenuOpen,
      silentProbeRef: useRef(false), modelProbeConfirmedRef: useRef(false),
      learnModelLabelsRef: useRef(() => {}), autoPickModelRef: useRef(() => false), finishSilentProbeRef: useRef(() => {}),
    });
    const channel = useCardChannel({
      scope, sessionId, t: zh, history, chatPage: false, activeSessionRef, viewRef, setView: vi.fn(),
      shellChannelError: vi.fn(), terminalMenuOpenRef, cards,
    });
    const drafts = useQuestionDrafts(channel.structuredQuestion);
    const life = useCardLifecycle({
      sessionId, t: zh, tRef: useRef(zh), history, items, tailGrowthRef: useRef(0), activeSessionRef,
      setSendError, setSendErrorText: vi.fn(), cards, channel, drafts,
    });
    const esc = useApprovalEscConfirm({ approval: channel.approval, terminalAttention: cards.terminalAttention, sessionId });
    const requestCards = useRequestCards({
      sessionId, t: zh, history, provider: "claude", chatUi: null, chatShown: true, view: "chat", setView: vi.fn(),
      settingsOpen: false,
      terminalReview: history?.pendingReview && history.pendingReview !== "gate" ? history.pendingReview : null,
      isCurrentOperation: () => true, setSendError, writeKeys: writeTerminalKeys, mountedRef: useRef(true), lastScreenRef: useRef(""),
      attentionGrammarRef: useRef({} as never), setMenuWatchUntil: vi.fn(),
      terminalMenuOpenRef, terminalMenuSeenRef, setTerminalMenuOpen,
      cards, channel, drafts, life, denyViaEsc: esc.denyViaEsc,
    });
    return { cards, channel, drafts, life, esc, requestCards };
  }, { initialProps: { history: historyOf(sessionId), items: [] } });
  return { ...hook, setSendError };
}

function historyOf(sessionId: number, extra: Partial<ChatHistory> = {}): ChatHistory {
  return { sessionId, provider: "claude", status: "running", items: [], pendingReview: null, ptyManaged: true, ...extra } as unknown as ChatHistory;
}

function brokerRequest(sessionId: number, extra: Partial<RuntimeRequest>): RuntimeRequest {
  return {
    sessionId, requestId: "r1", provider: "claude", kind: "approval", status: "pending", toolName: "Bash",
    description: null, input: JSON.stringify({ command: "ls" }), permissionSuggestions: [],
    responseCapability: { type: "broker_live" }, ...extra,
  } as RuntimeRequest;
}

const QUESTION_INPUT = JSON.stringify({
  questions: [{ header: "仓库名", question: "新仓库叫什么？", multiSelect: false, options: [{ label: "A" }, { label: "B" }] }],
});

beforeEach(() => {
  api.writeManagedTerminal.mockReset().mockResolvedValue(undefined);
  api.dismissInteractiveQuestion.mockReset().mockResolvedValue(undefined);
  api.refreshSessionModel.mockReset().mockResolvedValue(undefined);
  broker.respond.mockReset().mockResolvedValue({ ok: true });
});
afterEach(() => { vi.useRealTimers(); });

describe("审批作答", () => {
  it("broker 审批：卡上点允许经 broker 结算，结算成功后卡片收走", async () => {
    const sid = ++nextSid;
    const { result } = harness(sid);
    act(() => result.current.channel.setApproval(brokerRequest(sid, {})));
    expect(result.current.requestCards.approvalModel?.channel).toBe("broker");
    expect(result.current.requestCards.approvalModel?.live).toBe(true);
    await act(async () => { result.current.requestCards.decideCardApproval("allow_once"); });
    expect(broker.respond).toHaveBeenCalledWith("r1", "allow_once");
    await waitFor(() => expect(result.current.channel.approval).toBeNull());
    expect(result.current.channel.brokerOwnsReview).toBe(true);
    expect(api.writeManagedTerminal).not.toHaveBeenCalled();
  });

  it("屏幕审批：决定换成按键写进终端，写完收卡并压住兜底卡", async () => {
    const sid = ++nextSid;
    const { result } = harness(sid);
    const attention: TerminalAttention = {
      id: "claude:command-approval", kind: "approval", text: "Run ls?",
      options: [{ label: "Yes", input: "1", role: "allow_once" }, { label: "No", input: "3", role: "deny" }],
    };
    act(() => result.current.cards.revealTerminalAttention(attention));
    expect(result.current.requestCards.commandAttention?.id).toBe("claude:command-approval");
    expect(result.current.requestCards.approvalModel?.channel).toBe("terminal");
    await act(async () => { result.current.requestCards.decideCardApproval("allow_once"); });
    expect(api.writeManagedTerminal).toHaveBeenCalledWith(sid, "1");
    await waitFor(() => expect(result.current.cards.terminalAttention).toBeNull());
    expect(result.current.life.screenAnswered).toBe(true);
    expect(broker.respond).not.toHaveBeenCalled();
  });

  it("Esc 两段式：第一下只点亮确认，3 秒内第二下才拒绝；过了 3 秒确认态撤下", async () => {
    const sid = ++nextSid;
    const { result } = harness(sid);
    act(() => result.current.channel.setApproval(brokerRequest(sid, {})));
    const esc = () => act(() => { window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", cancelable: true })); });
    esc();
    expect(result.current.esc.escArmed).toBe(true);
    expect(broker.respond).not.toHaveBeenCalled();
    await act(async () => { esc(); });
    expect(broker.respond).toHaveBeenCalledWith("r1", "deny");

    vi.useFakeTimers();
    const denied = vi.fn();
    act(() => result.current.esc.denyViaEsc(denied));
    expect(result.current.esc.escArmed).toBe(true);
    act(() => { vi.advanceTimersByTime(3_000); });
    expect(result.current.esc.escArmed).toBe(false);
    act(() => result.current.esc.denyViaEsc(denied));
    expect(denied).not.toHaveBeenCalled();
  });
});

describe("提问作答与过期", () => {
  it("作答卡：逐题点选后提交，答案经 broker 回给 hook，卡片收走", async () => {
    const sid = ++nextSid;
    const { result } = harness(sid);
    act(() => result.current.channel.setStructuredQuestion(brokerRequest(sid, {
      requestId: "q1", kind: "question", toolName: "AskUserQuestion", input: QUESTION_INPUT,
    })));
    expect(result.current.requestCards.questionAnswerable).toBe(true);
    expect(result.current.requestCards.unansweredCount).toBe(1);
    act(() => result.current.requestCards.selectQuestionOption(0, "B"));
    expect(result.current.requestCards.unansweredCount).toBe(0);
    await act(async () => { await result.current.requestCards.submitQuestionAnswers(); });
    expect(broker.respond).toHaveBeenCalledTimes(1);
    const [requestId, choice] = broker.respond.mock.calls[0] as [string, string];
    expect(requestId).toBe("q1");
    expect(choice.startsWith("answers:")).toBe(true);
    expect(JSON.parse(choice.slice("answers:".length))).toEqual({ "新仓库叫什么？": "B" });
    expect(result.current.channel.structuredQuestion).toBeNull();
  });

  it("展示卡 180 秒没被接管就过期：说清去向，并清掉后端待处理表", () => {
    vi.useFakeTimers();
    const sid = ++nextSid;
    const { result, setSendError } = harness(sid);
    act(() => result.current.channel.setStructuredQuestion(brokerRequest(sid, {
      requestId: "q2", kind: "question", toolName: "AskUserQuestion", input: QUESTION_INPUT,
      responseCapability: { type: "terminal_live" },
    })));
    act(() => { vi.advanceTimersByTime(179_000); });
    expect(result.current.channel.structuredQuestion).not.toBeNull();
    act(() => { vi.advanceTimersByTime(1_000); });
    expect(result.current.channel.structuredQuestion).toBeNull();
    expect(setSendError).toHaveBeenCalledWith(zh.chat.questionExpired, { terminal: true });
    expect(api.dismissInteractiveQuestion).toHaveBeenCalledWith(sid);
  });

  it("排队答案：题面卡上先点选，屏幕认出表单后自动落键并收卡", async () => {
    const sid = ++nextSid;
    const { result } = harness(sid);
    act(() => result.current.channel.setStructuredQuestion(brokerRequest(sid, {
      requestId: "q3", kind: "question", toolName: "AskUserQuestion", input: QUESTION_INPUT,
      responseCapability: { type: "terminal_live" },
    })));
    act(() => result.current.requestCards.toggleQueuedAnswer(0, "B"));
    expect(result.current.requestCards.queuedLabels).toEqual(["B"]);
    expect(api.writeManagedTerminal).not.toHaveBeenCalled();
    act(() => result.current.cards.revealTerminalAttention({
      id: "claude:ask", kind: "question", text: "新仓库叫什么？",
      options: [
        { label: "A", input: "\r", kind: "choice", position: 0, focused: true },
        { label: "B", input: "\x1b[B\r", kind: "choice", position: 1 },
      ],
    }));
    await waitFor(() => expect(api.writeManagedTerminal).toHaveBeenCalledWith(sid, "\x1b[B\r"));
    await waitFor(() => expect(result.current.cards.terminalAttention).toBeNull());
    expect(result.current.drafts.queuedAnswers.size).toBe(0);
  });

  it("多选排队答案：屏幕认出表单后按顺序逐条落键到本会话，提交仍归用户", async () => {
    const sid = ++nextSid;
    const { result } = harness(sid);
    act(() => result.current.channel.setStructuredQuestion(brokerRequest(sid, {
      requestId: "q4", kind: "question", toolName: "AskUserQuestion",
      input: JSON.stringify({ questions: [{ header: "范围", question: "改哪些？", multiSelect: true, options: [{ label: "A" }, { label: "B" }, { label: "C" }] }] }),
      responseCapability: { type: "terminal_live" },
    })));
    act(() => result.current.requestCards.toggleQueuedAnswer(0, "A"));
    act(() => result.current.requestCards.toggleQueuedAnswer(0, "C"));
    expect(api.writeManagedTerminal).not.toHaveBeenCalled();
    act(() => result.current.cards.revealTerminalAttention({
      id: "kimi:ask", kind: "question", text: "改哪些？", absoluteKeys: true,
      options: [
        { label: "A", input: "1", kind: "choice", position: 0, focused: true },
        { label: "B", input: "2", kind: "choice", position: 1 },
        { label: "C", input: "3", kind: "choice", position: 2 },
        { label: "Submit", input: "\r", kind: "submit", position: 3 },
      ],
    }));
    await waitFor(() => expect(api.writeManagedTerminal).toHaveBeenCalledTimes(2));
    expect(api.writeManagedTerminal.mock.calls).toEqual([[sid, "1"], [sid, "3"]]);
    // 提交归用户：卡还在，A、C 已镜像成勾选。
    await waitFor(() => expect(result.current.cards.terminalAttention?.options?.filter((o) => o.selected).map((o) => o.label)).toEqual(["A", "C"]));
  });
});

describe("终端兜底卡", () => {
  it("有待处理审批但没有结构化卡时出兜底卡；broker 接管或屏幕卡刚答完时压住；可折叠", () => {
    const sid = ++nextSid;
    const { result, rerender } = harness(sid);
    expect(result.current.requestCards.terminalFallbackShown).toBe(false);
    rerender({ history: historyOf(sid, { pendingReview: "approval" }), items: [] });
    expect(result.current.requestCards.terminalFallbackShown).toBe(true);
    expect(result.current.requestCards.hasOverlayCard).toBe(true);
    const fold = result.current.requestCards.foldFor(result.current.requestCards.fallbackFoldKey);
    act(() => fold?.onFold());
    expect(result.current.requestCards.foldFor(result.current.requestCards.fallbackFoldKey)?.folded).toBe(true);

    act(() => result.current.life.setScreenAnswered(true));
    expect(result.current.requestCards.terminalFallbackShown).toBe(false);
    act(() => result.current.life.setScreenAnswered(false));
    act(() => result.current.channel.setBrokerOwnsReview(true));
    expect(result.current.requestCards.terminalFallbackShown).toBe(false);
    // pendingReview 清空：broker 接管标记随之复位。
    rerender({ history: historyOf(sid), items: [] });
    expect(result.current.channel.brokerOwnsReview).toBe(false);
  });

  it("托管终端写不进（ptyManaged=false）时不出兜底卡", () => {
    const sid = ++nextSid;
    const { result, rerender } = harness(sid);
    rerender({ history: historyOf(sid, { pendingReview: "approval", ptyManaged: false }), items: [] });
    expect(result.current.requestCards.terminalFallbackShown).toBe(false);
  });
});
