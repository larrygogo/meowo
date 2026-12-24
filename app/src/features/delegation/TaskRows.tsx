import { useEffect, useMemo, useRef, useState } from "react";
import type { Delegation } from "../../generated/contracts/Delegation";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icChevronRight } from "../../icons/glyphs.chat";
import { eventText } from "./TaskEvents";
import { TaskAge, TaskField, TaskMark } from "./TaskParts";
import { TaskRequests } from "./TaskRequests";
import { canReassign, latestNews, taskName, taskNeedsYou } from "./taskList";
import type { SessionTasks } from "./useSessionTasks";
import { useTaskActions } from "./useTaskActions";

/** 重派的请求写进主会话输入框，由用户自己发出。宿主只认主会话发起的重派。 */
export type Reassign = ((task: Delegation) => void) | null;

/** 待处理的那一件就地展开：回答、批准、重派都不用先点进去。 */
function TaskAct({ task, tasks, onReassign }: { task: Delegation; tasks: SessionTasks; onReassign: Reassign }) {
  const { locale, delegation: t } = useT();
  const actions = useTaskActions(task, tasks.refresh);
  const dirs = useMemo(() => [task.cwd], [task.cwd]);
  const news = latestNews(task);
  if (task.state !== "waiting" && task.state !== "failed" && task.childId !== null) {
    return <TaskRequests sessionId={task.childId} owner={`#${task.number} ${taskName(task.goal)}`} journal={null} dirs={dirs} />;
  }
  return <>
    {news && <p className={"task-say" + (task.state === "failed" ? " is-failed" : "")}>{eventText(news, locale)}</p>}
    {task.deliveryBlocked === "delegation/profile" && <p className="delegation-blocked">{t.profileBlocked}</p>}
    {actions.error && <div role="alert" className="task-problem">{actions.error}</div>}
    {task.state === "waiting" && (task.model
      ? <TaskField kind="answer" actions={actions} />
      : <p className="delegation-note">{t.legacy}</p>)}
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
  const open = taskNeedsYou(task, tasks.awaiting);
  const row = useRef<HTMLButtonElement>(null);
  // 处理完这一块就收起，原来在里面的焦点接回这一行，键盘才能接着走。
  const inside = useRef(false);
  useEffect(() => {
    if (open) return;
    if (inside.current && document.activeElement === document.body) row.current?.focus({ preventScroll: true });
    inside.current = false;
  }, [open]);
  return <li className="task-item" data-open={open || undefined}>
    <button type="button" className="task-row" data-task={task.taskId} ref={row} onClick={onOpen}>
      <TaskMark task={task} awaiting={tasks.awaiting} />
      <span className="task-name">{taskName(task.goal)}</span>
      <TaskAge task={task} />
      {!open && news && <span className="task-news">{eventText(news, locale)}</span>}
    </button>
    {open && <div className="task-act" onFocus={() => { inside.current = true; }}
      onBlur={(event) => { if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget)) inside.current = false; }}>
      <TaskAct task={task} tasks={tasks} onReassign={onReassign} />
    </div>}
  </li>;
}

/** 待处理的排前面并展开，其余各占一行，已结束的收在底部。 */
export function TaskList({ tasks, onSelect, onReassign }: {
  tasks: SessionTasks; onSelect: (taskId: string) => void; onReassign: Reassign;
}) {
  const t = useT().delegation;
  const { pending, rest, ended } = tasks.groups;
  const open = [...pending, ...rest];
  const [history, setHistory] = useState(open.length === 0);
  const rows = (list: Delegation[]) => <ul>
    {list.map((task) => <TaskItem key={task.taskId} task={task} tasks={tasks} onOpen={() => onSelect(task.taskId)} onReassign={onReassign} />)}
  </ul>;
  return <div className="task-list">
    {tasks.error && <div role="alert" className="task-problem">{tasks.error}</div>}
    {open.length > 0 && rows(open)}
    {ended.length > 0 && <>
      <button type="button" className="task-history" aria-expanded={history} onClick={() => setHistory(!history)}>
        <span className="task-mark"><Icon glyph={icChevronRight} size={14} /></span>{t.history}<span className="task-age">{ended.length}</span>
      </button>
      {history && rows(ended)}
    </>}
  </div>;
}
