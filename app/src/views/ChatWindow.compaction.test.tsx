import { expect, it } from "vitest";
import { act, render, screen } from "@testing-library/react";
import { eventListeners, invoke } from "./chatWindow.harness";
import { ChatWindow } from "./ChatWindow";
import { zh } from "../i18n/zh";
import type { JournalItem } from "../generated/contracts/JournalItem";

const sessionId = 9503;
const turn: JournalItem = {
  id: "turn:t", turnId: "t", ord: 1, seq: 1, createdAt: 0, updatedAt: 0,
  body: { kind: "turn", turnId: "t", state: "running" },
};
const output: JournalItem = {
  ...turn, id: "a", ord: 2, seq: 2, body: { kind: "message", role: "assistant", text: "正在检查" },
};
const progress: JournalItem = {
  ...turn, id: "c", ord: 3, seq: 3, body: { kind: "status", presentation: "compacting", text: "" },
};

function mount(items: JournalItem[], hasMore = false) {
  window.history.replaceState({}, "", `/?sessionId=${sessionId}`);
  invoke.mockImplementation(async (command: string) => {
    if (command === "get_chat_history") return {
      sessionId, title: "对话", status: "running", provider: "codex", cwd: "C:/repo",
      supported: true, offset: 3, reset: true, pendingReview: null, connected: true, currentActivity: "› cargo test",
      ptyManaged: false, chatSession: true, acp: true, journal: true, items: [],
    };
    if (command === "chat_journal_snapshot") return { sessionId, cursor: 3, from: 0, reset: true, hasMore, items };
    if (command === "pending_interaction") return { approval: null, question: null };
    if (command === "session_launch_selections") return { "meowo.ui": "chat" };
    if (command === "managed_terminal_binding") return null;
    if (command.startsWith("prompt_queue_")) return [];
  });
  render(<ChatWindow />);
}

function update(item: JournalItem) {
  const payload = { sessionId, cursor: item.seq, from: item.seq - 1, reset: false, items: [item] };
  act(() => eventListeners.get("chat-journal")!({ payload }));
}

const verb = () => document.querySelector(".chat-running-verb")?.textContent;
const announcement = () => document.querySelector('.chat-sronly[role="status"]')?.textContent;

it("压缩时运行条顶替工作中并隐藏旧命令，收到同一条目的完成事件才显示分隔线", async () => {
  mount([turn, output]);
  await screen.findByText("正在检查");
  expect(verb()).toBe(zh.chat.working);
  update({ ...progress, seq: 4 });
  expect(verb()).toBe(zh.chat.compacting);
  expect(announcement()).toBe(zh.chat.compacting);
  expect(document.querySelector(".chat-running-sub")).toBeNull();
  expect(screen.queryByText(zh.chat.compact)).toBeNull();
  update({ ...progress, seq: 5, body: { kind: "status", presentation: "compaction", text: "" } });
  expect(verb()).toBe(zh.chat.working);
  expect(announcement()).toBe(zh.chat.liveWorking);
  expect(screen.getAllByText(zh.chat.compact)).toHaveLength(1);
});

it("长回合的首行在上一页时仍显示压缩，下一回合不会沿用被打断的压缩", async () => {
  mount([output, progress], true);
  await screen.findByText("正在检查");
  expect(verb()).toBe(zh.chat.compacting);
  update({ ...turn, id: "turn:t2", seq: 4, ord: 4, turnId: "t2", body: { kind: "turn", turnId: "t2", state: "running" } });
  expect(verb()).toBe(zh.chat.working);
});

it("回合中断后即使会话状态还在运行，也收起压缩提示", async () => {
  mount([turn, output, progress]);
  await screen.findByText("正在检查");
  expect(verb()).toBe(zh.chat.compacting);
  update({ ...turn, seq: 4, body: { kind: "turn", turnId: "t", state: "interrupted" } });
  expect(verb()).toBe(zh.chat.working);
  expect(screen.queryByText(zh.chat.compact)).toBeNull();
});
