import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DelegationDock } from "./DelegationDock";
import { sampleTask, sampleTasks } from "./taskSamples";

afterEach(cleanup);

const link = (onToggle: (() => void) | null = vi.fn(), shown = false) => ({ shown, onToggle });

describe("输入框上方的子任务概况", () => {
  it("没有子任务时不占位置", () => {
    const { container } = render(<DelegationDock tasks={null} link={link()} coordinator={false} />);
    expect(container.textContent).toBe("");
  });

  it("只写几个在跑、几个待处理，点开交给右侧面板", () => {
    const onToggle = vi.fn();
    const tasks = sampleTasks([sampleTask(1), sampleTask(2, { state: "waiting" }), sampleTask(3), sampleTask(4, { state: "accepted" })], [103]);
    render(<DelegationDock tasks={tasks} link={link(onToggle)} coordinator={false} />);
    const bar = screen.getByRole("button", { name: /子任务/ });
    expect(bar.textContent).toBe("子任务1 个运行中 · 2 个待处理");
    expect(screen.getAllByRole("button")).toHaveLength(1);
    fireEvent.click(bar);
    expect(onToggle).toHaveBeenCalledTimes(1);
  });

  it("面板用不了时概况照常显示，按钮不可点", () => {
    render(<DelegationDock tasks={sampleTasks([sampleTask(1)])} link={link(null)} coordinator={false} />);
    expect(screen.getByRole<HTMLButtonElement>("button", { name: /1 个运行中/ }).disabled).toBe(true);
  });

  it("子会话显示自己那件任务，并能直接回主会话", () => {
    const onSelectSession = vi.fn();
    render(<DelegationDock tasks={sampleTasks([sampleTask(1)], [], { sessionId: 101, worker: true, onSelectSession })} link={link()} coordinator={false} />);
    expect(document.querySelector("[data-delegation-view='child']")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "返回主会话" }));
    expect(onSelectSession).toHaveBeenCalledWith(11);
  });
});
