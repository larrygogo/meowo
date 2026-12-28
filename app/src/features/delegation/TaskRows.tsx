import { useEffect, useMemo, useRef, useState } from "react";
import type { Delegation } from "../../generated/contracts/Delegation";
import { useT } from "../../i18n";
import { eventText } from "./TaskEvents";
import { StopTaskButton, TaskAge, TaskField, TaskMark } from "./TaskParts";
import { TaskRequests } from "./TaskRequests";
import { RECENT } from "../../views/chat/TasksPanel";
import { canReassign, canStop, canTalk, latestNews, taskName, taskNeedsYou } from "./taskList";
import type { SessionTasks } from "./useSessionTasks";
import { useTaskActions, type TaskActions } from "./useTaskActions";

/** 重派的请求写进主会话输入框，由用户自己发出。宿主只认主会话发起的重派。 */
export type Reassign = ((task: Delegation) => void) | null;

/** 待处理的那一件就地展开：回答、批准、重派都不用先点进去。 */
function TaskAct({ task, tasks, actions, onReassign }: { task: Delegation; tasks: SessionTasks; actions: TaskActions; onReassign: Reassign }) {
  const { locale, delegation: t } = useT();
  const dirs = useMemo(() => [task.cwd], [task.cwd]);
  const news = latestNews(task);
  const hasApproval = task.childId !== null && tasks.awaiting.has(task.childId);
  // 审批卡优先露出，但永不提前 return 吞掉 deliveryBlocked、actions.error 或重派出口（与 TaskDetail 同一口径）。
  return <>
    {hasApproval && (
      <TaskRequests sessionId={task.childId!} owner={`#${task.number} ${taskName(task.goal)}`} journal={null} dirs={dirs} />
    )}
    {news && (!hasApproval || task.state === "waiting" || task.state === "failed") && (
      <p className={"task-say" + (task.state === "failed" ? " is-failed" : "")}>{eventText(news, locale)}</p>
    )}
    {task.deliveryBlocked === "delegation/profile" && <p className="delegation-blocked">{t.profileBlocked}</p>}
    {actions.error && <div role="alert" className="task-problem">{actions.error}</div>}
    {!hasApproval && canTalk(task) && (task.state === "waiting" || task.state === "failed")
      && <TaskField kind={task.state === "waiting" ? "answer" : "add"} actions={actions} />}
    {!task.model && task.state === "waiting" && <p className="delegation-note">{t.legacy}</p>}
    {onReassign && canReassign(task) && <div className="task-buttons">
      <button type="button" className="btn-secondary" data-tip={t.reassignTip} onClick={() => onReassign(task)}>{t.reassign}</button>
    </div>}
  </>;
}

function TaskItem({ task, tasks, onOpen, onReassign }: {
  task: Delegation; tasks: SessionTasks; onOpen: () => void; onReassign: Reassign;
}) {
  const { locale } = useT();
  const news = latestNews(task);
  const actions = useTaskActions(task, tasks.refresh);
  const open = taskNeedsYou(task, tasks.awaiting);
  const row = useRef<HTMLButtonElement>(null);
  // 处理完这一块就收起：若仍有其他待处理执行者则顺移焦点到下一个，否则接回这一行。
  const inside = useRef(false);
  const pendingIdsRef = useRef<readonly string[]>([]);
  pendingIdsRef.current = tasks.groups.pending.map((item) => item.taskId);
  useEffect(() => {
    if (open) return;
    if (inside.current && document.activeElement === document.body) {
      const nextId = pendingIdsRef.current.find((id) => id !== task.taskId);
      const listEl = row.current?.closest(".task-list");
      const nextEl = nextId ? listEl?.querySelector<HTMLElement>(`[data-task="${nextId}"]`) : null;
      (nextEl ?? row.current)?.focus({ preventScroll: true });
    }
    inside.current = false;
  }, [open, task.taskId]);
  return <li className="task-item" data-open={open || undefined}>
    <div className="task-line">
      <button type="button" className="task-row" data-task={task.taskId} ref={row} onClick={onOpen}>
        <TaskMark task={task} awaiting={tasks.awaiting} />
        <span className="task-name">{taskName(task.goal)}</span>
        <TaskAge task={task} />
        {!open && news && <span className="task-news">{eventText(news, locale)}</span>}
      </button>
      {canStop(task) && <StopTaskButton task={task} busy={actions.busy} onStop={() => void actions.act("stop")} />}
    </div>
    {!open && actions.error && <div role="alert" className="task-problem">{actions.error}</div>}
    {open && <div className="task-act" onFocus={() => { inside.current = true; }}
      onBlur={(event) => { if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget)) inside.current = false; }}>
      <TaskAct task={task} tasks={tasks} actions={actions} onReassign={onReassign} />
    </div>}
  </li>;
}

/** 待处理的排前面并展开，其余各占一行，已结束的先列最近几件。 */
export function TaskList({ tasks, onSelect, onReassign }: {
  tasks: SessionTasks; onSelect: (taskId: string) => void; onReassign: Reassign;
}) {
  const t = useT().delegation;
  const { pending, rest, ended } = tasks.groups;
  const open = [...pending, ...rest];
  const [all, setAll] = useState(false);
  const rows = (list: Delegation[]) => <ul>
    {list.map((task) => <TaskItem key={task.taskId} task={task} tasks={tasks} onOpen={() => onSelect(task.taskId)} onReassign={onReassign} />)}
  </ul>;
  return <div className="task-list">
    {tasks.error && <div role="alert" className="task-problem">{tasks.error}</div>}
    {rows([...open, ...(all ? ended : ended.slice(0, RECENT))])}
    {ended.length > RECENT && !all && <button type="button" className="work-more" onClick={() => setAll(true)}>{t.earlier(ended.length - RECENT)}</button>}
  </div>;
}
