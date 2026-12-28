import { useEffect, useRef } from "react";
import type { Delegation } from "../../generated/contracts/Delegation";
import { useT } from "../../i18n";
import type { Dict } from "../../i18n/zh";
import { TaskDetail } from "./TaskDetail";
import { TaskList } from "./TaskRows";
import { taskName } from "./taskList";
import type { SessionTasks } from "./useSessionTasks";
import "./delegation.css";

/** 重派的请求写进主会话输入框，由用户自己发出。 */
export const reassignWith = (insert: (text: string) => void, { delegation: t }: Dict) =>
  (item: Delegation) => insert(t.reassignPrompt(item.number, taskName(item.goal)));

/** 执行者的列表和详情。右侧面板与手机整页共用。 */
export function TasksPanel({ tasks, selected, onSelect, onInsertPrompt }: {
  tasks: SessionTasks | null;
  /** 正在看的任务。null 为列表。 */
  selected: string | null;
  onSelect: (taskId: string | null) => void;
  /** 把一句话写进主会话输入框。 */
  onInsertPrompt: ((text: string) => void) | null;
}) {
  const t = useT();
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
  const reassign = onInsertPrompt && reassignWith(onInsertPrompt, t);
  return <div className="tasks-panel" ref={root}>
    {tasks?.loading && tasks.all.length === 0
      ? <p className="side-panel-empty" role="status">{t.chat.loadingConversation}</p>
      : !tasks ? <p className="side-panel-empty">{t.delegation.none}</p>
        : task ? <TaskDetail key={task.taskId} task={task} tasks={tasks} onBack={() => go(null)} onReassign={reassign} onSelectNext={go} />
          : <TaskList tasks={tasks} onSelect={go} onReassign={reassign} />}
  </div>;
}
