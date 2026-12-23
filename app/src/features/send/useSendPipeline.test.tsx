// 发送管线（useSendPipeline / useUndo）：发送锁与中断锁的互斥、换会话作废锁、正文消息按会话串行投递、
// 宿主排队的自动投递、中断后发送、撤回成功后原文放回输入框。写终端的底座（features/terminalIo）与后端换成桩。
import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ChatHistory, ChatItem, ChatUi, QueuedPromptDto } from "../../api";
import { zh } from "../../i18n/zh";
import { outgoingStore } from "../../views/chat/outgoingPrompts";
import { useSessionScope } from "../../views/chat/sessionScope";

const api = vi.hoisted(() => ({
  getChatHistory: vi.fn(),
  managedTerminalScreen: vi.fn(),
  writeManagedTerminal: vi.fn(),
  promptQueueClaim: vi.fn(),
  promptQueueFinish: vi.fn(),
  promptQueueRelease: vi.fn(),
  promptQueueEnqueue: vi.fn(),
  openNewSessionWindow: vi.fn(),
}));
vi.mock("../../api", async (importActual) => ({ ...(await importActual<typeof import("../../api")>()), ...api }));
const confirm = vi.hoisted(() => ({ appConfirm: vi.fn() }));
vi.mock("../../confirm", () => confirm);
const undo = vi.hoisted(() => ({ performUndo: vi.fn() }));
vi.mock("../../views/chat/undoTerminal", async (importActual) => ({
  ...(await importActual<typeof import("../../views/chat/undoTerminal")>()),
  performUndo: undo.performUndo,
}));

const { useSendPipeline } = await import("./useSendPipeline");
type Deps = Parameters<typeof useSendPipeline>[0];

let nextSid = 600;
const user = (id: string, text: string): ChatItem => ({ type: "user_text", id, timestamp: null, text } as ChatItem);

function setup(overrides: Partial<Omit<Deps, "scope">> = {}) {
  const sessionId = overrides.sessionId ?? ++nextSid;
  const submits: string[] = [];
  const io = {
    setNeedsTakeover: vi.fn(),
    retryRef: { current: null },
    rememberStartupFailure: (text: string) => text,
    terminalReadyMessages: { exited: () => "", failed: "", timeout: "" },
    failWithError: vi.fn(),
    submitToTerminal: vi.fn(async (_sid: number, content: string) => { submits.push(content); }),
    resumedAtRef: { current: 0 },
    ensureWritableTerminal: vi.fn(async () => true),
  };
  const deps = {
    sessionId,
    t: zh,
    history: { sessionId, provider: "claude", connected: true, status: "waiting", items: [] } as unknown as ChatHistory,
    chatUi: { interrupt_input: "\x1b", queue_input: "\t" } as unknown as ChatUi,
    provider: "claude",
    cwd: "C:/repo",
    dirGone: false,
    dirGoneOrigin: null,
    launchInfo: null,
    chatPage: false,
    chatShown: true,
    tone: "waiting",
    toneRef: { current: "waiting" },
    loading: false,
    items: [] as ChatItem[],
    itemsRef: { current: [] as ChatItem[] },
    setItemsFor: vi.fn(),
    offsetRef: { current: 0 },
    queueAcks: [],
    refreshRef: { current: async () => {} },
    undoPendingRef: { current: false },
    sending: false,
    setSending: vi.fn(),
    setSendError: vi.fn(),
    isCurrentOperation: () => true,
    activeSessionRef: { current: sessionId },
    leftBlockedRef: { current: new Map<number, boolean>() },
    interactionBlockedRef: { current: false },
    blockedMessage: () => zh.chat.cardLockPrompt,
    terminalAttention: null,
    setTerminalAttention: vi.fn(),
    terminalReview: null,
    approval: null,
    brokerOwnsReview: false,
    terminalEverShownRef: { current: false },
    attentionGrammar: { provider: "claude", selectorAnchors: [], attentionPatterns: [] },
    partialImageDraftsRef: { current: new Set<number>() },
    setImageDraftBlocked: vi.fn(),
    setAttachmentNotice: vi.fn(),
    prompt: "",
    attachments: [],
    promptRef: { current: "" },
    attachmentsRef: { current: [] },
    setPrompt: vi.fn(),
    setAttachments: vi.fn(),
    fillPromptText: vi.fn(),
    promptInputRef: { current: null },
    nativeDraft: { tidy: vi.fn(async () => ({ kind: "clean", verified: true })), dismiss: vi.fn(), setNext: vi.fn(), moved: false },
    sideQuestions: { answers: [], add: vi.fn(), settle: vi.fn(), remove: vi.fn(), clear: vi.fn() },
    io,
    queue: {
      outgoing: [], persistedQueue: [] as QueuedPromptDto[], refreshPromptQueue: vi.fn(async () => {}), upsertPromptQueue: vi.fn(),
      queueBusy: false, setQueueBusy: vi.fn(), queueHeldByStop: false,
    },
    firstPrompt: { firstEchoRef: { current: null }, unclaimedTempsRef: { current: new Set<number>() }, handoffRef: { current: null } },
    openTerminalMenu: vi.fn(async () => true),
    ...overrides,
  } as unknown as Omit<Deps, "scope">;
  const hook = renderHook((props: Omit<Deps, "scope">) => {
    const scope = useSessionScope();
    return { send: useSendPipeline({ ...props, scope }), scope };
  }, { initialProps: deps });
  return { ...hook, deps, io, submits };
}

beforeEach(() => {
  for (const fn of [...Object.values(api), confirm.appConfirm, undo.performUndo]) fn.mockReset();
  api.writeManagedTerminal.mockResolvedValue(undefined);
  api.promptQueueFinish.mockResolvedValue(undefined);
  api.getChatHistory.mockResolvedValue({ status: "waiting", pendingReview: null, screenState: null });
});

describe("发送锁与中断锁", () => {
  it("一次发送类动作在途时，第二次（含正文消息）被挡下；完成后放开", async () => {
    const { result } = setup();
    let release: () => void = () => {};
    const body = vi.fn(() => new Promise<boolean>((resolve) => { release = () => resolve(true); }));
    let first: Promise<boolean> | undefined;
    act(() => { first = result.current.send.withSendGuard(body); });
    await waitFor(() => expect(body).toHaveBeenCalledTimes(1));
    await expect(result.current.send.withSendGuard(async () => true)).resolves.toBe(false);
    await expect(result.current.send.withSendGuard(async () => true, { detached: true })).resolves.toBe(false);
    await act(async () => { release(); await first; });
    await expect(result.current.send.withSendGuard(async () => true)).resolves.toBe(true);
  });

  it("换会话（sessionScope 归零）即作废旧锁：新会话的发送不被旧的在途动作挡住", async () => {
    const { result } = setup();
    const body = vi.fn(() => new Promise<boolean>(() => {}));
    act(() => { void result.current.send.withSendGuard(body); });
    await waitFor(() => expect(body).toHaveBeenCalledTimes(1));
    await expect(result.current.send.withSendGuard(async () => true)).resolves.toBe(false);
    act(() => result.current.scope.reset());
    await expect(result.current.send.withSendGuard(async () => true)).resolves.toBe(true);
  });

  it("中断后发送在途时（中断锁），sendText、第二次中断后发送、只中断、正文消息都被挡下；完成后放开", async () => {
    // sending 是装配层的状态，这里 setSending 是桩、sending 一直是 false：挡人的只有中断锁本身。
    const toneRef = { current: "running" };
    const { result, io, submits } = setup({ tone: "running", toneRef, prompt: "停下来做这个", promptRef: { current: "停下来做这个" } });
    let releaseInterrupt: () => void = () => {};
    api.writeManagedTerminal.mockImplementationOnce(() => new Promise<void>((resolve) => {
      releaseInterrupt = () => { toneRef.current = "waiting"; resolve(); };
    }));
    let first: Promise<void> | undefined;
    act(() => { first = result.current.send.interruptAndSend(); });
    await waitFor(() => expect(api.writeManagedTerminal).toHaveBeenCalledTimes(1));
    await expect(result.current.send.sendText("插队")).resolves.toBe(false);
    await expect(result.current.send.withSendGuard(async () => true, { detached: true })).resolves.toBe(false);
    await act(async () => { await result.current.send.interruptAndSend(); });
    act(() => result.current.send.sendInterrupt());
    expect(api.writeManagedTerminal).toHaveBeenCalledTimes(1);
    expect(io.submitToTerminal).not.toHaveBeenCalled();
    await act(async () => { releaseInterrupt(); await first; });
    await waitFor(() => expect(submits).toEqual(["停下来做这个"]));
    await expect(result.current.send.withSendGuard(async () => true)).resolves.toBe(true);
  });

  it("终端在等交互：不写终端，错误条说卡片那一句", async () => {
    const { result, deps, io } = setup({ interactionBlockedRef: { current: true } });
    await expect(result.current.send.withSendGuard(async () => true)).resolves.toBe(false);
    expect(io.ensureWritableTerminal).not.toHaveBeenCalled();
    expect(deps.setSendError).toHaveBeenLastCalledWith(zh.chat.cardLockPrompt);
  });
});

describe("正文消息", () => {
  it("连发两条：先上屏，按发出的顺序依次写进终端，后一条等前一条写完", async () => {
    let gate: () => void = () => {};
    const { result, rerender, deps, io, submits } = setup();
    io.submitToTerminal.mockImplementationOnce(async (_sid: number, content: string) => {
      await new Promise<void>((resolve) => { gate = resolve; });
      submits.push(content);
    });
    const sid = deps.sessionId;
    act(() => { void result.current.send.sendPrompt({ prompt: "第一条", attachments: [] }); });
    rerender({ ...deps, prompt: "", sending: false });
    act(() => { void result.current.send.sendPrompt({ prompt: "第二条", attachments: [] }); });
    await waitFor(() => expect(outgoingStore.get(sid).map((entry) => entry.text)).toEqual(["第一条", "第二条"]));
    expect(submits).toEqual([]);
    await act(async () => { gate(); });
    await waitFor(() => expect(submits).toEqual(["第一条", "第二条"]));
    await waitFor(() => expect(outgoingStore.get(sid).every((entry) => entry.phase === "pending")).toBe(true));
  });

  it("输入框里正是这次提交的原文时清空；发送途中又写了新字就不动", async () => {
    const { result, deps } = setup({ prompt: "hello", promptRef: { current: "hello" } });
    await act(async () => { await result.current.send.sendPrompt(); });
    expect(deps.setPrompt).toHaveBeenCalledWith("");
    const other = setup({ prompt: "hello", promptRef: { current: "hello, and more" } });
    await act(async () => { await other.result.current.send.sendPrompt(); });
    expect(other.deps.setPrompt).not.toHaveBeenCalledWith("");
  });
});

describe("排队投递", () => {
  it("空闲、连着、没扣下时，自动领取排着的第一条发出去，并结算队列", async () => {
    const held = { id: 7, sessionId: 0, state: "held", draft: { prompt: "排着的", attachments: [] } } as unknown as QueuedPromptDto;
    api.promptQueueClaim.mockImplementation(async (_sid: number, id: number) => ({ ...held, id, updatedAt: 71 }));
    const sid = ++nextSid;
    const queued = { ...held, sessionId: sid };
    const { submits, deps } = setup({
      sessionId: sid,
      queue: {
        outgoing: [], persistedQueue: [queued], refreshPromptQueue: vi.fn(async () => {}), upsertPromptQueue: vi.fn(),
        queueBusy: false, setQueueBusy: vi.fn(), queueHeldByStop: false,
      } as unknown as Deps["queue"],
    });
    await waitFor(() => expect(api.promptQueueClaim).toHaveBeenCalledWith(sid, 7));
    await waitFor(() => expect(submits).toEqual(["排着的"]));
    await waitFor(() => expect(api.promptQueueFinish).toHaveBeenCalledWith(sid, 7, true, 71));
    expect(deps.queue.setQueueBusy).toHaveBeenCalledWith(true);
  });

  it("回合在跑、停止扣下、对话会话：都不自动投递", async () => {
    const queued = { id: 8, sessionId: 0, state: "held", draft: { prompt: "x", attachments: [] } } as unknown as QueuedPromptDto;
    for (const extra of [{ tone: "running" }, { chatPage: true }]) {
      const sid = ++nextSid;
      setup({
        sessionId: sid, ...extra,
        queue: { outgoing: [], persistedQueue: [{ ...queued, sessionId: sid }], refreshPromptQueue: vi.fn(async () => {}), upsertPromptQueue: vi.fn(), queueBusy: false, setQueueBusy: vi.fn(), queueHeldByStop: false } as unknown as Deps["queue"],
      });
    }
    const sid = ++nextSid;
    setup({
      sessionId: sid,
      queue: { outgoing: [], persistedQueue: [{ ...queued, sessionId: sid }], refreshPromptQueue: vi.fn(async () => {}), upsertPromptQueue: vi.fn(), queueBusy: false, setQueueBusy: vi.fn(), queueHeldByStop: true } as unknown as Deps["queue"],
    });
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(api.promptQueueClaim).not.toHaveBeenCalled();
  });
});

describe("中断后发送", () => {
  it("先写中断键，等回合停下再把草稿发出去", async () => {
    const toneRef = { current: "running" };
    const { result, submits } = setup({ tone: "running", toneRef, prompt: "停下来做这个", promptRef: { current: "停下来做这个" } });
    api.writeManagedTerminal.mockImplementation(async () => { toneRef.current = "waiting"; });
    await act(async () => { await result.current.send.interruptAndSend(); });
    expect(api.writeManagedTerminal).toHaveBeenCalledWith(expect.any(Number), "\x1b");
    await waitFor(() => expect(submits).toEqual(["停下来做这个"]));
  });

  it("回合 5 秒内没停：不发，说中断超时", async () => {
    vi.useFakeTimers();
    try {
      const { result, deps, submits } = setup({ tone: "running", toneRef: { current: "running" }, prompt: "x", promptRef: { current: "x" } });
      let done: Promise<void> | undefined;
      act(() => { done = result.current.send.interruptAndSend(); });
      await act(async () => { await vi.advanceTimersByTimeAsync(5_200); await done; });
      expect(deps.setSendError).toHaveBeenCalledWith(zh.chat.interruptTimeout);
      expect(submits).toEqual([]);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("撤回", () => {
  it("确认后撤回成功：原文放回输入框，亮「已撤回」回执", async () => {
    confirm.appConfirm.mockResolvedValue(true);
    undo.performUndo.mockImplementation(async (run: { onUndone: () => void }) => { run.onUndone(); return { kind: "done", clean: true }; });
    const items = [user("u1", "第一问"), user("u2", "第二问")];
    const { result, deps } = setup({
      chatUi: { undo: { command: "/undo", count_arg: true } } as unknown as ChatUi,
      items, itemsRef: { current: items },
    });
    expect([...(result.current.send.chatActions.undoableIds ?? [])]).toEqual(["u1", "u2"]);
    await act(async () => { await result.current.send.undoFrom("u1", "第一问"); });
    expect(undo.performUndo).toHaveBeenCalledWith(expect.objectContaining({ turns: 2, text: "第一问" }));
    const update = vi.mocked(deps.setPrompt).mock.calls.at(-1)![0] as (current: string) => string;
    expect(update("")).toBe("第一问");
    expect(update("草稿")).toBe("第一问\n\n草稿");
    expect(result.current.send.undoNotice).toBe(true);
  });

  it("回合在跑时不撤，说明原因；CLI 拒绝时照实报那一行", async () => {
    const items = [user("u1", "问")];
    const running = setup({ chatUi: { undo: { command: "/undo", count_arg: true } } as unknown as ChatUi, items, itemsRef: { current: items }, toneRef: { current: "running" } });
    await act(async () => { await running.result.current.send.undoFrom("u1", "问"); });
    expect(running.deps.setSendError).toHaveBeenCalledWith(zh.chat.undoBusy);
    confirm.appConfirm.mockResolvedValue(true);
    undo.performUndo.mockResolvedValue({ kind: "rejected", line: "Nothing to undo" });
    const idle = setup({ chatUi: { undo: { command: "/undo", count_arg: true } } as unknown as ChatUi, items, itemsRef: { current: items } });
    await act(async () => { await idle.result.current.send.undoFrom("u1", "问"); });
    expect(idle.deps.setSendError).toHaveBeenCalledWith(zh.chat.undoRejected("Nothing to undo"));
  });
});
