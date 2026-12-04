import { useEffect, useState, type ReactElement } from "react";
import { type AgentId, type AgentDescriptor, type DirListing, agentName, listSubdirectories } from "../../api";
import { normalizePath, pathKey, unquotePath } from "../../paths";
import { formatBackendError } from "../../i18n/errors";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icCheck, icChevronDown, icFolder } from "../../icons/glyphs";
import { icFolderPlus } from "../../icons/glyphs.chat";
import { BottomSheet } from "./BottomSheet";
import { AgentAppIcon } from "./AgentAppIcon";

/// 手机上的新建会话页零件（2026-12-04 打样选定 A：打开就是输入框，常用的露在拇指区）。
/// 桌面的工作区下拉、Agent 胶囊在手机上换成：最近项目一排芯片（一下点中），Agent 名字点开
/// 底部面板，其他目录在底部面板里逐级浏览——系统目录对话框在浏览器里弹不起来。

const baseName = (dir: string) => dir.split(/[\\/]/).filter(Boolean).pop() ?? dir;

/** 输入框上方的一排最近项目。当前选中的排最前，最后一枚是「浏览…」。横向滚动，不折行。 */
export function ProjectChips({ cwd, dirs, disabled, onPick, onBrowse }: {
  cwd: string;
  dirs: readonly string[];
  disabled?: boolean;
  onPick: (dir: string) => void;
  onBrowse: () => void;
}) {
  const t = useT();
  const current = cwd.trim() ? pathKey(cwd) : null;
  // 选中的挪到最前：切过去之后不用横滑去找它在哪。
  const ordered = current
    ? [...dirs.filter((dir) => pathKey(dir) === current), ...dirs.filter((dir) => pathKey(dir) !== current)]
    : dirs;
  return (
    <div className="nsp-m-projects" role="radiogroup" aria-label={t.newSession.dir}>
      {ordered.map((dir) => {
        const on = pathKey(dir) === current;
        return (
          <button
            key={dir}
            type="button"
            role="radio"
            aria-checked={on}
            className={"nsp-m-chip" + (on ? " is-on" : "")}
            disabled={disabled}
            onClick={() => onPick(dir)}
          >
            <Icon glyph={icFolder} size={16} />
            <span>{baseName(dir)}</span>
          </button>
        );
      })}
      <button type="button" className="nsp-m-chip" data-testid="nsp-m-browse" disabled={disabled} onClick={onBrowse}>
        <Icon glyph={icFolderPlus} size={16} />
        <span>{t.newSession.browse}</span>
      </button>
    </div>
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
export function DirBrowseSheet({ start, onPick, onClose }: {
  start: string;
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
    const dir = unquotePath(start);
    void listSubdirectories(dir || undefined)
      .then(setListing)
      .catch(() => go());
    // eslint-disable-next-line react-hooks/exhaustive-deps -- 只在打开时定一次起点
  }, []);
  const title = listing?.path ? baseName(listing.path) : t.newSession.drives;
  return (
    <BottomSheet title={title} onClose={onClose}>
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
