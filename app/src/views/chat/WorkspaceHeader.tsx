import { memo, type ReactNode } from "react";
import { useT } from "../../i18n";
import { folderName } from "../../paths";
import { openProjectDir, openNewSessionWindow } from "../../api";
import { remoteUi } from "../../remoteMode";
import { useWorkspaceMenu } from "./WorkspaceDirectory";
import { useWorkspaces, workspaceOf } from "../../workspaces";
import { Icon } from "../../icons/Icon";
import { icCircleCheck, icFolder, icMore, icPin, icPlus } from "../../icons/glyphs";

/// 工作区分组头（对照 Kimi 的 WorkspaceHome）：工作区名 + 主目录 +
/// 操作入口（打开目录、新建会话）。
export const WorkspaceHeader = memo(function WorkspaceHeader({ cwd, label, attention = 0, folded, onToggle, leading, summary, trailing, onFilter, onMarkAllDone, pinned = false }: {
  cwd: string | null;
  /// 不按路径取名的组（「其他会话」）用的组名。
  label?: string;
  /// 组内会话数。对照 Kimi 的分组头不显示，调用方仍传着，留作以后的读屏标签。
  count: number;
  /// 组内待处理（审批/提问/阻塞）的会话数，>0 时组头显示「N 项待处理」。
  attention?: number;
  folded: boolean;
  onToggle: () => void;
  leading?: ReactNode;
  /// 组名后的汇总状态点（组折起来时是这一组唯一的状态出口）。
  summary?: ReactNode;
  /// 行尾附加件（侧栏多选态的整组勾选圈）。
  trailing?: ReactNode;
  /// 右键菜单里的「只看这个工作区的会话」（侧栏的工作区筛选）。传稳定引用：组件是 memo 的。
  onFilter?: (cwd: string) => void;
  /** 组里的会话全部标记完成，这个目录随之移出进行中列表。不给就不出这个入口（已完成页签）。 */
  onMarkAllDone?: () => void;
  /// 这个工作区是否固定（设置里的 pinned_workspaces）：组名后标图钉，右键菜单给固定 / 取消固定。
  pinned?: boolean;
}) {
  const t = useT();
  // 订阅名册：组头是 memo 的，虚拟工作区改名后要自己重渲染。
  useWorkspaces();
  const virtual = workspaceOf(cwd);
  const name = folderName(cwd);
  // 虚拟工作区的提示列出它挂的文件夹（中枢目录路径对用户没有意义）。
  const tip = virtual ? virtual.dirs.map((d) => d.path).join("\n") : cwd ?? undefined;
  // 右键组头出工作区菜单（对照 Kimi 分组头的 onContextmenu），与工作空间页签同一个菜单。
  const menu = useWorkspaceMenu(cwd, onFilter ?? null, null, { pinned }, onMarkAllDone ?? null);
  const hasActions = !trailing && !!cwd;
  const touch = remoteUi();
  return (
    <div className={"chat-workspace-head" + (menu.open ? " is-menu-open" : "") + (hasActions ? " has-actions" : "")} onContextMenu={menu.onContextMenu}>
      <button type="button" className="chat-sidebar-group-head" aria-expanded={!folded} data-tip={tip} onClick={onToggle}>
        {leading}
        <span className="chat-workspace-name">{label ?? (name || t.chat.sidebarNoDir)}</span>
        {pinned && <span className="chat-workspace-pin" role="img" aria-label={t.chat.wsPinned}><Icon glyph={icPin} size={12} /></span>}
        {summary}
        {attention > 0 && <span className="chat-workspace-attention">{t.chat.groupAttention(attention)}</span>}
      </button>
      {hasActions && (
        <span className="chat-workspace-actions">
          {/* 触屏（手机、iPad 远程端）没有悬停：组头右侧只放一个常驻的 ⋯，点开就是右键菜单那一份
              （在这里新建会话、全部标记完成、固定、编辑、隐藏）。原来并排的 + 和 ✓ 跟小节标题的折叠、筛选
              叠在一起，右边一竖排全是没字的小图标（2026-12-07 用户：「感觉还是很丑」）。 */}
          {touch ? menu.render(<Icon glyph={icMore} size={20} />) : (<>
          {!virtual && (
            <button
              type="button"
              className="chat-workspace-action"
              aria-label={t.sticker.openProjectDir}
              data-tip={t.sticker.openProjectDir}
              onClick={(event) => {
                event.stopPropagation();
                void openProjectDir(cwd).catch(() => {});
              }}
            >
              <Icon glyph={icFolder} size={12} />
            </button>
          )}
          <button
            type="button"
            className="chat-workspace-action"
            aria-label={t.sticker.newSession}
            data-tip={t.sticker.newSession}
            onClick={(event) => {
              event.stopPropagation();
              void openNewSessionWindow({ cwd }).catch(() => {});
            }}
          >
            <Icon glyph={icPlus} size={12} />
          </button>
          {/* 悬停直接给，不只藏在右键菜单里：用户要清掉一串旧目录，右键找不到（2026-12-06）。 */}
          {onMarkAllDone && (
            <button
              type="button"
              className="chat-workspace-action"
              aria-label={t.chat.wsMarkAllDone}
              data-tip={t.chat.wsMarkAllDoneTip}
              onClick={(event) => {
                event.stopPropagation();
                onMarkAllDone();
              }}
            >
              <Icon glyph={icCircleCheck} size={12} />
            </button>
          )}
          </>)}
        </span>
      )}
      {trailing}
      {!(touch && hasActions) && menu.render(null)}
    </div>
  );
});
