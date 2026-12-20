import { useRef, useState } from "react";
import { busyProps } from "../../busyButton";
import type { AgentDescriptor } from "../../api";
import type { Delegation } from "../../generated/contracts/Delegation";
import { useDismissable } from "../../hooks/useDismissable";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icChevronDown, icRefresh } from "../../icons/glyphs";
import { icArrowUpRight, icChevronLeft, icChevronUp, icFolderTree } from "../../icons/glyphs.chat";
import { imeComposing } from "../../ime";
import { TaskEvents, TaskHistory, TaskIdentity, taskState } from "./TaskHistory";
import { useDelegation } from "./useDelegation";
import "./delegation.css";

interface Props {
  sessionId: number;
  agents: AgentDescriptor[] | null;
  coordinator: boolean;
  onSelect: (id: number) => void;
}

type Actions = ReturnType<typeof useDelegation>;

// 原生 maxLength 会静默截断粘贴内容，还会把一个增补字符算两次。按宿主的字符数校验。
function tooLong(text: string) {
  if (text.length <= 16384) return false;
  const trimmed = text.trim();
  return trimmed.length > 32768 || Array.from(trimmed).length > 16384;
}

function TaskField({ label, value, setValue, submit, busy }: {
  label: string; value: string; setValue: (s: string) => void; submit: () => void; busy: boolean;
}) {
  const { delegation: t } = useT();
  const invalid = tooLong(value);
  return <>
    <textarea rows={2} aria-label={label} placeholder={label} aria-invalid={invalid || undefined}
      value={value} onChange={(event) => setValue(event.target.value)}
      onKeyDown={(event) => {
        if (imeComposing(event)) { event.stopPropagation(); return; }
        if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
          event.preventDefault();
          if (!busy && !invalid && value.trim()) submit();
        }
      }} />
    {invalid && <div role="alert">{t.tooLong}</div>}
  </>;
}

function TaskControls({ task, actions }: { task: Delegation; actions: Actions }) {
  const { delegation: t } = useT();
  const [confirm, setConfirm] = useState<string | null>(null);
  const scope = task.dispatchId + ":" + task.version + ":" + task.state;
  const { state, canReassign } = task;
  const { busy, act, body, setBody } = actions;
  const waiting = state === "waiting";
  const working = state === "running" || state === "idle" || waiting;
  const submitted = state === "submitted";
  const canStop = working || submitted || state === "paused" || state === "pausing" || (state === "failed" && !canReassign);
  const sendText = () => void act(task, submitted ? "revise" : "answer");
  if (confirm === scope && canStop) {
    return <>
      <div className="delegation-note">{t.stopHint}</div>
      <div className="delegation-row">
        <button type="button" className="btn-ghost" {...busyProps(busy, () => setConfirm(null))}>{t.cancel}</button>
        <button type="button" className="btn-primary" {...busyProps(busy, () => void act(task, "stop"))}>{t.confirmStop}</button>
      </div>
    </>;
  }
  if (!canStop) return null;
  const canEdit = !!task.model && (working || submitted);
  return <>
    {!task.model && <div className="delegation-note">{t.legacy}</div>}
    {canEdit && <TaskField label={submitted ? t.reason : waiting ? t.answer : t.add}
      value={body} setValue={setBody} submit={sendText} busy={busy} />}
    <div className="delegation-row">
      {working && task.model && <button type="button" className="btn-secondary" {...busyProps(busy, () => void act(task, "pause"))}>{t.pause}</button>}
      {state === "paused" && task.model && <button type="button" className="btn-secondary" {...busyProps(busy, () => void act(task, "resume"))}>{t.resume}</button>}
      <button type="button" className="btn-ghost" {...busyProps(busy, () => setConfirm(scope))}>{t.stop}</button>
      {canEdit && <button type="button" disabled={!body.trim() || tooLong(body)} className={submitted ? "btn-secondary" : "btn-primary"}
        {...busyProps(busy, sendText)}>{submitted ? t.revise : waiting ? t.send : t.supplement}</button>}
      {submitted && <button type="button" disabled={!!body.trim()} className="btn-primary" {...busyProps(busy, () => void act(task, "accept"))}>{t.submit}</button>}
    </div>
  </>;
}

export function DelegationDock({ sessionId, agents, coordinator, onSelect }: Props) {
  const { delegation: t } = useT();
  const root = useRef<HTMLDivElement>(null);
  const toggle = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  const [history, setHistory] = useState(false);
  const actions = useDelegation(sessionId);
  const { task, error, busy, refresh } = actions;
  const parent = task?.parentId === sessionId;
  const child = !!task && task.childId === sessionId;
  const result = task?.events.slice().reverse().find((event) => event.kind === "result" || event.kind === "failure" || event.kind === "complete");
  useDismissable(root, {
    open: !!task && open, onClose: () => setOpen(false), escFocusReturn: () => toggle.current, swallowOutsideClick: false,
  });
  if (!task && !coordinator) return null;
  const linked = task && (parent ? task.childId : task.parentId);
  return <div className="delegation-dock" ref={root} data-delegation-view={child ? "child" : "parent"}>
    <div className="delegation-strip">
      {coordinator && <span className="delegation-tag" data-tip={t.coordinateTip}>{t.coordinator}</span>}
      {task && <button type="button" ref={toggle} className="delegation-trigger btn-ghost" aria-expanded={open}
        onClick={() => setOpen(!open)}>
        <Icon glyph={icFolderTree} size={14} />
        <span className="delegation-name">{task.goal}</span>
        <span className="delegation-state" data-state={task.state} role="status">{taskState(task, t)}</span>
        {result?.body && <span className="delegation-result" data-testid="delegation-result" data-result={result.body} aria-label={result.body} />}
        <Icon glyph={open ? icChevronDown : icChevronUp} size={12} />
      </button>}
      {linked != null && <button type="button" className="delegation-link btn-ghost" onClick={() => onSelect(linked)}>
        <Icon glyph={parent ? icArrowUpRight : icChevronLeft} size={14} />{parent ? t.child : t.parent}
      </button>}
    </div>
    {task?.deliveryBlocked === "delegation/profile" &&
      <div className="delegation-blocked" role="status">{t.profileBlocked}</div>}
    {task && open && <section className="delegation-panel" aria-label={t.heading} aria-busy={busy}>
      <div className="delegation-panel-head">
        <strong>{t.heading}</strong>
        {parent && <button type="button" className="btn-ghost" aria-pressed={history}
          onClick={() => setHistory(!history)}>{t.history}</button>}
        <button type="button" className="btn-ghost" aria-label={t.refresh} data-tip={t.refresh}
          onClick={() => void refresh()}><Icon glyph={icRefresh} size={14} /></button>
      </div>
      {error && <div role="alert">{error}</div>}
      {history && parent
        ? <TaskHistory key={task.taskId} agents={agents} task={task} onSelect={onSelect} />
        : <>
          <div className="delegation-goal">{task.goal}</div>
          <div className="delegation-path">{task.cwd}</div>
          <TaskIdentity task={task} agents={agents} />
          <TaskEvents task={task} onSelect={onSelect} />
          {parent && <TaskControls key={task.taskId} task={task} actions={actions} />}
        </>}
    </section>}
  </div>;
}
