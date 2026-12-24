import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icChevronLeft, icFolderTree } from "../../icons/glyphs.chat";
import { taskState } from "./TaskEvents";
import { taskName } from "./taskList";
import type { SessionTasks } from "./useSessionTasks";
import "./delegation.css";

export type TasksLink = {
  /** 右侧面板正显示执行者。 */
  shown: boolean;
  /** 打开或收起。面板用不了（目录已删、手机）时为 null。 */
  onToggle: (() => void) | null;
  /** 打开某一件的详情。 */
  onOpen: ((taskId: string) => void) | null;
};

/** 执行者自己的会话在输入框上方留一行：做的是哪件、怎么回主会话。 */
export function DelegationDock({ tasks, link, coordinator }: {
  tasks: SessionTasks | null; link: TasksLink; coordinator: boolean;
}) {
  const dict = useT();
  const t = dict.delegation;
  const own = tasks?.worker ? tasks.all[0] : null;
  if (!own && !coordinator) return null;
  return <div className="delegation-dock">
    <div className="delegation-strip">
      {coordinator && <span className="delegation-tag" data-tip={t.coordinateTip}>{t.coordinator}</span>}
      {own && <>
        <button type="button" className="delegation-trigger btn-ghost" aria-pressed={link.shown}
          disabled={!link.onToggle} onClick={() => link.onToggle?.()}>
          <Icon glyph={icFolderTree} size={14} />
          <span className="delegation-name">{taskName(own.goal)}</span>
          <span className="delegation-state" data-state={own.state} role="status">{taskState(own, dict)}</span>
        </button>
        <button type="button" className="delegation-link btn-ghost" onClick={() => tasks?.onSelectSession(own.parentId)}>
          <Icon glyph={icChevronLeft} size={14} />{t.parent}
        </button>
      </>}
    </div>
    {own?.deliveryBlocked === "delegation/profile" && <div className="delegation-blocked" role="status">{t.profileBlocked}</div>}
  </div>;
}
