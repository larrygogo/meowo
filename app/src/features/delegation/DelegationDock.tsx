import type { Dict } from "../../i18n/zh";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icChevronLeft, icFolderTree } from "../../icons/glyphs.chat";
import { taskState } from "./TaskEvents";
import { taskName } from "./taskList";
import type { SessionTasks } from "./useSessionTasks";
import "./delegation.css";

export type TasksLink = {
  /** 右侧面板正显示子任务。 */
  shown: boolean;
  /** 打开或切到子任务。面板用不了（目录已删）时为 null。 */
  onToggle: (() => void) | null;
};

function overview({ groups }: SessionTasks, t: Dict["delegation"]) {
  const running = groups.running > 0 && t.running(groups.running);
  const pending = groups.pending.length > 0 && <span className="delegation-pending">{t.pending(groups.pending.length)}</span>;
  if (running || pending) return <>{running}{running && pending && " · "}{pending}</>;
  return groups.rest.length > 0 ? t.open(groups.rest.length) : t.allEnded;
}

/** 输入框上方的一行概况。任务的内容和操作都在右侧面板。 */
export function DelegationDock({ tasks, link, coordinator }: {
  tasks: SessionTasks | null; link: TasksLink; coordinator: boolean;
}) {
  const dict = useT();
  const t = dict.delegation;
  if (!tasks && !coordinator) return null;
  const own = tasks?.worker ? tasks.all[0] : null;
  const blocked = tasks?.all.some((task) => task.deliveryBlocked === "delegation/profile");
  return <div className="delegation-dock" data-delegation-view={own ? "child" : "parent"}>
    <div className="delegation-strip">
      {coordinator && <span className="delegation-tag" data-tip={t.coordinateTip}>{t.coordinator}</span>}
      {tasks && <button type="button" className="delegation-trigger btn-ghost" aria-pressed={link.shown}
        disabled={!link.onToggle} onClick={() => link.onToggle?.()}>
        <Icon glyph={icFolderTree} size={14} />
        {own ? <>
          <span className="delegation-name">{taskName(own.goal)}</span>
          <span className="delegation-state" data-state={own.state} role="status">{taskState(own, dict)}</span>
        </> : <>
          <span className="delegation-name">{t.title}</span>
          <span className="delegation-overview" role="status">{overview(tasks, t)}</span>
        </>}
      </button>}
      {own && <button type="button" className="delegation-link btn-ghost" onClick={() => tasks?.onSelectSession(own.parentId)}>
        <Icon glyph={icChevronLeft} size={14} />{t.parent}
      </button>}
    </div>
    {blocked && <div className="delegation-blocked" role="status">{t.profileBlocked}</div>}
  </div>;
}
