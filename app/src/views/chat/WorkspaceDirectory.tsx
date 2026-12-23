/// 侧栏「工作区」页签（对照 Kimi Code 的 WorkspaceDirectory）：一行一个工作区，合上的文件夹
/// 图标 + 名称，下面一行是路径；点一下就在这个工作区新建会话，悬停出现「⋯」，右键出同一个菜单。
///
/// 工作区有两种：会话用过的文件夹（recent_cwds，最近用过的在前），和在 Meowo 里新建、挂了若干文件夹的
/// 虚拟工作区（workspaces.ts，任务 20261205-virtual-workspace）。文件夹工作区没有可改的记录，不给重命名；
/// 虚拟工作区菜单里多一项「编辑工作区…」（改名、增删文件夹）。其余菜单项两种一样：
/// 只看这个工作区的会话（切回进行中并按它筛选）、打开文件夹（桌面）、从列表中移除（用户要求，
/// 2026-11-09：只是不显示，磁盘不动；之后又在这里开会话会自动回来，见 hide_workspace）。

import { useEffect, useState, type MouseEvent as ReactMouseEvent, type ReactNode } from "react";
import { useT } from "../../i18n";
import { hideWorkspace, openNewSessionWindow, openProjectDir, pinWorkspace, restoreWorkspace } from "../../api";
import { remoteUi } from "../../remoteMode";
import { pathKey } from "../../paths";
import { openWorkspaceEditor, useWorkspaces, workspaceOf } from "../../workspaces";
import { useMenuPopup } from "../menu";
import { Icon } from "../../icons/Icon";
import { icFolderPlus } from "../../icons/glyphs.chat";
import { icFolder, icFolders, icMore, icPin } from "../../icons/glyphs";

/// 工作区菜单：工作区页签的目录行与会话列表的分组头共用。「⋯」按钮在按钮下方打开，右键
/// 在鼠标处打开（对照 Kimi 的 onContextmenu）。关闭（点外 / Esc / 滚动）走 useMenuPopup 的
/// useDismissable，与其它弹层同一套。
export function useWorkspaceMenu(
  cwd: string | null,
  onFilter: ((cwd: string) => void) | null,
  onHide: ((cwd: string) => void) | null = null,
  /// 固定常用工作区：pinned 为当前是否固定；null = 这里不给固定入口。
  pin: { pinned: boolean; onChange?: () => void } | null = null,
  /// 会话列表分组头：组里的会话全部标记完成（目录随之移出进行中列表）。
  onMarkAllDone: (() => void) | null = null,
) {
  const t = useT();
  useWorkspaces();
  const virtual = workspaceOf(cwd);
  const { open, setOpen, pos, ref, btnRef, menuRef, toggle, onKeyDown } = useMenuPopup({});
  // 右键打开时的鼠标位置；null = 从「⋯」按钮打开，用 hook 按按钮算的坐标。
  const [at, setAt] = useState<{ x: number; y: number } | null>(null);
  const create = () => { if (cwd) void openNewSessionWindow({ cwd }).catch(() => {}); };
  const pick = (action: () => void) => { setOpen(false); action(); };
  const onContextMenu = (event: ReactMouseEvent) => {
    if (!cwd) return;
    event.preventDefault();
    event.stopPropagation();
    // 菜单约 220×130，贴着窗口右缘 / 底边时往回收，不被裁掉。
    setAt({ x: Math.min(event.clientX, window.innerWidth - 228), y: Math.min(event.clientY, window.innerHeight - 140) });
    setOpen(true);
  };
  const render = (button: ReactNode | null) => (
    <div className="dd chat-ws-menu" ref={ref} onKeyDown={onKeyDown} onClick={(event) => event.stopPropagation()}>
      {button && (
        <button
          ref={btnRef}
          type="button"
          className="chat-sidebar-item-menu"
          aria-label={t.chat.wsOptions}
          data-tip={t.chat.wsOptions}
          aria-haspopup="menu"
          aria-expanded={open}
          onClick={() => { setAt(null); toggle(); }}
        >{button}</button>
      )}
      {open && cwd && (
        <div
          className="dd-menu"
          role="menu"
          ref={menuRef}
          style={at ? { position: "fixed", left: Math.max(6, at.x), top: Math.max(6, at.y) } : { position: "fixed", top: pos.top, bottom: pos.bottom, right: pos.right }}
        >
          <button type="button" role="menuitem" className="dd-item" onClick={() => pick(create)}>{t.chat.wsNewHere}</button>
          {pin && (
            <button
              type="button"
              role="menuitem"
              className="dd-item"
              data-tip={pin.pinned ? undefined : t.chat.wsPinTip}
              onClick={() => pick(() => void pinWorkspace(cwd, !pin.pinned).then(() => pin.onChange?.()).catch(() => {}))}
            >{pin.pinned ? t.chat.wsUnpin : t.chat.wsPin}</button>
          )}
          {onFilter && (
            <button type="button" role="menuitem" className="dd-item" onClick={() => pick(() => onFilter(cwd))}>{t.chat.wsShowSessions}</button>
          )}
          {virtual && (
            <button type="button" role="menuitem" className="dd-item" onClick={() => pick(() => openWorkspaceEditor({ hub: virtual.hub }))}>{t.chat.wsEdit}</button>
          )}
          {/* 虚拟工作区的中枢目录里只有 Meowo 写的说明文件，打开它没有用处。 */}
          {!remoteUi() && !virtual && (
            <button type="button" role="menuitem" className="dd-item" onClick={() => pick(() => void openProjectDir(cwd).catch(() => {}))}>{t.sticker.openProjectDir}</button>
          )}
          {onMarkAllDone && (
            <button type="button" role="menuitem" className="dd-item" data-tip={t.chat.wsMarkAllDoneTip} onClick={() => pick(onMarkAllDone)}>{t.chat.wsMarkAllDone}</button>
          )}
          {onHide && (
            <button type="button" role="menuitem" className="dd-item" data-tip={t.chat.wsHideTip} onClick={() => pick(() => onHide(cwd))}>{t.chat.wsHide}</button>
          )}
        </div>
      )}
    </div>
  );
  return { open, onContextMenu, render };
}

const MORE = <Icon glyph={icMore} size={14} />;
// 手机「工作区」页签每行的 ⋯ 是工作区菜单的唯一入口，放到 20（2026-12-07 用户真机截图说按钮小）。
const MORE_TOUCH = <Icon glyph={icMore} size={20} />;

function WorkspaceRow({ cwd, label, pinned, onFilter, onHide, onPinChange }: {
  cwd: string;
  label: string;
  pinned: boolean;
  onFilter: (cwd: string) => void;
  onHide: (cwd: string) => void;
  onPinChange?: () => void;
}) {
  const t = useT();
  const menu = useWorkspaceMenu(cwd, onFilter, onHide, { pinned, onChange: onPinChange });
  const virtual = workspaceOf(cwd);
  const create = () => void openNewSessionWindow({ cwd }).catch(() => {});
  return (
    <div
      className={"chat-ws-dir" + (menu.open ? " is-menu-open" : "")}
      role="button"
      tabIndex={0}
      onClick={create}
      onContextMenu={menu.onContextMenu}
      onKeyDown={(event) => {
        if (event.target !== event.currentTarget || (event.key !== "Enter" && event.key !== " ")) return;
        event.preventDefault();
        create();
      }}
    >
      <div className="chat-ws-dir-row">
        {/* 这一页只列工作区：图标同新建页、侧栏分组头的工作区（叠起的两个文件夹）。 */}
        <Icon glyph={virtual ? icFolders : icFolder} size={16} className="chat-ws-dir-icon" />
        <span className="chat-ws-dir-name">{label}</span>
        {pinned && <span className="chat-ws-dir-pin" role="img" aria-label={t.chat.wsPinned} data-tip={t.chat.wsPinned}><Icon glyph={icPin} size={12} /></span>}
      </div>
      {/* 页签只列 Meowo 里建的工作区（D10）：副标题是文件夹数，挂了哪些文件夹进 tip。 */}
      {virtual && <div className="chat-ws-dir-sub" data-tip={virtual.dirs.map((d) => d.path).join("\n")}>{t.chat.wsFolderCount(virtual.dirs.length)}</div>}
      {/* 「⋯」：点它不触发整行的新建会话。 */}
      <div className="chat-ws-dir-act">{menu.render(remoteUi() ? MORE_TOUCH : MORE)}</div>
    </div>
  );
}

/// 页签顶上直接摆「新建工作区…」，不收进菜单（2026-12-06：「我没有看到可以新建工作区的地方」）。
/// 只有在 Meowo 里新建的才叫工作区，文件夹不算（同日用户定），所以这里不再有「打开文件夹…」：
/// 在文件夹里开会话走新建会话页。手机同样一行，新建用同一个编辑表单、加文件夹走逐级浏览。
function AddWorkspaceButton() {
  const t = useT();
  const createVirtual = () => openWorkspaceEditor({ hub: null, onSaved: (ws) => void openNewSessionWindow({ cwd: ws.hub }).catch(() => {}) });
  return (
    <button type="button" className="chat-ws-add" data-testid="ws-add-virtual" onClick={createVirtual}>
      <Icon glyph={icFolderPlus} size={16} />
      <span>{t.chat.wsCreate}</span>
    </button>
  );
}

export function WorkspaceDirectory({ options, pinned = [], onFilter, onHidden, searching = false }: {
  /// 工作区（侧栏筛选同一份清单：已按路径归一去重，同名目录带上一级消歧）。后端已把固定的排在最前。
  options: readonly { value: string; label: string }[];
  /// 固定的常用工作区（设置里的 pinned_workspaces，原样路径）：行上标图钉，菜单给「取消固定」。
  pinned?: readonly string[];
  /// 「只看这个工作区的会话」：切回进行中并按它筛选。
  onFilter: (cwd: string) => void;
  /// 移除成功后让上层重拉清单。
  onHidden?: () => void;
  /// 搜索框有关键词但没有匹配项时，使用搜索空态，避免和「还没有工作区」混淆。
  searching?: boolean;
}) {
  const t = useT();
  // 先在本地摘掉（点了立刻消失），后端失败再放回来。
  const [gone, setGone] = useState<ReadonlySet<string>>(new Set());
  const unGone = (cwd: string) => setGone((prev) => { const next = new Set(prev); next.delete(cwd); return next; });
  // 刚移除的那一个：底部撤销条 5 秒（UI 调研 shell #15：误点之后没有立即找回的办法；标记完成有 8 秒撤销，
  // 这里只是「不显示」、代价更小，5 秒够）。后端照常立刻写入，撤销时再写一次 restore，不靠延迟提交——
  // 窗口在 5 秒内关掉也不会丢掉这次移除。
  const [undo, setUndo] = useState<string | null>(null);
  useEffect(() => {
    if (!undo) return;
    const timer = window.setTimeout(() => setUndo(null), 5_000);
    return () => window.clearTimeout(timer);
  }, [undo]);
  const hide = (cwd: string) => {
    setGone((prev) => new Set(prev).add(cwd));
    setUndo(cwd);
    hideWorkspace(cwd)
      .then(() => onHidden?.())
      .catch(() => { unGone(cwd); setUndo(null); });
  };
  const restore = (cwd: string) => {
    setUndo(null);
    unGone(cwd);
    restoreWorkspace(cwd).then(() => onHidden?.()).catch(() => {});
  };
  // 只列虚拟工作区：普通文件夹不算工作区（2026-12-06 用户定），它们只在新建会话的「文件夹」一节里。
  useWorkspaces();
  const shown = options.filter((option) => !gone.has(option.value) && workspaceOf(option.value));
  const pinnedKeys = new Set(pinned.map(pathKey));
  return (
    <>
      <AddWorkspaceButton />
      {shown.length === 0
        ? <div className="chat-sidebar-empty">{searching ? t.chat.wsSearchEmpty : t.chat.wsEmpty}</div>
        : shown.map((option) => (
          <WorkspaceRow
            key={option.value}
            cwd={option.value}
            label={option.label}
            pinned={pinnedKeys.has(pathKey(option.value))}
            onFilter={onFilter}
            onHide={hide}
            onPinChange={onHidden}
          />
        ))}
      {undo && (
        <div className="chat-sidebar-error is-undo chat-ws-undo" role="status">
          <span>{t.chat.wsHidden(workspaceOf(undo)?.name ?? options.find((o) => o.value === undo)?.label ?? undo)}</span>
          <button type="button" onClick={() => restore(undo)}>{t.sticker.archiveUndo}</button>
        </div>
      )}
    </>
  );
}
