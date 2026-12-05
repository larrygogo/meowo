import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock("../platform", () => ({ isMac: () => false }));

import { ChatSidebar } from "./ChatSidebar";
import type { LiveSession } from "../api";
import { zh } from "../i18n/zh";

function session(id: number, title: string, extra: Partial<LiveSession> = {}): LiveSession {
  return {
    session: { id, cc_session_id: `cc-${id}`, status: "running", last_event_at: 1_000 },
    project_name: "meowo",
    task_title: title,
    connected: true,
    pending_review: null,
    cwd: "C:/Users/me/workspace/meowo",
    provider: "claude",
    background: false,
    foreign: false,
    ...extra,
  } as unknown as LiveSession;
}

const ROWS = [
  session(1, "Meowo 里的会话"),
  session(2, "外部会话甲", { external: true }),
  session(3, "外部后台会话", { external: true, background: true }),
];

/// 外部会话（在 Meowo 之外的终端里起的、还在跑的）收进列表顶部默认收起的分组（放底部的话，滚到底会自动翻页，永远滑不到），展开状态记住；
/// 分组里的「继续」走接管，先确认。
describe("ChatSidebar 外部会话分组", () => {
  afterEach(cleanup);
  beforeEach(() => {
    invoke.mockReset();
    localStorage.clear();
  });

  const mount = (onSelect = vi.fn()) => {
    render(<ChatSidebar activeId={1} approvalAwaitingIds={new Set()} onSelect={onSelect} onCollapse={() => {}} />);
    return onSelect;
  };

  it("外部会话不和正常会话混排，分组默认收起，展开状态写进 localStorage", async () => {
    invoke.mockImplementation((command: string) => Promise.resolve(command === "get_live_sessions_page" ? ROWS : command === "get_settings" ? { show_external_sessions: true } : undefined));
    mount();
    await screen.findByRole("button", { name: /Meowo 里的会话/ });
    const head = screen.getByRole("button", { name: zh.chat.externalGroupToggle(2, false) });
    expect(head.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByRole("button", { name: /外部会话甲/ })).toBeNull();
    fireEvent.click(head);
    expect(await screen.findByRole("button", { name: /外部会话甲/ })).toBeTruthy();
    expect(localStorage.getItem("meowo-chat-sidebar-external-open")).toBe("1");
    // 外部分组在列表顶部：翻页加载追加在底部，不会把它推下去。
    const titles = [...document.querySelectorAll(".chat-sidebar-item .chat-sidebar-name-inner")].map((el) => el.textContent);
    expect(titles).toEqual(["外部会话甲", "外部后台会话", "Meowo 里的会话"]);
  });

  it("设置里没勾「显示外部终端的会话」时整组不出现，只露出当前打开的那条", async () => {
    invoke.mockImplementation((command: string) => Promise.resolve(command === "get_live_sessions_page" ? ROWS : command === "get_settings" ? {} : undefined));
    render(<ChatSidebar activeId={2} approvalAwaitingIds={new Set()} onSelect={vi.fn()} onCollapse={() => {}} />);
    await screen.findByRole("button", { name: /Meowo 里的会话/ });
    expect(await screen.findByRole("button", { name: /外部会话甲/ })).toBeTruthy();
    expect(screen.queryByTestId("sidebar-external-group")).toBeNull();
    expect(screen.queryByRole("button", { name: /外部后台会话/ })).toBeNull();
  });

  it("没有外部会话时不显示分组", async () => {
    invoke.mockImplementation((command: string) => Promise.resolve(command === "get_live_sessions_page" ? [ROWS[0]] : command === "get_settings" ? { show_external_sessions: true } : undefined));
    mount();
    await screen.findByRole("button", { name: /Meowo 里的会话/ });
    expect(screen.queryByTestId("sidebar-external-group")).toBeNull();
  });

  it("「继续」先确认，确认后接管并打开该会话；后台会话不给按钮", async () => {
    localStorage.setItem("meowo-chat-sidebar-external-open", "1");
    invoke.mockImplementation((command: string) => {
      if (command === "get_live_sessions_page") return Promise.resolve(ROWS);
      if (command === "get_settings") return Promise.resolve({ show_external_sessions: true });
      if (command === "confirm_dialog") return Promise.resolve(true);
      return Promise.resolve(undefined);
    });
    const onSelect = mount();
    await screen.findByRole("button", { name: /外部会话甲/ });
    const buttons = screen.getAllByTestId("sidebar-external-continue");
    expect(buttons).toHaveLength(1);
    fireEvent.click(buttons[0]);
    await waitFor(() => expect(onSelect).toHaveBeenCalledWith(2));
    const calls = invoke.mock.calls.map(([command]) => command);
    expect(calls.indexOf("confirm_dialog")).toBeLessThan(calls.indexOf("takeover_managed_terminal"));
    expect(invoke).toHaveBeenCalledWith("takeover_managed_terminal", expect.objectContaining({ sessionId: 2 }));
  });

  it("确认框取消时不接管", async () => {
    localStorage.setItem("meowo-chat-sidebar-external-open", "1");
    invoke.mockImplementation((command: string) => {
      if (command === "get_live_sessions_page") return Promise.resolve(ROWS);
      if (command === "get_settings") return Promise.resolve({ show_external_sessions: true });
      if (command === "confirm_dialog") return Promise.resolve(false);
      return Promise.resolve(undefined);
    });
    const onSelect = mount();
    await screen.findByRole("button", { name: /外部会话甲/ });
    fireEvent.click(screen.getByTestId("sidebar-external-continue"));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("confirm_dialog", expect.anything()));
    expect(invoke).not.toHaveBeenCalledWith("takeover_managed_terminal", expect.anything());
    expect(onSelect).not.toHaveBeenCalled();
  });
});
