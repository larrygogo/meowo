/// 记忆弹层：搜索、列表，点一条原地看正文。懒加载（带 Markdown 渲染，不进对话窗主 chunk，见 chunkSplit.test）。
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";
import { createPortal } from "react-dom";
import { revealPathInFileManager, sessionMemoryEntry } from "../../api";
import type { MemoryBodyDto } from "../../generated/contracts/MemoryBodyDto";
import type { MemoryEntryDto } from "../../generated/contracts/MemoryEntryDto";
import type { MemoryListDto } from "../../generated/contracts/MemoryListDto";
import { useDismissable } from "../../hooks/useDismissable";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icClose, icFolderOpen, icSearch } from "../../icons/glyphs";
import { icMemory } from "../../icons/glyphs.chat";
import { icArrowLeft } from "../../icons/glyphs.scm";
import { FileMarkdown } from "../../views/chat/FileMarkdown";

/** 列表的后端上限（memory_view::MAX_ENTRIES），截断提示里报这个数。 */
const LIST_CAP = 500;
const POP_WIDTH = 480;

const noImage = async () => null;

/** 路径拆成「所在目录 + 名字」：定位一个目录 = 在它的上级里选中它（同 ExtensionsSection）。 */
function splitPath(path: string): [string, string] {
  const at = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  return at < 0 ? [path, ""] : [path.slice(0, at), path.slice(at + 1)];
}

function matches(entry: MemoryEntryDto, q: string): boolean {
  if (!q) return true;
  return (entry.title + "\n" + (entry.description ?? "") + "\n" + entry.file).toLowerCase().includes(q);
}

/** 正文里的 [[别的记忆]]（Claude 记忆互相引用的写法）换成那条的标题（斜体，中英文通用）；找不到就留原名。 */
export function prepBody(text: string, entries: readonly MemoryEntryDto[]): string {
  const bySlug = new Map(entries.map((e) => [e.file.replace(/\.md$/i, ""), e.title]));
  return text.replace(/\[\[([^\]\n]+)\]\]/g, (_, slug: string) => `*${bySlug.get(slug.trim()) ?? slug.trim()}*`);
}

/** 搜索词在标题、一句话里标出来。 */
function hl(text: string, q: string): ReactNode {
  if (!q) return text;
  const i = text.toLowerCase().indexOf(q);
  if (i < 0) return text;
  return <>{text.slice(0, i)}<mark className="mem-hl">{text.slice(i, i + q.length)}</mark>{text.slice(i + q.length)}</>;
}

/** 弹层位置：徽标在栏上时居中对齐它；收进 ⋯ 时（徽标量不出宽度）贴标题栏右下。 */
function anchorRect(anchor: RefObject<HTMLElement | null>): { top: number; left: number } {
  const chip = anchor.current?.getBoundingClientRect();
  const onBar = !!chip && chip.width > 0;
  const r = onBar ? chip : document.querySelector<HTMLElement>(".chat-bar")?.getBoundingClientRect();
  const width = Math.min(POP_WIDTH, window.innerWidth - 16);
  if (!r) return { top: 48, left: window.innerWidth - width - 8 };
  const centered = onBar ? r.left + r.width / 2 - width / 2 : r.right - width - 8;
  return { top: r.bottom + 6, left: Math.min(Math.max(8, centered), window.innerWidth - width - 8) };
}

export default function MemoryPopover({ sessionId, list, anchor, onClose }: {
  sessionId: number;
  list: MemoryListDto;
  anchor: RefObject<HTMLButtonElement | null>;
  onClose: () => void;
}) {
  const t = useT();
  const ref = useRef<HTMLDivElement | null>(null);
  const [pos, setPos] = useState<{ top: number; left: number } | null>(null);
  const [query, setQuery] = useState("");
  const [openFile, setOpenFile] = useState<string | null>(null);
  const [body, setBody] = useState<{ file: string; dto: MemoryBodyDto | null; error: string | null } | null>(null);
  // 窗口尺寸变了就重新对齐徽标，不关弹层：边读边拉窗口不该把正文收掉。
  useLayoutEffect(() => {
    const place = () => setPos(anchorRect(anchor));
    place();
    window.addEventListener("resize", place);
    return () => window.removeEventListener("resize", place);
  }, [anchor]);
  // 点外关在 click 阶段并拦下：点徽标本身时只关不重开（同 SessionInfo）。
  useDismissable(ref, {
    onClose,
    outsideEvent: "click",
    interceptOutsideClick: true,
    escFocusReturn: () => anchor.current,
  });

  useEffect(() => {
    if (!openFile) { setBody(null); return; }
    let alive = true;
    setBody({ file: openFile, dto: null, error: null });
    sessionMemoryEntry(sessionId, openFile)
      .then((dto) => { if (alive) setBody({ file: openFile, dto, error: null }); })
      .catch((e) => { if (alive) setBody({ file: openFile, dto: null, error: String(e) }); });
    return () => { alive = false; };
  }, [sessionId, openFile]);

  const q = query.trim().toLowerCase();
  const total = list.entries.filter((e) => !e.missing).length;
  const shown = useMemo(() => list.entries.filter((e) => matches(e, q)), [list.entries, q]);
  const entry = openFile ? list.entries.find((e) => e.file === openFile) ?? null : null;
  const reveal = (file?: string) => {
    const [dir, name] = file ? [list.dir, file] : splitPath(list.dir);
    void revealPathInFileManager(dir, name).catch(() => {});
  };

  if (!pos) return null;
  const width = Math.min(POP_WIDTH, window.innerWidth - 16);
  return createPortal(
    <div ref={ref} className="mem-pop" role="dialog" aria-label={t.chat.memory} style={{ top: pos.top, left: pos.left, width }}>
      {entry ? (
        <>
          <div className="mem-pop-head is-detail">
            <button type="button" className="chat-diff-action" aria-label={t.chat.memoryBack} data-tip={t.chat.memoryBack} onClick={() => setOpenFile(null)}>
              <Icon glyph={icArrowLeft} size={14} />
            </button>
            <span className="mem-pop-title">{entry.title}</span>
          </div>
          <div className="mem-pop-body">
            {body?.error
              ? <p className="mem-pop-note">{t.chat.memoryLoadFailed}</p>
              : body?.dto && (
                <>
                  <div className="chat-md mem-md"><FileMarkdown text={prepBody(body.dto.text, list.entries)} resolveImage={noImage} /></div>
                  {body.dto.truncated && <p className="mem-pop-note">{t.chat.memoryTruncated}</p>}
                </>
              )}
          </div>
          <div className="mem-pop-foot">
            <span className="mem-faint">
              {[t.chat.memoryKind[entry.kind] ?? entry.kind, entry.modifiedMs != null ? t.chat.memoryUpdated(entry.modifiedMs) : null].filter(Boolean).join(" · ")}
            </span>
            <span className="chat-diff-spacer" />
            <button type="button" className="chat-diff-action mem-icon-btn" aria-label={t.chat.memoryReveal} data-tip={t.chat.memoryReveal} onClick={() => reveal(entry.file)}>
              <Icon glyph={icFolderOpen} size={14} />
            </button>
          </div>
        </>
      ) : (
        <>
          {list.entries.length > 0 && (
            <div className="mem-pop-head">
              <label className="mem-search">
                <Icon glyph={icSearch} size={12} />
                <input autoFocus value={query} placeholder={t.chat.memorySearch} aria-label={t.chat.memorySearch} onChange={(e) => setQuery(e.target.value)} />
                {query && (
                  <button type="button" className="mem-search-clear" aria-label={t.chat.memorySearchClear} onClick={() => setQuery("")}>
                    <Icon glyph={icClose} size={12} />
                  </button>
                )}
              </label>
              {list.exists && (
                <button type="button" className="chat-diff-action mem-icon-btn" aria-label={t.chat.memoryReveal} data-tip={t.chat.memoryReveal} onClick={() => reveal()}>
                  <Icon glyph={icFolderOpen} size={14} />
                </button>
              )}
            </div>
          )}
          {list.disabled && <p className="mem-pop-banner">{t.chat.memoryOffNote}</p>}
          <div className="mem-pop-list">
            {list.entries.length === 0 ? (
              <div className="mem-pop-empty">
                <p className="mem-pop-empty-title">{t.chat.memoryEmpty}</p>
                <p className="mem-pop-empty-hint">{t.chat.memoryEmptyHint}</p>
                <p className="mem-pop-path">{list.dir}</p>
                {list.exists && (
                  <button type="button" className="mem-text-btn" onClick={() => reveal()}>
                    <Icon glyph={icFolderOpen} size={14} />
                    <span>{t.chat.memoryReveal}</span>
                  </button>
                )}
              </div>
            ) : shown.length === 0 && <p className="side-panel-empty">{t.chat.memoryNone}</p>}
            {shown.map((e) => (
              <button
                key={e.file}
                type="button"
                className={"mem-pop-row" + (e.missing ? " is-missing" : "")}
                disabled={e.missing}
                data-tip={e.missing ? t.chat.memoryMissing : !e.indexed ? t.chat.memoryUnindexed : undefined}
                onClick={() => setOpenFile(e.file)}
              >
                <span className="mem-pop-row-title">{hl(e.title, q)}</span>
                <span className="mem-pop-row-hook">
                  {e.missing ? t.chat.memoryMissing : !e.indexed && !e.description ? t.chat.memoryUnindexed : hl(e.description ?? "", q)}
                </span>
              </button>
            ))}
          </div>
          {list.entries.length > 0 && (
            <div className="mem-pop-foot mem-pop-scope" data-tip={list.dir}>
              <Icon glyph={icMemory} size={12} />
              <span>{q ? `${shown.filter((e) => !e.missing).length} / ${total}` : t.chat.memoryCount(total)}</span>
              {list.truncated && <span className="mem-faint">{t.chat.memoryListTruncated(LIST_CAP)}</span>}
            </div>
          )}
        </>
      )}
    </div>,
    document.body,
  );
}
