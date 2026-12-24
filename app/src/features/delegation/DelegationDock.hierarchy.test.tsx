import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { DelegationDock } from "./DelegationDock";
import { sampleTask, sampleTasks } from "./taskSamples";

afterEach(cleanup);

const link = { shown: false, onToggle: vi.fn(), onOpen: vi.fn() };

it("主会话不占这一行，派出的执行者在停靠区的入口里看", () => {
  const { container } = render(<DelegationDock tasks={sampleTasks([sampleTask(1), sampleTask(2, { state: "waiting" })])} link={link} coordinator={false} />);
  expect(container.textContent).toBe("");
});

it("执行者的会话写明自己那件任务，并能直接回主会话", () => {
  const onSelectSession = vi.fn();
  render(<DelegationDock tasks={sampleTasks([sampleTask(1)], [], { sessionId: 101, worker: true, onSelectSession })} link={link} coordinator={false} />);
  expect(screen.getByRole("status").textContent).toBe("运行中");
  fireEvent.click(screen.getByRole("button", { name: "返回主会话" }));
  expect(onSelectSession).toHaveBeenCalledWith(11);
});
