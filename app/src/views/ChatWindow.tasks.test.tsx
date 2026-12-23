import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { eventListeners, invoke, queueFallback } from "./chatWindow.harness";
import { ChatWindow } from "./ChatWindow";
import type { Delegation } from "../generated/contracts/Delegation";
import type { DelegationAction } from "../generated/contracts/DelegationAction";
import { sampleTask } from "../features/delegation/taskSamples";
import { descriptors } from "../test/agents";

vi.mock("../platform", async (orig) => ({ ...(await orig<typeof import("../platform")>()), isWindows: () => true }));

const approval = (sessionId: number) => ({
  sessionId, requestId: `acp-${sessionId}-1`, provider: "claude", toolName: "Bash", description: "运行测试",
  input: JSON.stringify({ command: `test ${sessionId}` }), permissionSuggestions: [], answerable: true,
});

let tasks: Delegation[];
let approvals: Set<number>;
let acted: { sessionId: number; action: DelegationAction }[];

beforeEach(() => {
  tasks = [sampleTask(1), sampleTask(2, { state: "waiting" }), sampleTask(3)];
  approvals = new Set();
  acted = [];
});

function mount() {
  window.history.replaceState({}, "", "/?sessionId=11");
  invoke.mockImplementation(async (command: string, args: Record<string, unknown> = {}) => {
    const sessionId = (args.sessionId as number) ?? 11;
    switch (command) {
      case "list_agents":
      case "list_all_agents": return descriptors(["claude"]);
      case "get_settings": return {};
      case "delegation_tasks": return tasks.filter((task) => task.state !== "accepted" && task.state !== "stopped");
      case "delegation_history": return tasks;
      case "delegation_act": {
        const action = args.action as DelegationAction;
        acted.push({ sessionId, action });
        const next = action.kind === "stop" ? "stopping" : "running";
        tasks = tasks.map((task) => (task.dispatchId === action.dispatchId ? { ...task, state: next, version: task.version + 1 } : task));
        return tasks.find((task) => task.dispatchId === action.dispatchId);
      }
      case "awaiting_interaction_sessions": return [...approvals];
      case "pending_interaction": return { question: null, approval: approvals.has(sessionId) ? approval(sessionId) : null };
      case "respond_runtime_request": approvals.delete(sessionId); return true;
      case "session_launch_selections": return { "meowo.ui": "chat" };
      case "managed_terminal_binding": return null;
      case "get_chat_history": return {
        sessionId, title: "窗口 " + sessionId, status: "running", provider: "claude", cwd: "C:/repo", supported: true, offset: 1, reset: true,
        pendingReview: null, connected: true, busySubagents: 0, busyShells: 0, ptyManaged: false, chatSession: true, acp: true, journal: true, items: [],
      };
      case "chat_journal_snapshot": return { sessionId, cursor: 1, from: 0, reset: true, items: [
        { id: "u", ord: 1, seq: 1, turnId: "t", createdAt: 0, updatedAt: 0, body: { kind: "message", role: "user", text: "会话内容 " + sessionId, state: "completed" } },
      ] };
      default: return queueFallback(command);
    }
  });
  return render(<ChatWindow />);
}

const composer = () => screen.getByRole<HTMLTextAreaElement>("combobox", { name: "发送消息给 Agent" });
const panel = () => document.querySelector<HTMLElement>(".tasks-panel");
const button = (name: string | RegExp) => screen.getByRole<HTMLButtonElement>("button", { name });
const row = (n: number) => document.querySelector<HTMLElement>(`[data-task="t${n}"]`)!;
const rows = () => [...document.querySelectorAll<HTMLElement>("[data-task]")].map((el) => el.dataset.task);
const changed = () => act(async () => { eventListeners.get("delegation-changed")?.({ payload: { parentId: 11, childId: 102 } }); });
const openPanel = async () => {
  fireEvent.click(await screen.findByRole("button", { name: /^子任务.*(运行中|待处理)/ }));
  await waitFor(() => expect(panel()).toBeTruthy());
};

describe("右侧面板的子任务", () => {
  it("待处理时只给提示，不自动弹开面板，也不抢焦点", async () => {
    mount();
    await screen.findByText("会话内容 11");
    composer().focus();
    approvals.add(103);
    await changed();
    await act(async () => { eventListeners.get("pending-approval")?.({ payload: { sessionId: 103 } }); });
    expect((await screen.findByText("2 个待处理")).textContent).toBe("2 个待处理");
    expect(panel()).toBeNull();
    expect(document.activeElement).toBe(composer());
  });

  it("切换两件任务时主会话留在原处，草稿和滚动都不丢", async () => {
    mount();
    await screen.findByText("会话内容 11");
    await openPanel();
    expect(rows()).toEqual(["t2", "t1", "t3"]);
    fireEvent.change(composer(), { target: { value: "主会话草稿" } });
    const main = document.querySelector<HTMLElement>(".chat-scroll:not(.task-transcript)")!;
    Object.defineProperties(main, { scrollHeight: { value: 1000 }, clientHeight: { value: 200 } });
    main.scrollTop = 37;
    fireEvent.wheel(main, { deltaY: -100 });
    fireEvent.scroll(main);
    fireEvent.click(row(1));
    await screen.findByText("会话内容 101");
    // 列表卸载后，焦点跟到新内容。
    expect(document.activeElement).toBe(button("返回子任务列表"));
    fireEvent.click(within(screen.getByRole("navigation", { name: "切换子任务" })).getByRole("button", { name: /#2/ }));
    await screen.findByText("会话内容 102");
    expect(screen.queryByText("会话内容 101")).toBeNull();
    expect(screen.getByText("会话内容 11")).toBeTruthy();
    expect(document.querySelector(".chat-scroll:not(.task-transcript)")).toBe(main);
    expect(main.scrollTop).toBe(37);
    expect(composer().value).toBe("主会话草稿");
    fireEvent.click(button("返回子任务列表"));
    expect(document.activeElement).toBe(row(2));
  });

  it("回答一件、停止另一件，各自只作用于所选的任务", async () => {
    mount();
    await openPanel();
    fireEvent.click(row(2));
    fireEvent.change(await screen.findByRole("textbox", { name: "答复" }), { target: { value: "返回空文件" } });
    fireEvent.click(button("发送答复"));
    await waitFor(() => expect(acted).toHaveLength(1));
    expect(acted[0]).toMatchObject({ sessionId: 11, action: { dispatchId: "d2", kind: "answer", body: "返回空文件" } });
    fireEvent.click(within(screen.getByRole("navigation", { name: "切换子任务" })).getByRole("button", { name: /#3/ }));
    expect(screen.getByRole<HTMLTextAreaElement>("textbox", { name: "补充要求" }).value).toBe("");
    fireEvent.click(button("停止"));
    fireEvent.click(button("确认停止"));
    await waitFor(() => expect(acted).toHaveLength(2));
    expect(acted[1].action).toMatchObject({ dispatchId: "d3", kind: "stop" });
    expect(tasks.map((task) => task.state)).toEqual(["running", "running", "stopping"]);
    expect(screen.getByText("会话内容 11")).toBeTruthy();
  });

  it("审批卡写明属于哪件子任务，只认按钮，不接主会话的快捷键", async () => {
    approvals.add(103);
    mount();
    await openPanel();
    await waitFor(() => expect(rows()).toEqual(["t2", "t3", "t1"]));
    fireEvent.click(row(3));
    const title = await screen.findByText(/子任务 #3 任务3 · /);
    const card = title.closest<HTMLElement>(".chat-approval")!;
    expect(panel()!.contains(card)).toBe(true);
    expect(card.querySelector("kbd")).toBeNull();
    const resolved = () => invoke.mock.calls.filter(([cmd]) => cmd === "respond_runtime_request");
    for (const key of ["1", "2", "3"]) fireEvent.keyDown(document.body, { key });
    expect(resolved()).toHaveLength(0);
    // 看记录时卡片仍在。
    fireEvent.click(button("记录"));
    expect(screen.getByText(/子任务 #3 任务3 · /)).toBeTruthy();
    fireEvent.click(within(card).getByRole("button", { name: /允许一次/ }));
    await waitFor(() => expect(resolved()).toHaveLength(1));
    expect(resolved()[0][1]).toMatchObject({ sessionId: 103, requestId: "acp-103-1" });
  });

  it("Esc 只收起面板，不会拒绝子任务的请求，再打开仍可处理", async () => {
    approvals.add(103);
    mount();
    await openPanel();
    fireEvent.click(row(3));
    await screen.findByText(/子任务 #3 任务3 · /);
    (document.activeElement as HTMLElement | null)?.blur();
    fireEvent.keyDown(document.body, { key: "Escape" });
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(panel()).toBeNull();
    expect(invoke.mock.calls.some(([cmd]) => cmd === "respond_runtime_request")).toBe(false);
    await openPanel();
    expect(await screen.findByText(/子任务 #3 任务3 · /)).toBeTruthy();
  });

  it("主会话和子任务同时等审批，两张卡各归各的", async () => {
    approvals = new Set([11, 103]);
    mount();
    await openPanel();
    await waitFor(() => expect(row(3)).toBeTruthy());
    fireEvent.click(row(3));
    await screen.findByText(/子任务 #3 任务3 · /);
    const cards = [...document.querySelectorAll<HTMLElement>(".chat-approval")];
    expect(cards).toHaveLength(2);
    const own = cards.find((card) => !panel()!.contains(card))!;
    expect(own.textContent).not.toContain("子任务");
    fireEvent.click(within(own).getByRole("button", { name: /允许一次/ }));
    await waitFor(() => expect(approvals.has(11)).toBe(false));
    expect(approvals.has(103)).toBe(true);
    expect(screen.getByText(/子任务 #3 任务3 · /)).toBeTruthy();
  });

  it("记住正在看的任务，重开窗口仍在原处。没有子任务时页签说明情况", async () => {
    const first = mount();
    await openPanel();
    fireEvent.click(row(1));
    await screen.findByText("会话内容 101");
    first.unmount();
    const second = mount();
    await screen.findByText("会话内容 101");
    second.unmount();
    tasks = [];
    mount();
    expect(await screen.findByText("这个会话还没有子任务")).toBeTruthy();
    expect(document.querySelector(".delegation-dock")).toBeNull();
  });
});

describe("操作途中换会话", () => {
  it("迟到的结果不会清掉当前会话的任务条", async () => {
    mount();
    await openPanel();
    fireEvent.click(row(1));
    await screen.findByText("会话内容 101");
    let done!: () => void;
    const inner = invoke.getMockImplementation()!;
    invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === "delegation_act") await new Promise<void>((resolve) => { done = resolve; });
      return inner(command, args);
    });
    fireEvent.click(button("暂停"));
    fireEvent.click(button("在主区域打开完整会话"));
    await screen.findByRole("button", { name: "返回主会话" });
    await act(async () => done());
    await act(async () => {});
    expect(button("返回主会话")).toBeTruthy();
  });
});
