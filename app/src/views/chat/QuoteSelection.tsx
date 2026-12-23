// 选中 AI 回复里的一段 → 浮出「引用」→ 这段进输入框上方的引用小框，用户在输入框里接着写。
// 样子照微信的引用回复（2026-12-10 用户要求）：输入时引用在输入框上方、带 × 可删；发出去的原文是
// Markdown 引用块（`> `）在前、自己的话在后，气泡里再拆回「气泡 + 下方引用小框」，点小框跳回原文。
// 对照 ChatGPT 的「Ask ChatGPT」，它被抱怨最多的两点这里避开（调研 landscape.md 第 2 节）：
// 一次只能引用一段（这里可以连引几段）；发出后找不回原来读到的位置（引用不滚动对话区，
// 聚焦输入框也不带滚动；发送时对话区本来就不会把已上翻的人拽到底，见 useStickToBottom）。
//
// 只认 AI 正文（.chat-message.is-assistant .chat-text）：工具行、卡片、用户自己的消息里选字不出按钮。
import { useEffect, useState, type RefObject } from "react";
import { useT } from "../../i18n";

const ASSISTANT_TEXT = ".chat-message.is-assistant .chat-text";
/** 一次引用的上限：再长就不是「对这一句有疑问」了，截断免得把整篇回复塞回去。 */
const QUOTE_MAX = 2000;

/** 选中的文字 → 一段引用：超长截断，换行统一，多余的空行收成一个。 */
export function normalizeQuote(text: string): string {
  const clipped = text.length > QUOTE_MAX ? `${text.slice(0, QUOTE_MAX).trimEnd()}…` : text;
  return clipped.replace(/\r\n?/g, "\n").replace(/\n{3,}/g, "\n\n").trim();
}

/** 一段引用 → 引用块：每行前加 `> `，空行保留成 `>`。 */
function blockOf(quote: string): string {
  return quote.split("\n").map((line) => (line.trim() ? `> ${line}` : ">")).join("\n");
}

/** 选中的文字 → 引用块。 */
export function quoteBlock(text: string): string {
  return blockOf(normalizeQuote(text));
}

/** 输入框的引用小框 + 自己写的话 → 发出去的原文：引用块在前，各段之间空一行。
 *  没有引用时原样返回正文（发送、草稿比对都按全等判断，不能多出空白）。 */
export function joinComposerQuotes(quotes: readonly string[], own: string): string {
  if (quotes.length === 0) return own;
  const blocks = quotes.map(blockOf).join("\n\n");
  return own.trim() ? `${blocks}\n\n${own}` : `${blocks}\n\n`;
}

/** joinComposerQuotes 的反向：一段原文（存下的草稿、撤回放回的原文）装回输入框时，
 *  `> ` 引用行回到小框，其余进正文。没有引用行时正文原样返回。 */
export function splitComposerQuotes(text: string): { quotes: string[]; own: string } {
  const parts = splitUserQuotes(text);
  if (!parts.some((part) => part.quote)) return { quotes: [], own: text };
  return {
    quotes: parts.filter((part) => part.quote).map((part) => part.text),
    own: parts.filter((part) => !part.quote).map((part) => part.text).join("\n\n"),
  };
}

export type UserTextSegment = { quote: boolean; text: string };

/** 用户消息原文 → 引用段与正文段交替（quoteBlock 的反向）：连续的 `>` 行合成一段引用，去掉行首 `> `。
 *  引用块前后那一个空行是 joinComposerQuotes 为了在终端里分开而加的，气泡里由引用段的外边距代替，去掉。
 *  只认行首 `>`，不认缩进后的 `>`：用户手打的代码、比较式（a > b）不该被当成引用。 */
export function splitUserQuotes(body: string): UserTextSegment[] {
  const segments: UserTextSegment[] = [];
  for (const line of body.replace(/\r\n?/g, "\n").split("\n")) {
    const quote = /^>( |$)/.test(line);
    const text = quote ? line.replace(/^> ?/, "") : line;
    const last = segments[segments.length - 1];
    if (last && last.quote === quote) last.text += `\n${text}`;
    else segments.push({ quote, text });
  }
  return segments
    .map((segment) => (segment.quote ? segment : { ...segment, text: segment.text.replace(/^\n+|\n+$/g, "") }))
    .filter((segment) => segment.text.trim());
}

/** 在 from 之前的 AI 正文里找引用的出处，返回覆盖原文的 Range；找不到（原文已不在页面上、被改写过）返回 null。
 *  引用文字取自选区的 toString，和正文 textContent 只差空白（换行、缩进、列表间距），比对时去掉全部空白。
 *  先找整段；整段对不上（超长被截断、跨块排版差异）退回前 40 个字定位，至少能跳到那一处。
 *  从近往远找：同一句话出现在好几条回复里时，用户引的多半是最近那条。 */
export function findQuoteSource(from: Element, quote: string): Range | null {
  const full = quote.replace(/…$/, "").replace(/\s+/g, "");
  if (!full) return null;
  const candidates = Array.from(from.ownerDocument.querySelectorAll(ASSISTANT_TEXT))
    .filter((el) => el.compareDocumentPosition(from) & Node.DOCUMENT_POSITION_FOLLOWING)
    .reverse();
  for (const needle of [full, full.slice(0, 40)]) {
    for (const el of candidates) {
      // 每个非空白字符记下它所在的文字节点和偏移，拼成去空白的串去搜，命中后按下标换回 DOM 位置。
      const marks: { node: Text; offset: number }[] = [];
      let joined = "";
      const walker = from.ownerDocument.createTreeWalker(el, NodeFilter.SHOW_TEXT);
      for (let node = walker.nextNode() as Text | null; node; node = walker.nextNode() as Text | null) {
        const data = node.data;
        for (let i = 0; i < data.length; i += 1) {
          if (/\s/.test(data[i])) continue;
          marks.push({ node, offset: i });
          joined += data[i];
        }
      }
      const at = joined.indexOf(needle);
      if (at < 0) continue;
      const start = marks[at];
      const end = marks[at + needle.length - 1];
      const range = from.ownerDocument.createRange();
      range.setStart(start.node, start.offset);
      range.setEnd(end.node, end.offset + 1);
      return range;
    }
  }
  return null;
}

/** 点引用框跳回原文：把原文滚到对话区中间，用文字高亮标出引的那一段，停一会儿自己褪掉。
 *  高亮走 CSS Custom Highlight，不改正文 DOM（正文是 React 渲染的，插 <mark> 会被下次渲染冲掉或打乱）。 */
const SOURCE_HIGHLIGHT = "chat-quote-source";
let clearSourceHighlight = 0;
export function revealQuoteSource(range: Range) {
  const anchor = range.startContainer.parentElement;
  anchor?.scrollIntoView?.({ block: "center" });
  const registry = typeof CSS !== "undefined" ? (CSS as unknown as { highlights?: Map<string, unknown> }).highlights : undefined;
  const HighlightCtor = (globalThis as unknown as { Highlight?: new (...ranges: Range[]) => unknown }).Highlight;
  if (!registry || !HighlightCtor) return;
  registry.set(SOURCE_HIGHLIGHT, new HighlightCtor(range));
  window.clearTimeout(clearSourceHighlight);
  clearSourceHighlight = window.setTimeout(() => registry.delete(SOURCE_HIGHLIGHT), 2400);
}

function elementOf(node: Node | null): Element | null {
  return node instanceof Element ? node : node?.parentElement ?? null;
}

type Picked = { text: string; top: number; bottom: number; left: number; right: number };

/** 当前选区若整段落在 root 里的 AI 正文中，返回选中的文字与位置；否则 null。 */
export function pickQuote(root: HTMLElement | null): Picked | null {
  const selection = typeof window !== "undefined" ? window.getSelection() : null;
  if (!root || !selection || selection.rangeCount === 0 || selection.isCollapsed) return null;
  const range = selection.getRangeAt(0);
  const start = elementOf(range.startContainer)?.closest(ASSISTANT_TEXT);
  const end = elementOf(range.endContainer)?.closest(ASSISTANT_TEXT);
  // 起点、终点要在同一条回复里（做空第一轮）：跨两条回复拖选时，中间的用户消息、工具行文字也会被选进来。
  if (!start || start !== end || !root.contains(start)) return null;
  const text = selection.toString().trim();
  if (!text) return null;
  const rect = typeof range.getBoundingClientRect === "function" ? range.getBoundingClientRect() : null;
  // 选区已经滚出对话区（上翻或下翻看别处）：不给按钮，免得它钉在窗口边上、离开选中的字。
  const view = root.getBoundingClientRect();
  if (rect && view.height > 0 && (rect.bottom < view.top || rect.top > view.bottom)) return null;
  return { text, top: rect?.top ?? 0, bottom: rect?.bottom ?? 0, left: rect?.left ?? 0, right: rect?.right ?? 0 };
}

export function QuoteSelection({ root, onQuote }: { root: RefObject<HTMLElement | null>; onQuote: (text: string) => void }) {
  const t = useT();
  const [picked, setPicked] = useState<Picked | null>(null);
  useEffect(() => {
    let frame = 0;
    // 选区在拖动中会连发很多次 selectionchange，合到下一帧算一次。
    const update = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => setPicked(pickQuote(root.current)));
    };
    const scroller = root.current;
    document.addEventListener("selectionchange", update);
    scroller?.addEventListener("scroll", update, { passive: true });
    window.addEventListener("resize", update);
    return () => {
      cancelAnimationFrame(frame);
      document.removeEventListener("selectionchange", update);
      scroller?.removeEventListener("scroll", update);
      window.removeEventListener("resize", update);
    };
  }, [root]);
  if (!picked) return null;
  // iPhone 实拍里系统菜单也会出现在选区下方，两侧都要为拖动手柄和菜单留空。
  // 钳在滚动视口内，防止贴顶选字压住顶栏或贴底选字压住输入框。
  const coarse = typeof window.matchMedia === "function" && window.matchMedia("(pointer: coarse)").matches;
  const view = root.current?.getBoundingClientRect();
  const minTop = view && view.height > 0 ? Math.max(8, view.top + 8) : 8;
  const height = coarse ? 36 : 30;
  const gap = coarse ? 80 : 8;
  const viewBottom = view && view.height > 0 ? view.bottom : window.innerHeight;
  const maxTop = Math.max(minTop, viewBottom - height - 8);
  const below = picked.bottom + gap;
  const above = picked.top - gap - height;
  // 两边都放不下时，触屏选剩余空间更大的一侧。
  const preferBelow = coarse
    ? below <= maxTop || maxTop - below >= above - minTop
    : above < minTop;
  const rawTop = preferBelow ? below : above;
  const top = Math.min(Math.max(minTop, rawTop), maxTop);
  const minLeft = view && view.width > 0 ? Math.max(8, view.left + 8) : 8;
  const maxLeft = view && view.width > 0 ? Math.max(minLeft, view.right - 88) : Math.max(8, window.innerWidth - 96);
  const left = Math.min(Math.max(minLeft, picked.right - 40), maxLeft);
  return (
    <button
      type="button"
      className="chat-quote-button"
      style={{ top, left }}
      // 按下时不让浏览器先把选区清掉（清掉了 click 时就拿不到选中的字）。
      onMouseDown={(event) => event.preventDefault()}
      onClick={() => {
        onQuote(picked.text);
        window.getSelection()?.removeAllRanges();
        setPicked(null);
      }}
      data-tip={t.chat.quoteTip}
    >
      {t.chat.quote}
    </button>
  );
}
