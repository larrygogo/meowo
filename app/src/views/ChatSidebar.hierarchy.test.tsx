import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("../platform", () => ({ isMac: () => false }));
const remote = vi.hoisted(() => ({ on: false }));
vi.mock("../remoteMode", async (orig) => ({ ...(await orig<typeof import("../remoteMode")>()), remoteUi: () => remote.on }));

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
  remote.on = false;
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

describe("ChatSidebar delegated executors hidden from list", () => {
  it("hides delegated executors from the desktop session list instead of nesting them", async () => {
    render(<ChatSidebar activeId={11} approvalAwaitingIds={new Set()} onSelect={() => {}} onCollapse={() => {}} />);

    await screen.findByRole("button", { name: /主会话/ });
    await waitFor(() => expect(document.querySelector(".chat-sidebar-item[data-session-id='12']")).toBeNull());
    expect(document.querySelector(".chat-sidebar-item[data-session-id='11']")).toBeTruthy();
    expect(document.querySelector(".chat-sidebar-child-item")).toBeNull();
    expect(document.querySelector(".chat-sidebar-child-list")).toBeNull();
    expect(document.querySelector(".chat-sidebar-hierarchy")).toBeNull();
    expect(invoke.mock.calls.filter(([command]) => command === "delegation_session_links")).toHaveLength(1);
    expect(invoke.mock.calls.some(([command]) => command === "delegation_get")).toBe(false);
  });

  it("手机的会话列表同样不显示委派执行者", async () => {
    remote.on = true;
    render(<ChatSidebar activeId={11} approvalAwaitingIds={new Set()} onSelect={() => {}} onCollapse={() => {}} />);
    await screen.findByRole("button", { name: /主会话/ });
    await waitFor(() => expect(document.querySelector(".chat-sidebar-item[data-session-id='12']")).toBeNull());
    expect(document.querySelector(".chat-sidebar-child-list")).toBeNull();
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

  it("无论状态、归档、当前打开或等审批，都不在列表渲染委派执行者", async () => {
    const states: [id: number, state: string][] = [
      [12, "running"],
      [13, "waiting"],
      [14, "failed"],
      [15, "stopped"],
      [16, "accepted"],
      [17, "running"],
    ];
    invoke.mockImplementation((command: string) => {
      if (command === "get_live_sessions_page") return Promise.resolve([
        session(11, "主会话"),
        ...states.map(([id]) => ({ ...session(id, `子会话${id}`), archived: id === 17 })),
      ]);
      if (command === "delegation_session_links") return Promise.resolve(states.map(([sessionId, state]) => (
        { sessionId, kind: "delegatedChild", parentId: 11, dispatchId: `d${sessionId}`, taskId: `t${sessionId}`, state, orphanReason: null }
      )));
      return Promise.resolve();
    });

    render(<ChatSidebar activeId={13} approvalAwaitingIds={new Set([12])} onSelect={() => {}} onCollapse={() => {}} />);
    await screen.findByRole("button", { name: /主会话/ });
    await waitFor(() => {
      expect([...document.querySelectorAll(".chat-sidebar-item")].map((el) => Number(el.getAttribute("data-session-id")))).toEqual([11]);
    });
    expect(document.querySelector(".chat-sidebar-child-list")).toBeNull();
  });

  it("bubbles a hidden executor's approval state up to the parent row", async () => {
    render(<ChatSidebar activeId={11} approvalAwaitingIds={new Set([12])} onSelect={() => {}} onCollapse={() => {}} />);

    await screen.findByRole("button", { name: /主会话/ });
    await waitFor(() => expect(document.querySelector(".chat-sidebar-item[data-session-id='12']")).toBeNull());
    const parent = document.querySelector(".chat-sidebar-item[data-session-id='11']");
    expect(parent?.querySelector(".chat-sidebar-dot.is-approval")).toBeTruthy();
  });

  it("excludes delegated executors from search results and transcript hits even when parent is absent", async () => {
    invoke.mockImplementation((command: string) => {
      if (command === "get_live_sessions_page") return Promise.resolve([session(12, "子会话")]);
      if (command === "delegation_session_links") return Promise.resolve([
        { sessionId: 12, kind: "delegatedChild", parentId: 11, dispatchId: "dispatch", taskId: "task", state: "running", orphanReason: null },
      ]);
      if (command === "search_chat_transcripts") return Promise.resolve([
        { sessionId: 12, title: "子会话", projectName: "meowo", excerpt: "子会话命中" },
        { sessionId: 13, title: "普通会话", projectName: "meowo", excerpt: "普通命中" },
      ]);
      return Promise.resolve();
    });

    render(<ChatSidebar activeId={11} approvalAwaitingIds={new Set()} onSelect={() => {}} onCollapse={() => {}} />);
    const input = await screen.findByRole("textbox", { name: "搜索" });
    fireEvent.change(input, { target: { value: "子会话" } });
    await waitFor(() => expect(document.querySelector(".chat-sidebar-deep button")).toBeTruthy());
    expect(document.querySelector(".chat-sidebar-item[data-session-id='12']")).toBeNull();

    fireEvent.click(document.querySelector(".chat-sidebar-deep button")!);
    await waitFor(() => expect(document.querySelectorAll(".chat-sidebar-deep-hit")).toHaveLength(1));
    expect(document.querySelector(".chat-sidebar-deep")?.textContent).toContain("普通会话");
    expect(document.querySelector(".chat-sidebar-deep")?.textContent).not.toContain("子会话");
  });
});
