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
const menu = (name: string) => {
  fireEvent.click(button("更多操作"));
  fireEvent.click(screen.getByRole("menuitem", { name }));
};
const card = (n: number) => screen.findByRole("alertdialog", { name: new RegExp(`执行者 #${n} 任务${n} · `) });
const popup = () => document.querySelector<HTMLElement>(".panel-work");
/** 输入框上方的入口，点开是执行者、子任务和后台命令的清单。 */
const openList = async () => {
  fireEvent.click(await screen.findByRole("button", { name: /个执行者/ }));
  await waitFor(() => expect(popup()).toBeTruthy());
};
/** 从清单点进一件，在右侧面板里看。 */
const openWorker = async (n: number) => {
  await openList();
  fireEvent.click(row(n));
  await waitFor(() => expect(panel()).toBeTruthy());
  expect(popup()).toBeNull();
};

describe("主会话里的执行者", () => {
  it("待处理时只给提示，不自动弹开，也不抢焦点", async () => {
    mount();
    await screen.findByText("会话内容 11");
    composer().focus();
    approvals.add(103);
    await changed();
    await act(async () => { eventListeners.get("pending-approval")?.({ payload: { sessionId: 103 } }); });
    expect((await screen.findByText("2 个待处理")).textContent).toBe("2 个待处理");
    expect(panel()).toBeNull();
    expect(popup()).toBeNull();
    expect(document.activeElement).toBe(composer());
  });

  it("切换两件任务时主会话留在原处，草稿和滚动都不丢", async () => {
    mount();
    await screen.findByText("会话内容 11");
    fireEvent.change(composer(), { target: { value: "主会话草稿" } });
    const main = document.querySelector<HTMLElement>(".chat-scroll:not(.task-transcript)")!;
    Object.defineProperties(main, { scrollHeight: { value: 1000 }, clientHeight: { value: 200 } });
    main.scrollTop = 37;
    fireEvent.wheel(main, { deltaY: -100 });
    fireEvent.scroll(main);
    await openWorker(1);
    await screen.findByText("会话内容 101");
    fireEvent.click(button("返回执行者列表"));
    expect(document.activeElement).toBe(row(1));
    expect(rows()).toEqual(["t2", "t1", "t3"]);
    fireEvent.click(row(2));
    // 列表卸载后，焦点跟到新内容。
    expect(document.activeElement).toBe(button("返回执行者列表"));
    await screen.findByText("会话内容 102");
    expect(screen.queryByText("会话内容 101")).toBeNull();
    expect(screen.getByText("会话内容 11")).toBeTruthy();
    expect(document.querySelector(".chat-scroll:not(.task-transcript)")).toBe(main);
    expect(main.scrollTop).toBe(37);
    expect(composer().value).toBe("主会话草稿");
    fireEvent.click(button("返回执行者列表"));
    expect(document.activeElement).toBe(row(2));
  });

  it("回答一件、停止另一件，各自只作用于所选的任务", async () => {
    mount();
    await openWorker(2);
    fireEvent.change(await screen.findByRole("textbox", { name: "答复" }), { target: { value: "返回空文件" } });
    fireEvent.click(button("发送答复"));
    await waitFor(() => expect(acted).toHaveLength(1));
    expect(acted[0]).toMatchObject({ sessionId: 11, action: { dispatchId: "d2", kind: "answer", body: "返回空文件" } });
    fireEvent.click(button("返回执行者列表"));
    fireEvent.click(row(3));
    expect(screen.getByRole<HTMLTextAreaElement>("textbox", { name: "补充要求" }).value).toBe("");
    fireEvent.click(button("停止"));
    fireEvent.click(button("停止「任务3」"));
    await waitFor(() => expect(acted).toHaveLength(2));
    expect(acted[1].action).toMatchObject({ dispatchId: "d3", kind: "stop" });
    expect(tasks.map((task) => task.state)).toEqual(["running", "running", "stopping"]);
    expect(screen.getByText("会话内容 11")).toBeTruthy();
  });

  it("在列表里直接回答和批准，处理完收起，焦点留在这一行", async () => {
    approvals.add(103);
    mount();
    await openList();
    // 两件待处理的各自展开，运行中的只占一行。
    const say = await screen.findByRole<HTMLTextAreaElement>("textbox", { name: "答复" });
    const request = await card(3);
    expect(screen.queryByRole("textbox", { name: "补充要求" })).toBeNull();
    for (const key of ["1", "2", "3"]) fireEvent.keyDown(document.body, { key });
    expect(invoke.mock.calls.some(([cmd]) => cmd === "respond_runtime_request")).toBe(false);
    say.focus();
    fireEvent.change(say, { target: { value: "返回空文件" } });
    fireEvent.keyDown(say, { key: "Enter", shiftKey: true });
    fireEvent.keyDown(say, { key: "Enter", isComposing: true });
    expect(acted).toHaveLength(0);
    fireEvent.keyDown(say, { key: "Enter" });
    await waitFor(() => expect(acted).toHaveLength(1));
    expect(acted[0]).toMatchObject({ sessionId: 11, action: { dispatchId: "d2", kind: "answer", body: "返回空文件" } });
    await waitFor(() => expect(say.isConnected).toBe(false));
    expect(document.activeElement).toBe(row(3));
    fireEvent.click(within(request).getByRole("button", { name: /允许一次/ }));
    await waitFor(() => expect(approvals.has(103)).toBe(false));
    expect(invoke.mock.calls.find(([cmd]) => cmd === "respond_runtime_request")![1]).toMatchObject({ sessionId: 103, requestId: "acp-103-1" });
  });

  it("列表里没写完的答复，点进去还在。等批准时不给补充框", async () => {
    approvals.add(103);
    mount();
    await openList();
    fireEvent.change(await screen.findByRole("textbox", { name: "答复" }), { target: { value: "写到一半" } });
    fireEvent.click(row(2));
    expect(screen.getByRole<HTMLTextAreaElement>("textbox", { name: "答复" }).value).toBe("写到一半");
    fireEvent.click(button("返回执行者列表"));
    fireEvent.click(row(3));
    await card(3);
    expect(panel()!.querySelector(".task-field")).toBeNull();
  });

  it("清单里每行都能直接停，做完的没有停止按钮", async () => {
    tasks = [sampleTask(1), sampleTask(2, { state: "submitted" })];
    mount();
    await openList();
    expect(screen.queryByRole("button", { name: "停止「任务2」" })).toBeNull();
    const stopBtn = button("停止「任务1」");
    fireEvent.click(stopBtn);
    expect(stopBtn.getAttribute("aria-pressed")).toBe("true");
    expect(acted).toHaveLength(0);
    fireEvent.click(stopBtn);
    await waitFor(() => expect(acted).toHaveLength(1));
    expect(acted[0]).toMatchObject({ sessionId: 11, action: { dispatchId: "d1", kind: "stop" } });
    expect(popup()).toBeTruthy();
    expect(panel()).toBeNull();
  });

  it("交付即完成，仍可接着提要求。出错的重派写进主会话输入框", async () => {
    tasks = [sampleTask(1, { state: "submitted" }), sampleTask(2, { state: "failed", canReassign: true })];
    mount();
    await openList();
    fireEvent.click(button("重新安排"));
    expect(composer().value).toContain("请重新安排执行者 #2（任务2）。");
    if (!popup()) await openList();
    fireEvent.click(row(1));
    expect(screen.queryByRole("button", { name: /验收|退回/ })).toBeNull();
    fireEvent.change(await screen.findByRole("textbox", { name: "补充要求" }), { target: { value: "少了空表" } });
    fireEvent.click(button("发送补充"));
    await waitFor(() => expect(acted).toHaveLength(1));
    expect(acted[0].action).toMatchObject({ dispatchId: "d1", kind: "answer", body: "少了空表" });
  });

  it("审批卡给读屏写明属于哪个执行者，只认按钮，不接主会话的快捷键", async () => {
    approvals.add(103);
    mount();
    await openList();
    await waitFor(() => expect(rows()).toEqual(["t2", "t3", "t1"]));
    fireEvent.click(row(3));
    const shown = await card(3);
    expect(panel()!.contains(shown)).toBe(true);
    expect(shown.querySelector("kbd")).toBeNull();
    const resolved = () => invoke.mock.calls.filter(([cmd]) => cmd === "respond_runtime_request");
    for (const key of ["1", "2", "3"]) fireEvent.keyDown(document.body, { key });
    expect(resolved()).toHaveLength(0);
    // 看记录时卡片仍在。
    menu("记录");
    expect(await card(3)).toBe(shown);
    fireEvent.click(within(shown).getByRole("button", { name: /允许一次/ }));
    await waitFor(() => expect(resolved()).toHaveLength(1));
    expect(resolved()[0][1]).toMatchObject({ sessionId: 103, requestId: "acp-103-1" });
  });

  it("Esc 只收起面板，不会拒绝执行者的请求，再打开仍可处理", async () => {
    approvals.add(103);
    mount();
    await openWorker(3);
    await card(3);
    (document.activeElement as HTMLElement | null)?.blur();
    fireEvent.keyDown(document.body, { key: "Escape" });
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(panel()).toBeNull();
    expect(invoke.mock.calls.some(([cmd]) => cmd === "respond_runtime_request")).toBe(false);
    await openList();
    expect(await card(3)).toBeTruthy();
  });

  it("主会话和执行者同时等审批，两张卡各归各的", async () => {
    approvals = new Set([11, 103]);
    mount();
    await openWorker(3);
    await card(3);
    const cards = [...document.querySelectorAll<HTMLElement>(".chat-approval")];
    expect(cards).toHaveLength(2);
    const own = cards.find((item) => !panel()!.contains(item))!;
    expect(own.getAttribute("aria-label")).not.toContain("执行者");
    fireEvent.click(within(own).getByRole("button", { name: /允许一次/ }));
    await waitFor(() => expect(approvals.has(11)).toBe(false));
    expect(approvals.has(103)).toBe(true);
    expect(await card(3)).toBeTruthy();
  });

  it("记住正在看的任务，重开窗口仍在原处。没派出过执行者时页签说明情况", async () => {
    const first = mount();
    await openWorker(1);
    await screen.findByText("会话内容 101");
    first.unmount();
    const second = mount();
    await screen.findByText("会话内容 101");
    second.unmount();
    tasks = [];
    mount();
    expect(await screen.findByText("这个会话还没有派出执行者")).toBeTruthy();
    expect(document.querySelector(".delegation-dock")).toBeNull();
  });
});

describe("操作途中换会话", () => {
  it("迟到的结果不会清掉当前会话的任务条", async () => {
    mount();
    await openWorker(1);
    await screen.findByText("会话内容 101");
    let done!: () => void;
    const inner = invoke.getMockImplementation()!;
    invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === "delegation_act") await new Promise<void>((resolve) => { done = resolve; });
      return inner(command, args);
    });
    menu("暂停");
    menu("打开完整会话");
    await screen.findByRole("button", { name: "返回主会话" });
    await act(async () => done());
    await act(async () => {});
    expect(button("返回主会话")).toBeTruthy();
  });
});
