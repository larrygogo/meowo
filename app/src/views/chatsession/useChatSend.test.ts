import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { cancelAcpTurn, promptQueueEnqueue, promptQueueFinish, promptQueueRelease, sendAcpPrompt, type ChatHistory, type QueuedPromptDto } from "../../api";
import { useChatSend } from "./useChatSend";
import { promptQueueClaim, promptQueueClaimBatch, promptQueueList, promptQueueRetry } from "../../api";
import { useAutoDelivery } from "../../features/send/queueDelivery";

const calls: string[] = [];
const queued = (id: number, prompt = "顺便看看"): QueuedPromptDto => ({ id, sessionId: 7, state: "held", draft: { prompt, attachments: [] } } as unknown as QueuedPromptDto);
// 宿主队列里排着的：先排的一条、Ctrl+Enter 刚排进去的一条。
let stored: QueuedPromptDto[] = [];

vi.mock("../../hooks/useTauriEvent", () => ({ useTauriEvent: () => {} }));
vi.mock("../../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../api")>()),
  promptQueueList: vi.fn(async () => stored),
  promptQueueClaimBatch: vi.fn(async () => {
    const items = stored.filter(item => item.state === "held");
    for (const item of items) calls.push(`claim ${item.id}`);
    return items;
  }),
  promptQueueEnqueue: vi.fn(async () => { calls.push("enqueue"); return queued(9); }),
  promptQueueClaim: vi.fn(async (_sid: number, id: number) => { calls.push(`claim ${id}`); return stored.find((item) => item.id === id) ?? null; }),
  promptQueueFinish: vi.fn(async () => true),
  promptQueueRetry: vi.fn(async () => true),
  cancelAcpTurn: vi.fn(async () => { calls.push("cancel"); }),
  promptQueueRelease: vi.fn(async () => { calls.push("release"); }),
  sendAcpPrompt: vi.fn(async (_sid: number, text: string) => { calls.push(`send ${text}`); }),
}));

// Kimi、Antigravity 这类走 ACP 的：回合中不收话（chatMidTurnInput 不为真）。
const history = { connected: true, acp: true, chatMidTurnInput: false } as unknown as ChatHistory;

function setup() {
  return renderHook(() => useChatSend({
    sessionId: 7, history, running: true, turnRunningRef: { current: true }, turnRunning: true, onError: () => {},
  }));
}

describe("回合中不收话的对话会话：中断并发送", () => {
  beforeEach(() => { calls.length = 0; stored = []; vi.clearAllMocks(); });

  it.each([false, true])("领取中切换会话归还消息，批量 %s", async batch => {
    stored = batch ? [queued(3), queued(9)] : [queued(3)];
    const hook = renderHook((sessionId: number) => useChatSend({
      sessionId, history, running: true, turnRunning: true, turnRunningRef: { current: true }, onError: () => {},
    }), { initialProps: 7 });
    let resume!: () => void;
    const pending = new Promise<void>(resolve => { resume = resolve; });
    if (batch) vi.mocked(promptQueueClaimBatch).mockImplementationOnce(() => pending.then(() => stored));
    else vi.mocked(promptQueueClaim).mockImplementationOnce(() => pending.then(() => stored[0]));
    let delivery!: Promise<void>;
    await act(async () => {
      delivery = batch ? hook.result.current.interruptAndRelease() : hook.result.current.deliver(stored[0]);
    });
    hook.rerender(8);
    await act(async () => { resume(); await delivery; });
    expect(sendAcpPrompt).not.toHaveBeenCalled();
    for (const item of stored) expect(promptQueueRetry).toHaveBeenCalledWith(7, item.id);
  });

  it("三次失败后仍会退避重试", async () => {
    vi.useFakeTimers();
    const deliver = vi.fn(async () => {});
    const hook = renderHook(() => useAutoDelivery([queued(3)], true, deliver));
    try {
      for (const delay of [1000, 2000, 4000]) {
        hook.rerender();
        await act(async () => { await vi.advanceTimersByTimeAsync(delay); });
      }
      expect(deliver).toHaveBeenCalledTimes(4);
    } finally {
      hook.unmount();
      vi.useRealTimers();
    }
  });

  it("自动领取失败后不会立刻重复领取", async () => {
    stored = [queued(3)];
    vi.mocked(promptQueueClaim).mockRejectedValueOnce(new Error("offline"));
    const { unmount } = renderHook(() => useChatSend({
      sessionId: 7, history, running: false, turnRunning: false, turnRunningRef: { current: false }, onError: () => {},
    }));
    vi.mocked(promptQueueClaim).mockImplementationOnce(() => new Promise(() => {}));
    await act(async () => {});
    unmount();
    const count = vi.mocked(promptQueueClaim).mock.calls.length;
    vi.mocked(promptQueueClaim).mockReset();
    expect(count).toBe(1);
  });

  it("入队成功后刷新失败仍清草稿", async () => {
    const { result } = setup();
    vi.mocked(promptQueueList).mockRejectedValueOnce(new Error("offline"));
    await act(async () => {
      expect(await result.current.send({ prompt: "测试", attachments: [] })).toBe(true);
    });
  });

  it("结算失败只重试结算", async () => {
    stored = [queued(3)];
    const { result } = setup();
    vi.mocked(promptQueueFinish).mockRejectedValueOnce(new Error("offline"));
    await act(() => result.current.deliver(queued(3)));
    expect(promptQueueFinish).toHaveBeenCalledTimes(2);
    expect(sendAcpPrompt).toHaveBeenCalledTimes(1);
  });

  it("Ctrl+Enter：这句排到队尾，停掉当前回合，排着的连同这句合成一句马上发出", async () => {
    stored = [queued(3, "先排的"), queued(9, "顺便看看")];
    const { result } = setup();
    let handed = false;
    await act(async () => { handed = await result.current.interruptAndSend({ prompt: "顺便看看", attachments: [] }); });
    expect(handed).toBe(true);
    expect(calls).toEqual(["enqueue", "cancel", "release", "claim 3", "claim 9", "send 先排的\n\n顺便看看"]);
    expect(promptQueueEnqueue).toHaveBeenCalledWith(7, { prompt: "顺便看看", attachments: [] });
    expect(promptQueueFinish).toHaveBeenCalledWith(7, 3, true);
    expect(promptQueueFinish).toHaveBeenCalledWith(7, 9, true);
  });

  it("排队卡片上的「中断并处理」：不再多排一条，排着的照样合成一句发出", async () => {
    stored = [queued(3, "先排的")];
    const { result } = setup();
    await act(async () => { await result.current.interruptAndRelease(); });
    expect(calls).toEqual(["cancel", "release", "claim 3", "send 先排的"]);
    expect(cancelAcpTurn).toHaveBeenCalledWith(7);
    expect(promptQueueRelease).toHaveBeenCalledWith(7);
    // 新回合紧接着开跑、running 一直为真：停止键不能卡在「正在中断」。
    expect(result.current.interrupting).toBe(false);
  });

  it("发不出去时排着的记为没送达，不当成已发", async () => {
    stored = [queued(3, "先排的")];
    vi.mocked(sendAcpPrompt).mockRejectedValueOnce(new Error("boom"));
    const { result } = setup();
    await act(async () => { await result.current.interruptAndRelease(); });
    expect(promptQueueFinish).toHaveBeenCalledWith(7, 3, false);
  });

  it("普通 Enter 照旧只排队，不打断当前回合", async () => {
    const { result } = setup();
    await act(async () => { await result.current.send({ prompt: "顺便看看", attachments: [] }); });
    expect(calls).toEqual(["enqueue"]);
  });
});
