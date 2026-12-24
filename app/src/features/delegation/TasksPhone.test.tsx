import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Delegation } from "../../generated/contracts/Delegation";
import { DelegationEditors } from "./DelegationEditors";
import { TasksPhone } from "./TasksPhone";
import { sampleTask, sampleTasks } from "./taskSamples";
import { useSessionTasks } from "./useSessionTasks";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));
vi.mock("../../remoteMode", async (orig) => ({ ...(await orig<typeof import("../../remoteMode")>()), remoteUi: () => true }));

const pill = () => screen.getByRole("button", { name: /^子任务/ });
const page = () => screen.queryByRole("dialog", { name: "子任务" });

let server: Delegation[];
beforeEach(() => {
  server = [];
  invoke.mockReset();
  invoke.mockImplementation(async (command: string) => {
    if (command === "delegation_tasks" || command === "delegation_history") return server;
    if (command === "awaiting_interaction_sessions") return [];
    return null;
  });
});
afterEach(() => { cleanup(); vi.useRealTimers(); });

it("一行写明几个在跑、几个待处理，点开整页，逐层退回", async () => {
  const tasks = sampleTasks([sampleTask(1), sampleTask(2, { state: "waiting" })]);
  render(<DelegationEditors><TasksPhone tasks={tasks} onInsertPrompt={() => {}} /></DelegationEditors>);
  expect(pill().textContent).toBe("子任务1 个运行中1 个待处理");
  expect(page()).toBeNull();
  fireEvent.click(pill());
  expect(page()).toBeTruthy();
  expect(screen.getByRole("textbox", { name: "答复" })).toBeTruthy();
  fireEvent.click(document.querySelector<HTMLElement>('[data-task="t1"]')!);
  expect(screen.getByRole("heading", { name: "任务1" })).toBeTruthy();
  await act(async () => {});
  fireEvent.keyDown(window, { key: "Escape" });
  expect(document.querySelector('[data-task="t1"]')).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "返回主会话" }));
  expect(page()).toBeNull();
});

it("重新安排会关掉整页，把话写进主会话输入框", () => {
  const onInsertPrompt = vi.fn();
  render(<DelegationEditors><TasksPhone tasks={sampleTasks([sampleTask(3, { state: "failed", canReassign: true })])} onInsertPrompt={onInsertPrompt} /></DelegationEditors>);
  fireEvent.click(pill());
  fireEvent.click(screen.getByRole("button", { name: "重新安排" }));
  expect(onInsertPrompt).toHaveBeenCalledWith("请重新安排子任务 #3（任务3）。");
  expect(page()).toBeNull();
});

function Live() {
  return <TasksPhone tasks={useSessionTasks({ sessionId: 11, enabled: true, agents: null, onSelectSession: () => {} })} onInsertPrompt={() => {}} />;
}

it("手机收不到通知，靠定时读看到新派的子任务。上一次没回来就不再发", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  render(<DelegationEditors><Live /></DelegationEditors>);
  await act(async () => {});
  expect(screen.queryByRole("button", { name: /^子任务/ })).toBeNull();
  server = [sampleTask(1)];
  await act(async () => { await vi.advanceTimersByTimeAsync(4100); });
  await waitFor(() => expect(pill().textContent).toContain("1 个运行中"));
  invoke.mockImplementation(() => new Promise(() => {}));
  await act(async () => { await vi.advanceTimersByTimeAsync(4100); });
  const sent = invoke.mock.calls.length;
  await act(async () => { await vi.advanceTimersByTimeAsync(12_000); });
  expect(invoke.mock.calls.length).toBe(sent);
});
