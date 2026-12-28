import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ChatHistory } from "../../api";
import type { JournalItem } from "../../generated/contracts/JournalItem";
import { TaskConversation } from "./TaskConversation";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));

let history: ChatHistory;
let items: JournalItem[];
let approval: {
  sessionId: number;
  requestId: string;
  provider: string;
  toolName: string;
  description: string;
  input: string;
  permissionSuggestions: [];
  answerable: boolean;
} | null;

const baseHistory = (patch: Partial<ChatHistory> = {}): ChatHistory => ({
  sessionId: 101,
  title: "执行者",
  status: "waiting",
  provider: "claude",
  cwd: "C:/repo",
  supported: true,
  offset: 3,
  reset: true,
  pendingReview: null,
  connected: true,
  busySubagents: 0,
  busyShells: 0,
  ptyManaged: false,
  chatSession: true,
  acp: true,
  journal: true,
  chatTaskStop: "all",
  items: [],
  ...patch,
} as ChatHistory);

const completedTurnWithTool = (): JournalItem[] => [
  { id: "t1", ord: 1, seq: 1, turnId: "turn-1", createdAt: 1000, updatedAt: 5000, body: { kind: "turn", turnId: "turn-1", state: "completed", startedAt: 1000, completedAt: 5000 } },
  { id: "u1", ord: 2, seq: 2, turnId: "turn-1", createdAt: 1000, updatedAt: 1000, body: { kind: "message", role: "user", text: "检查一下", state: "completed" } },
  { id: "c1", ord: 3, seq: 3, turnId: "turn-1", createdAt: 1500, updatedAt: 2500, body: { kind: "tool_call", name: "Bash", toolKind: "run", title: "git status", output: "clean", state: "completed" } },
  { id: "a1", ord: 4, seq: 4, turnId: "turn-1", createdAt: 3000, updatedAt: 5000, body: { kind: "message", role: "assistant", text: "已检查完毕", state: "completed" } },
];

const backgroundWorkItems = (): JournalItem[] => [
  {
    id: "sub1",
    ord: 1,
    seq: 1,
    turnId: "turn-1",
    createdAt: 1000,
    updatedAt: 1500,
    body: {
      kind: "tool_call",
      name: "Agent",
      toolKind: "agent",
      title: "查资料",
      output: "running",
      state: "running",
      background: true,
      subagent: { callId: "ag-1" },
    },
  },
  {
    id: "sh1",
    ord: 2,
    seq: 2,
    turnId: "turn-1",
    createdAt: 1200,
    updatedAt: 1500,
    body: {
      kind: "tool_call",
      name: "Bash",
      toolKind: "run",
      title: "npm run dev",
      detail: { kind: "command", command: "npm run dev", description: "开发服务" },
      output: "started",
      state: "running",
      background: true,
    },
  },
];

beforeEach(() => {
  history = baseHistory();
  items = completedTurnWithTool();
  approval = null;
  invoke.mockReset();
  invoke.mockImplementation(async (command: string) => {
    switch (command) {
      case "get_chat_history": return history;
      case "chat_journal_snapshot": return { sessionId: 101, cursor: 3, from: 0, reset: true, hasMore: false, items };
      case "pending_interaction": return { approval, question: null };
      case "probe_subagent_states": return {};
      default: return null;
    }
  });
});

afterEach(cleanup);

describe("TaskConversation matches main chat view", () => {
  it("renders completed turns unfolded like the main chat page", async () => {
    render(
      <div className="task-chat">
        <TaskConversation sessionId={101} owner="#1 审查" visible onRequest={() => {}} />
      </div>,
    );

    await screen.findByText("已检查完毕");
    expect(document.querySelector(".turn-fold.is-reply")).toBeNull();
    expect(document.body.textContent).toContain("git status");
  });

  it("floats pending approval cards in task-requests-overlay and switches to record flow without unmounting", async () => {
    approval = {
      sessionId: 101,
      requestId: "acp-101-1",
      provider: "claude",
      toolName: "Bash",
      description: "运行测试",
      input: JSON.stringify({ command: "cargo test" }),
      permissionSuggestions: [],
      answerable: true,
    };
    const { rerender } = render(
      <div className="task-chat">
        <TaskConversation sessionId={101} owner="#1 审查" visible onRequest={() => {}} />
      </div>,
    );

    const card = await screen.findByRole("alertdialog", { name: /执行者 #1 审查/ });
    expect(card.closest(".task-requests-overlay.is-active")).toBeTruthy();
    expect(document.querySelector(".task-transcript .chat-overlay-spacer")).toBeTruthy();

    rerender(
      <div className="task-chat is-record">
        <TaskConversation sessionId={101} owner="#1 审查" visible={false} onRequest={() => {}} />
      </div>,
    );
    expect(card.closest(".task-requests-record")).toBeTruthy();
    expect(card.closest(".task-requests-overlay")).toBeNull();
  });

  it("shows executor subagents, background commands, and background running bar", async () => {
    history = baseHistory({ status: "waiting", busySubagents: 1, busyShells: 1 });
    items = backgroundWorkItems();
    render(
      <div className="task-chat">
        <TaskConversation sessionId={101} owner="#1 审查" visible onRequest={() => {}} />
      </div>,
    );

    const pill = await screen.findByRole("button", { name: "1 个子任务 · 1 条后台命令" });
    expect(document.querySelector(".chat-running.is-background")).toBeTruthy();
    fireEvent.click(pill);
    await waitFor(() => {
      expect(screen.getAllByRole("heading").map((h) => h.textContent)).toEqual(["子任务", "后台命令"]);
    });
  });

  it("shows shell-only background status when only background commands remain", async () => {
    history = baseHistory({ status: "waiting", busySubagents: 0, busyShells: 1 });
    items = [backgroundWorkItems()[1]];
    render(
      <div className="task-chat">
        <TaskConversation sessionId={101} owner="#1 审查" visible onRequest={() => {}} />
      </div>,
    );

    await screen.findByRole("button", { name: "1 条后台命令" });
    const bar = document.querySelector(".chat-running.is-background");
    expect(bar).toBeTruthy();
    expect(bar?.querySelector(".chat-running-snake")).toBeNull();
  });
});
