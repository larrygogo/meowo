// 路径菜单（复制路径 / 定位 / 打开方式）与它的小图标。从 GitDiffView 拆出来：浏览器页签、
// 面板、源代码管理都要用这份菜单，原先直接从 GitDiffView 引，等于把整个改动面板（连同
// rehype-raw 的 HTML 解析器）静态拖进对话窗主 chunk，ChatWindow 那里的懒加载形同虚设
// （vite 构建警告「GitDiffView is dynamically imported … but also statically imported」）。
import { createContext, useContext, useEffect, useState } from "react";
import { listFileOpeners, openPathWith, revealPathInFileManager, type FileOpenerDto } from "../../api";
import { useT } from "../../i18n";
import { ContextMenu as PathMenu, type ContextMenuItem as PathMenuItem } from "../ContextMenu";
import type { Dict } from "../../i18n/zh";
import { Icon } from "../../icons/Icon";
import { icAt, icCode, icCopy } from "../../icons/glyphs.chat";
import { icFolderOpen, icMore, icExternal } from "../../icons/glyphs";
import { icAppWindow } from "../../icons/glyphs.scm";

/** cwd + rel 拼绝对路径（复制路径用）：cwd 是本机形态，Windows 下 rel 的正斜杠翻成反斜杠。 */
export function joinAbsPath(cwd: string, rel: string): string {
  const base = cwd.replace(/[\\/]+$/, "");
  if (!rel) return base || cwd;
  const windows = cwd.includes("\\") || /^[A-Za-z]:/.test(cwd);
  return windows ? `${base}\\${rel.replace(/\//g, "\\")}` : `${base}/${rel}`;
}

/** rel 路径的小写扩展名（无扩展名/点文件返回空串），打开方式清单按它缓存。 */
export function extKeyOf(rel: string): string {
  const base = rel.split("/").pop() ?? "";
  const dot = base.lastIndexOf(".");
  return dot > 0 ? base.slice(dot + 1).toLowerCase() : "";
}

/** 打开方式清单按扩展名跨组件缓存：同类型文件共用一份，右键/切文件不重复枚举。 */
const openerCache = new Map<string, FileOpenerDto[]>();

/** 能打开 rel 的应用清单（rel 为 null/目录/无扩展名时恒空；失败静默为空——
 *  菜单仍有复制/定位/系统默认三项可用）。 */
export function useFileOpeners(cwd: string, rel: string | null): FileOpenerDto[] {
  const ext = rel ? extKeyOf(rel) : "";
  const [openers, setOpeners] = useState<FileOpenerDto[]>(() => (ext ? openerCache.get(ext) ?? [] : []));
  useEffect(() => {
    if (!rel || !ext) {
      setOpeners([]);
      return;
    }
    const cached = openerCache.get(ext);
    if (cached) {
      setOpeners(cached);
      return;
    }
    let alive = true;
    listFileOpeners(cwd, rel)
      .then((list) => {
        openerCache.set(ext, list);
        if (alive) setOpeners(list);
      })
      .catch(() => {
        if (alive) setOpeners([]);
      });
    return () => {
      alive = false;
    };
  }, [cwd, rel, ext]);
  return openers;
}

export { PathMenu, type PathMenuItem };

/** 路径菜单里的「添加到对话」：把相对路径插进输入框（ChatWindow 经 SidePanel 提供，照 Kimi Code
 *  文件树的同名项）。没人提供（手机页、老的 GitDiffView 面板）就不出这一项。 */
export const PathMentionContext = createContext<((rel: string) => void) | null>(null);

/** 应用自带图标（data URL）优先，取不到落回通用编辑器线稿图标。 */
export function OpenerIcon({ opener }: { opener: FileOpenerDto }) {
  return opener.icon ? <img className="path-app-ico" src={opener.icon} alt="" /> : <EditorIcon />;
}

/** 「打开」菜单条目：复制路径 / 文件管理器定位 / 分隔 / 编辑器们 / 系统默认应用。
 *  动作全部 fire-and-forget（打开失败无处安放弹窗，静默即可——与 openProjectDir 同约定）。 */
export function buildPathMenuItems(
  cwd: string,
  rel: string,
  openers: FileOpenerDto[],
  t: Dict,
  mention: ((rel: string) => void) | null = null,
): (PathMenuItem | "sep")[] {
  const head: (PathMenuItem | "sep")[] = mention
    ? [{ key: "mention", label: t.chat.filesMention, icon: <MentionIcon />, onSelect: () => mention(rel) }, "sep"]
    : [];
  return [
    ...head,
    {
      key: "copy",
      label: t.chat.diffCopyPath,
      icon: <CopyIcon />,
      onSelect: () => void navigator.clipboard?.writeText(joinAbsPath(cwd, rel)).catch(() => {}),
    },
    {
      key: "reveal",
      label: t.chat.diffReveal,
      icon: <RevealIcon />,
      onSelect: () => void revealPathInFileManager(cwd, rel).catch(() => {}),
    },
    "sep",
    ...openers.map((opener) => ({
      key: opener.id,
      label: opener.name,
      icon: <OpenerIcon opener={opener} />,
      onSelect: () => void openPathWith(cwd, rel, opener.id).catch(() => {}),
    })),
    {
      key: "default",
      label: t.chat.diffOpenWithDefault,
      icon: <AppWindowIcon />,
      onSelect: () => void openPathWith(cwd, rel, "default").catch(() => {}),
    },
  ];
}

/** 树行/结果行右键菜单：按需拉该文件类型的打开方式清单（目录不拉——只有
 *  复制/定位/系统默认三项）；清单异步到位后条目就地补齐（有扩展名缓存，通常瞬时）。 */
export function PathContextMenu({ cwd, rel, isDir, x, y, onClose, extraItems = [] }: {
  extraItems?: (PathMenuItem | "sep")[];
  cwd: string;
  rel: string;
  isDir: boolean;
  x: number;
  y: number;
  onClose: () => void;
}) {
  const t = useT();
  const openers = useFileOpeners(cwd, isDir ? null : rel);
  const mention = useContext(PathMentionContext);
  return <PathMenu x={x} y={y} items={[...extraItems, ...buildPathMenuItems(cwd, rel, openers, t, mention)]} onClose={onClose} />;
}

/** 树行悬停时右端的「…」：和右键同一份路径菜单，照 Kimi Code 的文件树（不知道能右键的人也找得到）。 */
export function RowMore({ label, open, onOpen }: { label: string; open: boolean; onOpen: (x: number, y: number) => void }) {
  return (
    <button
      type="button"
      className="chat-diff-tree-more"
      aria-label={label}
      data-tip={label}
      aria-haspopup="menu"
      aria-expanded={open}
      onClick={(event) => {
        event.stopPropagation();
        const rect = event.currentTarget.getBoundingClientRect();
        onOpen(rect.left, rect.bottom + 2);
      }}
    >
      <Icon glyph={icMore} size={14} />
    </button>
  );
}

function MentionIcon() {
  return (
    <Icon glyph={icAt} size={14} />
  );
}

/* ——「打开」按钮与路径菜单的小图标（与全库同款 lucide 线稿风）—— */

export function OpenIcon() {
  return (
    <Icon glyph={icExternal} size={12} />
  );
}

export function CopyIcon() {
  return (
    <Icon glyph={icCopy} size={14} />
  );
}

function RevealIcon() {
  return (
    <Icon glyph={icFolderOpen} size={14} />
  );
}

function EditorIcon() {
  return (
    <Icon glyph={icCode} size={14} />
  );
}

function AppWindowIcon() {
  return (
    <Icon glyph={icAppWindow} size={14} />
  );
}
