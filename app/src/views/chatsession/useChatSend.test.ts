import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { cancelAcpTurn, promptQueueEnqueue, promptQueueRelease, sendAcpPrompt, type ChatHistory, type QueuedPromptDto } from "../../api";
import { useChatSend } from "./useChatSend";

const calls: string[] = [];
const queued = (id: number): QueuedPromptDto => ({ id, sessionId: 7, state: "held", draft: { prompt: "顺便看看", attachments: [] } } as unknown as QueuedPromptDto);

vi.mock("../../hooks/useTauriEvent", () => ({ useTauriEvent: () => {} }));
vi.mock("../../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../api")>()),
  promptQueueList: vi.fn(async () => []),
  promptQueueEnqueue: vi.fn(async () => { calls.push("enqueue"); return queued(1); }),
  cancelAcpTurn: vi.fn(async () => { calls.push("cancel"); }),
  promptQueueRelease: vi.fn(async () => { calls.push("release"); }),
  sendAcpPrompt: vi.fn(async () => { calls.push("send"); }),
}));

// Kimi、Antigravity 这类走 ACP 的：回合中不收话（chatMidTurnInput 不为真）。
const history = { connected: true, acp: true, chatMidTurnInput: false } as unknown as ChatHistory;

function setup() {
  return renderHook(() => useChatSend({
    sessionId: 7, history, running: true, turnRunningRef: { current: true }, turnRunning: true, onError: () => {},
  }));
}

describe("回合中不收话的对话会话：中断并发送", () => {
  beforeEach(() => { calls.length = 0; vi.clearAllMocks(); });

  it("Ctrl+Enter：先把这句排进队列，再停掉当前回合，停止扣下的随即放行", async () => {
    const { result } = setup();
    let handed = false;
    await act(async () => { handed = await result.current.interruptAndSend({ prompt: "顺便看看", attachments: [] }); });
    expect(handed).toBe(true);
    expect(calls).toEqual(["enqueue", "cancel", "release"]);
    // 回合还没停稳：不直接发，等自动续发接手（ACP 回合中再发 session/prompt 会被拒）。
    expect(sendAcpPrompt).not.toHaveBeenCalled();
    expect(promptQueueEnqueue).toHaveBeenCalledWith(7, { prompt: "顺便看看", attachments: [] });
  });

  it("排队卡片上的「中断并处理」：停掉当前回合并放行，不再多排一条", async () => {
    const { result } = setup();
    await act(async () => { await result.current.interruptAndRelease(); });
    expect(calls).toEqual(["cancel", "release"]);
    expect(cancelAcpTurn).toHaveBeenCalledWith(7);
    expect(promptQueueRelease).toHaveBeenCalledWith(7);
  });

  it("普通 Enter 照旧只排队，不打断当前回合", async () => {
    const { result } = setup();
    await act(async () => { await result.current.send({ prompt: "顺便看看", attachments: [] }); });
    expect(calls).toEqual(["enqueue"]);
  });
});
