import { memo, useEffect, useMemo, useRef, useState, type RefObject } from "react";
import { type ChatItem } from "../../api";
import { useT } from "../../i18n";
import { imageOnlyPaths, splitUserText } from "./Message";
import { parseUserText } from "./localCommand";
import { Icon } from "../../icons/Icon";
import { icTerminal } from "../../icons/glyphs";

/** 一条导航项：id 对应气泡上的 data-msg-id；kind 决定前缀图标与空正文时的占位。 */
export type UserNavEntry = { id: string; label: string; kind: "text" | "command" | "image" };

/// 时间线里「用户自己说的话」，口径与 Message/Transcript 的渲染一致：只剩免责声明的
/// 本地命令、后台任务通知、跨会话消息都不是用户发的，不进导航；连续纯图消息在
/// Transcript 里并成一组（锚点只挂在组首），组内后续几条跳过。
export function userNavEntries(items: readonly ChatItem[]): UserNavEntry[] {
  const out: UserNavEntry[] = [];
  for (let index = 0; index < items.length; index += 1) {
    const item = items[index];
    if (item.type !== "user_text") continue;
    if (imageOnlyPaths(item.text)) {
      const prev = items[index - 1];
      if (prev?.type === "user_text" && imageOnlyPaths(prev.text)) continue;
      out.push({ id: item.id, label: "", kind: "image" });
      continue;
    }
    const entry = userNavEntry(item.id, item.text);
    if (entry) out.push(entry);
  }
  return out;
}

/// 一条用户消息的导航项（纯图片消息不在这里并组，调用方按自己的时间线决定）。没东西可写返回 null。
export function userNavEntry(id: string, text: string): UserNavEntry | null {
  const parts = parseUserText(text);
  if (parts.local && parts.commands.length > 0) {
    const { name, args } = parts.commands[0];
    const command = name.startsWith("/") ? name : `/${name}`;
    return { id, label: args ? `${command} ${args}` : command, kind: "command" };
  }
  const { body, images, files } = splitUserText(parts.text);
  // CLI 粘贴图片在正文里留的 `[Image #N]` 占位符不是用户写的字，目录里去掉（用户实拍）。
  const label = body.replace(/\[Image #\d+\]/g, " ").replace(/\s+/g, " ").trim();
  if (label) return { id, label, kind: "text" };
  if (images.length > 0 || /\[Image #\d+\]/.test(body)) return { id, label: "", kind: "image" };
  // 只发了文件：目录里写文件名。
  if (files.length > 0) return { id, label: files.map((file) => file.path.split(/[\\/]/).pop()).join(" "), kind: "text" };
  return null;
}

/// 刻度贴在阅读列右侧的最小留白：标题要在这段空白里滑出来，不够就改贴窗口右缘、
/// 标题往左展开（Kimi 的 ConversationToc 不够 160px 时直接隐藏；meowo 有「铺满」宽度
/// 选项，那时根本没有右侧留白，隐藏等于永远没有导航）。
const SIDE_MIN = 160;
/// 刻度与阅读列的间距（Kimi 同值）。
const SIDE_GAP = 14;
/// 标题展开的上限与贴右缘的留白（Kimi ConversationToc 的 240 / 12）：标题最多滑到滚动区右缘前
/// 12px，空间不够就截短，不会滑出窗口。
const EXPAND_MAX = 240;
const EXPAND_EDGE = 12;

const escapeId = (id: string) => (typeof CSS !== "undefined" && CSS.escape ? CSS.escape(id) : id.replace(/"/g, '\\"'));

/// 与 styles.css 里 `.chat-msg-nav { display: none }` 的媒体查询同口径，改一处要同步另一处。
/// 隐藏时 CSS 只是不画，滚动监听照跑：手机远程页 300 轮长会话实测（4x 降速）滚动期间
/// 这里的逐帧定位吃掉约 1s 脚本时间，帧间隔中位数掉到 33ms——「网页端滚动卡」即此。
const NAV_HIDDEN_QUERY = "(hover: none), (max-width: 680px)";
// jsdom 没有 matchMedia，按显示处理（测试语义不变）。
const navHiddenNow = () => typeof window.matchMedia === "function" && window.matchMedia(NAV_HIDDEN_QUERY).matches;

/// 用户消息目录：短线标记阅读位置，悬停或键盘聚焦时展开带序号的标题。
/// 绝对定位在 .chat-main（position: relative）里、贴着滚动区，不随内容滚走。
/// 终端会话给 items（按上面的规则换算）；对话会话给已经算好的 entries（读日志条目，见 chatsession/journalFacts）。
export const UserMessageNav = memo(function UserMessageNav({ items, entries: given, scrollRef }: {
  items?: readonly ChatItem[];
  entries?: readonly UserNavEntry[];
  scrollRef: RefObject<HTMLElement>;
}) {
  const t = useT();
  const entries = useMemo(() => given ?? userNavEntries(items ?? []), [given, items]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [box, setBox] = useState<{ top: number; height: number; left: number | null; expand: number } | null>(null);
  const [dismissed, setDismissed] = useState(false);
  const listRef = useRef<HTMLDivElement>(null);
  const entriesRef = useRef(entries);
  entriesRef.current = entries;
  const [hidden, setHidden] = useState(navHiddenNow);
  useEffect(() => {
    if (typeof window.matchMedia !== "function") return;
    const mq = window.matchMedia(NAV_HIDDEN_QUERY);
    const sync = () => setHidden(mq.matches);
    sync();
    mq.addEventListener("change", sync);
    return () => mq.removeEventListener("change", sync);
  }, []);

  // 贴住滚动区的纵向范围（标题行/运行条/composer 高度随时在变，写死 top/bottom 会错位）。
  useEffect(() => {
    const scroller = scrollRef.current;
    if (!scroller || hidden) return;
    // 横向：阅读列右缘 + 14px；右侧留白不够 SIDE_MIN 时 left=null，退到窗口右缘。
    // --chat-col 是 720px 或 100%（铺满），百分比按整宽算。
    const measure = () => setBox((current) => {
      const width = scroller.clientWidth;
      const raw = getComputedStyle(scroller).getPropertyValue("--chat-col").trim();
      const col = raw.endsWith("px") ? Number.parseFloat(raw) : Number.NaN;
      const colWidth = Number.isFinite(col) ? Math.min(col, width) : width;
      const left = (width - colWidth) / 2 - SIDE_GAP >= SIDE_MIN ? scroller.offsetLeft + (width + colWidth) / 2 + SIDE_GAP : null;
      // 标题可展开宽度：刻度右侧到滚动区右缘（贴窗口右缘时标题往左展开，按左侧阅读列外的空间算）。
      const room = left != null ? scroller.offsetLeft + width - left - EXPAND_EDGE : (width - colWidth) / 2 + colWidth - EXPAND_EDGE;
      const expand = Math.max(0, Math.min(EXPAND_MAX, Math.round(room)));
      const next = { top: scroller.offsetTop, height: scroller.clientHeight, left, expand };
      return current && current.top === next.top && current.height === next.height && current.left === next.left && current.expand === next.expand ? current : next;
    });
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(scroller);
    return () => observer.disconnect();
  }, [scrollRef, hidden]);

  // 当前项 = 顶端已滚过视口上 1/3 线的最后一条用户消息；贴底时恒为最后一条
  // （末条往往很短，到底了也越不过那条线，不特判会永远亮倒数第二条）。
  useEffect(() => {
    const scroller = scrollRef.current;
    if (!scroller || hidden) return;
    const ids = new Set(entries.map((entry) => entry.id));
    let frame = 0;
    const update = () => {
      frame = 0;
      const list = entriesRef.current;
      if (list.length === 0) { setActiveId(null); return; }
      if (scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 4) {
        setActiveId(list[list.length - 1].id);
        return;
      }
      const line = scroller.getBoundingClientRect().top + scroller.clientHeight / 3;
      // 每帧只扫一遍 DOM，再按文档顺序二分：此前逐条 querySelector + 量位置，
      // 长会话每帧 O(条数 × DOM)，是滚动卡顿的大头（见 NAV_HIDDEN_QUERY 处的实测）。
      const els = Array.from(scroller.querySelectorAll<HTMLElement>("[data-msg-id]"))
        .filter((el) => ids.has(el.dataset.msgId ?? ""));
      let lo = 0;
      let hi = els.length;
      while (lo < hi) {
        const mid = (lo + hi) >> 1;
        if (els[mid].getBoundingClientRect().top > line) hi = mid;
        else lo = mid + 1;
      }
      setActiveId(lo > 0 ? els[lo - 1].dataset.msgId ?? list[0].id : list[0].id);
    };
    const schedule = () => { if (!frame) frame = window.requestAnimationFrame(update); };
    schedule();
    scroller.addEventListener("scroll", schedule, { passive: true });
    return () => {
      scroller.removeEventListener("scroll", schedule);
      if (frame) window.cancelAnimationFrame(frame);
    };
  }, [scrollRef, entries, hidden]);

  // 消息多到列表要滚时，让当前项留在列表可视范围内。只动列表自己的 scrollTop——
  // scrollIntoView 会连带滚动外层，把对话区一起拽走。
  useEffect(() => {
    const list = listRef.current;
    if (!list || !activeId) return;
    const row = list.querySelector<HTMLElement>(`[data-nav-id="${escapeId(activeId)}"]`);
    if (!row) return;
    if (row.offsetTop < list.scrollTop) list.scrollTop = row.offsetTop;
    else if (row.offsetTop + row.offsetHeight > list.scrollTop + list.clientHeight) {
      list.scrollTop = row.offsetTop + row.offsetHeight - list.clientHeight;
    }
  }, [activeId]);

  // 只有一条时没有可跳的地方，不占位。
  // 隐藏态也不渲染：CSS 的 display:none 只是不画，几百个按钮照样挂在 DOM 里。
  if (entries.length < 2 || hidden) return null;
  // 屏外条目是 content-visibility: auto（高度按估值占位），滚过去的途中它们逐个真渲染、
  // 高度变化，一次 scrollIntoView 落点会偏（实测停在目标上方一屏多）。所以用瞬时滚动，
  // 再连续几帧重新对齐，直到沿途布局稳定。平滑滚动在这里只会把偏差放大。
  const jump = (id: string) => {
    const el = scrollRef.current?.querySelector<HTMLElement>(`[data-msg-id="${escapeId(id)}"]`);
    if (!el) return;
    const align = (frames: number) => {
      el.scrollIntoView?.({ block: "start", behavior: "instant" });
      if (frames > 0) window.requestAnimationFrame(() => align(frames - 1));
    };
    align(4);
    if (!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) {
      el.animate?.([{ backgroundColor: "var(--fill-selected)" }, { backgroundColor: "transparent" }], { duration: 650 });
    }
    setActiveId(id);
  };
  return (
    <nav
      className={"chat-msg-nav" + (box?.left == null ? " is-edge" : "") + (dismissed ? " is-dismissed" : "")}
      onPointerLeave={() => setDismissed(false)}
      aria-label={t.chat.messageNav}
      style={box ? { top: box.top, height: box.height, left: box.left ?? undefined, ["--nav-expand" as string]: `${box.expand}px` } : undefined}
    >
      <div className="chat-msg-nav-list" ref={listRef}>
        {entries.map((entry, index) => (
          <button
            type="button"
            key={entry.id}
            data-nav-id={entry.id}
            className={"chat-msg-nav-item" + (entry.id === activeId ? " is-active" : "")}
            aria-label={entry.kind === "image" ? t.chat.messageNavImage : entry.label}
            aria-current={entry.id === activeId ? "true" : undefined}
            onClick={(event) => {
              setDismissed(event.detail > 0);
              jump(entry.id);
            }}
          >
            <i className="chat-msg-nav-bar" aria-hidden="true" />
            <span className="chat-msg-nav-label">
              <span className="chat-msg-nav-index" aria-hidden="true">{String(index + 1).padStart(2, "0")}</span>
              {entry.kind === "command" && (
                <Icon glyph={icTerminal} size={12} />
              )}
              <span className="chat-msg-nav-text">{entry.kind === "image" ? t.chat.messageNavImage : entry.label}</span>
            </span>
          </button>
        ))}
      </div>
    </nav>
  );
});
