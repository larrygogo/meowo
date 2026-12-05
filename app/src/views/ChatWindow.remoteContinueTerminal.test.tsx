// @vitest-environment jsdom
// 手机上对话会话也能「在终端中继续」：原来标题栏用 !remoteUi() 挡掉、桥也没放行，手机只能终端转对话、
// 不能反过来（2026-12-05 用户：「为什么只能终端转对话，不能对话转终端」）。
import { vi, describe, expect, it } from "vitest";
vi.mock("./legacyTerminalPage", () => ({ legacyTerminalChatPage: () => true }));
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke } from "./chatWindow.harness";
import { ChatWindow } from "./ChatWindow";
import { zh } from "../i18n/zh";
import { chatUi } from "../test/agents";
import { markRemoteUi } from "../remoteMode";

describe("手机对话会话：在终端中继续", () => {
  it("标题栏有入口，点了按桥的参数形状调 continue_in_terminal", async () => {
    markRemoteUi();
    window.history.replaceState({}, "", "/?sessionId=31");
    invoke.mockImplementation((command: string) => {
      if (command === "get_chat_history") return Promise.resolve({
        sessionId: 31, title: "对话", status: "waiting", provider: "claude", cwd: "C:/repo",
        supported: true, offset: 0, reset: false, pendingReview: null, items: [], connected: false,
        ptyManaged: false, chatSession: true, acp: true, journal: true,
      });
      if (command === "chat_journal_snapshot") return Promise.resolve({ sessionId: 31, cursor: 0, from: 0, items: [], reset: true });
      if (command === "pending_interaction") return Promise.resolve({ approval: null, question: null });
      if (command === "agent_chat_ui") return Promise.resolve(chatUi("claude"));
      if (command === "managed_terminal_snapshot") return Promise.resolve({ sessionId: 31, active: false, managed: false, data: "", startOffset: 0, endOffset: 0, exited: false, exitCode: null });
      return Promise.resolve();
    });
    render(<ChatWindow />);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("chat_journal_snapshot", expect.anything()));
    await act(async () => { await new Promise((r) => setTimeout(r, 0)); });
    const button = await screen.findByRole("button", { name: zh.chat.continueInTerminal });
    fireEvent.click(button);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("continue_in_terminal", expect.objectContaining({ sessionId: 31 })));
    const call = invoke.mock.calls.find((c) => c[0] === "continue_in_terminal")!;
    // 桥是 deny_unknown_fields：多一个键手机端就 400。
    expect(Object.keys(call[1] as object).sort()).toEqual(["cols", "rows", "sessionId"]);
  });
});
