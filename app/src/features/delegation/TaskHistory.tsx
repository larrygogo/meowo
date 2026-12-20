import { useEffect, useState } from "react";
import { agentName, delegationHistory, type AgentDescriptor } from "../../api";
import type { Delegation } from "../../generated/contracts/Delegation";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";

type TaskProps = { task: Delegation; onSelect: (id: number) => void };

// 主会话核对后的任务与用户主动验收共用终态，展示时按操作来源区分。
export function taskState(task: Delegation, t: ReturnType<typeof useT>["delegation"]) {
  return task.state === "accepted" && task.events.some((e) => e.kind === "complete")
    ? t.completed : t.state[task.state];
}

// 历史和当前任务都按实际派发时保存的模型显示，不能套用当前主会话的选择。
type Identity = { task: Delegation; agents: AgentDescriptor[] | null };

export function TaskIdentity({ task, agents }: Identity) {
  const { delegation: t } = useT();
  const agent = agentName(agents ?? [], task.provider);
  return <div className="delegation-note">
    {agent} · {task.model ?? t.unknownModel} · {task.workspaceWrite ? t.writeAccess : t.readAccess}
  </div>;
}

export function TaskEvents({ task, onSelect }: TaskProps) {
  const { locale, delegation: t } = useT();
  return (
    <ol className="delegation-events">
      {[...task.events].reverse().map((event) => {
        const { id, dispatchId, kind, version, createdAt, delivery, body, evidence, targetId } = event;
        const direct = kind === "answer" && event.senderId === targetId;
        // 只翻译宿主结算的状态。用户输入即使碰巧等于原因码，也要原样保留。
        const text = kind === "failure" || kind === "idle" ? formatBackendError(body, locale) : body;
        const date = new Date(createdAt);
        return (
          <li key={id} data-kind={kind}>
            <div className="delegation-event-head">
              <strong>{direct ? t.childInput : t.event[kind]}</strong>
              <span>{t.version(version)}</span>
              {t.delivery[delivery] && <span data-delivery={delivery}>{t.delivery[delivery]}</span>}
              <time dateTime={date.toISOString()}>{date.toLocaleString(locale, { dateStyle: "short", timeStyle: "short" })}</time>
            </div>
            {body && <div className="delegation-text">{text}</div>}
            {evidence && <div className="delegation-evidence">{evidence}</div>}
            {kind === "request" && targetId !== null && dispatchId !== task.dispatchId &&
              <button type="button" className="btn-secondary" onClick={() => onSelect(targetId)}>{t.previous}</button>}
          </li>
        );
      })}
    </ol>
  );
}

// 旧任务只读，按需加载。历史里只能导航到原会话，不能对当前指派发操作。
export function TaskHistory({ task, onSelect, agents }: TaskProps & Identity) {
  const { locale, delegation: t } = useT();
  const [items, setItems] = useState<Delegation[]>();
  const [error, setError] = useState("");
  useEffect(() => {
    let active = true;
    void delegationHistory(task.parentId)
      .then((list) => { if (active) setItems(list.filter((item) => item.taskId !== task.taskId)); })
      .catch((e) => { if (active) setError(formatBackendError(e, locale)); });
    return () => { active = false; };
  }, [task.parentId, task.taskId, locale]);
  if (error) return <div role="alert">{error}</div>;
  if (!items) return <span className="chat-model-spinner" aria-hidden="true" />;
  if (!items.length) return <div className="delegation-note">{t.empty}</div>;
  return <>{items.map((item) => {
    const childId = item.childId;
    return <details key={item.taskId}>
      <summary><span>{item.goal}</span> · {taskState(item, t)}</summary>
      <TaskIdentity task={item} agents={agents} />
      {childId !== null && <button type="button" className="btn-secondary" onClick={() => onSelect(childId)}>{t.child}</button>}
      <TaskEvents task={item} onSelect={onSelect} />
    </details>;
  })}</>;
}
