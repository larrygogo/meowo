import { useState } from "react";
import { busyProps } from "../../busyButton";
import type { Delegation } from "../../generated/contracts/Delegation";
import { useT } from "../../i18n";
import { imeComposing } from "../../ime";
import type { TaskActions } from "./useTaskActions";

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

/** onReassign：把重派的请求写进主会话输入框，由用户自己发出。宿主只认主会话发起的重派。 */
export function TaskControls({ task, actions, onReassign }: {
  task: Delegation; actions: TaskActions; onReassign: (() => void) | null;
}) {
  const { delegation: t } = useT();
  const [confirm, setConfirm] = useState<string | null>(null);
  const scope = task.dispatchId + ":" + task.version + ":" + task.state;
  const { state, canReassign } = task;
  const { busy, act, body, setBody } = actions;
  const waiting = state === "waiting";
  const working = state === "running" || state === "idle" || waiting;
  const submitted = state === "submitted";
  const canStop = working || submitted || state === "paused" || state === "pausing" || (state === "failed" && !canReassign);
  const sendText = () => void act(submitted ? "revise" : "answer");
  if (confirm === scope && canStop) {
    return <>
      <div className="delegation-note">{t.stopHint}</div>
      <div className="delegation-row">
        <button type="button" className="btn-ghost" {...busyProps(busy, () => setConfirm(null))}>{t.cancel}</button>
        <button type="button" className="btn-primary" {...busyProps(busy, () => void act("stop"))}>{t.confirmStop}</button>
      </div>
    </>;
  }
  if (!canStop) {
    return canReassign && task.model && onReassign
      ? <div className="delegation-row"><button type="button" className="btn-secondary" data-tip={t.reassignTip} onClick={onReassign}>{t.reassign}</button></div>
      : null;
  }
  const canEdit = !!task.model && (working || submitted);
  const question = waiting && [...task.events].reverse().find((event) => event.kind === "question")?.body;
  return <>
    {!task.model && <div className="delegation-note">{t.legacy}</div>}
    {question && <div className="task-question">{question}</div>}
    {canEdit && <TaskField label={submitted ? t.reason : waiting ? t.answer : t.add}
      value={body} setValue={setBody} submit={sendText} busy={busy} />}
    <div className="delegation-row">
      {working && task.model && <button type="button" className="btn-secondary" {...busyProps(busy, () => void act("pause"))}>{t.pause}</button>}
      {state === "paused" && task.model && <button type="button" className="btn-secondary" {...busyProps(busy, () => void act("resume"))}>{t.resume}</button>}
      <button type="button" className="btn-ghost" {...busyProps(busy, () => setConfirm(scope))}>{t.stop}</button>
      {canEdit && <button type="button" disabled={!body.trim() || tooLong(body)} className={submitted ? "btn-secondary" : "btn-primary"}
        {...busyProps(busy, sendText)}>{submitted ? t.revise : waiting ? t.send : t.supplement}</button>}
      {submitted && <button type="button" disabled={!!body.trim()} className="btn-primary" {...busyProps(busy, () => void act("accept"))}>{t.submit}</button>}
    </div>
  </>;
}
