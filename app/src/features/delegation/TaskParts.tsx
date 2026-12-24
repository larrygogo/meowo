import { useState } from "react";
import { busyProps } from "../../busyButton";
import type { Delegation } from "../../generated/contracts/Delegation";
import { useVisibleInterval } from "../../hooks/useVisibleInterval";
import { useT } from "../../i18n";
import { Icon, type Glyph } from "../../icons/Icon";
import { icAlert, icCheck, icHand, icStopCircle } from "../../icons/glyphs";
import { icArrowUp, icClock, icMessage, icPause } from "../../icons/glyphs.chat";
import { imeComposing } from "../../ime";
import { SnakeSpinner } from "../../views/chat/RunningBar";
import { fmtShortAgo } from "../../views/sticker/helpers";
import { enterIntent, enterKeyHint } from "../composer/promptKeys";
import { taskState } from "./TaskEvents";
import { taskNeedsYou } from "./taskList";
import type { TaskActions } from "./useTaskActions";

const MARKS: Partial<Record<Delegation["state"], Glyph>> = {
  waiting: icMessage, idle: icClock, submitted: icCheck, accepted: icCheck, failed: icAlert, paused: icPause, stopped: icStopCircle,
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
    data-tone={task.state === "failed" ? "failed" : needs ? "pending" : undefined}>
    {glyph ? <Icon glyph={glyph} size={16} /> : <SnakeSpinner />}
    <span className="chat-subagent-sr">{label}</span>
  </span>;
}

/** 距上一次有动静多久。 */
export function TaskAge({ task }: { task: Delegation }) {
  const t = useT();
  const [, tick] = useState(0);
  useVisibleInterval(() => tick((n) => n + 1), 30_000);
  const last = task.events[task.events.length - 1];
  return last ? <span className="task-age">{fmtShortAgo(last.createdAt, t)}</span> : null;
}

// 原生 maxLength 会静默截断粘贴内容，还会把一个增补字符算两次。按宿主的字符数校验。
function tooLong(text: string) {
  if (text.length <= 16384) return false;
  const trimmed = text.trim();
  return trimmed.length > 32768 || Array.from(trimmed).length > 16384;
}

/** 答复、补充、退回修改共用的输入框。列表和详情写的是同一份草稿。 */
export function TaskField({ kind, actions }: { kind: "answer" | "add" | "revise"; actions: TaskActions }) {
  const { delegation: t } = useT();
  const { body, setBody, busy, act } = actions;
  const label = kind === "answer" ? t.answer : kind === "add" ? t.add : t.reason;
  const action = kind === "answer" ? t.send : kind === "add" ? t.supplement : t.revise;
  const invalid = tooLong(body);
  const send = () => { if (!busy && !invalid && body.trim()) void act(kind === "revise" ? "revise" : "answer"); };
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
