import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(() => Promise.resolve(null)),
}));

import type { ItemDto, LiveSession } from "../../api";
import { ItemProgressPanel } from "./ItemProgressPanel";
import { SidebarChildSessions, SidebarWorkspaceItems } from "./SidebarItemTree";
import { parseItemReceipt } from "./ItemEventLine";

afterEach(cleanup);

const baseItem: ItemDto = {
  id: 10,
  workspaceCwd: "C:/work/meowo",
  title: "重构侧栏与事项主线",
  note: "桌面与手机远程页保持一致。",
  plan: "1. 落盘 items 三张表\n2. 侧栏显示主从树",
  conclusion: "后端已完成",
  attachments: [],
  sourceLabel: "Claude Code · 方案讨论",
  sourceSessionId: 101,
  done: false,
  doneAt: null,
  createdAt: 1000,
  updatedAt: 2000,
  sessions: [
    { itemId: 10, sessionId: 201, role: "main", summary: "主线对话", createdAt: 1100 },
    { itemId: 10, sessionId: 202, role: "child", summary: "Codex 跑测试", createdAt: 1200 },
  ],
  ledger: [
    { id: 1, itemId: 10, externalId: "db", text: "完成表结构与桥接", note: "", status: "done", orderIdx: 0, createdAt: 1100, updatedAt: 1200 },
    { id: 2, itemId: 10, externalId: "ui", text: "实现进展台账面板", note: "无 checkbox", status: "active", orderIdx: 1, createdAt: 1200, updatedAt: 1300 },
  ],
};

function makeSession(id: number, title: string, provider = "claude"): LiveSession {
  return {
    session: {
      id,
      project_id: 1,
      cc_session_id: `cc-${id}`,
      status: "running",
      title,
      cwd: "C:/work/meowo",
      started_at: 1000,
      last_event_at: 2000,
      ended_at: null,
      model: null,
      provider,
      profile: null,
      pid: null,
      archived: false,
      rank: null,
      origin_root: null,
      context_pct: null,
      context_window: null,
      last_user_text: null,
      last_ai_text: null,
    },
    project_name: "meowo",
    task_title: title,
    cwd: "C:/work/meowo",
    provider,
    connected: true,
    pty_managed: true,
    archived: false,
    foreign: false,
    unread: false,
    endable: true,
    errored: false,
    cwd_missing: false,
    origin_root: null,
    preview: null,
    last_user_text: null,
    last_ai_text: null,
    screen_state: null,
    screen_retry: null,
    background: false,
  } as unknown as LiveSession;
}

describe("ItemProgressPanel & SidebarItemTree", () => {
  it("renders plan, ledger without manual checkboxes, and director actions", () => {
    const onInsertComment = vi.fn();
    const onSpawnChild = vi.fn();
    const onSelectSession = vi.fn();
    const sessions = new Map<number, LiveSession>([
      [201, makeSession(201, "主线对话", "claude")],
      [202, makeSession(202, "Codex 跑测试", "codex")],
    ]);

    render(
      <ItemProgressPanel
        item={baseItem}
        allItems={[baseItem]}
        currentSessionId={201}
        sessionMap={sessions}
        actions={{ onInsertComment, onSpawnChild, onSelectSession }}
      />,
    );

    // 绝不渲染给人打勾的 checkbox
    expect(screen.queryByRole("checkbox")).toBeNull();
    expect(screen.getByText("重构侧栏与事项主线")).toBeTruthy();
    expect(screen.getByText("实现进展台账面板")).toBeTruthy();

    // 提意见把引用塞进输入框
    const commentButtons = screen.getAllByRole("button", { name: "提意见" });
    fireEvent.click(commentButtons[0]);
    expect(onInsertComment).toHaveBeenCalledTimes(1);

    // 派子会话
    fireEvent.click(screen.getByTestId("item-progress-spawn-child"));
    expect(onSpawnChild).toHaveBeenCalledWith(baseItem, null);

    // 点击子会话直接切换
    fireEvent.click(screen.getByText("Codex 跑测试"));
    expect(onSelectSession).toHaveBeenCalledWith(202);
  });

  it("renders unstarted draft items and nested child sessions in sidebar", () => {
    const draft: ItemDto = { ...baseItem, id: 11, title: "未开始草稿", sessions: [] };
    const onSelectItem = vi.fn();
    const onSelectSession = vi.fn();
    const sessions = new Map<number, LiveSession>([
      [202, makeSession(202, "Codex 跑测试", "codex")],
    ]);

    render(
      <>
        <SidebarWorkspaceItems
          items={[draft, baseItem]}
          archivedView={false}
          activeItemId={null}
          activeSessionId={201}
          sessionMap={sessions}
          approvalAwaitingIds={new Set()}
          onSelectItem={onSelectItem}
          onSelectSession={onSelectSession}
        />
        <SidebarChildSessions
          item={baseItem}
          mainSessionId={201}
          activeSessionId={201}
          sessionMap={sessions}
          approvalAwaitingIds={new Set()}
          onSelectSession={onSelectSession}
        />
      </>,
    );

    fireEvent.click(screen.getByTestId("sidebar-item-draft"));
    expect(onSelectItem).toHaveBeenCalledWith(11);

    fireEvent.click(screen.getByTestId("sidebar-child-session"));
    expect(onSelectSession).toHaveBeenCalledWith(202);
  });

  it("parses MCP [Item: {...}] receipt lines", () => {
    const receipt = parseItemReceipt('已记入事项\n[Item: {"action":"add","itemId":9,"title":"修构建","workspace":"meowo"}]');
    expect(receipt).toEqual({ action: "add", itemId: 9, title: "修构建", workspace: "meowo" });
    expect(parseItemReceipt("普通文本")).toBeNull();
  });
});
