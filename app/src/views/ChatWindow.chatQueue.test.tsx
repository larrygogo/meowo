// 对话界面会话回合进行中再发一句：先进宿主队列（排队卡片），不直接并发给 Agent（redteam-3 N2、redteam-4 N8）。
// 夹具与 mock 见 chatWindow.harness.tsx（必须先于 ./ChatWindow 导入）。
import { describe, expect, it } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { invoke, chatUiReady } from "./chatWindow.harness";
import { ChatWindow } from "./ChatWindow";
import { chatUi } from "../test/agents";

function mount(sessionId: number, status: string, provider = "kimi", midTurn = false) {
  window.history.replaceState({}, "", `/?sessionId=${sessionId}`);
  const history = {
    sessionId, title: "对话", status, provider, cwd: "C:/repo", chatMidTurnInput: midTurn,
    supported: true, offset: 1, reset: false, pendingReview: null, hasMore: false, earliest: 0,
    items: [{ type: "user_text", id: "u1", timestamp: null, text: "你好" }],
    acp: true, acpFork: false, clearedContext: false, ptyManaged: false, connected: true,
  };
  invoke.mockImplementation((command: string, args?: { offset?: number; draft?: { prompt: string } }) => {
    if (command === "get_chat_history") return Promise.resolve({ ...history, items: (args?.offset ?? 0) > 0 ? [] : history.items });
    if (command === "pending_interaction") return Promise.resolve({ approval: null, question: null });
    if (command === "agent_chat_ui") return Promise.resolve(chatUi(provider));
    if (command === "session_launch_selections") return Promise.resolve({ "meowo.ui": "chat" });
    if (command === "managed_terminal_binding") return Promise.resolve(null);
    if (command === "prompt_queue_enqueue") {
      return Promise.resolve({ id: 1, sessionId, draft: { prompt: args?.draft?.prompt ?? "", attachments: [] }, state: "held", createdAt: 1, updatedAt: 1 });
    }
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
});
