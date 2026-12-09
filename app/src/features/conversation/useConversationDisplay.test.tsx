import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, renderHook } from "@testing-library/react";

import { useStartingSlow } from "./useConversationDisplay";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("对话展示状态", () => {
  it("临时会话八秒后才显示慢启动出口，切会话立即复位", () => {
    vi.useFakeTimers();
    const { result, rerender } = renderHook(({ sessionId }) => useStartingSlow(sessionId), { initialProps: { sessionId: -1 } });
    act(() => vi.advanceTimersByTime(7_999));
    expect(result.current).toBe(false);
    act(() => vi.advanceTimersByTime(1));
    expect(result.current).toBe(true);
    rerender({ sessionId: 2 });
    expect(result.current).toBe(false);
    act(() => vi.advanceTimersByTime(8_000));
    expect(result.current).toBe(false);
  });
});
