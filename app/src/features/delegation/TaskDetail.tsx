import { useRef, useState } from "react";
import { busyProps } from "../../busyButton";
import type { Delegation } from "../../generated/contracts/Delegation";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icRefresh } from "../../icons/glyphs";
import { icChevronLeft } from "../../icons/glyphs.chat";
import { ActionMenu } from "../../views/menu";
import { TaskConversation } from "./TaskConversation";
import { eventText, TaskEvents, TaskIdentity } from "./TaskEvents";
import type { Reassign } from "./TaskRows";
import { TaskAge, TaskField, TaskMark } from "./TaskParts";
import { canReassign, canStop, latestNews, taskName } from "./taskList";
import type { SessionTasks } from "./useSessionTasks";
import { useTaskActions, type TaskActions } from "./useTaskActions";

const WORKING: ReadonlySet<Delegation["state"]> = new Set(["running", "idle", "waiting"]);
/** 做完了也能接着要求，会回到原来的会话里继续。 */
const TALKABLE: ReadonlySet<Delegation["state"]> = new Set([...WORKING, "submitted"]);

/** 对话下方只放此刻用得上的那一个操作，其余在「更多操作」里。 */
function TaskFoot({ task, tasks, actions, asking, onReassign }: {
  task: Delegation; tasks: SessionTasks; actions: TaskActions;
  /** 子会话的审批卡正挂着，先处理它。 */
  asking: boolean;
  onReassign: Reassign;
}) {
  const { locale, delegation: t } = useT();
  const { busy, act } = actions;
  const { state, model } = task;
  const say = state === "waiting" || state === "failed" ? latestNews(task) : null;
  const problem = actions.error || tasks.error;
  return <>
    {task.deliveryBlocked === "delegation/profile" && <p className="delegation-blocked">{t.profileBlocked}</p>}
    {problem && <div role="alert" className="task-problem">{problem}
      <button type="button" className="icon-btn" aria-label={t.refresh} data-tip={t.refresh} onClick={() => void tasks.refresh()}>
        <Icon glyph={icRefresh} size={14} /></button></div>}
    {!model && canStop(task) && <p className="delegation-note">{t.legacy}</p>}
    {say && <p className={"task-say" + (state === "failed" ? " is-failed" : "")}>{eventText(say, locale)}</p>}
    {model && TALKABLE.has(state) && !asking && <TaskField kind={state === "waiting" ? "answer" : "add"} actions={actions} />}
    {model && state === "paused" && <div className="task-buttons">
      <button type="button" className="btn-primary" {...busyProps(busy, () => void act("resume"))}>{t.resume}</button>
    </div>}
    {onReassign && canReassign(task) && <div className="task-buttons">
      <button type="button" className="btn-secondary" data-tip={t.reassignTip} onClick={() => onReassign(task)}>{t.reassign}</button>
    </div>}
  </>;
}

export function TaskDetail({ task, tasks, onBack, onReassign }: {
  task: Delegation; tasks: SessionTasks; onBack: () => void; onReassign: Reassign;
}) {
  const t = useT().delegation;
  const actions = useTaskActions(task, tasks.refresh);
  const { busy, act } = actions;
  // 执行者自己的会话就在主区域开着，这里只看记录。
  const child = tasks.worker ? null : task.childId;
  const [record, setRecord] = useState(child === null);
  const [asking, setAsking] = useState(false);
  const back = useRef<HTMLButtonElement>(null);
  const onShown = (shown: boolean) => {
    // 审批卡收起时焦点若在卡上会掉到页面顶端，接回这件任务。
    if (asking && !shown && document.activeElement === document.body) back.current?.focus({ preventScroll: true });
    setAsking(shown);
  };
  const leave = () => { if (record && child !== null) setRecord(false); else onBack(); };
  const items = tasks.worker ? [] : [
    ...(task.model && WORKING.has(task.state) ? [{ key: "pause", label: t.pause, onSelect: () => { if (!busy) void act("pause"); } }] : []),
    ...(child === null ? [] : [
      { key: "record", label: record ? t.conversation : t.record, onSelect: () => setRecord(!record) },
      { key: "open", label: t.openMain, onSelect: () => tasks.onSelectSession(child) },
    ]),
    ...(canStop(task) ? [{ key: "stop", label: t.stop, danger: true, onSelect: () => { if (!busy) void act("stop"); } }] : []),
  ];
  return <div className="task-detail">
    <header className="task-head">
      {!tasks.worker && <button type="button" ref={back} className="icon-btn task-back" aria-label={record && child !== null ? t.backChat : t.back} onClick={leave}>
        <Icon glyph={icChevronLeft} size={16} />
      </button>}
      <h2 title={task.goal}>{taskName(task.goal)}</h2>
      <TaskMark task={task} awaiting={tasks.awaiting} live />
      <TaskAge task={task} />
      <ActionMenu items={items} label={t.more} />
    </header>
    {/* 审批卡随对话挂着，看记录时也不能漏掉，所以换到记录只藏不卸。 */}
    {child !== null && <div className={"task-chat" + (record ? " is-record" : "")}>
      <TaskConversation key={child} sessionId={child} owner={`#${task.number} ${taskName(task.goal)}`} visible={!record} onRequest={onShown} />
    </div>}
    {record && <div className="task-record">
      <div className="delegation-goal">{task.goal}</div>
      <TaskIdentity task={task} agents={tasks.agents} />
      <div className="delegation-path">{task.cwd}</div>
      <TaskEvents task={task} onSelect={tasks.onSelectSession} />
    </div>}
    {!tasks.worker && <footer className="task-foot" aria-busy={busy}>
      <TaskFoot task={task} tasks={tasks} actions={actions} asking={asking || (task.childId !== null && tasks.awaiting.has(task.childId))} onReassign={onReassign} />
    </footer>}
  </div>;
}
