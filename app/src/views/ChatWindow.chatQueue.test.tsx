// 对话界面会话回合进行中再发一句：先进宿主队列（排队卡片），不直接并发给 Agent（redteam-3 N2、redteam-4 N8）。
// 夹具与 mock 见 chatWindow.harness.tsx（必须先于 ./ChatWindow 导入）。
import { describe, expect, it } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { invoke, chatUiReady } from "./chatWindow.harness";
import { ChatWindow } from "./ChatWindow";
import { chatUi } from "../test/agents";

function mount(sessionId: number, status: string, provider = "kimi", midTurn = false, queue: Array<{ id: number; state: string; prompt: string }> = [], facts: Record<string, unknown> = {}, confirmed = false) {
  window.history.replaceState({}, "", `/?sessionId=${sessionId}`);
  const history = {
    sessionId, title: "对话", status, provider, cwd: "C:/repo", chatMidTurnInput: midTurn,
    supported: true, offset: 1, reset: false, pendingReview: null, hasMore: false, earliest: 0,
    items: [{ type: "user_text", id: "u1", timestamp: null, text: "你好" }],
    acp: true, acpFork: false, clearedContext: false, ptyManaged: false, connected: true, ...facts,
  };
  invoke.mockImplementation((command: string, args?: { offset?: number; draft?: { prompt: string } }) => {
    if (command === "fork_chat_session") return Promise.reject(new Error("fork unavailable"));
    if (command === "confirm_dialog") return Promise.resolve(confirmed);
    if (command === "get_chat_history") return Promise.resolve({ ...history, items: (args?.offset ?? 0) > 0 ? [] : history.items });
    if (command === "pending_interaction") return Promise.resolve({ approval: null, question: null });
    if (command === "agent_chat_ui") return Promise.resolve(chatUi(provider));
    if (command === "session_launch_selections") return Promise.resolve({ "meowo.ui": "chat" });
    if (command === "managed_terminal_binding") return Promise.resolve(null);
    if (command === "prompt_queue_enqueue") {
      return Promise.resolve({ id: 1, sessionId, draft: { prompt: args?.draft?.prompt ?? "", attachments: [] }, state: "held", createdAt: 1, updatedAt: 1 });
    }
    if (command === "prompt_queue_list") {
      return Promise.resolve(queue.map((q) => ({ id: q.id, sessionId, draft: { prompt: q.prompt, attachments: [] }, state: q.state, createdAt: 1, updatedAt: 1 })));
    }
    if (command === "prompt_queue_claim") return Promise.resolve(null);
    if (command.startsWith("prompt_queue_")) return Promise.resolve([]);
    return Promise.resolve();
  });
  render(<ChatWindow />);
}

const box = () => screen.getByRole("combobox", { name: "发送消息给 Agent" }) as HTMLTextAreaElement;
const calls = (name: string) => invoke.mock.calls.filter(([command]) => command === name);

async function enter(text: string) {
  fireEvent.change(box(), { target: { value: text } });
  await act(async () => {});
  fireEvent.keyDown(box(), { key: "Enter" });
  await act(async () => { await new Promise((resolve) => setTimeout(resolve, 50)); });
}

describe("ChatWindow 对话会话排队", () => {
  it("对话按本次发送的去向提示，不沿用 Codex 终端的排队文案", async () => {
    invoke.mockClear();
    mount(9410, "running", "codex", true, [], { chatMidTurnDelivery: "currentTurn" });
    await chatUiReady();
    expect(box().placeholder).toContain("插入当前回合");
    await enter("继续");
    expect(calls("send_acp_prompt")).toHaveLength(1);
    expect(calls("prompt_queue_enqueue")).toHaveLength(0);
  });

  it("旧宿主只声明接收时不承诺处理时机", async () => {
    mount(9411, "running", "codex", true);
    await chatUiReady();
    expect(box().placeholder).toContain("交给 Agent");
  });

  it.each([false, true])("文件撤回先确认，确认结果 %s", async (confirmed) => {
    invoke.mockClear();
    mount(9412, "waiting", "opencode", false, [], { chatUndo: true, chatUndoScope: "workspace" }, confirmed);
    await chatUiReady();
    await enter("/undo ");
    expect(calls("confirm_dialog")).toHaveLength(1);
    expect(calls("confirm_dialog")[0][1]).toMatchObject({ danger: true, message: expect.stringContaining("文件") });
    expect(calls("undo_chat_turn")).toHaveLength(confirmed ? 1 : 0);
    expect(calls("send_acp_prompt")).toHaveLength(0);
    expect(box().value.trim()).toBe(confirmed ? "" : "/undo");
  });

  it("旧宿主缺少撤回范围，取消时不唤醒会话", async () => {
    invoke.mockClear();
    mount(9414, "waiting", "opencode", false, [], { chatUndo: true, acp: false, chatSession: true, connected: false });
    await chatUiReady();
    await enter("/undo ");
    expect(calls("confirm_dialog")).toHaveLength(1);
    expect(calls("undo_chat_turn")).toHaveLength(0);
    expect(calls("reopen_chat_session")).toHaveLength(0);
  });

  it.each([false, true])("没有宿主撤回能力时，只转交 Agent 明确声明的命令 %s", async (reported) => {
    invoke.mockClear();
    mount(9415, "waiting", "grok", false, [], {
      acpCommands: reported ? [{ name: "undo", token: "/", kind: "command" }] : [],
    });
    await chatUiReady();
    await enter("/undo ");
    expect(calls("undo_chat_turn")).toHaveLength(0);
    expect(calls("send_acp_prompt")).toHaveLength(reported ? 1 : 0);
    expect(box().value.trim()).toBe(reported ? "" : "/undo");
  });

  it.each(["/compact ", "/COMPACT 重点", "/effort high"])("未声明的命令 %s 不当作提示发送", async (command) => {
    invoke.mockClear();
    mount(9420, "waiting", "qwen-code", false, [], { acpCommands: [] });
    await chatUiReady();
    await enter(command);
    expect(calls("send_acp_prompt")).toHaveLength(0);
    expect(box().value.trim()).toBe(command.trim());
  });

  it.each(["effort", "compact"])("没有宿主入口时保留上报的原生命令 /%s", async (name) => {
    invoke.mockClear();
    mount(9421, "waiting", "qwen-code", false, [], {
      acpCommands: [{ token: "/", name, kind: "command" }],
    });
    await chatUiReady();
    await enter("/" + name + " high");
    expect(calls("send_acp_prompt")).toHaveLength(1);
    expect(box().value).toBe("");
  });

  it.each([true, false])("分叉失败保留草稿，不额外重开原会话（在线 %s）", async (acp) => {
    invoke.mockClear();
    mount(9430, "waiting", "codex", true, [], { chatSession: true, acp, connected: acp, acpFork: true });
    await chatUiReady();
    await enter("/fork ");
    expect(calls("fork_chat_session")).toHaveLength(1);
    expect(calls("reopen_chat_session")).toHaveLength(0);
    expect(calls("send_acp_prompt")).toHaveLength(0);
    expect(box().value.trim()).toBe("/fork");
  });

  it("只撤回对话不显示文件警告", async () => {
    invoke.mockClear();
    mount(9413, "waiting", "kimi", false, [], { chatUndo: true, chatUndoScope: "conversation" });
    await chatUiReady();
    await enter("/undo ");
    expect(calls("confirm_dialog")).toHaveLength(0);
    expect(calls("undo_chat_turn")).toHaveLength(1);
  });

  it("回合在跑时发的话进排队卡片，不直接发给 Agent", async () => {
    invoke.mockClear();
    mount(9401, "running");
    await chatUiReady();
    await enter("BRAVO");
    expect(calls("prompt_queue_enqueue").map(([, args]) => (args as { draft: { prompt: string } }).draft.prompt)).toEqual(["BRAVO"]);
    expect(calls("send_acp_prompt")).toHaveLength(0);
    expect(box().value).toBe("");
  });

  it("回合中接得住话的家（Claude、Codex）回合在跑时照旧直接发，CLI 自己并进当前回合", async () => {
    invoke.mockClear();
    mount(9403, "running", "claude", true);
    await chatUiReady();
    await enter("CHARLIE");
    expect(calls("send_acp_prompt").map(([, args]) => (args as { text: string }).text)).toEqual(["CHARLIE"]);
    expect(calls("prompt_queue_enqueue")).toHaveLength(0);
  });

  it("空闲时直接发给 Agent", async () => {
    invoke.mockClear();
    mount(9402, "waiting");
    await chatUiReady();
    await enter("ALPHA");
    expect(calls("send_acp_prompt").map(([, args]) => (args as { text: string }).text)).toEqual(["ALPHA"]);
    expect(calls("prompt_queue_enqueue")).toHaveLength(0);
  });

  it("停止时扣下的（paused）新开的窗口也不自动发出，标题照实说（redteam-5 N10）", async () => {
    invoke.mockClear();
    mount(9404, "waiting", "kimi", false, [{ id: 7, state: "paused", prompt: "Reply CHARLIE" }]);
    await chatUiReady();
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 1500)); });
    expect(calls("prompt_queue_claim")).toHaveLength(0);
    expect(calls("send_acp_prompt")).toHaveLength(0);
    expect(screen.getByText("已暂停")).toBeTruthy();
    expect(screen.getByText("已停止，排着的消息先不发送")).toBeTruthy();
  });

  it("扣下后再发一句：这句进队尾，扣下的放回等待", async () => {
    invoke.mockClear();
    mount(9405, "waiting", "kimi", false, [{ id: 7, state: "paused", prompt: "Reply CHARLIE" }]);
    await chatUiReady();
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 300)); });
    await enter("DELTA");
    expect(calls("prompt_queue_enqueue").map(([, args]) => (args as { draft: { prompt: string } }).draft.prompt)).toEqual(["DELTA"]);
    expect(calls("prompt_queue_release")).toHaveLength(1);
    // 先放行再入队：反过来的话中间那一下新消息能领、扣下的领不走，别的窗口会让新消息插队
    const order = invoke.mock.calls.map(([command]) => command).filter((c) => c === "prompt_queue_release" || c === "prompt_queue_enqueue");
    expect(order).toEqual(["prompt_queue_release", "prompt_queue_enqueue"]);
    expect(calls("send_acp_prompt")).toHaveLength(0);
  });

  it("扣下的排在前面、后面有等待中的：整体不自动发，不让后面的插队", async () => {
    invoke.mockClear();
    mount(9407, "waiting", "kimi", false, [{ id: 7, state: "paused", prompt: "Reply CHARLIE" }, { id: 9, state: "held", prompt: "Reply DELTA" }]);
    await chatUiReady();
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 1500)); });
    expect(calls("prompt_queue_claim")).toHaveLength(0);
  });

  it("等待中的（held）空闲时自动领走发出", async () => {
    invoke.mockClear();
    mount(9406, "waiting", "kimi", false, [{ id: 8, state: "held", prompt: "Reply ECHO" }]);
    await chatUiReady();
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 1500)); });
    expect(calls("prompt_queue_claim").length).toBeGreaterThan(0);
  });
});
