import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useApprovalChannel } from "./useApprovalChannel";

const { pending, events } = vi.hoisted(() => ({
  pending: vi.fn(),
  events: new Map<string, (event: { payload: object }) => void>(),
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (key: string, fn: (event: { payload: object }) => void) => {
    events.set(key, fn);
    return () => events.delete(key);
  },
}));
vi.mock("../../api", async (actual) => ({
  ...await actual<typeof import("../../api")>(),
  pendingInteraction: pending,
  registerApprovalConsumer: async () => {},
  unregisterApprovalConsumer: async () => {},
  awaitingInteractionSessions: async () => [],
}));

const request = (id: string) => ({ sessionId: 17, requestId: id, answerable: true });
const empty = { approval: null, question: null, runtimeRequests: [] };
function mount() {
  const options = {
    sessionId: 17, activeSessionRef: { current: 17 }, viewRef: { current: "chat" as const },
    setView: vi.fn(), setSendError: vi.fn(),
  };
  let resolve!: (value: object) => void;
  pending.mockResolvedValue(empty).mockReturnValueOnce(new Promise((done) => { resolve = done; }));
  const { result } = renderHook(() => useApprovalChannel(options));
  const push = (key: string, payload: object) => act(() => events.get(key)!({ payload }));
  return { result, push, resolve, error: options.setSendError };
}

afterEach(() => { cleanup(); pending.mockReset(); });

describe("审批和题面先收到新状态，旧轮询后到", () => {
  it("另一端处理后，慢到的未决快照不能复活审批", async () => {
    const { result, push, resolve } = mount();
    push("pending-approval", request("old"));
    push("pending-approval-cleared", request("old"));
    expect(result.current.approval).toBeNull();
    await act(async () => resolve({ approval: request("old"), question: null }));
    expect(result.current.approval).toBeNull();
  });

  it("旧空快照不收走新卡也不误报别处作答", async () => {
    const { result, push, resolve, error } = mount();
    push("pending-approval", request("new"));
    push("interactive-question", request("question"));
    await act(async () => resolve(empty));
    expect(result.current.approval?.requestId).toBe("new");
    expect(result.current.structuredQuestion?.requestId).toBe("question");
    expect(error).not.toHaveBeenCalled();
  });

  it("恢复联网时立刻查新状态，断网前的旧回复不覆盖新卡", async () => {
    const { result, resolve } = mount();
    pending.mockResolvedValue({ approval: request("current"), question: null });
    await act(async () => { window.dispatchEvent(new Event("online")); });
    expect(result.current.approval?.requestId).toBe("current");
    await act(async () => resolve({ approval: request("stale"), question: null }));
    expect(result.current.approval?.requestId).toBe("current");
  });
});
