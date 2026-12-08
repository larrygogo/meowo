import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { resolveChatPanes, useRemoteSessionHistory, type useChatShellLayout } from "./useChatShell";

afterEach(() => {
  cleanup();
  window.history.replaceState(null, "");
  vi.restoreAllMocks();
});

describe("手机会话历史", () => {
  it("进会话压历史，返回手势回会话列表", async () => {
    const showRemoteSessions = vi.fn();
    const { result } = renderHook(() => useRemoteSessionHistory({
      remoteListMode: false, remoteBackMode: true, showRemoteSessions,
      panelVisible: false, onHidePanel: vi.fn(),
    }));
    expect(window.history.state?.meowoChat).toBe(true);
    act(() => result.current());
    await waitFor(() => expect(showRemoteSessions).toHaveBeenCalledTimes(1));
  });

  it("已在列表时清掉遗留的对话历史，避免白退一步", () => {
    window.history.replaceState({ meowoChat: true }, "");
    const back = vi.spyOn(window.history, "back").mockImplementation(() => {});
    renderHook(() => useRemoteSessionHistory({
      remoteListMode: true, remoteBackMode: false, showRemoteSessions: vi.fn(),
      panelVisible: false, onHidePanel: vi.fn(),
    }));
    expect(back).toHaveBeenCalledTimes(1);
  });
});

describe("栏宽分配", () => {
  const layout = (narrow: boolean, sidebarCollapsed = false) => ({
    narrow, sidebarCollapsed, sidebarWidth: 280, chatBodyWidth: 900, uiScale: 1,
  }) as ReturnType<typeof useChatShellLayout>;

  it("停靠时同时约束侧栏和面板，窄窗不摆停靠侧栏", () => {
    const desktop = resolveChatPanes(layout(false), 500, 500);
    expect(desktop.dockedSidebar).toBe(true);
    expect(desktop.shownSidebarWidth).toBeGreaterThan(0);
    expect(desktop.shownSidebarWidth).toBeLessThanOrEqual(280);
    expect(desktop.shownPanelWidth).toBeLessThanOrEqual(500);
    const phone = resolveChatPanes(layout(true), null, 500);
    expect(phone.dockedSidebar).toBe(false);
    expect(phone.shownSidebarWidth).toBe(280);
    expect(phone.shownPanelWidth).toBe(500);
  });
});
