import { memo, useCallback, useEffect, useMemo, useRef, useState, type RefObject } from "react";
import { type ChatItem } from "../../api";
import { MessageNavList, type NavBox, type NavHistory } from "./MessageNavList";
import { imageOnlyPaths, splitUserText } from "./Message";
import { parseUserText } from "./localCommand";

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
export const UserMessageNav = memo(function UserMessageNav({ items, entries: given, scrollRef, history }: {
  items?: readonly ChatItem[];
  entries?: readonly UserNavEntry[];
  scrollRef: RefObject<HTMLElement>;
  history?: NavHistory;
}) {
  const [hidden, setHidden] = useState(navHiddenNow);
  useEffect(() => {
    if (typeof window.matchMedia !== "function") return;
    const mq = window.matchMedia(NAV_HIDDEN_QUERY);
    const sync = () => setHidden(mq.matches);
    sync();
    mq.addEventListener("change", sync);
    return () => mq.removeEventListener("change", sync);
  }, []);

  const entries = useMemo(() => hidden ? [] : given ?? userNavEntries(items ?? []), [hidden, given, items]);
  // 翻页函数会随时间线每次更新而变化，点击时取最新版本。
  const loadRef = useRef(history?.loadEarlier);
  loadRef.current = history?.loadEarlier;
  const { hasEarlier, loadingEarlier, earlierError } = history ?? {};
  const paging = useMemo(() => hasEarlier ? {
    hasEarlier, loadingEarlier: !!loadingEarlier, earlierError: !!earlierError,
    loadEarlier: async () => { await loadRef.current?.(); },
  } : undefined, [hasEarlier, loadingEarlier, earlierError]);
  if (!entries.length || (entries.length === 1 && !hasEarlier)) return null;
  return <MessageNav entries={entries} scrollRef={scrollRef} history={paging} />;
});

type MessageNavProps = { entries: readonly UserNavEntry[]; scrollRef: RefObject<HTMLElement>; history?: NavHistory };

// 流式回复会反复生成内容相同的目录，保留用户消息的节点索引和滚动监听。
function sameNav(prev: MessageNavProps, next: MessageNavProps) {
  if (prev.scrollRef !== next.scrollRef || prev.history !== next.history || prev.entries.length !== next.entries.length) return false;
  return prev.entries.every((entry, index) => {
    const other = next.entries[index];
    return entry.id === other.id && entry.kind === other.kind && entry.label === other.label;
  });
}

const MessageNav = memo(function MessageNav({ entries, scrollRef, history }: MessageNavProps) {
  const [activeId, setActiveId] = useState<string | null>(null);
  const [box, setBox] = useState<NavBox | null>(null);
  const jumpFrame = useRef(0);
  const target = useRef<{ el: HTMLElement; id: string; margin: number } | null>(null);

  // 贴住滚动区的纵向范围（标题行/运行条/composer 高度随时在变，写死 top/bottom 会错位）。
  useEffect(() => {
    const scroller = scrollRef.current;
    if (!scroller) return;
    // 横向：阅读列右缘 + 14px；右侧留白不够 SIDE_MIN 时 left=null，退到窗口右缘。
    // --chat-col 是 720px 或 100%（铺满），百分比按整宽算。
    const measure = () => setBox((current) => {
      const width = scroller.clientWidth;
      const style = getComputedStyle(scroller);
      const raw = style.getPropertyValue("--chat-col").trim();
      const scale = Number.parseFloat(style.getPropertyValue("--cc-ui")) || 1;
      const rowHeight = Math.max(32, Math.ceil(30 * scale));
      const col = raw.endsWith("px") ? Number.parseFloat(raw) : Number.NaN;
      const colWidth = Number.isFinite(col) ? Math.min(col, width) : width;
      const left = (width - colWidth) / 2 - SIDE_GAP >= SIDE_MIN ? scroller.offsetLeft + (width + colWidth) / 2 + SIDE_GAP : null;
      // 标题可展开宽度：刻度右侧到滚动区右缘（贴窗口右缘时标题往左展开，按左侧阅读列外的空间算）。
      const room = left != null ? scroller.offsetLeft + width - left - EXPAND_EDGE : (width - colWidth) / 2 + colWidth - EXPAND_EDGE;
      const expand = Math.max(0, Math.min(EXPAND_MAX, Math.round(room)));
      const next = { top: scroller.offsetTop, height: scroller.clientHeight, left, expand, rowHeight };
      return current && current.top === next.top && current.height === next.height && current.left === next.left
        && current.expand === next.expand && current.rowHeight === rowHeight ? current : next;
    });
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(scroller);
    return () => observer.disconnect();
  }, [scrollRef]);

  // 当前项 = 顶端已滚过视口上 1/3 线的最后一条用户消息；贴底时恒为最后一条
  // （末条往往很短，到底了也越不过那条线，不特判会永远亮倒数第二条）。
  useEffect(() => {
    const scroller = scrollRef.current;
    if (!scroller) return;
    const ids = new Set(entries.map((entry) => entry.id));
    let anchors: HTMLElement[] | undefined;
    let frame = 0;
    const update = () => {
      frame = 0;
      // 多条短消息可能一起越过阅读线。只要点击的消息还对齐上沿，就保持它的高亮。
      const pinned = target.current;
      if (pinned) {
        const delta = pinned.el.getBoundingClientRect().top - scroller.getBoundingClientRect().top - pinned.margin;
        if (scroller.contains(pinned.el) && Math.abs(delta) <= 1) {
          setActiveId(pinned.id);
          return;
        }
        target.current = null;
      }
      if (scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 4) {
        setActiveId(entries[entries.length - 1].id);
        return;
      }
      const line = scroller.getBoundingClientRect().top + scroller.clientHeight / 3;
      // 只缓存节点。图片加载、折叠和屏外占位都会改变高度，二分时再读实际位置。
      anchors ??= Array.from(scroller.querySelectorAll<HTMLElement>("[data-msg-id]"))
        .filter((el) => ids.has(el.dataset.msgId ?? ""));
      let lo = 0;
      let hi = anchors.length;
      while (lo < hi) {
        const mid = (lo + hi) >> 1;
        if (anchors[mid].getBoundingClientRect().top > line) hi = mid;
        else lo = mid + 1;
      }
      setActiveId(anchors[lo - 1]?.dataset.msgId ?? entries[0].id);
    };
    const schedule = () => { if (!frame) frame = window.requestAnimationFrame(update); };
    // 用户气泡是滚动区的直接子节点，同一条消息也可能重新挂载。忽略回复内部的逐字更新。
    const observer = new MutationObserver(() => {
      anchors = undefined;
      schedule();
    });
    observer.observe(scroller, { childList: true });
    schedule();
    scroller.addEventListener("scroll", schedule, { passive: true });
    return () => {
      observer.disconnect();
      scroller.removeEventListener("scroll", schedule);
      if (frame) window.cancelAnimationFrame(frame);
    };
  }, [scrollRef, entries]);

  const cancelJump = useCallback(() => {
    if (jumpFrame.current) window.cancelAnimationFrame(jumpFrame.current);
    jumpFrame.current = 0;
  }, []);
  useEffect(() => {
    const scroller = scrollRef.current;
    if (!scroller) return;
    scroller.addEventListener("wheel", cancelJump, { passive: true });
    scroller.addEventListener("pointerdown", cancelJump);
    window.addEventListener("keydown", cancelJump);
    return () => {
      cancelJump();
      scroller.removeEventListener("wheel", cancelJump);
      scroller.removeEventListener("pointerdown", cancelJump);
      window.removeEventListener("keydown", cancelJump);
    };
  }, [scrollRef, cancelJump]);

  const jump = useCallback((id: string) => {
    cancelJump();
    const scroller = scrollRef.current;
    const el = scroller?.querySelector<HTMLElement>(`[data-msg-id="${escapeId(id)}"]`);
    if (!scroller || !el) return;
    // 屏外消息按估值占位，跳远后实高可能把目标挤开一屏。前四帧只在偏离且有余量时校正，
    // 避免连续 scrollIntoView 打断紧接着的滚轮操作。
    const margin = Number.parseFloat(getComputedStyle(el).scrollMarginTop) || 0;
    target.current = { el, id, margin };
    const align = () => el.scrollIntoView?.({ block: "start", behavior: "instant" });
    let remaining = 4;
    const check = () => {
      jumpFrame.current = 0;
      if (!scroller.contains(el)) return;
      const delta = el.getBoundingClientRect().top - scroller.getBoundingClientRect().top - margin;
      if ((delta < -1 && scroller.scrollTop > 0) ||
          (delta > 1 && scroller.scrollTop + scroller.clientHeight < scroller.scrollHeight - 1)) align();
      if (--remaining > 0) jumpFrame.current = window.requestAnimationFrame(check);
    };
    align();
    jumpFrame.current = window.requestAnimationFrame(check);
    if (!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) {
      el.animate?.([{ backgroundColor: "var(--fill-selected)" }, { backgroundColor: "transparent" }], { duration: 650 });
    }
    setActiveId(id);
  }, [scrollRef, cancelJump]);
  return <MessageNavList entries={entries} activeId={activeId} box={box} history={history} jump={jump} />;
}, sameNav);
