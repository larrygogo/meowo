import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { DelegationEvent } from "../../generated/contracts/DelegationEvent";
import { DelegationEditors } from "./DelegationEditors";
import { TaskDetail } from "./TaskDetail";
import { TaskAge, TaskMark } from "./TaskParts";
import { sampleTask, sampleTasks } from "./taskSamples";

const invoke = vi.hoisted(() => vi.fn(async () => null));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));

const event = (kind: DelegationEvent["kind"], body: string, createdAt: number): DelegationEvent => ({
  id: `${kind}-${createdAt}`,
  dispatchId: "d1",
  version: 1,
  kind,
  body,
  evidence: null,
  createdAt,
  delivery: "acked",
  claimId: null,
  targetId: 11,
  senderId: 101,
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("idle delegation status rendering", () => {
  it("freezes elapsed duration and marks idle state with warning tone", () => {
    vi.useFakeTimers();
    vi.setSystemTime(1000 + 68 * 60_000);
    const task = sampleTask(1, {
      state: "idle",
      events: [
        event("request", "任务1", 1000),
        event("idle", "delegation/no_submission", 1000 + 38 * 60_000),
      ],
    });
    render(
      <>
        <TaskMark task={task} awaiting={new Set()} />
        <TaskAge task={task} />
      </>,
    );
    expect(document.querySelector(".task-age")?.textContent).toBe("38 分 0 秒");
    expect(document.querySelector(".task-mark")?.getAttribute("data-tone")).toBe("pending");
  });

  it("shows translated idle reason in TaskDetail footer", () => {
    const task = sampleTask(1, {
      state: "idle",
      events: [
        event("request", "任务1", 1000),
        event("idle", "delegation/no_submission", 1000 + 38 * 60_000),
      ],
    });
    render(
      <DelegationEditors>
        <TaskDetail
          task={task}
          tasks={sampleTasks([task])}
          onBack={() => {}}
          onReassign={null}
        />
      </DelegationEditors>,
    );
    const say = screen.getByText("本轮结束，执行者没有交付成果");
    expect(say.className).toContain("is-idle");
  });
});
