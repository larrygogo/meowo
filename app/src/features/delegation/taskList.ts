import type { Delegation } from "../../generated/contracts/Delegation";
import type { DelegationEvent } from "../../generated/contracts/DelegationEvent";

/** 任务名取目标的第一行，与宿主报给主会话的名字一致。 */
export function taskName(goal: string): string {
  const line = goal.split(/\r?\n/).map((part) => part.trim()).find(Boolean) ?? "";
  const chars = Array.from(line);
  return chars.length <= 60 ? line : chars.slice(0, 59).join("") + "…";
}

/** 交付即完成。失败的还要人看，不算结束。 */
export const taskEnded = ({ state }: Delegation) => state === "submitted" || state === "accepted" || state === "stopped";

/** 等用户处理：任务在提问、出错、账号不符，或它的会话停在审批和提问上。 */
export function taskNeedsYou(task: Delegation, awaiting: ReadonlySet<number>): boolean {
  if (taskEnded(task)) return false;
  return task.state === "waiting" || task.state === "failed" || !!task.deliveryBlocked || (task.childId !== null && awaiting.has(task.childId));
}

const WORKING: ReadonlySet<Delegation["state"]> = new Set(["reserved", "running", "pausing", "stopping"]);

export type TaskGroups = { pending: Delegation[]; rest: Delegation[]; ended: Delegation[]; running: number };

/** 待处理的排前面，组内一律按编号。收到进展不改变次序。 */
export function groupTasks(tasks: readonly Delegation[], awaiting: ReadonlySet<number>): TaskGroups {
  const sorted = [...tasks].sort((a, b) => a.number - b.number);
  const open = sorted.filter((task) => !taskEnded(task));
  const pending = open.filter((task) => taskNeedsYou(task, awaiting));
  const rest = open.filter((task) => !pending.includes(task));
  return {
    pending, rest,
    ended: sorted.filter(taskEnded).reverse(),
    running: rest.filter((task) => WORKING.has(task.state)).length,
  };
}

/** 列表里那一行「最近进展」。委派原文就是任务名，不重复。 */
export function latestNews(task: Delegation): DelegationEvent | null {
  return [...task.events].reverse().find((event) => event.kind !== "request" && !!event.body) ?? null;
}

/** 还在进行、可以叫停的。 */
export function canStop({ state, canReassign: replaceable }: Delegation) {
  return state === "reserved" || state === "running" || state === "idle" || state === "waiting" || state === "paused" || state === "pausing" || (state === "failed" && !replaceable);
}

/** 会话还在，发消息就能接着做。做完的和出错的也算。 */
export const canTalk = ({ state, canReassign: replaceable, model }: Delegation) => !!model &&
  (state === "running" || state === "idle" || state === "waiting" || state === "submitted" || (state === "failed" && !replaceable));

/** 可以换一个执行者重来。旧任务没有记录模型，无从重派。 */
export const canReassign = (task: Delegation) => task.canReassign && !!task.model;
