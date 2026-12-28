import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { cancelAcpTurn, promptQueueEnqueue, promptQueueFinish, promptQueueRelease, sendAcpPrompt, type ChatHistory, type QueuedPromptDto } from "../../api";
import { useChatSend } from "./useChatSend";
import { promptQueueClaim, promptQueueClaimBatch, promptQueueDispatchChat, promptQueueList, promptQueueRetry, reopenChatSession } from "../../api";
import { useAutoDelivery } from "../../features/send/queueDelivery";

const calls: string[] = [];
const queued = (id: number, prompt = "顺便看看"): QueuedPromptDto => ({ id, sessionId: 7, updatedAt: id * 100, state: "held", draft: { prompt, attachments: [] } } as unknown as QueuedPromptDto);
// 宿主队列里排着的：先排的一条、Ctrl+Enter 刚排进去的一条。
let stored: QueuedPromptDto[] = [];

vi.mock("../../hooks/useTauriEvent", () => ({ useTauriEvent: () => {} }));
vi.mock("../../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../api")>()),
  promptQueueList: vi.fn(async () => stored),
  reopenChatSession: vi.fn(async () => {}),
  promptQueueDispatchChat: vi.fn(async () => true),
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
  beforeEach(() => {
    calls.length = 0;
    stored = [];
    vi.clearAllMocks();
    vi.mocked(reopenChatSession).mockReset();
    vi.mocked(promptQueueDispatchChat).mockReset();
    vi.mocked(sendAcpPrompt).mockReset();
  });

  it.each(["claude", "codex", "kimi", "opencode", "antigravity", "grok", "qwen-code"])(
    "%s 重开成功后再次退出，下一句重新唤醒；同时发起的重开只调用一次",
    async provider => {
      const stopped = { ...history, provider, acp: false, chatSession: true };
      const hook = renderHook((acp: boolean) => useChatSend({
        sessionId: 7, history: { ...stopped, acp }, running: false, turnRunning: false,
        turnRunningRef: { current: false }, onError: () => {},
      }), { initialProps: false });
      await act(async () => {
        await Promise.all([hook.result.current.ensureOpen(), hook.result.current.ensureOpen()]);
      });
      expect(reopenChatSession).toHaveBeenCalledTimes(1);
      hook.rerender(true);
      hook.rerender(false);
      vi.mocked(reopenChatSession).mockRejectedValueOnce(new Error("offline"));
      await act(async () => {
        expect(await hook.result.current.send({ prompt: "保留", attachments: [] })).toBe(false);
      });
      expect(sendAcpPrompt).not.toHaveBeenCalled();
      await act(async () => {
        expect(await hook.result.current.send({ prompt: "保留", attachments: [] })).toBe(true);
      });
      expect(reopenChatSession).toHaveBeenCalledTimes(3);
      expect(sendAcpPrompt).toHaveBeenCalledTimes(1);
      hook.unmount();
    },
  );

  function setupHostQueue(acp = true) {
    const onError = vi.fn();
    const hook = renderHook(() => useChatSend({
      sessionId: 7, history: { ...history, acp, chatSession: true, chatQueueDispatch: true }, running: true,
      turnRunning: true, turnRunningRef: { current: true }, onError,
    }));
    return { ...hook, onError };
  }

  it("单条消息缺少编号时，不能误当成中断后整批放行", async () => {
    const { result } = setupHostQueue();
    const item = { ...queued(3), state: "paused" };
    Reflect.deleteProperty(item, "id");
    await act(() => result.current.deliver(item));
    expect(promptQueueRelease).not.toHaveBeenCalled();
    expect(promptQueueDispatchChat).not.toHaveBeenCalled();
  });

  it("暂停消息手动继续时，重开失败不提前放行其它窗口的队列", async () => {
    const paused = { ...queued(3), state: "paused" };
    stored = [paused];
    const { result, onError } = setupHostQueue(false);
    vi.mocked(reopenChatSession).mockRejectedValueOnce(new Error("offline"));
    await act(() => result.current.deliver(paused));
    expect(onError).toHaveBeenCalledOnce();
    expect(promptQueueRelease).not.toHaveBeenCalled();
    expect(promptQueueDispatchChat).not.toHaveBeenCalled();
    expect(result.current.heldByStop).toBe(true);
  });

  it.each([false, true])("宿主发出后丢失响应，刷新队列，不重发也不补记失败，批量 %s", async batch => {
    const item = queued(3);
    stored = batch ? [item, queued(9)] : [item];
    const { result } = setupHostQueue();
    vi.mocked(promptQueueDispatchChat).mockImplementationOnce(async () => {
      stored = [];
      throw new Error("remote/timeout");
    });
    vi.mocked(sendAcpPrompt).mockRejectedValueOnce(new Error("remote/timeout"));
    await act(async () => { await (batch ? result.current.interruptAndRelease() : result.current.deliver(item)); });
    expect(promptQueueFinish).not.toHaveBeenCalledWith(7, 3, false, 300);
    expect(promptQueueDispatchChat).toHaveBeenCalledExactlyOnceWith(7, batch ? null : 3);
    expect(promptQueueClaim).not.toHaveBeenCalled();
    expect(promptQueueClaimBatch).not.toHaveBeenCalled();
    expect(promptQueueRelease).not.toHaveBeenCalled();
    expect(sendAcpPrompt).not.toHaveBeenCalled();
    expect(promptQueueFinish).not.toHaveBeenCalled();
    expect(result.current.queue).toHaveLength(0);
    expect(result.current.queueBusy).toBe(false);
  });

  it("中断未成功，保留已经入队的正文和附件，不放行或领取，重试只中断和投递一次", async () => {
    const draft = { prompt: "稍后看", attachments: [{ path: "a.txt", name: "a.txt", image: false }] };
    const { result, onError } = setupHostQueue();
    vi.mocked(promptQueueEnqueue).mockImplementationOnce(async () => {
      stored = [{ ...queued(9), draft }];
      return stored[0];
    });
    vi.mocked(cancelAcpTurn).mockRejectedValueOnce(new Error("cancel failed"));
    await act(async () => { expect(await result.current.interruptAndSend(draft)).toBe(true); });
    expect(onError).toHaveBeenCalledOnce();
    expect(result.current.queue[0].draft).toEqual(draft);
    expect(result.current.interrupting).toBe(false);
    expect(promptQueueDispatchChat).not.toHaveBeenCalled();
    expect(promptQueueRelease).not.toHaveBeenCalled();
    await act(() => result.current.interruptAndRelease());
    expect(promptQueueEnqueue).toHaveBeenCalledOnce();
    expect(promptQueueDispatchChat).toHaveBeenCalledExactlyOnceWith(7, null);
    expect(sendAcpPrompt).not.toHaveBeenCalled();
  });

  it.each([false, true])("领取中切换会话归还消息，批量 %s", async batch => {
    stored = batch ? [queued(3), queued(9)] : [queued(3)];
    const hook = renderHook((sessionId: number) => useChatSend({
      sessionId, history, running: true, turnRunning: true, turnRunningRef: { current: true }, onError: () => {},
    }), { initialProps: 7 });
    let resume!: () => void;
    const pending = new Promise<void>(resolve => { resume = resolve; });
    if (batch) vi.mocked(promptQueueClaimBatch).mockImplementationOnce(() => pending.then(() => stored));
    else vi.mocked(promptQueueClaim).mockImplementationOnce(() => pending.then(() => stored[0]));
    let delivery!: Promise<boolean | void>;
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
    expect(vi.mocked(promptQueueFinish).mock.calls).toEqual([[7, 3, true, 300], [7, 3, true, 300]]);
    expect(sendAcpPrompt).toHaveBeenCalledTimes(1);
  });

  it("中断并发送逐条带回各自的领取版本", async () => {
    stored = [queued(3), queued(9)];
    const { result } = setup();
    await act(() => result.current.interruptAndRelease());
    expect(vi.mocked(promptQueueFinish).mock.calls).toEqual([[7, 3, true, 300], [7, 9, true, 900]]);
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
    expect(promptQueueFinish).toHaveBeenCalledWith(7, 3, true, 300);
    expect(promptQueueFinish).toHaveBeenCalledWith(7, 9, true, 900);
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
    expect(promptQueueFinish).toHaveBeenCalledWith(7, 3, false, 300);
  });

  it("普通 Enter 照旧只排队，不打断当前回合", async () => {
    const { result } = setup();
    await act(async () => { await result.current.send({ prompt: "顺便看看", attachments: [] }); });
    expect(calls).toEqual(["enqueue"]);
  });
});
