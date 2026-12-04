// 对话界面会话的斜杠命令：Agent 还没报模型时的 /model、这家不支持分叉时的 /fork。
// 夹具与 mock 见 chatWindow.harness.tsx（必须先于 ./ChatWindow 导入）。
import { describe, expect, it } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { invoke, chatUiReady } from "./chatWindow.harness";
import { ChatWindow } from "./ChatWindow";
import { zh } from "../i18n/zh";
import { chatUi } from "../test/agents";

function mount(sessionId: number, provider: string, extra: Record<string, unknown> = {}) {
  window.history.replaceState({}, "", `/?sessionId=${sessionId}`);
  const history = {
    sessionId, title: "对话", status: "waiting", provider, cwd: "C:/repo",
    supported: true, offset: 1, reset: false, pendingReview: null, hasMore: false, earliest: 0,
    items: [{ type: "user_text", id: "u1", timestamp: null, text: "你好" }],
    acp: true, acpFork: false, clearedContext: false, ptyManaged: false, connected: false,
    ...extra,
  };
  invoke.mockImplementation((command: string, args?: { offset?: number }) => {
    if (command === "get_chat_history") return Promise.resolve({ ...history, items: (args?.offset ?? 0) > 0 ? [] : history.items });
    if (command === "pending_interaction") return Promise.resolve({ approval: null, question: null });
    if (command === "agent_chat_ui") return Promise.resolve(chatUi(provider));
    if (command === "session_launch_selections") return Promise.resolve({ "meowo.ui": "chat" });
    if (command === "managed_terminal_binding") return Promise.resolve(null);
    if (command.startsWith("prompt_queue_")) return Promise.resolve([]);
    return Promise.resolve();
  });
  render(<ChatWindow />);
}

const box = () => screen.getByRole("combobox", { name: "发送消息给 Agent" }) as HTMLTextAreaElement;
const sent = () => invoke.mock.calls.filter(([command]) => command === "send_acp_prompt");

async function enter(text: string) {
  fireEvent.change(box(), { target: { value: text } });
  await act(async () => {});
  fireEvent.keyDown(box(), { key: "Enter" });
  await act(async () => { await new Promise((resolve) => setTimeout(resolve, 50)); });
}

describe("ChatWindow 对话界面斜杠命令", () => {
  it("Agent 还没报模型时 /model 不开空菜单，留着草稿说明一句", async () => {
    invoke.mockClear();
    mount(9301, "kimi");
    await chatUiReady();
    await enter("/model");
    expect(screen.getByText(zh.chat.chatSlashNoModels)).toBeTruthy();
    expect(box().value).toBe("/model");
    expect(document.querySelector(".chat-model-button")?.getAttribute("aria-expanded")).not.toBe("true");
    expect(sent()).toHaveLength(0);
  });

  it("这家不支持分叉、自己也没有 /fork 时拦下说明，不当成一句话发出去", async () => {
    invoke.mockClear();
    mount(9302, "antigravity");
    await chatUiReady();
    await enter("/fork");
    expect(screen.getByText(zh.chat.chatSlashNoFork)).toBeTruthy();
    expect(sent()).toHaveLength(0);
  });

  it("高亮项只是说明里含输入的词时，回车按原文发出，不补成那一项", async () => {
    invoke.mockClear();
    mount(9304, "antigravity", { acpCommands: [{ name: "account", kind: "command", token: "/", description: "auth login/status/logout" }] });
    await chatUiReady();
    fireEvent.change(box(), { target: { value: "/logout" } });
    await act(async () => {});
    expect(document.querySelector(".chat-slash-menu")?.textContent).toContain("/account");
    fireEvent.keyDown(box(), { key: "Enter" });
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 50)); });
    expect(sent().map(([, args]) => (args as { text: string }).text)).toEqual(["/logout"]);
  });

  it("高亮项是接着输入往下补的命令时，回车补全而不发送", async () => {
    invoke.mockClear();
    mount(9305, "antigravity", { acpCommands: [{ name: "account", kind: "command", token: "/", description: "共享" }] });
    await chatUiReady();
    fireEvent.change(box(), { target: { value: "/acc" } });
    await act(async () => {});
    fireEvent.keyDown(box(), { key: "Enter" });
    await act(async () => {});
    expect(box().value.trim()).toBe("/account");
    expect(sent()).toHaveLength(0);
  });

  it("用方向键挪到说明命中或中段命中的那一项，回车补全它，不发半截输入", async () => {
    invoke.mockClear();
    mount(9306, "antigravity", { acpCommands: [
      { name: "review", kind: "command", token: "/", description: "审查" },
      { name: "code-review", kind: "command", token: "/", description: "代码审查" },
    ] });
    await chatUiReady();
    fireEvent.change(box(), { target: { value: "/rev" } });
    await act(async () => {});
    fireEvent.keyDown(box(), { key: "ArrowDown" });
    await act(async () => {});
    fireEvent.keyDown(box(), { key: "Enter" });
    await act(async () => {});
    expect(box().value.trim()).toBe("/code-review");
    expect(sent()).toHaveLength(0);
  });

  it("Agent 自己报了 /fork 时原样发给它", async () => {
    invoke.mockClear();
    mount(9303, "antigravity", { acpCommands: [{ name: "fork", kind: "command", token: "/", description: "自带的分叉" }] });
    await chatUiReady();
    await enter("/fork");
    expect(sent()).toHaveLength(1);
  });
});
