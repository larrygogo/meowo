import { useEffect, useRef, useState } from "react";
import type { Delegation } from "../../generated/contracts/Delegation";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icRefresh } from "../../icons/glyphs";
import { icArrowUpRight, icChevronLeft, icChevronRight } from "../../icons/glyphs.chat";
import { TaskConversation } from "./TaskConversation";
import { TaskControls } from "./TaskControls";
import { TaskEvents, TaskIdentity, eventText, taskState } from "./TaskEvents";
import { latestNews, taskEnded, taskName, taskNeedsYou } from "./taskList";
import type { SessionTasks } from "./useSessionTasks";
import { useTaskActions } from "./useTaskActions";
import "./delegation.css";

type PanelProps = {
  tasks: SessionTasks | null;
  /** 正在看的任务。null 为列表。 */
  selected: string | null;
  onSelect: (taskId: string | null) => void;
  /** 把一句话写进主会话输入框。 */
  onInsertPrompt: ((text: string) => void) | null;
};

/** 状态点的颜色按「要不要你管」分，文字始终写明状态。 */
function tone(task: Delegation, awaiting: ReadonlySet<number>) {
  if (task.state === "failed") return "failed";
  if (taskNeedsYou(task, awaiting)) return "pending";
  return task.state === "running" ? "running" : "idle";
}

function TaskRow({ task, tasks, onOpen }: { task: Delegation; tasks: SessionTasks; onOpen: () => void }) {
  const t = useT();
  const news = latestNews(task);
  return <li>
    <button type="button" className="task-row" data-task={task.taskId} onClick={onOpen}>
      <span className="task-dot" data-tone={tone(task, tasks.awaiting)} aria-hidden="true" />
      <span className="task-number">#{task.number}</span>
      <span className="task-name">{taskName(task.goal)}</span>
      <span className="task-status" data-tone={tone(task, tasks.awaiting)}>{taskState(task, t, tasks.awaiting)}</span>
      {news && <span className="task-news">{eventText(news, t.locale)}</span>}
    </button>
  </li>;
}

function TaskList({ tasks, onSelect }: { tasks: SessionTasks; onSelect: (taskId: string) => void }) {
  const t = useT().delegation;
  const { pending, rest, ended } = tasks.groups;
  const [history, setHistory] = useState(pending.length + rest.length === 0);
  const rows = (list: Delegation[]) => <ul className="task-rows">
    {list.map((task) => <TaskRow key={task.taskId} task={task} tasks={tasks} onOpen={() => onSelect(task.taskId)} />)}
  </ul>;
  return <div className="task-list">
    {pending.length > 0 && <section aria-label={t.groupPending}><h3>{t.groupPending}</h3>{rows(pending)}</section>}
    {rest.length > 0 && <section aria-label={t.groupOpen}>{pending.length > 0 && <h3>{t.groupOpen}</h3>}{rows(rest)}</section>}
    {ended.length > 0 && <section aria-label={t.history}>
      <button type="button" className="task-history" aria-expanded={history} onClick={() => setHistory(!history)}>
        <Icon glyph={icChevronRight} size={12} />{t.history}<span>{ended.length}</span>
      </button>
      {history && rows(ended)}
    </section>}
  </div>;
}

function TaskDetail({ task, tasks, onBack, onSelect, onInsertPrompt }: {
  task: Delegation; tasks: SessionTasks; onBack: () => void;
  onSelect: (taskId: string) => void; onInsertPrompt: PanelProps["onInsertPrompt"];
}) {
  const dict = useT();
  const t = dict.delegation;
  const actions = useTaskActions(task, tasks.refresh);
  const child = tasks.worker ? null : task.childId;
  const [tab, setTab] = useState<"chat" | "record">(child !== null && !taskEnded(task) ? "chat" : "record");
  const heading = useRef<HTMLButtonElement>(null);
  // 审批卡收起时焦点若在卡上会掉到页面顶端，接回这件任务。
  const carded = useRef(false);
  const onRequest = (shown: boolean) => {
    if (carded.current && !shown && document.activeElement === document.body) heading.current?.focus({ preventScroll: true });
    carded.current = shown;
  };
  const name = taskName(task.goal);
  const { pending, rest } = tasks.groups;
  const others = [...pending, ...rest].sort((a, b) => a.number - b.number);
  const state = taskState(task, dict, tasks.awaiting);
  const problem = actions.error || tasks.error;
  const chat = tab === "chat" && child !== null;
  return <div className="task-detail">
    <header className="task-head">
      {!tasks.worker && <button type="button" ref={heading} className="chat-diff-action task-back" aria-label={t.back} data-tip={t.back} onClick={onBack}>
        <Icon glyph={icChevronLeft} size={14} />
      </button>}
      <h2 title={task.goal}><span className="task-number">#{task.number}</span> {name}</h2>
      <span className="task-dot" data-tone={tone(task, tasks.awaiting)} aria-hidden="true" />
      <span className="task-status" data-tone={tone(task, tasks.awaiting)} role="status">{state}</span>
    </header>
    <div className="task-bar">
      {child !== null && <div className="chat-diff-tabs" role="group" aria-label={t.view}>
        <button type="button" aria-pressed={chat} className={chat ? "is-active" : ""} onClick={() => setTab("chat")}>{t.conversation}</button>
        <button type="button" aria-pressed={!chat} className={chat ? "" : "is-active"} onClick={() => setTab("record")}>{t.record}</button>
      </div>}
      {others.length > 1 && <nav className="task-switch" aria-label={t.switchTask}>
        {others.map((other) => <button key={other.taskId} type="button" aria-current={other.taskId === task.taskId || undefined}
          aria-label={`#${other.number} ${taskName(other.goal)} ${taskState(other, dict, tasks.awaiting)}`}
          data-tip={`${taskName(other.goal)} · ${taskState(other, dict, tasks.awaiting)}`} onClick={() => onSelect(other.taskId)}>
          <span className="task-dot" data-tone={tone(other, tasks.awaiting)} aria-hidden="true" />{other.number}
        </button>)}
      </nav>}
      {child !== null && <button type="button" className="chat-diff-action task-open" aria-label={t.openMain} data-tip={t.openMain}
        onClick={() => tasks.onSelectSession(child)}><Icon glyph={icArrowUpRight} size={14} /></button>}
    </div>
    {/* 审批卡随对话挂着，看记录时也不能漏掉，所以切页签只藏不卸。 */}
    {child !== null && (chat || !taskEnded(task)) && <div className={"task-chat" + (chat ? "" : " is-record")}>
      <TaskConversation key={child} sessionId={child} owner={`#${task.number} ${name}`} visible={chat} onRequest={onRequest} />
    </div>}
    {!chat && <div className="task-record">
      <div className="delegation-goal">{task.goal}</div>
      <TaskIdentity task={task} agents={tasks.agents} />
      <div className="delegation-path">{task.cwd}</div>
      <TaskEvents task={task} onSelect={tasks.onSelectSession} />
    </div>}
    {!tasks.worker && <footer className="task-controls" aria-busy={actions.busy}>
      {task.deliveryBlocked === "delegation/profile" && <div className="delegation-blocked">{t.profileBlocked}</div>}
      {problem && <div role="alert" className="task-problem">{problem}
        <button type="button" className="chat-diff-action" aria-label={t.refresh} data-tip={t.refresh} onClick={() => void tasks.refresh()}>
          <Icon glyph={icRefresh} size={14} /></button></div>}
      <TaskControls task={task} actions={actions}
        onReassign={onInsertPrompt && (() => onInsertPrompt(t.reassignPrompt(task.number, name)))} />
    </footer>}
  </div>;
}

/** 右侧面板的「子任务」：列表，点进去看对话、处理审批、操作这一件。 */
export function TasksPanel({ tasks, selected, onSelect, onInsertPrompt }: PanelProps) {
  const t = useT().delegation;
  const root = useRef<HTMLDivElement>(null);
  const task = tasks?.worker ? tasks.all[0] : tasks?.all.find((item) => item.taskId === selected);
  // 点了行或返回后，原来的按钮随列表卸载。焦点跟到新内容上，键盘才能接着走。
  const moved = useRef<string | null>(null);
  const go = (next: string | null) => {
    moved.current = next === null ? `[data-task="${selected}"]` : ".task-back";
    onSelect(next);
  };
  useEffect(() => {
    if (!moved.current) return;
    root.current?.querySelector<HTMLElement>(moved.current)?.focus({ preventScroll: true });
    moved.current = null;
  }, [selected]);
  return <div className="tasks-panel" ref={root}>
    {!tasks ? <p className="side-panel-empty">{t.none}</p>
      : task ? <TaskDetail key={task.taskId} task={task} tasks={tasks} onBack={() => go(null)} onSelect={go} onInsertPrompt={onInsertPrompt} />
        : <>
          {tasks.error && <div role="alert" className="task-problem">{tasks.error}</div>}
          <TaskList tasks={tasks} onSelect={go} />
        </>}
  </div>;
}
