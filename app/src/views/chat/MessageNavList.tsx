import { memo, useCallback, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { busyProps } from "../../busyButton";
import { useDismissable } from "../../hooks/useDismissable";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icRefresh, icSearch, icTerminal } from "../../icons/glyphs";
import { icArrowUp } from "../../icons/glyphs.chat";
import type { UserNavEntry } from "./UserMessageNav";

export type NavHistory = {
  hasEarlier: boolean;
  loadingEarlier: boolean;
  earlierError: boolean;
  loadEarlier: () => Promise<void>;
};

export type NavBox = { top: number; height: number; left: number | null; expand: number; rowHeight: number };

type Contents = {
  entries: readonly UserNavEntry[];
  activeId: string | null;
  box: NavBox | null;
};

type Props = Contents & { history?: NavHistory; jump: (id: string) => void };

const OVERSCAN = 5;

export function MessageNavList({ entries, activeId, box, history, jump }: Props) {
  const t = useT();
  const root = useRef<HTMLElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const [held, setHeld] = useState<Contents | null>(null);
  const [query, setQuery] = useState("");
  const [first, setFirst] = useState(0);
  const [focusIndex, setFocusIndex] = useState<number | null>(null);
  const [requested, setRequested] = useState<Contents | null>(null);

  // 13 条目录悬停第 9 条时，补入历史并追加一条新消息会让同一坐标点中第 10 条。
  // 选取期间固定标题、顺序、阅读位置和容器位置。点击仍按消息 ID 查找当前气泡。
  const open = () => setHeld((current) => current ?? { entries, activeId, box });
  const close = useCallback(() => {
    setHeld(null);
    setQuery("");
    setRequested(null);
  }, []);
  useDismissable(root, {
    open: !!held,
    swallowOutsideClick: false,
    closeOnBlur: true,
    onClose: () => {
      if (document.activeElement instanceof HTMLElement && root.current?.contains(document.activeElement)) {
        document.activeElement.blur();
      }
      close();
    },
  });

  const source = held?.entries ?? entries;
  const current = held ? held.activeId : activeId;
  const bounds = held?.box ?? box;
  const rowHeight = bounds?.rowHeight ?? 32;
  const capacity = Math.max(2, Math.floor(((bounds?.height || 480) - 160) / rowHeight));
  const count = Math.min(source.length, capacity);
  const needle = query.trim().toLowerCase();
  const matches = useMemo(() => {
    if (!needle) return null;
    const indices: number[] = [];
    source.forEach((entry, index) => {
      const label = entry.kind === "image" ? t.chat.messageNavImage : entry.label;
      if (label.toLowerCase().includes(needle)) indices.push(index);
    });
    return indices;
  }, [source, needle, t.chat.messageNavImage]);
  const total = matches?.length ?? source.length;
  const start = Math.max(0, Math.min(first, total - count) - OVERSCAN);
  const end = Math.min(total, first + count + OVERSCAN + 1);
  const prefix = useMemo(() => {
    if (entries === source) return 0;
    return entries.findIndex((entry) => entry.id === source[0].id);
  }, [entries, source]);
  const canPage = prefix > 0 || history?.hasEarlier;
  const showSearch = held && (source.length > capacity || source.length >= 8 || canPage || query.length > 0);

  // 只滚目录自己的视口。收起后才跟随正文，搜索时从第一个匹配项开始。
  const scrollTo = useCallback((index: number) => {
    const node = list.current;
    if (!node) return;
    const top = Math.max(0, index) * rowHeight;
    node.scrollTop = top;
    setFirst(Math.floor(node.scrollTop / rowHeight));
  }, [rowHeight]);
  useLayoutEffect(() => {
    if (held) return;
    const index = entries.findIndex((entry) => entry.id === activeId);
    if (index < 0) return;
    const from = (list.current?.scrollTop ?? 0) / rowHeight;
    if (index < from) scrollTo(index);
    else if (index >= from + count) scrollTo(index - count + 1);
  }, [held, activeId, entries, rowHeight, count, scrollTo]);

  // 只有主动向前翻页才纳入新到的历史。请求期间已移回候选行时，留到下一次翻页再显示。
  const earlier = async () => {
    if (!held || history?.loadingEarlier) return;
    if (prefix <= 0) await history?.loadEarlier();
    setRequested(held);
  };
  useLayoutEffect(() => {
    if (!requested) return;
    setRequested(null);
    if (requested !== held || prefix <= 0 || list.current?.matches(":hover")) return;
    setHeld({ ...requested, entries: [...entries.slice(0, prefix), ...requested.entries] });
    scrollTo(0);
  }, [requested, held, prefix, entries, scrollTo]);

  const select = useCallback((id: string, pointer: boolean) => {
    jump(id);
    if (pointer) close();
    else setHeld((current) => current && { ...current, activeId: id });
  }, [jump, close]);

  // Home / End 可以跨越尚未挂载的行，等可视区更新后再移焦。
  useLayoutEffect(() => {
    if (focusIndex === null) return;
    list.current?.querySelector<HTMLElement>(`[aria-posinset="${focusIndex + 1}"]`)?.focus({ preventScroll: true });
    setFocusIndex(null);
  }, [focusIndex]);

  const navigate = (event: KeyboardEvent<HTMLElement>) => {
    if (event.nativeEvent.isComposing || !(event.target instanceof HTMLElement) || !total) return;
    const input = event.target instanceof HTMLInputElement;
    if (input && event.key === "Enter" && matches) {
      event.preventDefault();
      select(source[matches[0]].id, true);
      return;
    }
    if (input && event.key !== "ArrowDown") return;
    const position = event.target.getAttribute("aria-posinset");
    if (!position && !input) return;
    const index = Number(position) - 1;
    const destinations: Record<string, number> = {
      ArrowDown: index + 1, ArrowUp: index - 1, Home: 0, End: total - 1,
      PageDown: index + count, PageUp: index - count,
    };
    if (typeof destinations[event.key] !== "number") return;
    event.preventDefault();
    const next = Math.min(total - 1, Math.max(0, destinations[event.key]));
    if (event.key === "PageUp" || event.key === "PageDown") scrollTo(first + next - index);
    else if (next < first) scrollTo(next);
    else if (next >= first + count) scrollTo(next - count + 1);
    setFocusIndex(next);
  };
  const earlierLabel = history?.loadingEarlier ? t.chat.loadingEarlier : history?.earlierError ? t.chat.retryNow : t.chat.messageNavEarlier;

  return (
    <nav
      ref={root}
      className={"chat-msg-nav" + (bounds?.left == null ? " is-edge" : "") + (held ? " is-open" : "")}
      aria-label={t.chat.messageNav}
      onPointerEnter={open}
      onPointerLeave={() => { if (!root.current?.contains(document.activeElement)) close(); }}
      onFocus={open}
      onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget) && !event.currentTarget.matches(":hover")) close();
      }}
      onKeyDown={navigate}
      style={bounds ? { top: bounds.top, height: bounds.height, left: bounds.left ?? undefined,
        ["--nav-expand" as string]: `${bounds.expand}px`, ["--nav-row" as string]: `${rowHeight}px` } : undefined}
    >
      <div className="chat-msg-nav-body" style={{ height: count * rowHeight }}>
        {showSearch && (
          <div className="chat-msg-nav-search">
            <Icon glyph={icSearch} size={14} />
            <input type="search" value={query} aria-label={t.chat.messageNavSearch} placeholder={t.chat.messageNavSearch}
              onChange={(event) => { setQuery(event.target.value); scrollTo(0); }} />
            <span role="status">{total}</span>
            {canPage && (
              <button type="button" aria-label={earlierLabel} data-tip={earlierLabel}
                {...busyProps(!!history?.loadingEarlier, () => void earlier())}>
                <Icon glyph={history?.earlierError ? icRefresh : icArrowUp} size={14} />
              </button>
            )}
          </div>
        )}
        <div className="chat-msg-nav-list" ref={list}
          onScroll={(event) => setFirst(Math.floor(event.currentTarget.scrollTop / rowHeight))}>
          {!total && <div className="chat-msg-nav-empty">{t.chat.searchNoMatch}</div>}
          <div style={{ height: total * rowHeight, paddingTop: start * rowHeight }}>
            {Array.from({ length: end - start }, (_, offset) => {
              const position = start + offset;
              const index = matches?.[position] ?? position;
              const entry = source[index];
              return <NavItem key={entry.id} id={entry.id} label={entry.kind === "image" ? t.chat.messageNavImage : entry.label}
                kind={entry.kind} index={index} position={position} total={total} active={entry.id === current} jump={select} />;
            })}
          </div>
        </div>
      </div>
    </nav>
  );
}

// 阅读线跨过一条消息时，只有原位置和新位置需要更新。
const NavItem = memo(function NavItem({ id, label, kind, index, active, jump, position, total }: UserNavEntry & {
  index: number;
  position: number;
  total: number;
  active: boolean;
  jump: (id: string, pointer: boolean) => void;
}) {
  return (
    <button
      type="button"
      data-nav-id={id}
      aria-posinset={position + 1}
      aria-setsize={total}
      className={"chat-msg-nav-item" + (active ? " is-active" : "")}
      aria-label={label}
      aria-current={active ? "true" : undefined}
      data-tip={label.length > 120 ? label.slice(0, 120) + "…" : label}
      data-tip-placement="left"
      onClick={(event) => jump(id, event.detail > 0)}
    >
      <i className="chat-msg-nav-bar" aria-hidden="true" />
      <span className="chat-msg-nav-label">
        <span className="chat-msg-nav-index" aria-hidden="true">{String(index + 1).padStart(2, "0")}</span>
        {kind === "command" && <Icon glyph={icTerminal} size={12} />}
        <span className="chat-msg-nav-text" data-tip-overflow="">{label}</span>
      </span>
    </button>
  );
});
