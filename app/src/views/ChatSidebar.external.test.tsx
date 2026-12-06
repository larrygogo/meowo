import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock("../platform", () => ({ isMac: () => false }));

import { ChatSidebar } from "./ChatSidebar";
import type { LiveSession } from "../api";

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

/// 外部会话（不是在 Meowo 里建的）由后端按「显示外部会话」过滤；前端拿到什么就按正常规则排什么，
/// 不再单独分组（2026-12-06 用户：勾上后按正常逻辑展示）。运行中的外部会话行内仍有「继续」（接管），先确认。
describe("ChatSidebar 外部会话", () => {
  afterEach(cleanup);
  beforeEach(() => {
    invoke.mockReset();
    localStorage.clear();
  });

  const mount = (onSelect = vi.fn()) => {
    render(<ChatSidebar activeId={1} approvalAwaitingIds={new Set()} onSelect={onSelect} onCollapse={() => {}} />);
    return onSelect;
  };

  it("外部会话按后端给的顺序和其他会话混排，没有单独的外部分组", async () => {
    invoke.mockImplementation((command: string) => Promise.resolve(command === "get_live_sessions_page" ? ROWS : command === "get_settings" ? { show_external_sessions: true } : undefined));
    mount();
    await screen.findByRole("button", { name: /外部会话甲/ });
    const titles = [...document.querySelectorAll(".chat-sidebar-item .chat-sidebar-name-inner")].map((el) => el.textContent);
    expect(titles).toEqual(["Meowo 里的会话", "外部会话甲", "外部后台会话"]);
    expect(document.querySelector(".chat-sidebar-external")).toBeNull();
    expect(screen.queryByText("在外部终端运行")).toBeNull();
  });

  it("「继续」先确认，确认后接管并打开该会话；后台会话不给按钮", async () => {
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
