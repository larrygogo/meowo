// 执行者测试的样例：编号 n 的任务由会话 100+n 执行，主会话是 11。
import type { Delegation } from "../../generated/contracts/Delegation";
import { groupTasks } from "./taskList";
import type { SessionTasks } from "./useSessionTasks";

export function sampleTask(n: number, overrides: Partial<Delegation> = {}): Delegation {
  return {
    runId: `r${n}`, taskId: `t${n}`, number: n, parentId: 11, childId: 100 + n, childNativeId: `n${n}`, dispatchId: `d${n}`,
    version: 1, generation: 1, goal: `任务${n}`, cwd: "C:/repo", profileId: null, state: "running", canReassign: false,
    provider: "claude", model: "claude-sonnet-5-6", workspaceWrite: false, events: [], ...overrides,
  };
}

export function sampleTasks(all: Delegation[], awaiting: number[] = [], overrides: Partial<SessionTasks> = {}): SessionTasks {
  const waiting = new Set(awaiting);
  return {
    sessionId: 11, worker: false, all, awaiting: waiting, groups: groupTasks(all, waiting), error: "", agents: null,
    refresh: async () => {}, onSelectSession: () => {}, ...overrides,
  };
}
