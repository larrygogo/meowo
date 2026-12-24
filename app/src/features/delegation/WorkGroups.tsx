import { useCallback } from "react";
import { probeSubagentStates, stopChatTask } from "../../api";
import type { ChatTaskStop } from "../../generated/contracts/ChatTaskStop";
import type { Dict } from "../../i18n/zh";
import { useT } from "../../i18n";
import { requestOpenSubagent } from "../../views/chat/openSubagent";
import { recordSubagentSteps } from "../../views/chat/subagentActivity";
import { TaskGroup, type BackgroundTask, type TaskProbe } from "../../views/chat/TasksPanel";
import { TaskList, type Reassign } from "./TaskRows";
import type { SessionTasks } from "./useSessionTasks";
import "./delegation.css";

/** 这个会话派出去的全部工作：Meowo 另开会话的执行者，Agent 自带的子任务，后台命令。 */
export type SessionWork = {
  sessionId: number;
  /** 执行者自己的会话不列，它在顶上有单独一行。 */
  workers: SessionTasks | null;
  subagents: BackgroundTask[];
  commands: BackgroundTask[];
  /** 这家 Agent 能单独停下哪些。 */
  stop: ChatTaskStop | undefined;
};

export type WorkSummary = { active: boolean; text: string; pending: number };

/** 还有没做完的就只数没做完的，否则数总数。什么都没派过时为 null。 */
export function workSummary({ workers, subagents, commands }: SessionWork, t: Dict): WorkSummary | null {
  const groups = workers?.groups;
  const total = [workers?.all.length ?? 0, subagents.length, commands.length];
  if (!total.some(Boolean)) return null;
  const running = (list: BackgroundTask[]) => list.filter((task) => task.state === "run").length;
  const open = [groups ? groups.pending.length + groups.rest.length : 0, running(subagents), running(commands)];
  const active = open.some(Boolean);
  const words = [t.delegation.workers, t.delegation.subtasks, t.delegation.commands];
  const text = (active ? open : total).flatMap((n, i) => (n > 0 ? [words[i](n)] : [])).join(" · ");
  return { active: (groups?.running ?? 0) + open[1] + open[2] > 0, text, pending: groups?.pending.length ?? 0 };
}

export function WorkGroups({ work, onOpenWorker, onReassign, onOpened }: {
  work: SessionWork;
  onOpenWorker: (taskId: string) => void;
  onReassign: Reassign;
  /** 打开了对话里的子任务卡，面板该让开。 */
  onOpened: () => void;
}) {
  const t = useT();
  const { sessionId, workers, subagents, commands, stop } = work;
  const probe = useCallback((ids: string[]) => probeSubagentStates(sessionId, ids), [sessionId]);
  const onProbes = useCallback((probes: Record<string, TaskProbe>) => recordSubagentSteps(sessionId, probes), [sessionId]);
  const onStop = useCallback((task: BackgroundTask) => stopChatTask(sessionId, task.id), [sessionId]);
  const onOpen = useCallback((task: BackgroundTask) => { if (requestOpenSubagent(task.id)) onOpened(); }, [onOpened]);
  return <div className="work-groups">
    {workers && <section className="work-group" aria-label={t.delegation.title}>
      <h3>{t.delegation.title}</h3>
      <TaskList tasks={workers} onSelect={onOpenWorker} onReassign={onReassign} />
    </section>}
    {subagents.length > 0 && <TaskGroup title={t.chat.tasksSubagents} tasks={subagents} probe={probe} onProbes={onProbes}
      onOpen={onOpen} onStop={stop ? onStop : undefined} />}
    {commands.length > 0 && <TaskGroup title={t.chat.tasksBackground} tasks={commands} onStop={stop === "all" ? onStop : undefined} />}
  </div>;
}
