/// 标题栏贡献：会话信息栏开关、侧边面板开关（两者的状态都由 useSidePanelHost 给出）。
/// 由 ChatWindow 调 usePanelTitleItems 汇总进 ChatTitleBar 的 items（D10：标题栏不认识贡献者）。
/// JSX 逐字搬自 ChatTitleBar，类名、DOM 结构、条件、文案不变。
import { useT } from "../../i18n";
import { Icon, type IconSize } from "../../icons/Icon";
import { icList, icSidebarRight } from "../../icons/glyphs.chat";
import { remoteUi } from "../../remoteMode";
import { tipWithKeys } from "../../views/chat/WindowModals";
import { titleCollapse } from "../titleBar/titleOverflow";
import type { ToolbarItem } from "../toolbarSlot/types";

type T = ReturnType<typeof useT>;

const infoIcon = (size: IconSize) => <Icon glyph={icList} size={size} />;

/** 侧边面板对标题栏的贡献：会话信息栏开关、事项进展开关、面板开关。 */
export function usePanelTitleItems({ info = null, cwd, panelOpen, onTogglePanel, panelAgentBusy = false, panelWaiting = null, itemProgress = null }: {
  /** 会话信息栏开关（面板收起时才有，同 Kimi Code 的「显示 / 隐藏会话信息」）。 */
  info?: { open: boolean; onToggle: () => void } | null;
  cwd: string | null;
  panelOpen: boolean;
  onTogglePanel: () => void;
  panelAgentBusy?: boolean;
  panelWaiting?: "browser" | "tasks" | null;
  /** 当前会话归属事项时的「进展」入口（普通问答无计划/台账时保持轻静）。 */
  itemProgress?: { open: boolean; badge?: string | null; onToggle: () => void } | null;
}): ToolbarItem[] {
  const t = useT();
  return [
    itemProgressTitleItem({ itemProgress, t }),
    sessionInfoTitleItem({ info, t }),
    panelToggleTitleItem({ cwd, panelOpen, onTogglePanel, panelAgentBusy, panelWaiting, t }),
  ];
}

export function itemProgressTitleItem({ itemProgress, t }: { itemProgress: { open: boolean; badge?: string | null; onToggle: () => void } | null; t: T }): ToolbarItem {
  return {
    id: "item-progress",
    group: "4_view",
    order: 15,
    when: !!itemProgress,
    // 手机竖屏保留在顶栏（同「改动」胶囊），不因窄屏被收进 ⋯ 菜单导致找不到「进展」入口。
    collapse: remoteUi() ? null : titleCollapse("info"),
    render: () => itemProgress && (
      <button
        type="button"
        className={"chat-todo-btn chat-item-progress-btn" + (itemProgress.open ? " is-active" : "")}
        data-tip={t.items.tabTip}
        aria-label={t.items.tabLabel}
        aria-pressed={itemProgress.open}
        data-testid="title-item-progress-btn"
        onClick={itemProgress.onToggle}
      >
        {infoIcon(14)}
        <span className="chat-item-progress-label">{t.items.tabLabel}</span>
        {itemProgress.badge && <span className="chat-item-progress-badge">{itemProgress.badge}</span>}
      </button>
    ),
    menu: () => (itemProgress ? [{ key: "item-progress", label: t.items.tabLabel, icon: infoIcon(14), onClick: itemProgress.onToggle }] : []),
  };
}

/** 会话信息栏开关（面板收起时才有，同 Kimi Code 的「显示 / 隐藏会话信息」）。 */
export function sessionInfoTitleItem({ info, t }: { info: { open: boolean; onToggle: () => void } | null; t: T }): ToolbarItem {
  return {
    id: "info",
    group: "4_view",
    order: 20,
    when: !!info,
    collapse: titleCollapse("info"),
    render: () => info && (
      <button
        type="button"
        className={"chat-todo-btn chat-info-toggle" + (info.open ? " is-active" : "")}
        data-tip={info.open ? t.chat.sessionInfoHide : t.chat.sessionInfoShow}
        aria-label={info.open ? t.chat.sessionInfoHide : t.chat.sessionInfoShow}
        aria-pressed={info.open}
        onClick={info.onToggle}
      >
        {infoIcon(16)}
      </button>
    ),
    menu: () => (info ? [{ key: "info", label: info.open ? t.chat.sessionInfoHide : t.chat.sessionInfoShow, icon: infoIcon(14), onClick: info.onToggle }] : []),
  };
}

/** 侧边面板（文件 / 改动停靠面板）开合，回到上次看的页签；不是仓库就只有文件页。
 *  远程不放行文件页，面板只能经改动入口打开。永不收（collapse=null）。 */
export function panelToggleTitleItem({ cwd, panelOpen, onTogglePanel, panelAgentBusy, panelWaiting, t }: {
  cwd: string | null;
  panelOpen: boolean;
  onTogglePanel: () => void;
  /** 面板收起着，但 agent 正在操作这个会话的面板浏览器：开关上亮一个点（同 Kimi Code）。 */
  panelAgentBusy: boolean;
  /** 面板收起时，里面的网页在等用户答复权限请求，或有子任务待处理。 */
  panelWaiting: "browser" | "tasks" | null;
  t: T;
}): ToolbarItem {
  const waiting = panelWaiting === "browser" ? t.chat.browserPermissionWaiting : panelWaiting === "tasks" ? t.delegation.pendingTip : null;
  const label = waiting ? `${waiting} · ${t.chat.togglePanel}` : panelAgentBusy ? `${t.chat.browserAgentBusyTip} · ${t.chat.togglePanel}` : t.chat.togglePanel;
  return {
    id: "panel",
    group: "4_view",
    order: 30,
    when: !remoteUi() && !!cwd,
    collapse: null,
    render: () => (
      <button
        type="button"
        className={"chat-todo-btn chat-panel-toggle" + (panelOpen ? " is-active" : "")}
        data-tip={tipWithKeys(label, "Ctrl+Shift+B")}
        aria-label={label}
        aria-pressed={panelOpen}
        onClick={onTogglePanel}
      >
        <Icon glyph={icSidebarRight} size={16} />
        {panelWaiting
          ? <span className="chat-panel-waiting-dot" aria-hidden="true" />
          : panelAgentBusy && <span className="chat-panel-agent-dot" aria-hidden="true" />}
      </button>
    ),
  };
}
