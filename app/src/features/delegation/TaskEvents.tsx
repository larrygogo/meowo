import { agentName, type AgentDescriptor } from "../../api";
import type { Delegation } from "../../generated/contracts/Delegation";
import type { DelegationEvent } from "../../generated/contracts/DelegationEvent";
import { useT } from "../../i18n";
import type { Dict } from "../../i18n/zh";
import { formatBackendError } from "../../i18n/errors";

// 主会话核对后的任务与用户主动验收共用终态，展示时按操作来源区分。
// 任务在跑、会话却停在审批或提问上时，说清是在等人。
export function taskState(task: Delegation, t: Dict, awaiting?: ReadonlySet<number>) {
  const words = t.delegation;
  if (task.state === "accepted" && task.events.some((e) => e.kind === "complete")) return words.completed;
  if (task.state === "running" && task.childId !== null && awaiting?.has(task.childId)) return t.vocab.request.blocked;
  return words.state[task.state];
}

// 只翻译宿主结算的状态。用户输入即使碰巧等于原因码，也要原样保留。
export function eventText({ kind, body }: DelegationEvent, locale: Dict["locale"]) {
  return kind === "failure" || kind === "idle" ? formatBackendError(body, locale) : body;
}

// 历史和当前任务都按实际派发时保存的模型显示，不能套用当前主会话的选择。
export function TaskIdentity({ task, agents }: { task: Delegation; agents: AgentDescriptor[] | null }) {
  const { delegation: t } = useT();
  const agent = agentName(agents ?? [], task.provider);
  return <div className="delegation-note">
    {agent} · {task.model ?? t.unknownModel} · {task.workspaceWrite ? t.writeAccess : t.readAccess}
  </div>;
}

export function TaskEvents({ task, onSelect }: { task: Delegation; onSelect: (id: number) => void }) {
  const { locale, delegation: t } = useT();
  return (
    <ol className="delegation-events">
      {[...task.events].reverse().map((event) => {
        const { id, dispatchId, kind, version, createdAt, delivery, body, evidence, targetId } = event;
        const direct = kind === "answer" && event.senderId === targetId;
        const date = new Date(createdAt);
        return (
          <li key={id} data-kind={kind}>
            <div className="delegation-event-head">
              <strong>{direct ? t.childInput : t.event[kind]}</strong>
              <span>{t.version(version)}</span>
              {t.delivery[delivery] && <span data-delivery={delivery}>{t.delivery[delivery]}</span>}
              <time dateTime={date.toISOString()}>{date.toLocaleString(locale, { dateStyle: "short", timeStyle: "short" })}</time>
            </div>
            {body && <div className="delegation-text">{eventText(event, locale)}</div>}
            {evidence && <div className="delegation-evidence">{evidence}</div>}
            {kind === "request" && targetId !== null && dispatchId !== task.dispatchId &&
              <button type="button" className="btn-secondary" onClick={() => onSelect(targetId)}>{t.previous}</button>}
          </li>
        );
      })}
    </ol>
  );
}
