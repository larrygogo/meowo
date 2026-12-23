import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("../platform", () => ({ isMac: () => false }));

import { ChatSidebar } from "./ChatSidebar";
import type { LiveSession } from "../api";

function session(id: number, title: string): LiveSession {
  return {
    session: { id, cc_session_id: `cc-${id}`, status: "waiting" },
    project_name: "meowo",
    task_title: title,
    connected: true,
    pending_review: null,
    cwd: "C:/repo",
    provider: "claude",
  } as unknown as LiveSession;
}

afterEach(cleanup);
beforeEach(() => {
  invoke.mockReset();
  localStorage.clear();
  invoke.mockImplementation((command: string) => {
    if (command === "get_live_sessions_page") return Promise.resolve([session(11, "主会话"), session(12, "子会话")]);
    if (command === "delegation_session_links") return Promise.resolve([
      { sessionId: 11, kind: "independent", parentId: null, dispatchId: null, taskId: null, state: null, orphanReason: null },
      { sessionId: 12, kind: "delegatedChild", parentId: 11, dispatchId: "dispatch", taskId: "task", state: "running", orphanReason: null },
    ]);
    return Promise.resolve();
  });
});

describe("ChatSidebar parent-child hierarchy", () => {
  it("renders the child beneath its parent instead of as a peer session row", async () => {
    render(<ChatSidebar activeId={11} approvalAwaitingIds={new Set()} onSelect={() => {}} onCollapse={() => {}} />);

    await screen.findByRole("button", { name: /主会话/ });
    await waitFor(() => expect(document.querySelector(".chat-sidebar-child-item")).toBeTruthy());
    const parent = screen.getByRole("button", { name: /主会话/ });
    const child = document.querySelector(".chat-sidebar-child-item");
    expect(child?.textContent).toContain("子会话");
    expect(parent.closest(".chat-sidebar-hierarchy")?.querySelectorAll(":scope > .chat-sidebar-item")).toHaveLength(1);
    expect(child?.closest(".chat-sidebar-child-list")).toBeTruthy();
    expect(invoke.mock.calls.filter(([command]) => command === "delegation_session_links")).toHaveLength(1);
    expect(invoke.mock.calls.some(([command]) => command === "delegation_get")).toBe(false);
    fireEvent.click(child!);
  });

  it("keeps an orphan child as a directly reachable session row", async () => {
    invoke.mockImplementation((command: string) => {
      if (command === "get_live_sessions_page") return Promise.resolve([session(11, "主会话"), session(12, "孤立子会话")]);
      if (command === "delegation_session_links") return Promise.resolve([
        { sessionId: 12, kind: "orphanChild", parentId: 11, dispatchId: "dispatch", taskId: "task", state: "failed", orphanReason: "parent_missing" },
      ]);
      return Promise.resolve();
    });

    render(<ChatSidebar activeId={11} approvalAwaitingIds={new Set()} onSelect={() => {}} onCollapse={() => {}} />);
    await waitFor(() => expect(document.querySelector(".chat-sidebar-item[data-session-id='12']")).toBeTruthy());
    expect(document.querySelector(".chat-sidebar-child-item")).toBeNull();
    expect(document.querySelector(".chat-sidebar-group-card > .chat-sidebar-item[data-session-id='12']")).toBeTruthy();
  });

  it("does not promote a delegated child when its parent is outside the current page", async () => {
    invoke.mockImplementation((command: string) => {
      if (command === "get_live_sessions_page") return Promise.resolve([session(12, "分页中的子会话")]);
      if (command === "delegation_session_links") return Promise.resolve([
        { sessionId: 12, kind: "delegatedChild", parentId: 11, dispatchId: "dispatch", taskId: "task", state: "running", orphanReason: null },
      ]);
      return Promise.resolve();
    });

    render(<ChatSidebar activeId={12} approvalAwaitingIds={new Set()} onSelect={() => {}} onCollapse={() => {}} />);
    await waitFor(() => expect(document.querySelector(".chat-sidebar-item[data-session-id='12']")).toBeNull());
    expect(document.querySelector(".chat-sidebar-child-item")).toBeNull();
  });
});
