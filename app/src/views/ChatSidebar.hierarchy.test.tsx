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

  it("手机的会话列表同样把子会话收在主会话下", async () => {
    remote.on = true;
    render(<ChatSidebar activeId={11} approvalAwaitingIds={new Set()} onSelect={() => {}} onCollapse={() => {}} />);
    await waitFor(() => expect(document.querySelector(".chat-sidebar-child-list")?.textContent).toContain("子会话"));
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

  // links 与后端一致：按创建时间倒序，最新派发的在前。
  const showChildren = async (states: [id: number, state: string, task?: string][], options: { activeId?: number; approvals?: number[]; archived?: number[] } = {}) => {
    invoke.mockImplementation((command: string) => {
      if (command === "get_live_sessions_page") return Promise.resolve([
        session(11, "主会话"),
        ...states.map(([id]) => ({ ...session(id, `子会话${id}`), archived: options.archived?.includes(id) ?? false })),
      ]);
      if (command === "delegation_session_links") return Promise.resolve(states.map(([sessionId, state, task]) => (
        { sessionId, kind: "delegatedChild", parentId: 11, dispatchId: `d${sessionId}`, taskId: task ?? `t${sessionId}`, state, orphanReason: null })));
      return Promise.resolve();
    });
    render(<ChatSidebar activeId={options.activeId ?? 11} approvalAwaitingIds={new Set(options.approvals)} onSelect={() => {}} onCollapse={() => {}} />);
    await screen.findByRole("button", { name: /主会话/ });
    // 归属索引到达前子会话还在顶层，等它们离开顶层再读结果。
    await waitFor(() => expect(document.querySelectorAll(".chat-sidebar-group-card > .chat-sidebar-item, .chat-sidebar-hierarchy > .chat-sidebar-item")).toHaveLength(1));
    return [...document.querySelectorAll(".chat-sidebar-child-item")].map((el) => Number(el.getAttribute("data-session-id")));
  };

  it("已停止和已完成的子会话不占位，进行中的保留", async () => {
    expect(await showChildren([[15, "running"], [14, "stopped"], [13, "accepted"]])).toEqual([15]);
  });

  it("失败的子会话留到同一件任务重派为止", async () => {
    expect(await showChildren([[14, "running", "a"], [13, "failed", "b"], [12, "failed", "a"]])).toEqual([14, 13]);
  });

  it("同一件任务连续失败只留最近一次", async () => {
    expect(await showChildren([[13, "failed", "a"], [12, "failed", "a"]])).toEqual([13]);
  });

  it("手动标为已完成后不再出现", async () => {
    expect(await showChildren([[13, "running"], [12, "waiting"]], { archived: [12] })).toEqual([13]);
  });

  it("正打开或等审批的子会话即使已结束也保留", async () => {
    expect(await showChildren([[14, "stopped"], [13, "stopped"], [12, "stopped"]], { activeId: 13, approvals: [12] })).toEqual([13, 12]);
  });
});
