// 对话会话：主回合停了、后台命令还在跑时，对话页自己交代一句、工具行是运行中、停靠栏有后台命令；
// 跑完（结局通知回来、计数归零）都恢复。2026-12-05 手机实拍：这三处都没有，只能切去终端才看得出后台还在跑。
// 夹具与 mock 见 chatWindow.harness.tsx（必须先于 ./ChatWindow 导入）。
import { describe, expect, it } from "vitest";
import { act, render, screen } from "@testing-library/react";
import { invoke } from "./chatWindow.harness";
import { ChatWindow } from "./ChatWindow";
import { zh } from "../i18n/zh";

function mount(sessionId: number, busyShells: number, background: boolean) {
  window.history.replaceState({}, "", `/?sessionId=${sessionId}`);
  const tool = {
    id: "claude:tool:t1", ord: 2, seq: 2, turnId: "t", createdAt: 1_000, updatedAt: 2_000,
    body: {
      kind: "tool_call", name: "Bash", toolKind: "run", title: "sleep 180",
      detail: { kind: "command", command: "sleep 180", description: "起一个后台命令" },
      output: background ? "Command running in background with ID: b1." : "done",
      state: background ? "running" : "completed", ...(background ? { background: true } : {}),
    },
  };
  invoke.mockImplementation((command: string) => {
    if (command === "get_chat_history") return Promise.resolve({
      sessionId, title: "对话", status: "waiting", provider: "claude", cwd: "C:/repo",
      supported: true, offset: 3, reset: true, pendingReview: null, connected: true, busySubagents: 0, busyShells,
      ptyManaged: false, chatSession: true, acp: true, journal: true, items: [],
    });
    if (command === "chat_journal_snapshot") return Promise.resolve({ sessionId, cursor: 3, from: 0, reset: true, items: [
      { id: "turn:t", ord: 0, seq: 3, turnId: "t", createdAt: 0, updatedAt: 3_000, body: { kind: "turn", turnId: "t", state: "completed", startedAt: 0, completedAt: 3_000 } },
      { id: "u", ord: 1, seq: 1, turnId: "t", createdAt: 0, updatedAt: 0, body: { kind: "message", role: "user", text: "跑个后台命令", state: "completed" } },
      tool,
    ] });
    if (command === "pending_interaction") return Promise.resolve({ approval: null, question: null });
    if (command === "session_launch_selections") return Promise.resolve({ "meowo.ui": "chat" });
    if (command === "managed_terminal_binding") return Promise.resolve(null);
    if (command.startsWith("prompt_queue_")) return Promise.resolve([]);
    return Promise.resolve();
  });
  render(<ChatWindow />);
}

describe("对话会话：只剩后台命令在跑", () => {
  it("时间线末尾有后台提示（不转圈），停靠栏有后台命令", async () => {
    mount(9501, 1, true);
    const note = await screen.findByText(zh.chat.backgroundShellOnlyRunning);
    const bar = note.closest(".chat-running.is-background");
    expect(bar).not.toBeNull();
    expect(bar?.querySelector(".snake-spinner, [class*=spinner]")).toBeNull();
    // 停靠栏收着时是一颗「后台 Bash 1」胶囊。
    expect(document.querySelector(".chat-dock")?.textContent).toContain("后台 Bash1");
  });

  it("后台命令跑完：提示和停靠栏里的后台命令都没有了", async () => {
    mount(9502, 0, false);
    await screen.findByText("跑个后台命令");
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 50)); });
    expect(screen.queryByText(zh.chat.backgroundShellOnlyRunning)).toBeNull();
    expect(document.querySelector(".chat-running.is-background")).toBeNull();
    expect(document.querySelector(".chat-dock")?.textContent ?? "").not.toContain("后台 Bash");
  });
});
