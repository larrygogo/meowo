import { describe, expect, it } from "vitest";
import { activityTone } from "./activity";

describe("activityTone", () => {
  it("未识别的屏幕不覆盖运行记录，确凿空闲仍优先", () => {
    expect(activityTone({ status: "running", screenState: "idle", screenAssumed: true })).toBe("running");
    expect(activityTone({ status: "running", screenState: "idle", screenAssumed: false })).toBe("waiting");
    expect(activityTone({ status: "waiting", screenState: "idle", screenAssumed: true })).toBe("waiting");
    expect(activityTone({ status: "ended", screenState: "idle", screenAssumed: true })).toBeNull();
    expect(activityTone({ status: "running", pendingReview: "approval", screenState: "idle", screenAssumed: true })).toBe("pending");
  });
  /// Lead 关卡等 leader 拍板时（后端关卡巡检写 pending_review=gate），看板/侧栏都算「待处理」，
  /// 即使 agent 本身已停下、屏幕 idle。
  it("Lead 关卡挂起算待处理", () => {
    expect(activityTone({ status: "waiting", pendingReview: "gate", screenState: "idle" })).toBe("pending");
    expect(activityTone({ status: "waiting", pendingReview: null, screenState: "idle" })).toBe("waiting");
  });
  /// 只剩后台命令（盯 CI 的 gh run watch）：不算闲着（12-05 反馈），也不算在干活（11-17 反馈）。
  it("只剩后台命令是「后台运行」，有子任务仍是运行中，审批和屏幕在干活优先", () => {
    expect(activityTone({ status: "waiting", busyShells: 1 })).toBe("background");
    expect(activityTone({ status: "running", screenState: "idle", busyShells: 1 })).toBe("background");
    expect(activityTone({ status: "waiting", busyShells: 1, busySubagents: 1 })).toBe("running");
    expect(activityTone({ status: "waiting", screenState: "working", busyShells: 1 })).toBe("running");
    expect(activityTone({ status: "waiting", pendingReview: "approval", busyShells: 1 })).toBe("pending");
    expect(activityTone({ status: "waiting", screenState: "blocked", busyShells: 1 })).toBe("pending");
    // 主回合在跑（DB running、没屏幕）时就是运行中，后台命令不把它降成静态。
    expect(activityTone({ status: "running", busyShells: 1 })).toBe("running");
    // ended 的残留 idle 屏照旧不抬进任何一档。
    expect(activityTone({ status: "ended", screenState: "idle", busyShells: 1 })).toBeNull();
    expect(activityTone({ status: "waiting", busyShells: 0 })).toBe("waiting");
  });
});
