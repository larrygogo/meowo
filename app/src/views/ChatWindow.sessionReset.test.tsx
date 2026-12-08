// 会话级状态登记进 sessionScope 之后：切会话的同一帧里旧会话的状态全部归零（不闪旧数据），
// 认领（临时 id → 真 id）时草稿留下、会话级状态照样归零。夹具与 mock 见 chatWindow.harness.tsx（必须先于 ./ChatWindow 导入）。
import { vi, describe, expect, it } from "vitest";
// 这里测的是 CLI 会话的旧对话页（桌面上已取消，只剩手机页在用，见 legacyTerminalPage.ts）。
vi.mock("./legacyTerminalPage", () => ({ legacyTerminalChatPage: () => true }));
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke, eventListeners, queueFallback, stubEarlierObserver } from "./chatWindow.harness";
import { ChatWindow } from "./ChatWindow";
import { zh } from "../i18n/zh";
import { chatUi } from "../test/agents";

const historyOf = (sessionId: number, text: string, extra: Record<string, unknown> = {}) => ({
  sessionId, title: `会话 ${sessionId}`, status: "idle", provider: "claude", cwd: "C:/repo",
  supported: true, offset: 100, reset: false, pendingReview: null, connected: true,
  model: null, contextPct: null, contextWindow: null, currentActivity: null, hasMore: false, earliest: 0,
  items: [{ type: "user_text", id: `${sessionId}-u`, timestamp: null, text }],
  ...extra,
});

describe("ChatWindow 会话级状态归零", () => {
  it("切会话的同一帧里：加载更早的入口与失败提示、旧会话的消息都不跟过去（新会话的首读还没回来）", async () => {
    window.history.replaceState({}, "", "/?sessionId=31");
    const { revealEarlier } = stubEarlierObserver();
    invoke.mockImplementation((command: string, args?: Record<string, unknown>) => {
      if (command === "get_chat_history") {
        if (Number(args?.sessionId) === 32) return new Promise(() => {});
        if (args?.before !== undefined) return Promise.reject(new Error("翻页失败"));
        return Promise.resolve(historyOf(31, "三十一的消息", { reset: args?.offset === 0, hasMore: true, earliest: 120 }));
      }
      if (command === "pending_interaction") return Promise.resolve({ approval: null, question: null });
      if (command === "agent_chat_ui") return Promise.resolve(chatUi("claude"));
      return queueFallback(command, args) ?? Promise.resolve();
    });
    render(<ChatWindow />);
    await screen.findByText("三十一的消息", { selector: ".chat-text" });
    await waitFor(() => expect(document.querySelector(".chat-earlier-sentinel")).toBeTruthy());
    revealEarlier();
    await screen.findByText(zh.chat.loadEarlierFailed);

    act(() => eventListeners.get("chat-session-changed")?.({ payload: 32 }));
    // 不等任何异步：同一批更新里就该是新会话的初始样子。
    expect(document.querySelector(".chat-earlier-sentinel")).toBeNull();
    expect(screen.queryByText(zh.chat.loadEarlierFailed)).toBeNull();
    expect(screen.queryByText("三十一的消息", { selector: ".chat-text" })).toBeNull();
    expect(invoke).toHaveBeenCalledWith("get_chat_history", expect.objectContaining({ sessionId: 32, offset: 0 }));
  });

  it("认领（临时 id → 真 id）：输入框里的字跟过去，列表换成真 id 的记录", async () => {
    window.history.replaceState({}, "", "/?sessionId=-7");
    let claimed = false;
    invoke.mockImplementation((command: string, args?: Record<string, unknown>) => {
      if (command === "managed_terminal_binding") return Promise.resolve(claimed ? 71 : null);
      if (command === "managed_terminal_pending_launch") return Promise.resolve({ provider: "claude", cwd: "C:/repo" });
      if (command === "get_chat_history") return Promise.resolve(historyOf(71, "真会话的记录", { reset: args?.offset === 0 }));
      if (command === "pending_interaction") return Promise.resolve({ approval: null, question: null });
      if (command === "agent_chat_ui") return Promise.resolve(chatUi("claude"));
      return queueFallback(command, args) ?? Promise.resolve();
    });
    render(<ChatWindow />);
    const input = await screen.findByRole("combobox", { name: "发送消息给 Agent" });
    fireEvent.change(input, { target: { value: "认领前写了一半" } });
    claimed = true;
    await screen.findByText("真会话的记录", { selector: ".chat-text" });
    expect(invoke).toHaveBeenCalledWith("get_chat_history", expect.objectContaining({ sessionId: 71 }));
    expect((screen.getByRole("combobox", { name: "发送消息给 Agent" }) as HTMLTextAreaElement).value).toBe("认领前写了一半");
  });
  it("屏外终端（terminalMonitorNeeded）切会话的同一帧里归零：旧会话探到活跃 PTY 挂上的 xterm 不跟到新会话", async () => {
    window.history.replaceState({}, "", "/?sessionId=41");
    invoke.mockImplementation((command: string, args?: Record<string, unknown>) => {
      if (command === "get_chat_history") {
        if (Number(args?.sessionId) === 42) return new Promise(() => {});
        return Promise.resolve(historyOf(41, "四十一的消息", { reset: args?.offset === 0, ptyManaged: true }));
      }
      // 只有 41 的 PTY 是活的：探测到它才在屏外挂终端；42 的探测一直不回。
      if (command === "managed_terminal_snapshot") {
        if (Number(args?.sessionId) !== 41) return new Promise(() => {});
        return Promise.resolve({ sessionId: 41, active: true, managed: true, data: "", startOffset: 0, endOffset: 0, exited: false, exitCode: null });
      }
      if (command === "pending_interaction") return Promise.resolve({ approval: null, question: null });
      if (command === "agent_chat_ui") return Promise.resolve(chatUi("claude"));
      return queueFallback(command, args) ?? Promise.resolve();
    });
    render(<ChatWindow />);
    await screen.findByText("四十一的消息", { selector: ".chat-text" });
    // 对话视图、从没开过终端页：屏外终端是探测挂上的（terminalMonitorNeeded），不是「显示过」。
    await screen.findByText("PTY 41");

    act(() => eventListeners.get("chat-session-changed")?.({ payload: 42 }));
    // 不等任何异步：同一批更新里屏外终端就卸掉（新会话还没探到活跃 PTY）。
    expect(screen.queryByText(/^PTY \d+$/)).toBeNull();
  });
});
