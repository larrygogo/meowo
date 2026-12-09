import { useEffect, useSyncExternalStore } from "react";
import { probeSubagentStates } from "../../api";
import type { SubagentProbeDto } from "../../generated/contracts/SubagentProbeDto";
import type { SubagentStepDto } from "../../generated/contracts/SubagentStepDto";

/// 在跑的子任务此刻在做的一步，按会话、子任务块的调用 id 存。
///
/// 一个会话同一时刻只有一路在探测：停靠栏（DockWork）本来就算着哪些子任务在跑，由它统一问侧车
/// （probe_subagent_states），结果放进这里；子任务面板开着时它本来就在探测（要用量），这一路让给它，
/// 面板的结果也写进这里。对话里的子任务块只读，不各自起定时器。
/// 拿不到的 agent、已结束的子任务不在表里，块就不显示这一段。

const steps = new Map<number, ReadonlyMap<string, SubagentStepDto>>();
const listeners = new Set<() => void>();
const EMPTY: ReadonlyMap<string, SubagentStepDto> = new Map();

function publish(sessionId: number, next: ReadonlyMap<string, SubagentStepDto>) {
  const prev = steps.get(sessionId) ?? EMPTY;
  if (prev.size === 0 && next.size === 0) return;
  steps.set(sessionId, next);
  listeners.forEach((listener) => listener());
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

/// 子任务块读自己那一步。返回同一个对象引用直到它真的变了，避免每次通知都重渲染。
export function useSubagentStep(sessionId: number, id: string): SubagentStepDto | null {
  return useSyncExternalStore(subscribe, () => steps.get(sessionId)?.get(id) ?? null);
}

/// 把一次探测的结果记下来（停靠栏这一路和子任务面板那一路共用）。
export function recordSubagentSteps(sessionId: number, probes: Record<string, SubagentProbeDto>) {
  const next = new Map<string, SubagentStepDto>();
  const prev = steps.get(sessionId);
  for (const [id, probe] of Object.entries(probes)) {
    const step = probe.activity;
    if (!step) continue;
    // 和上一次一样就沿用旧对象：读的组件按引用比较，不白重渲染。
    const old = prev?.get(id);
    next.set(id, old && old.name === step.name && old.kind === step.kind && old.summary === step.summary ? old : step);
  }
  publish(sessionId, next);
}

/// 探测间隔：子任务一步通常几秒，3 秒够跟上又不至于频繁读盘。
const PROBE_MS = 3_000;

/// 停靠栏调用：有子任务在跑、窗口可见时，每 3 秒问一次侧车它们此刻在做什么。没有在跑的就停，并清空这一会话的记录。
/// `paused`：子任务面板开着，由面板那一路探测并记录，这里不再重复问（记录保留）。
export function useSubagentStepProbe(sessionId: number, runningIds: readonly string[], paused: boolean) {
  const key = runningIds.join("|");
  useEffect(() => {
    const ids = key ? key.split("|") : [];
    if (ids.length === 0) {
      publish(sessionId, EMPTY);
      return;
    }
    if (paused) return;
    let alive = true;
    const tick = () => {
      if (document.visibilityState === "hidden") return;
      probeSubagentStates(sessionId, ids)
        .then((probes) => { if (alive) recordSubagentSteps(sessionId, probes); })
        .catch(() => { /* 查不到就不显示 */ });
    };
    tick();
    const timer = window.setInterval(tick, PROBE_MS);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [sessionId, key, paused]);
}
