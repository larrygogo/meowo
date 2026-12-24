import { describe, expect, it } from "vitest";
import { sampleTask } from "./taskSamples";
import { groupTasks, latestNews, taskName } from "./taskList";
import type { DelegationEvent } from "../../generated/contracts/DelegationEvent";

const numbers = (list: { number: number }[]) => list.map((task) => task.number);
const event = (kind: DelegationEvent["kind"], body: string): DelegationEvent => ({
  id: kind + body, dispatchId: "d", version: 1, kind, body, evidence: null, createdAt: 0, delivery: "acked", claimId: null, targetId: 11, senderId: 101,
});

describe("子任务的分组和次序", () => {
  it("提问、失败、停在审批上的排前面，其余按编号，交付的算结束", () => {
    const groups = groupTasks([
      sampleTask(6, { state: "stopped" }), sampleTask(5), sampleTask(4, { state: "failed" }), sampleTask(3),
      sampleTask(2, { state: "waiting" }), sampleTask(1, { state: "accepted" }), sampleTask(7, { state: "submitted" }),
    ], new Set([105]));
    expect(numbers(groups.pending)).toEqual([2, 4, 5]);
    expect(numbers(groups.rest)).toEqual([3]);
    expect(numbers(groups.ended)).toEqual([7, 6, 1]);
    expect(groups.running).toBe(1);
  });

  it("执行者的账号对不上时要用户处理，做完的不再提醒", () => {
    const blocked = { deliveryBlocked: "delegation/profile" };
    const groups = groupTasks([sampleTask(1, blocked), sampleTask(2, { ...blocked, state: "submitted" })], new Set());
    expect(numbers(groups.pending)).toEqual([1]);
  });

  it("来了新进展也不改变次序", () => {
    const tasks = [sampleTask(1), sampleTask(2), sampleTask(3)];
    const before = numbers(groupTasks(tasks, new Set()).rest);
    const after = groupTasks([{ ...tasks[2], events: [event("progress", "刚有进展")] }, tasks[1], tasks[0]], new Set());
    expect(numbers(after.rest)).toEqual(before);
  });

  it("已结束的任务即使会话还停在审批上，也不催用户", () => {
    expect(groupTasks([sampleTask(1, { state: "stopped" })], new Set([101])).pending).toEqual([]);
  });

  it("任务名取第一行，过长时截断。最近进展不重复委派原文", () => {
    expect(taskName("\n  修复校验 \n细节")).toBe("修复校验");
    expect(Array.from(taskName("甲".repeat(80)))).toHaveLength(60);
    expect(latestNews(sampleTask(1, { events: [event("request", "原文")] }))).toBeNull();
    expect(latestNews(sampleTask(1, { events: [event("progress", "一"), event("progress", "二")] }))?.body).toBe("二");
  });
});
