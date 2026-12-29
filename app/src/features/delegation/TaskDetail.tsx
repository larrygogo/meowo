import { useEffect, useRef, useState } from "react";
import type { ChatHistory } from "../../api";
import { busyProps } from "../../busyButton";
import type { Delegation } from "../../generated/contracts/Delegation";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icRefresh } from "../../icons/glyphs";
import { icChevronLeft } from "../../icons/glyphs.chat";
import { ActionMenu } from "../../views/menu";
import { TaskComposer } from "./TaskComposer";
import { TaskConversation } from "./TaskConversation";
import { eventText, TaskEvents, TaskIdentity } from "./TaskEvents";
import type { Reassign } from "./TaskRows";
import { StopTaskButton, TaskAge, TaskMark } from "./TaskParts";
import { canReassign, canStop, canTalk, latestNews, taskName, taskNeedsYou } from "./taskList";
import type { SessionTasks } from "./useSessionTasks";
import { useTaskActions, type TaskActions } from "./useTaskActions";
import { useTaskSettings, type TaskSettings } from "./useTaskSettings";

const WORKING: ReadonlySet<Delegation["state"]> = new Set(["running", "idle", "waiting"]);
// 记住每个 (主会话, 执行者) 最近看的是「对话」还是「记录」，切主会话再切回时不重置回对话。
const taskViewCache = new Map<string, "chat" | "record">();
export function clearTaskViewCacheForTest() {
  taskViewCache.clear();
}

/** 对话下方只放此刻用得上的那一个操作，其余在「更多操作」里。 */
function TaskFoot({ task, tasks, actions, settings, asking, onReassign }: {
  task: Delegation; tasks: SessionTasks; actions: TaskActions; settings: TaskSettings;
  /** 子会话的审批卡正挂着，先处理它。 */
  asking: boolean;
  onReassign: Reassign;
}) {
  const { locale, delegation: t } = useT();
  const { busy, act } = actions;
  const { state, model } = task;
  const say = state === "waiting" || state === "failed" || state === "idle" ? latestNews(task) : null;
  const problem = settings.error || actions.error || tasks.error;
  const showComposer = canTalk(task) && !asking;
  const showStandaloneStop = !showComposer && canStop(task);
  return <>
    {task.deliveryBlocked === "delegation/profile" && <p className="delegation-blocked">{t.profileBlocked}</p>}
    {problem && <div role="alert" className="task-problem">{problem}
      <button type="button" className="icon-btn" aria-label={t.refresh} data-tip={t.refresh} onClick={() => void tasks.refresh()}>
        <Icon glyph={icRefresh} size={14} /></button></div>}
    {!model && canStop(task) && <p className="delegation-note">{t.legacy}</p>}
    {say && <p className={"task-say" + (state === "failed" ? " is-failed" : state === "idle" ? " is-idle" : "")}>{eventText(say, locale)}</p>}
    {showComposer && <TaskComposer task={task} kind={state === "waiting" ? "answer" : "add"} actions={actions} settings={settings} />}
    {model && state === "paused" && <div className="task-buttons">
      <button type="button" className="btn-primary" {...busyProps(busy, () => void act("resume"))}>{t.resume}</button>
    </div>}
    {((onReassign && canReassign(task)) || showStandaloneStop) && <div className="task-buttons">
      {onReassign && canReassign(task) && (
        <button type="button" className="btn-secondary" data-tip={t.reassignTip} onClick={() => onReassign(task)}>{t.reassign}</button>
      )}
      {showStandaloneStop && (
        <StopTaskButton variant="secondary" task={task} busy={busy} onStop={() => void act("stop")} />
      )}
    </div>}
  </>;
}

export function TaskDetail({ task, tasks, onBack, onReassign, onSelectNext }: {
  task: Delegation; tasks: SessionTasks; onBack: () => void; onReassign: Reassign;
  /** 跳到另一个待处理执行者（多个待处理时露出计数与跳转按钮）。 */
  onSelectNext?: (taskId: string) => void;
}) {
  const fullT = useT();
  const t = fullT.delegation;
  const actions = useTaskActions(task, tasks.refresh);
  const { busy, act } = actions;
  // 执行者自己的会话就在主区域开着，这里只看记录。
  const child = tasks.worker ? null : task.childId;
  const [childHistory, setChildHistory] = useState<ChatHistory | null>(null);
  useEffect(() => { setChildHistory(null); }, [child]);
  const settings = useTaskSettings({ task, agents: tasks.agents, childHistory, refresh: tasks.refresh });
  const viewKey = `${tasks.sessionId}:${task.taskId}`;
  const [record, setRecordState] = useState(() => (child === null ? true : taskViewCache.get(viewKey) === "record"));
  const setRecord = (next: boolean) => {
    setRecordState(next);
    if (child !== null) taskViewCache.set(viewKey, next ? "record" : "chat");
  };
  useEffect(() => {
    setRecordState(child === null ? true : taskViewCache.get(viewKey) === "record");
  }, [child, viewKey]);
  const [asking, setAsking] = useState(false);
  const back = useRef<HTMLButtonElement>(null);
  const nextPendingBtn = useRef<HTMLButtonElement>(null);
  const pending = tasks.groups.pending;
  const pendingIndex = pending.findIndex((item) => item.taskId === task.taskId);
  const nextPending = onSelectNext
    ? (pendingIndex >= 0
      ? (pending.length > 1 ? pending[(pendingIndex + 1) % pending.length] : null)
      : pending[0] ?? null)
    : null;
  const showPendingNav = !!nextPending && (pending.length > 1 || pendingIndex < 0);
  const focusAfterSettle = () => {
    // 若当前任务刚处理完且还有别的待处理项，优先把焦点引导到「下一个待处理」而非返回列表。
    if (nextPending && nextPendingBtn.current) {
      nextPendingBtn.current.focus({ preventScroll: true });
      return;
    }
    back.current?.focus({ preventScroll: true });
  };
  const needs = taskNeedsYou(task, tasks.awaiting);
  const wasNeedsRef = useRef(needs);
  useEffect(() => {
    if (wasNeedsRef.current && !needs && document.activeElement === document.body) {
      focusAfterSettle();
    }
    wasNeedsRef.current = needs;
  });
  const onShown = (shown: boolean) => {
    // 审批卡收起时焦点若在卡上会掉到页面顶端，优先移向下一个待处理，否则接回返回钮。
    if (asking && !shown && document.activeElement === document.body) focusAfterSettle();
    setAsking(shown);
  };
  const leave = () => { if (record && child !== null) setRecord(false); else onBack(); };
  // 运行中任务的「停止」已提升到 footer 次级操作位，不再藏进更多操作菜单里重复出现。
  const items = tasks.worker ? [] : [
    ...(task.model && WORKING.has(task.state) ? [{ key: "pause", label: t.pause, onSelect: () => { if (!busy) void act("pause"); } }] : []),
    ...(child === null ? [] : [
      { key: "record", label: record ? t.conversation : t.record, onSelect: () => setRecord(!record) },
      { key: "open", label: t.openMain, onSelect: () => tasks.onSelectSession(child) },
    ]),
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
    {showPendingNav && nextPending && (
      <div className="task-pending-nav" role="status">
        <span>
          {pendingIndex >= 0 ? `${fullT.vocab.session.pending} ${pendingIndex + 1}/${pending.length}` : t.pending(pending.length)}
        </span>
        <button
          type="button"
          ref={nextPendingBtn}
          className="btn-secondary task-next-pending"
          data-tip={taskName(nextPending.goal)}
          onClick={() => onSelectNext?.(nextPending.taskId)}
        >
          {`#${nextPending.number} ${taskName(nextPending.goal)} →`}
        </button>
      </div>
    )}
    {/* 审批卡随对话挂着，看记录时也不能漏掉，所以换到记录只藏不卸。 */}
    {child !== null && <div className={"task-chat" + (record ? " is-record" : "")}>
      <TaskConversation key={child} sessionId={child} owner={`#${task.number} ${taskName(task.goal)}`} visible={!record} onRequest={onShown} onHistory={setChildHistory} />
    </div>}
    {record && <div className="task-record">
      <div className="delegation-goal">{task.goal}</div>
      <TaskIdentity task={task} agents={tasks.agents} />
      <div className="delegation-path">{task.cwd}</div>
      <TaskEvents task={task} onSelect={tasks.onSelectSession} />
    </div>}
    {!tasks.worker && <footer className="task-foot" aria-busy={busy}>
      <TaskFoot task={task} tasks={tasks} actions={actions} settings={settings} asking={asking || (task.childId !== null && tasks.awaiting.has(task.childId))} onReassign={onReassign} />
    </footer>}
  </div>;
}
