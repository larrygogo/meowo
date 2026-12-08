import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { getSubagentTranscript, type ChatItem } from "../../api";
import { zh } from "../../i18n/zh";
import { resetFoldMemory } from "./foldMemory";
import { outcomeBadge, SubagentBlock } from "./SubagentBlock";
import { collectBackgroundTasks, filterTasks, TasksPanel } from "./TasksPanel";
import type { ToolCall } from "./toolSteps";

vi.mock("../../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../api")>()),
  getSubagentTranscript: vi.fn(() => Promise.resolve([])),
}));

// 子代理「is waiting on its own background work」（做空第二轮定）：结论已交，按完成算，次行小字
// 「后台仍在运行」；不算进行中——本机实拍 9 次里 4 次之后再无 finished，挂进行中会永远占着面板。
// 之后 finished 到了去掉次行。

afterEach(() => { cleanup(); resetFoldMemory(); });

const use: ChatItem = {
  type: "tool_use", id: "toolu_a", timestamp: "2026-11-11T05:00:00Z", name: "Agent", kind: "agent", summary: "查误报",
  subagent: { description: "查误报", agent_type: "general-purpose", count: 1 },
};
const launched: ChatItem = { type: "tool_result", id: "r1", timestamp: "2026-11-11T05:00:01Z", tool_use_id: "toolu_a", text: "Async agent launched", is_error: false, subagent: { running: 1, completed: 0, failed: 0, task_id: "a87" } };
const waiting: ChatItem = { type: "tool_result", id: "r2", timestamp: "2026-11-11T05:26:55Z", tool_use_id: "toolu_a", text: "waiting", is_error: false, subagent: { running: 0, completed: 1, failed: 0, background_running: true, task_id: "a87" } };
const done: ChatItem = { type: "tool_result", id: "r3", timestamp: "2026-11-11T05:34:25Z", tool_use_id: "toolu_a", text: "done", is_error: false, subagent: { running: 0, completed: 1, failed: 0, task_id: "a87" } };

describe("子代理交了结论但后台仍在运行", () => {
  it("徽标：完成，次行「后台仍在运行」；finished 后次行消失", () => {
    expect(outcomeBadge({ running: 0, completed: 1, failed: 0, background_running: true }, zh)).toEqual({ tone: "completed", text: "已完成", note: "后台仍在运行" });
    expect(outcomeBadge({ running: 0, completed: 1, failed: 0 }, zh)).toEqual({ tone: "completed", text: "已完成" });
  });

  it("进度面板：按完成算，不占「进行中」，次行提示；再无 finished 时保持，finished 后提示消失", () => {
    const tasks = collectBackgroundTasks([use, launched, waiting]).subagents;
    expect(tasks.map((task) => [task.state, task.backgroundRunning])).toEqual([["done", true]]);
    expect(filterTasks(tasks, "running")).toHaveLength(0);
    expect(filterTasks(tasks, "done")).toHaveLength(1);
    render(<TasksPanel tasks={tasks} filter="recent" />);
    expect(screen.getByText("后台仍在运行")).toBeTruthy();
    expect(collectBackgroundTasks([use, launched, waiting, done]).subagents.map((task) => [task.state, task.backgroundRunning])).toEqual([["done", false]]);
  });

  it("卡片展开过（改用侧车状态）也保留次行；子代理续上在跑时不挂", async () => {
    const call: ToolCall = {
      id: "toolu_a", timestamp: "2026-11-11T05:00:00Z", name: "Agent", kind: "agent", summary: "查误报",
      subagent: { description: "查误报", agent_type: "general-purpose", count: 1 },
    };
    const expand = (view: ReturnType<typeof render>) => {
      const details = view.container.querySelector("details.chat-subagent") as HTMLDetailsElement;
      details.open = true;
      fireEvent(details, new Event("toggle"));
    };
    const outcome = { running: 0, completed: 1, failed: 0, background_running: true };
    const sidecar = (status: string) => [{ label: null, status, items: [
      { type: "assistant_text" as const, id: "sa-1", timestamp: "2026-11-11T05:26:50Z", text: "等截图跑完" },
    ] }];
    vi.mocked(getSubagentTranscript).mockResolvedValueOnce(sidecar("completed"));
    const view = render(<SubagentBlock sessionId={7} item={call} outcome={outcome} settled finishedAt="2026-11-11T05:26:55Z" />);
    expand(view);
    await screen.findByText("等截图跑完");
    expect(view.container.querySelector(".chat-subagent-status")?.className).toContain("is-completed");
    expect(view.container.querySelector(".chat-subagent-note")?.textContent).toBe("后台仍在运行");
    view.unmount();
    resetFoldMemory();

    vi.mocked(getSubagentTranscript).mockResolvedValueOnce(sidecar("running"));
    const resumed = render(<SubagentBlock sessionId={7} item={call} outcome={outcome} settled finishedAt="2026-11-11T05:26:55Z" />);
    expand(resumed);
    await screen.findByText("等截图跑完");
    expect(resumed.container.querySelector(".chat-subagent-status")?.className).toContain("is-running");
    expect(resumed.container.querySelector(".chat-subagent-note")).toBeNull();
  });
});
