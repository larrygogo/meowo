import { useEffect, useState, type ReactElement } from "react";
import { type AgentId, type AgentDescriptor, type DirListing, agentName, listSubdirectories } from "../../api";
import { folderName, normalizePath, parentSegment, pathKey, tildePath, unquotePath } from "../../paths";
import { useWorkspaces, workspaceOf } from "../../workspaces";
import { formatBackendError } from "../../i18n/errors";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icCheck, icChevronDown, icFolder, icFolders } from "../../icons/glyphs";
import { icFolderPlus } from "../../icons/glyphs.chat";
import { BottomSheet } from "./BottomSheet";
import { AgentAppIcon } from "./AgentAppIcon";

/// 手机上的新建会话页零件（2026-12-04 打样选定 A：打开就是输入框，常用的露在拇指区）。
/// 桌面的工作区下拉、Agent 胶囊在手机上换成：当前目录 + 几个最近目录一排芯片（一下点中），全部目录、
/// Agent 名字都点开底部面板，其他目录在底部面板里逐级浏览——系统目录对话框在浏览器里弹不起来。

// 虚拟工作区的中枢目录显示工作区名字（folderName 查名册），其余取末段。
const baseName = (dir: string) => folderName(dir) || dir;

/// 输入框上方一排最多放几枚快捷项目（不含打头的当前目录）。2026-12-05 用户实测：原先把 8 个最近目录
/// 全排成一行、「浏览…」压在最后，要找的目录得一路拖到底。现在全部目录从打头那枚点开，这一排只留
/// 最常用的几个；名字长时末枚露半截可横滑，但不再需要滑到底才能选。
const QUICK_CHIPS = 3;

/** 输入框上方的一排项目。打头的是当前目录（带 ▾，点开底部面板看全部），后面是几个最近目录，一下切过去。 */
export function ProjectChips({ cwd, dirs, pinned, disabled, onPick, onOpenAll }: {
  cwd: string;
  dirs: readonly string[];
  /** 固定的工作区：快捷项先放它们，再放最近用过的。 */
  pinned: readonly string[];
  disabled?: boolean;
  onPick: (dir: string) => void;
  onOpenAll: () => void;
}) {
  const t = useT();
  // 名册变了要重渲染（工作区名字、同名判断）。
  useWorkspaces();
  const current = cwd.trim() ? pathKey(cwd) : null;
  const pinnedKeys = new Set(pinned.map(pathKey));
  const others = dirs.filter((dir) => pathKey(dir) !== current);
  const quick = [...others.filter((dir) => pinnedKeys.has(pathKey(dir))), ...others.filter((dir) => !pinnedKeys.has(pathKey(dir)))].slice(0, QUICK_CHIPS);
  // 同名消歧：工作区常与它的主文件夹同名（新建时默认取第一个文件夹的名字），一排里并排两个「meowo」分不出。
  // 只有这一排里撞名时才补一段灰色小字：工作区与文件夹撞名就标「工作区」「文件夹」；两个文件夹撞名才写上一级
  // 目录（同侧栏目录下拉的消歧）。不拿上一级目录去区分工作区和文件夹：常见的上一级就叫 workspace，读着像「工作区」。
  const shown = [...(current ? [cwd] : []), ...quick];
  const hintOf = (dir: string) => {
    const same = shown.filter((other) => baseName(other) === baseName(dir));
    if (same.length < 2) return null;
    if (workspaceOf(dir)) return t.newSession.workspaceTag;
    return same.some((other) => workspaceOf(other)) ? t.newSession.folderTag : parentSegment(dir) || null;
  };
  const currentWs = current ? workspaceOf(cwd) : null;
  return (
    <div className="nsp-m-projects" role="group" aria-label={t.newSession.dir}>
      <button
        type="button"
        className={"nsp-m-chip is-current" + (current ? " is-on" : "")}
        data-testid="nsp-m-workspace"
        aria-haspopup="dialog"
        disabled={disabled}
        onClick={onOpenAll}
      >
        <Icon glyph={currentWs ? icFolders : icFolder} size={16} />
        <span>{current ? baseName(cwd) : t.newSession.chooseWorkspace}</span>
        <Icon glyph={icChevronDown} size={16} />
      </button>
      {quick.map((dir) => (
        <button key={dir} type="button" className="nsp-m-chip" disabled={disabled} onClick={() => onPick(dir)}>
          <span>{baseName(dir)}</span>
          {hintOf(dir) && <span className="nsp-m-chip-hint">{hintOf(dir)}</span>}
        </button>
      ))}
    </div>
  );
}

/** 选位置：「工作区」「文件夹」两节（固定的各自排前），名字下面一行路径（同名目录靠它分）；底部新建工作区、浏览其他目录。 */
export function WorkspaceSheet({ cwd, dirs, pinned, onPick, onBrowse, onCreate, onClose }: {
  cwd: string;
  dirs: readonly string[];
  pinned: readonly string[];
  onPick: (dir: string) => void;
  onBrowse: () => void;
  /// 新建虚拟工作区（2026-12-06 用户在手机上找不到新建）；不给就不显示。
  onCreate?: () => void;
  onClose: () => void;
}) {
  const t = useT();
  // 名册变了要重渲染（名字、文件夹数）。
  const workspaces = useWorkspaces();
  const current = cwd.trim() ? pathKey(cwd) : null;
  // 同桌面新建页：只有 Meowo 里建的叫工作区（2026-12-06 用户），分「工作区」「文件夹」两节，固定的在节内排前。
  const pinnedKeys = new Set(pinned.map(pathKey));
  const pinRank = new Map(pinned.map((dir, index) => [pathKey(dir), index]));
  const pinnedFirst = (list: readonly string[]) => [
    ...list.filter((dir) => pinnedKeys.has(pathKey(dir))).sort((a, b) => pinRank.get(pathKey(a))! - pinRank.get(pathKey(b))!),
    ...list.filter((dir) => !pinnedKeys.has(pathKey(dir))),
  ];
  // 工作区始终列全（最近目录只取前几个，久不用的工作区会被挤掉）；「从列表中移除」过的不列（后端算好 hidden）。
  const virtualDirs = pinnedFirst(workspaces.filter((ws) => !ws.hidden).map((ws) => ws.hub));
  const virtualKeys = new Set(workspaces.map((ws) => pathKey(ws.hub)));
  const folderDirs = pinnedFirst(dirs.filter((dir) => !virtualKeys.has(pathKey(dir))));
  const row = (dir: string) => {
    const active = pathKey(dir) === current;
    const virtual = workspaceOf(dir);
    return (
      <button
        key={dir}
        type="button"
        role="menuitem"
        className={"chat-model-item" + (active ? " is-active" : "")}
        onClick={() => { onClose(); if (!active) onPick(dir); }}
      >
        <span className="chat-model-icon" aria-hidden="true"><Icon glyph={virtual ? icFolders : icFolder} size={16} /></span>
        <span className="chat-model-item-text">
          <span className="chat-model-item-name">{baseName(dir)}</span>
          {virtual
            ? <span className="chat-model-item-desc">{t.chat.wsFolderCount(virtual.dirs.length)}</span>
            : <span className="chat-model-item-desc nsp-m-ws-path"><bdi>{tildePath(dir)}</bdi></span>}
        </span>
        <span className="chat-model-check-slot" aria-hidden="true">{active && <Icon glyph={icCheck} size={16} className="chat-model-check" />}</span>
      </button>
    );
  };
  return (
    <BottomSheet
      title={t.newSession.chooseWorkspace}
      onClose={onClose}
      // 钉在面板底部、不随列表滚（2026-12-05 用户：目录多了要一路滑到底才看到，而浏览其他目录很常用）。
      // 不叠面板：先关这一层再开逐级浏览。
      footer={
        <div className="nsp-m-ws-foot">
          {onCreate && (
            <button type="button" className="nsp-m-ws-browse" data-testid="nsp-m-ws-create" onClick={() => { onClose(); onCreate(); }}>
              <Icon glyph={icFolderPlus} size={16} />
              <span>{t.chat.wsCreate}</span>
            </button>
          )}
          <button type="button" className="nsp-m-ws-browse" data-testid="nsp-m-browse" onClick={() => { onClose(); onBrowse(); }}>
            <Icon glyph={icFolder} size={16} />
            <span>{t.newSession.browseOther}</span>
          </button>
        </div>
      }
    >
      <div className="chat-sheet-list" role="menu" data-testid="nsp-m-ws-sheet">
        {virtualDirs.length > 0 && <div className="nsp-m-ws-section">{t.chat.sidebarWorkspaces}</div>}
        {virtualDirs.map(row)}
        {folderDirs.length > 0 && <div className="nsp-m-ws-section">{t.newSession.folders}</div>}
        {folderDirs.map(row)}
      </div>
    </BottomSheet>
  );
}

/** 页面中间的 Agent 名字：点开底部面板换一家。 */
export function AgentNameButton({ provider, agents, avail, onPick }: {
  provider: AgentId;
  agents: AgentDescriptor[] | null;
  avail: readonly AgentId[];
  onPick: (id: AgentId) => void;
}): ReactElement {
  const t = useT();
  const [open, setOpen] = useState(false);
  return (
    <>
      <button
        type="button"
        className="nsp-m-agent"
        data-testid="nsp-agent"
        aria-haspopup="dialog"
        aria-expanded={open}
        onClick={() => setOpen(true)}
      >
        <span>{agentName(agents ?? [], provider)}</span>
        <Icon glyph={icChevronDown} size={16} />
      </button>
      {open && (
        <BottomSheet title={t.newSession.agent} onClose={() => setOpen(false)}>
          <div className="chat-sheet-list" role="menu">
            {avail.map((id) => {
              const active = id === provider;
              return (
                <button
                  key={id}
                  type="button"
                  role="menuitem"
                  data-testid={"nsp-agent-" + id}
                  className={"chat-model-item" + (active ? " is-active" : "")}
                  onClick={() => { setOpen(false); if (!active) onPick(id); }}
                >
                  {/* 与页面中间的大图标同一套应用图标外框：几家徽标原始尺寸不一（opencode 只有一个小方块），裸放一排参差。 */}
                  <AgentAppIcon provider={id} className="nsp-m-agent-icon" tiled />
                  <span className="chat-model-item-text"><span className="chat-model-item-name">{agentName(agents ?? [], id)}</span></span>
                  <span className="chat-model-check-slot" aria-hidden="true">{active && <Icon glyph={icCheck} size={16} className="chat-model-check" />}</span>
                </button>
              );
            })}
          </div>
        </BottomSheet>
      )}
    </>
  );
}

/** 「浏览…」：底部面板里逐级下钻子目录，「用这个目录」选中当前这一级。 */
export function DirBrowseSheet({ start, onPick, onClose, aboveModal }: {
  start: string;
  aboveModal?: boolean;
  onPick: (dir: string) => void;
  onClose: () => void;
}) {
  const t = useT();
  const [listing, setListing] = useState<DirListing | null>(null);
  const [error, setError] = useState<string | null>(null);
  const go = (path?: string) => listSubdirectories(path)
    .then((next) => { setListing(next); setError(null); })
    .catch((reason) => setError(formatBackendError(reason, t.locale)));
  useEffect(() => {
    // 起点取当前目录；不存在就退到磁盘列表，两级都列不了时把原因写在面板里（点了没反应像卡死，自审 L12）。
    // 没有起点时从用户主目录开始（「~」由后端展开），不从磁盘根列表一级级点（2026-12-06 用户要求）。
    const dir = unquotePath(start) || "~";
    void listSubdirectories(dir)
      .then(setListing)
      .catch(() => go());
    // eslint-disable-next-line react-hooks/exhaustive-deps -- 只在打开时定一次起点
  }, []);
  const title = listing?.path ? baseName(listing.path) : t.newSession.drives;
  return (
    <BottomSheet title={title} onClose={onClose} aboveModal={aboveModal}>
      <div className="nsp-m-browse" data-testid="ns-dirbrowse">
        <div className="nsp-m-browse-head">
          <button type="button" className="nsp-m-browse-btn" disabled={!listing || listing.parent === null} onClick={() => void go(listing?.parent || undefined)}>
            {t.newSession.up}
          </button>
          {listing?.path && (
            <button type="button" className="nsp-m-browse-btn btn-primary" onClick={() => { onPick(normalizePath(listing.path)); onClose(); }}>
              {t.newSession.pickHere}
            </button>
          )}
        </div>
        {error && <div className="nsp-m-browse-empty is-error" role="alert">{error}</div>}
        <div className="chat-sheet-list">
          {listing?.dirs.map((dir) => (
            <button key={dir.path} type="button" className="chat-model-item" onClick={() => void go(dir.path)}>
              <span className="chat-model-icon" aria-hidden="true"><Icon glyph={icFolder} size={16} /></span>
              <span className="chat-model-item-text"><span className="chat-model-item-name">{dir.name}</span></span>
            </button>
          ))}
          {listing && listing.dirs.length === 0 && <div className="nsp-m-browse-empty">{t.newSession.noSubdirs}</div>}
        </div>
      </div>
    </BottomSheet>
  );
}
