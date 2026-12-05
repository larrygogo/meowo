/// 侧栏「工作区」页签（对照 Kimi Code 的 WorkspaceDirectory）：一行一个工作区，合上的文件夹
/// 图标 + 名称，下面一行是路径；点一下就在这个工作区新建会话，悬停出现「⋯」，右键出同一个菜单。
///
/// 工作区有两种：会话用过的文件夹（recent_cwds，最近用过的在前），和在 Meowo 里新建、挂了若干文件夹的
/// 虚拟工作区（workspaces.ts，任务 20261205-virtual-workspace）。文件夹工作区没有可改的记录，不给重命名；
/// 虚拟工作区菜单里多一项「编辑工作区…」（改名、增删文件夹）。其余菜单项两种一样：
/// 只看这个工作区的会话（切回进行中并按它筛选）、打开文件夹（桌面）、从列表中移除（用户要求，
/// 2026-11-09：只是不显示，磁盘不动；之后又在这里开会话会自动回来，见 hide_workspace）。

import { useEffect, useState, type MouseEvent as ReactMouseEvent, type ReactNode } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { useT } from "../../i18n";
import { hideWorkspace, openNewSessionWindow, openProjectDir, pinWorkspace, restoreWorkspace } from "../../api";
import { remoteUi } from "../../remoteMode";
import { pathKey, tildePath } from "../../paths";
import { openWorkspaceEditor, useWorkspaces, workspaceOf } from "../../workspaces";
import { useMenuPopup } from "../menu";
import { Icon } from "../../icons/Icon";
import { icFolderPlus } from "../../icons/glyphs.chat";
import { icFolder, icMore, icPin } from "../../icons/glyphs";

/// 工作区菜单：工作区页签的目录行与会话列表的分组头共用。「⋯」按钮在按钮下方打开，右键
/// 在鼠标处打开（对照 Kimi 的 onContextmenu）。关闭（点外 / Esc / 滚动）走 useMenuPopup 的
/// useDismissable，与其它弹层同一套。
export function useWorkspaceMenu(
  cwd: string | null,
  onFilter: ((cwd: string) => void) | null,
  onHide: ((cwd: string) => void) | null = null,
  /// 固定常用工作区：pinned 为当前是否固定；null = 这里不给固定入口。
  pin: { pinned: boolean; onChange?: () => void } | null = null,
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
          {virtual && !remoteUi() && (
            <button type="button" role="menuitem" className="dd-item" onClick={() => pick(() => openWorkspaceEditor({ hub: virtual.hub }))}>{t.chat.wsEdit}</button>
          )}
          {/* 虚拟工作区的中枢目录里只有 Meowo 写的说明文件，打开它没有用处。 */}
          {!remoteUi() && !virtual && (
            <button type="button" role="menuitem" className="dd-item" onClick={() => pick(() => void openProjectDir(cwd).catch(() => {}))}>{t.sticker.openProjectDir}</button>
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
        <Icon glyph={icFolder} size={16} className="chat-ws-dir-icon" />
        <span className="chat-ws-dir-name">{label}</span>
        {pinned && <span className="chat-ws-dir-pin" role="img" aria-label={t.chat.wsPinned} data-tip={t.chat.wsPinned}><Icon glyph={icPin} size={12} /></span>}
      </div>
      {/* 尾部优先：同一 monorepo 下有区分度的是路径末尾（shell #10）。path-tail 用 rtl 让省略号落在开头，
          bdi 保住路径本身的书写顺序；完整路径进 tip。 */}
      {virtual
        ? <div className="chat-ws-dir-sub" data-tip={virtual.dirs.map((d) => d.path).join("\n")}>{t.chat.wsFolderCount(virtual.dirs.length)}</div>
        : <div className="chat-ws-dir-sub path-tail" data-tip={cwd}><bdi>{tildePath(cwd)}</bdi></div>}
      {/* 「⋯」：点它不触发整行的新建会话。 */}
      <div className="chat-ws-dir-act">{menu.render(MORE)}</div>
    </div>
  );
}

/// 「打开文件夹…」（对照 Kimi 的 addWorkspace）：没开过会话的文件夹在这个页签里没有入口。桌面弹系统
/// 目录框、选好直接进新建会话页（预填它）；手机弹不出系统目录框，打开新建会话面板，用它的逐级目录浏览选。
async function addFolderWorkspace() {
  if (remoteUi()) {
    void openNewSessionWindow().catch(() => {});
    return;
  }
  const picked = await open({ directory: true }).catch(() => null);
  if (typeof picked === "string") void openNewSessionWindow({ cwd: picked }).catch(() => {});
}

/// 「添加工作区…」：桌面给两条路——新建虚拟工作区（起名字、挂多个文件夹），或照旧直接打开一个文件夹。
/// 手机本期不做新建虚拟工作区（任务 SPEC「不做」），点了照旧走新建会话面板。
function AddWorkspaceButton() {
  const t = useT();
  const { open: menuOpen, setOpen, pos, ref, btnRef, menuRef, toggle, onKeyDown } = useMenuPopup({ align: "left" });
  if (remoteUi()) {
    return (
      <button type="button" className="chat-ws-add" onClick={() => void addFolderWorkspace()}>
        <Icon glyph={icFolderPlus} size={16} />
        <span>{t.chat.wsAdd}</span>
      </button>
    );
  }
  const pick = (action: () => void) => { setOpen(false); action(); };
  return (
    <div className="dd chat-ws-add-wrap" ref={ref} onKeyDown={onKeyDown}>
      <button ref={btnRef} type="button" className="chat-ws-add" aria-haspopup="menu" aria-expanded={menuOpen} data-testid="ws-add" onClick={toggle}>
        <Icon glyph={icFolderPlus} size={16} />
        <span>{t.chat.wsAdd}</span>
      </button>
      {menuOpen && (
        <div className="dd-menu" role="menu" ref={menuRef} style={{ position: "fixed", top: pos.top, bottom: pos.bottom, left: pos.left }}>
          <button
            type="button"
            role="menuitem"
            className="dd-item"
            data-testid="ws-add-virtual"
            onClick={() => pick(() => openWorkspaceEditor({ hub: null, onSaved: (ws) => void openNewSessionWindow({ cwd: ws.hub }).catch(() => {}) }))}
          >{t.chat.wsCreate}</button>
          <button type="button" role="menuitem" className="dd-item" onClick={() => pick(() => void addFolderWorkspace())}>{t.chat.wsOpenFolder}</button>
        </div>
      )}
    </div>
  );
}

export function WorkspaceDirectory({ options, pinned = [], onFilter, onHidden }: {
  /// 工作区（侧栏筛选同一份清单：已按路径归一去重，同名目录带上一级消歧）。后端已把固定的排在最前。
  options: readonly { value: string; label: string }[];
  /// 固定的常用工作区（设置里的 pinned_workspaces，原样路径）：行上标图钉，菜单给「取消固定」。
  pinned?: readonly string[];
  /// 「只看这个工作区的会话」：切回进行中并按它筛选。
  onFilter: (cwd: string) => void;
  /// 移除成功后让上层重拉清单。
  onHidden?: () => void;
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
  const shown = options.filter((option) => !gone.has(option.value));
  const pinnedKeys = new Set(pinned.map(pathKey));
  return (
    <>
      <AddWorkspaceButton />
      {shown.length === 0
        ? <div className="chat-sidebar-empty">{t.chat.wsEmpty}</div>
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
