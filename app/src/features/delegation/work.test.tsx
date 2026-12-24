import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Delegation } from "../../generated/contracts/Delegation";
import { zh } from "../../i18n/zh";
import { DockWork, type DockFacts } from "../../views/chat/DockWork";
import type { BackgroundTask } from "../../views/chat/TasksPanel";
import { DelegationEditors } from "./DelegationEditors";
import { sampleTask, sampleTasks } from "./taskSamples";
import { useSessionTasks } from "./useSessionTasks";
import { workSummary } from "./WorkGroups";

const invoke = vi.hoisted(() => vi.fn());
const remote = vi.hoisted(() => ({ on: false }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));
vi.mock("../../remoteMode", async (orig) => ({ ...(await orig<typeof import("../../remoteMode")>()), remoteUi: () => remote.on }));

const row = (id: string, state: BackgroundTask["state"] = "run"): BackgroundTask => ({ id, name: id, meta: null, state, durationMs: null, sortKey: id });
const facts = (subagents: BackgroundTask[], bash: BackgroundTask[] = []): DockFacts => ({ todos: [], plan: null, planReviewed: true, backgroundTasks: { subagents, bash } });
const history = { agentModes: [], pendingReview: null, todos: [] };

function Dock(props: Partial<Parameters<typeof DockWork>[0]>) {
  return <DelegationEditors><DockWork sessionId={11} loading={false} facts={facts([])} history={history} {...props} /></DelegationEditors>;
}

let server: Delegation[];
beforeEach(() => {
  server = [];
  remote.on = false;
  invoke.mockReset();
  invoke.mockImplementation(async (command: string) => {
    if (command === "delegation_tasks" || command === "delegation_history") return server;
    if (command === "awaiting_interaction_sessions") return [];
    if (command === "probe_subagent_states") return {};
    return null;
  });
});
afterEach(async () => { cleanup(); vi.useRealTimers(); await new Promise((done) => setTimeout(done, 0)); });

it("入口只数还没做完的，都做完了才数总数，待处理单独写", () => {
  const work = (workers: Delegation[], subagents: BackgroundTask[], commands: BackgroundTask[]) =>
    workSummary({ sessionId: 11, workers: workers.length ? sampleTasks(workers) : null, subagents, commands, stop: undefined }, zh);
  expect(work([], [], [])).toBeNull();
  expect(work([sampleTask(1), sampleTask(2, { state: "waiting" }), sampleTask(3, { state: "submitted" })], [row("a"), row("b", "done")], [row("c", "done")]))
    .toEqual({ active: true, text: "2 个执行者 · 1 个子任务", pending: 1 });
  expect(work([sampleTask(1, { state: "submitted" })], [row("b", "done")], [row("c", "done")]))
    .toEqual({ active: false, text: "1 个执行者 · 1 个子任务 · 1 条后台命令", pending: 0 });
});

it("电脑上只有一个入口，三类各成一组，点执行者去右侧面板看详情", () => {
  const onOpenWorker = vi.fn();
  render(<Dock facts={facts([row("查资料")], [row("开发服务")])} workers={sampleTasks([sampleTask(1)])} onOpenWorker={onOpenWorker} />);
  const entry = screen.getByRole("button", { name: "1 个执行者 · 1 个子任务 · 1 条后台命令" });
  expect(screen.getAllByRole("button")).toHaveLength(1);
  fireEvent.click(entry);
  expect(screen.getAllByRole("heading").map((h) => h.textContent)).toEqual(["执行者", "子任务", "后台命令"]);
  fireEvent.click(screen.getByRole("button", { name: /运行中任务1/ }));
  expect(onOpenWorker).toHaveBeenCalledWith("t1");
  expect(screen.queryByRole("heading")).toBeNull();
});

it("能单独停下哪些由这家 Agent 决定", async () => {
  const both = facts([row("查资料")], [row("开发服务")]);
  const { rerender } = render(<Dock facts={both} />);
  fireEvent.click(screen.getByRole("button", { name: /个子任务/ }));
  expect(screen.queryByRole("button", { name: /^停止/ })).toBeNull();
  rerender(<Dock facts={both} history={{ ...history, chatTaskStop: "subagents" }} />);
  expect(screen.getAllByRole("button", { name: /^停止/ })).toHaveLength(1);
  rerender(<Dock facts={both} history={{ ...history, chatTaskStop: "all" }} />);
  fireEvent.click(screen.getByRole("button", { name: "停止「开发服务」" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("stop_chat_task", { sessionId: 11, itemId: "开发服务" }));
});

it("执行者自己的会话里只列它的子任务", () => {
  const own = sampleTasks([sampleTask(1)], [], { sessionId: 101, worker: true });
  const { rerender } = render(<Dock workers={own} />);
  expect(screen.queryByRole("button")).toBeNull();
  rerender(<Dock workers={own} facts={facts([row("查资料")])} />);
  expect(screen.getByRole("button").textContent).toBe("1 个子任务");
});

it("停过的子任务被续上后，还能再停", async () => {
  const live = { ...history, chatTaskStop: "all" as const };
  const { rerender } = render(<Dock facts={facts([row("查资料")])} history={live} />);
  fireEvent.click(screen.getByRole("button", { name: /个子任务/ }));
  const stop = () => screen.getByRole("button", { name: "停止「查资料」" });
  fireEvent.click(stop());
  await act(async () => {});
  rerender(<Dock facts={facts([row("查资料", "stop")])} history={live} />);
  rerender(<Dock facts={facts([row("查资料")])} history={live} />);
  fireEvent.click(stop());
  await waitFor(() => expect(invoke.mock.calls.filter(([cmd]) => cmd === "stop_chat_task")).toHaveLength(2));
});

it("出错但会话还在的执行者，就地发消息接着做", () => {
  render(<Dock workers={sampleTasks([sampleTask(1, { state: "failed" })])} />);
  fireEvent.click(screen.getByRole("button", { name: /1 个执行者/ }));
  expect(screen.getByRole("textbox", { name: "补充要求" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "重新安排" })).toBeNull();
});

const page = () => screen.queryByRole("dialog", { name: "任务" });

it("手机点开整页，提问就地回答，执行者的详情逐层退回", async () => {
  remote.on = true;
  render(<Dock workers={sampleTasks([sampleTask(1), sampleTask(2, { state: "waiting" })])} facts={facts([row("查资料")])} />);
  fireEvent.click(screen.getByRole("button", { name: /2 个执行者/ }));
  expect(within(page()!).getByRole("textbox", { name: "答复" })).toBeTruthy();
  fireEvent.click(document.querySelector<HTMLElement>('[data-task="t1"]')!);
  expect(screen.getByRole("heading", { name: "任务1" })).toBeTruthy();
  await act(async () => {});
  fireEvent.keyDown(window, { key: "Escape" });
  expect(document.querySelector('[data-task="t1"]')).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "返回主会话" }));
  expect(page()).toBeNull();
});

it("重新安排会关掉整页，把话写进主会话输入框", () => {
  remote.on = true;
  const onInsertPrompt = vi.fn();
  render(<Dock workers={sampleTasks([sampleTask(3, { state: "failed", canReassign: true })])} onInsertPrompt={onInsertPrompt} />);
  fireEvent.click(screen.getByRole("button", { name: /1 个执行者/ }));
  fireEvent.click(screen.getByRole("button", { name: "重新安排" }));
  expect(onInsertPrompt).toHaveBeenCalledWith("请重新安排执行者 #3（任务3）。");
  expect(page()).toBeNull();
});

function Live() {
  return <Dock workers={useSessionTasks({ sessionId: 11, enabled: true, agents: null, onSelectSession: () => {} })} />;
}

it("手机收不到通知，靠定时读看到新派的执行者。上一次没回来就不再发", async () => {
  remote.on = true;
  vi.useFakeTimers({ shouldAdvanceTime: true });
  render(<Live />);
  await act(async () => {});
  expect(screen.queryByRole("button")).toBeNull();
  server = [sampleTask(1)];
  await act(async () => { await vi.advanceTimersByTimeAsync(4100); });
  await waitFor(() => expect(screen.getByRole("button").textContent).toBe("1 个执行者"));
  invoke.mockImplementation(() => new Promise(() => {}));
  await act(async () => { await vi.advanceTimersByTimeAsync(4100); });
  const sent = invoke.mock.calls.length;
  await act(async () => { await vi.advanceTimersByTimeAsync(12_000); });
  expect(invoke.mock.calls.length).toBe(sent);
});
