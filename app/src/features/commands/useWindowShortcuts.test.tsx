// 窗口级快捷键（useWindowShortcuts）与 Alt 切会话（useSessionSwitchShortcuts）：每个键触发对应动作、
// 设置页开着时只认 Ctrl+,、手机不拦 Ctrl+,、输入框里的 ? 是正文、终端聚焦时让位。
import { act, cleanup, fireEvent, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { zh } from "../../i18n/zh";

const remote = vi.hoisted(() => ({ on: false }));
vi.mock("../../remoteMode", async (importActual) => ({
  ...(await importActual<typeof import("../../remoteMode")>()),
  remoteUi: () => remote.on,
}));
const api = vi.hoisted(() => ({
  openNewSessionWindow: vi.fn(),
  getLiveSessionsPage: vi.fn(),
}));
vi.mock("../../api", async (importActual) => ({
  ...(await importActual<typeof import("../../api")>()),
  openNewSessionWindow: api.openNewSessionWindow,
  getLiveSessionsPage: api.getLiveSessionsPage,
  // 行的状态按桩里写好的 tone 读，免得测试去拼后端字段。
  liveSessionTone: (row: { tone: string }) => row.tone,
}));
const viewPref = vi.hoisted(() => ({ remember: vi.fn() }));
vi.mock("../../views/chat/viewPref", async (importActual) => ({
  ...(await importActual<typeof import("../../views/chat/viewPref")>()),
  rememberViewPref: viewPref.remember,
}));

const { useWindowShortcuts, useSessionSwitchShortcuts } = await import("./useWindowShortcuts");

type View = "chat" | "terminal";

function windowDeps() {
  return {
    settingsOpenRef: { current: false },
    openSettingsRef: { current: vi.fn() as (section?: string | null) => void },
    closeSettingsRef: { current: vi.fn() as () => void },
    settingsTeamDirtyRef: { current: false },
    settingsTeamHoldRef: { current: vi.fn() as (() => void) | null },
    viewRef: { current: "chat" as View },
    toggleSidebarRef: { current: vi.fn() as () => void },
    setView: vi.fn<(view: View) => void>(),
  };
}

const key = (init: KeyboardEventInit & { code?: string }) =>
  act(() => { fireEvent.keyDown(window, init); });
const ctrl = (code: string, extra: KeyboardEventInit = {}) => key({ code, ctrlKey: true, ...extra });

beforeEach(() => {
  remote.on = false;
  api.openNewSessionWindow.mockReset().mockResolvedValue(undefined);
  api.getLiveSessionsPage.mockReset();
  viewPref.remember.mockReset();
});
afterEach(() => {
  cleanup();
  document.body.innerHTML = "";
});

describe("useWindowShortcuts", () => {
  it("Ctrl+F 在对话视图开区内搜索，终端视图调终端找字；Ctrl+Shift+F 是别名，Ctrl+Alt+F 不响应", () => {
    const deps = windowDeps();
    const hook = renderHook(() => useWindowShortcuts(deps));
    ctrl("KeyF");
    expect(hook.result.current.searchOpen).toBe(true);
    act(() => hook.result.current.setSearchOpen(false));
    ctrl("KeyF", { shiftKey: true });
    expect(hook.result.current.searchOpen).toBe(true);
    act(() => hook.result.current.setSearchOpen(false));
    ctrl("KeyF", { altKey: true });
    expect(hook.result.current.searchOpen).toBe(false);

    const find = vi.fn();
    hook.result.current.terminalFindRef.current = find;
    deps.viewRef.current = "terminal";
    ctrl("KeyF");
    expect(find).toHaveBeenCalledTimes(1);
    expect(hook.result.current.searchOpen).toBe(false);
  });

  it("焦点在托管终端里时 Ctrl+F 让位给 xterm", () => {
    const deps = windowDeps();
    const hook = renderHook(() => useWindowShortcuts(deps));
    document.body.innerHTML = `<div class="managed-terminal"><textarea id="xterm"></textarea></div>`;
    (document.getElementById("xterm") as HTMLTextAreaElement).focus();
    ctrl("KeyF");
    expect(hook.result.current.searchOpen).toBe(false);
  });

  it("Ctrl+K 开合命令面板，B 收展侧栏，1/2 切视图并记住，N 新建会话", () => {
    const deps = windowDeps();
    const hook = renderHook(() => useWindowShortcuts(deps));
    ctrl("KeyK");
    expect(hook.result.current.switcherOpen).toBe(true);
    ctrl("KeyK");
    expect(hook.result.current.switcherOpen).toBe(false);
    ctrl("KeyB");
    expect(deps.toggleSidebarRef.current).toHaveBeenCalledTimes(1);
    ctrl("Digit1");
    expect(viewPref.remember).toHaveBeenLastCalledWith("chat");
    expect(deps.setView).toHaveBeenLastCalledWith("chat");
    ctrl("Digit2");
    expect(viewPref.remember).toHaveBeenLastCalledWith("terminal");
    expect(deps.setView).toHaveBeenLastCalledWith("terminal");
    ctrl("KeyN");
    expect(api.openNewSessionWindow).toHaveBeenCalledTimes(1);
    // 带 Shift / Alt 的组合不归这里。
    ctrl("KeyK", { shiftKey: true });
    ctrl("KeyN", { altKey: true });
    expect(hook.result.current.switcherOpen).toBe(false);
    expect(api.openNewSessionWindow).toHaveBeenCalledTimes(1);
  });

  it("Meta 键（macOS）与 Ctrl 等价", () => {
    const deps = windowDeps();
    const hook = renderHook(() => useWindowShortcuts(deps));
    key({ code: "KeyK", metaKey: true });
    expect(hook.result.current.switcherOpen).toBe(true);
  });

  it("焦点在托管终端里的 Ctrl+B 归 agent，不收侧栏", () => {
    const deps = windowDeps();
    renderHook(() => useWindowShortcuts(deps));
    document.body.innerHTML = `<div class="managed-terminal"><textarea id="xterm"></textarea></div>`;
    (document.getElementById("xterm") as HTMLTextAreaElement).focus();
    ctrl("KeyB");
    expect(deps.toggleSidebarRef.current).not.toHaveBeenCalled();
  });

  it("? 打开速查表；焦点在输入框、文本域、可编辑区时 ? 是正文", () => {
    const deps = windowDeps();
    const hook = renderHook(() => useWindowShortcuts(deps));
    document.body.innerHTML = `<input id="i" /><textarea id="t"></textarea><div id="e" contenteditable="true"></div>`;
    for (const id of ["i", "t"]) {
      (document.getElementById(id) as HTMLElement).focus();
      key({ key: "?" });
      expect(hook.result.current.shortcutsOpen).toBe(false);
    }
    const editable = document.getElementById("e") as HTMLElement;
    // jsdom 不实现 isContentEditable，按浏览器语义补上。
    Object.defineProperty(editable, "isContentEditable", { value: true });
    editable.focus();
    key({ key: "?" });
    expect(hook.result.current.shortcutsOpen).toBe(false);
    (document.activeElement as HTMLElement).blur();
    key({ key: "?", ctrlKey: true });
    expect(hook.result.current.shortcutsOpen).toBe(false);
    key({ key: "?" });
    expect(hook.result.current.shortcutsOpen).toBe(true);
  });

  it("Ctrl+, 开合设置页；团队子页有未保存改动时交给拦截", () => {
    const deps = windowDeps();
    renderHook(() => useWindowShortcuts(deps));
    ctrl("Comma");
    expect(deps.openSettingsRef.current).toHaveBeenCalledTimes(1);
    deps.settingsOpenRef.current = true;
    ctrl("Comma");
    expect(deps.closeSettingsRef.current).toHaveBeenCalledTimes(1);
    deps.settingsTeamDirtyRef.current = true;
    ctrl("Comma");
    expect(deps.settingsTeamHoldRef.current).toHaveBeenCalledTimes(1);
    expect(deps.closeSettingsRef.current).toHaveBeenCalledTimes(1);
    // 带 Shift 不算。
    deps.settingsOpenRef.current = false;
    ctrl("Comma", { shiftKey: true });
    expect(deps.openSettingsRef.current).toHaveBeenCalledTimes(1);
  });

  it("设置页开着时除 Ctrl+, 外都不响应", () => {
    const deps = windowDeps();
    deps.settingsOpenRef.current = true;
    const hook = renderHook(() => useWindowShortcuts(deps));
    ctrl("KeyF");
    ctrl("KeyK");
    ctrl("KeyB");
    ctrl("Digit1");
    ctrl("KeyN");
    key({ key: "?" });
    expect(hook.result.current.searchOpen).toBe(false);
    expect(hook.result.current.switcherOpen).toBe(false);
    expect(hook.result.current.shortcutsOpen).toBe(false);
    expect(deps.toggleSidebarRef.current).not.toHaveBeenCalled();
    expect(deps.setView).not.toHaveBeenCalled();
    expect(api.openNewSessionWindow).not.toHaveBeenCalled();
  });

  it("手机不拦 Ctrl+,（没有桌面设置页），其余键照常", () => {
    remote.on = true;
    const deps = windowDeps();
    const hook = renderHook(() => useWindowShortcuts(deps));
    const event = new KeyboardEvent("keydown", { code: "Comma", ctrlKey: true, cancelable: true });
    act(() => { window.dispatchEvent(event); });
    expect(event.defaultPrevented).toBe(false);
    expect(deps.openSettingsRef.current).not.toHaveBeenCalled();
    ctrl("KeyK");
    expect(hook.result.current.switcherOpen).toBe(true);
  });

  it("卸载后不再监听", () => {
    const deps = windowDeps();
    const hook = renderHook(() => useWindowShortcuts(deps));
    hook.unmount();
    ctrl("KeyB");
    ctrl("Comma");
    expect(deps.toggleSidebarRef.current).not.toHaveBeenCalled();
    expect(deps.openSettingsRef.current).not.toHaveBeenCalled();
  });
});

function switchDeps(order: number[], active: number) {
  return {
    settingsOpenRef: { current: false },
    sidebarOrderRef: { current: order },
    sidebarAttentionRef: { current: new Set<number>() },
    activeSessionRef: { current: active },
    leavePages: vi.fn(),
    resetTo: vi.fn<(id: number) => void>(),
    setCopyNotice: vi.fn(),
    tRef: { current: zh },
  };
}

const alt = (key: string, extra: KeyboardEventInit = {}) =>
  act(() => { fireEvent.keyDown(window, { key, altKey: true, ...extra }); });

describe("useSessionSwitchShortcuts", () => {
  it("Alt+↑/↓ 按侧栏顺序切上一条/下一条，先让位新建页/管理页；到头不循环", () => {
    const deps = switchDeps([1, 2, 3], 2);
    renderHook(() => useSessionSwitchShortcuts(deps));
    alt("ArrowDown");
    expect(deps.leavePages).toHaveBeenCalledTimes(1);
    expect(deps.resetTo).toHaveBeenLastCalledWith(3);
    alt("ArrowUp");
    expect(deps.resetTo).toHaveBeenLastCalledWith(1);
    deps.activeSessionRef.current = 3;
    alt("ArrowDown");
    expect(deps.resetTo).toHaveBeenCalledTimes(2);
  });

  it("侧栏收起（镜像为空）、带 Ctrl、设置页开着、终端聚焦时 Alt+↑/↓ 不动", () => {
    const empty = switchDeps([], 2);
    renderHook(() => useSessionSwitchShortcuts(empty));
    alt("ArrowDown");
    expect(empty.resetTo).not.toHaveBeenCalled();
    cleanup();

    const deps = switchDeps([1, 2, 3], 2);
    renderHook(() => useSessionSwitchShortcuts(deps));
    alt("ArrowDown", { ctrlKey: true });
    deps.settingsOpenRef.current = true;
    alt("ArrowDown");
    deps.settingsOpenRef.current = false;
    document.body.innerHTML = `<div class="managed-terminal"><textarea id="xterm"></textarea></div>`;
    (document.getElementById("xterm") as HTMLTextAreaElement).focus();
    alt("ArrowDown");
    expect(deps.resetTo).not.toHaveBeenCalled();
  });

  it("Alt+Shift+↓ 按镜像跳下一个待处理的会话（循环）；没有就提示", () => {
    const deps = switchDeps([1, 2, 3, 4], 3);
    deps.sidebarAttentionRef.current = new Set([1, 2]);
    renderHook(() => useSessionSwitchShortcuts(deps));
    alt("ArrowDown", { shiftKey: true });
    expect(deps.leavePages).toHaveBeenCalledTimes(1);
    expect(deps.resetTo).toHaveBeenLastCalledWith(1);
    deps.sidebarAttentionRef.current = new Set();
    alt("ArrowDown", { shiftKey: true });
    expect(deps.setCopyNotice).toHaveBeenCalledWith({ text: zh.chat.noPendingSession });
    expect(deps.resetTo).toHaveBeenCalledTimes(1);
    // Alt+Shift+↓ 不同时触发 Alt+↓ 的「下一条」。
    expect(deps.resetTo).not.toHaveBeenCalledWith(4);
  });

  it("镜像为空时 Alt+Shift+↓ 退回后端列表现查", async () => {
    const row = (id: number, tone: string) => ({ session: { id }, tone });
    api.getLiveSessionsPage.mockResolvedValue({ items: [row(5, "waiting"), row(6, "running"), row(7, "pending")] });
    const deps = switchDeps([], 5);
    renderHook(() => useSessionSwitchShortcuts(deps));
    alt("ArrowDown", { shiftKey: true });
    expect(api.getLiveSessionsPage).toHaveBeenCalledWith("all", null, null, 200);
    await act(async () => {});
    expect(deps.leavePages).toHaveBeenCalledTimes(1);
    expect(deps.resetTo).toHaveBeenCalledWith(7);
  });
});
