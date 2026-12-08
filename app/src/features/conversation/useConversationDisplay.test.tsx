import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, renderHook } from "@testing-library/react";

vi.mock("../../hooks/useSettings", () => ({ useSettingsEffect: () => {} }));

import { setRemoteTurnFolding } from "../../remotePrefs";
import { useStartingSlow, useTurnFolding } from "./useConversationDisplay";

const setRemote = (on: boolean) => { (globalThis as Record<string, unknown>).__MEOWO_REMOTE__ = on || undefined; };
afterEach(() => {
  cleanup();
  setRemote(false);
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

  it("手机自己的折叠开关优先并响应变更", () => {
    setRemote(true);
    setRemoteTurnFolding(false);
    const phone = renderHook(() => useTurnFolding());
    expect(phone.result.current).toBe(false);
    act(() => setRemoteTurnFolding(true));
    expect(phone.result.current).toBe(true);
  });
});
