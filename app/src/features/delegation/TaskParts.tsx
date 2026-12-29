import { useEffect, useState } from "react";
import { busyProps } from "../../busyButton";
import type { Delegation } from "../../generated/contracts/Delegation";
import { useVisibleInterval } from "../../hooks/useVisibleInterval";
import { useT } from "../../i18n";
import { Icon, type Glyph } from "../../icons/Icon";
import { icAlert, icCircleCheck, icHand, icStopCircle } from "../../icons/glyphs";
import { icArrowUp, icClock, icMessage, icPause, icStop } from "../../icons/glyphs.chat";
import { imeComposing } from "../../ime";
import { durationText } from "../../views/chat/shared";
import { enterIntent, enterKeyHint } from "../composer/promptKeys";
import { taskState } from "./TaskEvents";
import { taskEnded, taskName, taskNeedsYou } from "./taskList";
import type { TaskActions } from "./useTaskActions";

const MARKS: Partial<Record<Delegation["state"], Glyph>> = {
  waiting: icMessage, idle: icClock, submitted: icCircleCheck, accepted: icCircleCheck, failed: icAlert, paused: icPause, stopped: icStopCircle,
};

/** 状态只用一个图标说一次，全称在悬停提示里，也读给读屏。没有图标的状态都是还在动的。 */
export function TaskMark({ task, awaiting, live = false }: {
  task: Delegation; awaiting: ReadonlySet<number>;
  /** 状态变了主动念出来。只给正在看的那一件，列表里会念个不停。 */
  live?: boolean;
}) {
  const label = taskState(task, useT(), awaiting);
  const needs = taskNeedsYou(task, awaiting);
  const glyph = MARKS[task.state] ?? (needs ? icHand : null);
  return <span className="task-mark" role={live ? "status" : undefined} data-tip={label}
    data-tone={task.state === "failed" ? "failed" : needs || task.state === "idle" ? "pending" : taskEnded(task) && task.state !== "stopped" ? "done" : undefined}>
    {glyph ? <Icon glyph={glyph} size={16} /> : <span className="chat-task-spin" aria-hidden="true" />}
    <span className="chat-subagent-sr">{label}</span>
  </span>;
}

/** 这一次派出后做了多久，和子任务那几行同一种算法。 */
export function TaskAge({ task }: { task: Delegation }) {
  const t = useT();
  const [now, setNow] = useState(() => Date.now());
  // idle（本轮未交付）表示本轮已停下，继续走表会让已退出的执行者看起来像仍在运行。
  const live = !taskEnded(task) && task.state !== "failed" && task.state !== "paused" && task.state !== "idle";
  useVisibleInterval(() => { if (live) setNow(Date.now()); }, 1000);
  const own = task.events.filter((event) => event.dispatchId === task.dispatchId);
  if (own.length === 0) return null;
  const end = live ? now : own[own.length - 1].createdAt;
  return <span className="task-age">{durationText(end - own[0].createdAt, t)}</span>;
}

// 原生 maxLength 会静默截断粘贴内容，还会把一个增补字符算两次。按宿主的字符数校验。
function tooLong(text: string) {
  if (text.length <= 16384) return false;
  const trimmed = text.trim();
  return trimmed.length > 32768 || Array.from(trimmed).length > 16384;
}

/** 答复和补充共用的输入框。列表和详情写的是同一份草稿。 */
export function TaskField({ kind, actions }: { kind: "answer" | "add"; actions: TaskActions }) {
  const { delegation: t } = useT();
  const { body, setBody, busy, act } = actions;
  const label = kind === "answer" ? t.answer : t.add;
  const action = kind === "answer" ? t.send : t.supplement;
  const invalid = tooLong(body);
  const send = () => { if (!busy && !invalid && body.trim()) void act("answer"); };
  return <>
    <div className="task-field">
      <textarea rows={1} enterKeyHint={enterKeyHint()} aria-label={label} placeholder={label} aria-invalid={invalid || undefined}
        value={body} onChange={(event) => setBody(event.target.value)}
        onKeyDown={(event) => {
          if (imeComposing(event)) { event.stopPropagation(); return; }
          if (!enterIntent(event)) return;
          event.preventDefault();
          send();
        }} />
      <button type="button" className="task-send" aria-label={action} data-tip={action} disabled={!body.trim() || invalid} {...busyProps(busy, send)}>
        <Icon glyph={icArrowUp} size={16} />
      </button>
    </div>
    {invalid && <div role="alert" className="task-problem">{t.tooLong}</div>}
  </>;
}

/** 停止执行者：轻量二次点击确认（3 秒内未再点自动复原），避免单点误停运行中的任务。 */
export function StopTaskButton({
  task,
  busy,
  onStop,
  variant = "icon",
}: {
  task: Delegation;
  busy: boolean;
  onStop: () => void;
  variant?: "icon" | "secondary" | "composer" | "composerSecondary";
}) {
  const { delegation: t } = useT();
  const [armed, setArmed] = useState(false);
  useEffect(() => {
    if (!armed) return;
    const timer = window.setTimeout(() => setArmed(false), 3000);
    return () => window.clearTimeout(timer);
  }, [armed]);
  const name = taskName(task.goal);
  const label = t.stopOne(name);
  const click = () => {
    if (busy) return;
    if (!armed) {
      setArmed(true);
      return;
    }
    setArmed(false);
    onStop();
  };
  if (variant === "composer" || variant === "composerSecondary") {
    const className = "chat-send-button is-stop"
      + (variant === "composerSecondary" ? " chat-stop-secondary" : "")
      + (armed ? " is-armed" : "");
    return (
      <button
        type="button"
        className={className}
        aria-label={armed ? label : t.stop}
        aria-pressed={armed}
        data-armed={armed || undefined}
        data-tip={armed ? t.stopConfirm(name) : t.stop}
        {...busyProps(busy, click)}
      >
        <Icon glyph={icStop} size={16} />
      </button>
    );
  }
  if (variant === "secondary") {
    return (
      <button
        type="button"
        className={"btn-secondary task-stop-btn" + (armed ? " is-armed" : "")}
        aria-label={armed ? label : t.stop}
        aria-pressed={armed}
        data-armed={armed || undefined}
        data-tip={armed ? label : t.stop}
        {...busyProps(busy, click)}
      >
        <Icon glyph={icStopCircle} size={14} />
        <span>{armed ? label : t.stop}</span>
      </button>
    );
  }
  return (
    <button
      type="button"
      className={"icon-btn task-stop" + (armed ? " is-armed" : "")}
      aria-label={label}
      aria-pressed={armed}
      data-armed={armed || undefined}
      data-tip={armed ? label : t.stop}
      {...busyProps(busy, click)}
    >
      <Icon glyph={icStopCircle} size={16} />
    </button>
  );
}
