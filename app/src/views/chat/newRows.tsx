// 「新消息」分隔线：离开期间（切去别的会话，或窗口失焦、手机页切到后台）有新消息，回来时在第一条新消息上方
// 画一条细线，原本跟着最新消息的人直接停在这条线上，不再一进来就落到最底下、把没看的内容整段跳过。
// 没有新消息照旧到底。用户在这个会话里打字后线消失；每个会话各记一份读到哪（最近 MEMORY_LIMIT 个）。
//
// 终端会话（ChatItem 时间线）和对话会话（日志条目时间线）共用：条目的 id、计不计数、时间戳由调用方给。
// 计数口径同「回到最新」的未读数（useStickToBottom 的 countsAsUnseen、journalFacts 的 journalCountsAsUnseen）。
//
// 「回来」那一刻屏上可能还是切走前的快照（historyCache），补读要等下一轮拉取才到。所以回来时先把屏上已有、
// 排在读到位置之后的算作没看的；没有的话，之后补到的条目按时间戳认：创建时刻早于回来时刻的是离开期间写的，
// 回来之后才写的是看着它出现的，不算。

import { createContext, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type RefObject } from "react";
import { useT } from "../../i18n";

/** 离开时一条计数的条目都还没有：之后来的全算新的。 */
const BEFORE_ALL = "";

type Pending = {
  /** 读到的最后一条（计数口径）的 id，或 BEFORE_ALL。 */
  after: string;
  /** 回来的时刻（毫秒）。 */
  since: number;
  /** 回来后还没见过非空的时间线：下一次见到的条目都是离开期间就有的，不看时间戳。 */
  fresh: boolean;
};

export type Seen = {
  /** 离开时读到哪（离开期间才有）。 */
  left: string | null;
  /** 回来了、还在等补读的条目。 */
  pending: Pending | null;
  /** 分隔线画在这条上方，直到用户在这个会话里打字。 */
  missed: string | null;
  /** 刚认出来、还没把视口带过去。 */
  arriving: boolean;
};

export const NOT_SEEN: Seen = { left: null, pending: null, missed: null, arriving: false };

export type RowsView<T> = {
  items: readonly T[];
  idOf: (item: T) => string;
  counts: (item: T) => boolean;
  /** 条目创建时刻（毫秒）；拿不到（乐观回显）为 null，这种条目不按时间戳认。 */
  stampOf: (item: T) => number | null;
};

/** 离开：记下读到的最后一条。线还画着（没回过话）就留着它不动：人可能读到一半。 */
export function leaveRows<T>(seen: Seen, view: RowsView<T>): Seen {
  if (seen.missed !== null && view.items.some((item) => view.idOf(item) === seen.missed)) {
    return { ...seen, left: null, pending: null, arriving: false };
  }
  // 回来后补读还没到又走了：读到的位置仍是上一次离开时那条。
  if (seen.pending) return { ...NOT_SEEN, left: seen.pending.after };
  if (view.items.length === 0) return NOT_SEEN;
  for (let index = view.items.length - 1; index >= 0; index -= 1) {
    if (view.counts(view.items[index])) return { ...NOT_SEEN, left: view.idOf(view.items[index]) };
  }
  return { ...NOT_SEEN, left: BEFORE_ALL };
}

/** 回来：开始认离开期间的新条目。 */
export function returnRows(seen: Seen, now: number): Seen {
  if (seen.left === null) return seen;
  return { ...seen, left: null, pending: { after: seen.left, since: now, fresh: true } };
}

/** 时间线变了（含回来那一刻）：在读到的位置之后找第一条没看的。 */
export function settleRows<T>(seen: Seen, view: RowsView<T>): Seen {
  const pending = seen.pending;
  if (!pending || view.items.length === 0) return seen;
  let start = 0;
  if (pending.after !== BEFORE_ALL) {
    start = view.items.findIndex((item) => view.idOf(item) === pending.after) + 1;
    // 读到的那条已经不在时间线里（换了一页、清空过上下文）：认不出从哪开始算新，不画线。
    if (start === 0) return { ...seen, pending: null };
  }
  for (let index = start; index < view.items.length; index += 1) {
    const item = view.items[index];
    if (!view.counts(item)) continue;
    const stamp = view.stampOf(item);
    if (pending.fresh || (stamp !== null && stamp <= pending.since)) {
      return { ...seen, pending: null, missed: view.idOf(item), arriving: true };
    }
  }
  return pending.fresh ? { ...seen, pending: { ...pending, fresh: false } } : seen;
}

// 各会话读到哪：切走时写、回来时读。只在内存里，重开应用不保留（重开后照旧到底）。
const MEMORY_LIMIT = 50;
const memory = new Map<string, Seen>();
function remember(key: string, seen: Seen) {
  memory.delete(key);
  if (seen === NOT_SEEN || (seen.left === null && seen.pending === null && seen.missed === null)) return;
  memory.set(key, seen);
  while (memory.size > MEMORY_LIMIT) memory.delete(memory.keys().next().value!);
}

/** 测试用：清空各会话的记录。 */
export function resetNewRowsMemory() {
  memory.clear();
  focused = true;
}

// 窗口在不在前台：可见且有焦点。焦点挪进右侧面板的浏览器（iframe）时窗口也会收到 blur，那时
// document.hasFocus() 仍为真，不算离开。
let focused = true;
const subscribers = new Set<() => void>();
function onFocusChange(event: Event) {
  focused = event.type === "focus" || (event.type === "blur" ? document.hasFocus() : focused);
  for (const notify of subscribers) notify();
}
function subscribeForeground(notify: () => void) {
  if (subscribers.size === 0) {
    window.addEventListener("focus", onFocusChange);
    window.addEventListener("blur", onFocusChange);
    document.addEventListener("visibilitychange", onFocusChange);
  }
  subscribers.add(notify);
  return () => {
    subscribers.delete(notify);
    if (subscribers.size > 0) return;
    window.removeEventListener("focus", onFocusChange);
    window.removeEventListener("blur", onFocusChange);
    document.removeEventListener("visibilitychange", onFocusChange);
  };
}
const foregroundNow = () => focused && document.visibilityState !== "hidden";
export function useWindowForeground(): boolean {
  return useSyncExternalStore(subscribeForeground, foregroundNow);
}

export type NewRowsMarker = {
  /** 分隔线画在这条上方；null = 不画。 */
  id: string | null;
  /** 用户在这个会话里回了话：线收掉。 */
  dismiss: () => void;
};

/** 分隔线的元素上带这个属性，回来时按它找位置。 */
const MARKER_ATTR = "data-new-rows";

/**
 * 认出离开期间的第一条新消息，并在刚认出时把视口带到分隔线（reveal 由 useStickToBottom 的 revealAt 给：只带原本
 * 跟着最新消息的人）。必须排在换会话复位滚动（resetForSession）之后调用：复位会重新打开自动跟随，排在后面才
 * 不会把刚停好的位置又钉回底部。
 */
export function useNewRowsMarker<T>({ memoryKey, view, visible, scrollRef, reveal }: {
  /** 一个会话一份，终端会话和对话会话的 id 各加前缀。 */
  memoryKey: string;
  view: RowsView<T>;
  /** 这条时间线此刻在给人看（不在别的页盖着）。 */
  visible: boolean;
  scrollRef: RefObject<HTMLElement | null>;
  /** 把视口带到这个元素；unseen = 线下面有几条没看的（「回到最新」的未读数从这里起算）。 */
  reveal: (el: HTMLElement, unseen: number) => void;
}): NewRowsMarker {
  const foreground = useWindowForeground();
  const watching = foreground && visible;
  const [seen, setSeen] = useState<Seen>(() => memory.get(memoryKey) ?? NOT_SEEN);
  const state = useRef({ key: memoryKey, watching: false, view, seen });

  useLayoutEffect(() => {
    const cur = state.current;
    let next = cur.seen;
    if (cur.key !== memoryKey) {
      // 换会话：旧会话按离开记下（时间线还是上一次提交时那份），新会话取它自己的记录，按「回来」处理。
      remember(cur.key, cur.watching ? leaveRows(cur.seen, cur.view) : cur.seen);
      next = memory.get(memoryKey) ?? NOT_SEEN;
      cur.key = memoryKey;
      cur.watching = false;
    }
    if (cur.watching && !watching) next = leaveRows(next, view);
    else if (!cur.watching && watching) next = returnRows(next, Date.now());
    if (watching) next = settleRows(next, view);
    cur.watching = watching;
    cur.view = view;
    if (next !== cur.seen) {
      cur.seen = next;
      remember(memoryKey, next);
      setSeen(next);
    }
  }, [memoryKey, watching, view]);

  // 卸载（换成另一种会话页）也算离开。
  useLayoutEffect(() => () => {
    const cur = state.current;
    remember(cur.key, cur.watching ? leaveRows(cur.seen, cur.view) : cur.seen);
  }, []);

  const shown = seen.missed !== null && state.current.key === memoryKey ? seen.missed : null;

  // 刚认出来：把视口带到线上（只一次）。线下面有几条没看的，交给「回到最新」当未读数。
  const { items, idOf, counts } = view;
  useLayoutEffect(() => {
    if (!seen.arriving || shown === null) return;
    const el = scrollRef.current?.querySelector<HTMLElement>(`[${MARKER_ATTR}]`);
    if (el) {
      const at = items.findIndex((item) => idOf(item) === shown);
      let unseen = 0;
      for (let index = Math.max(0, at); index < items.length; index += 1) if (counts(items[index])) unseen += 1;
      reveal(el, unseen);
    }
    const next = { ...state.current.seen, arriving: false };
    state.current.seen = next;
    remember(memoryKey, next);
    setSeen(next);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 只在认出来那一刻跑；items 等取当时的值
  }, [seen.arriving, shown]);

  const dismiss = useCallback(() => {
    const cur = state.current;
    if (cur.seen.missed === null && cur.seen.pending === null && cur.seen.left === null) return;
    cur.seen = NOT_SEEN;
    remember(cur.key, NOT_SEEN);
    setSeen(NOT_SEEN);
  }, []);

  // 在这个会话的输入框（或终端）里打字就是回了话：线收掉。区内搜索、面板里的输入不算。
  // 回来后还在等补读时也听：人已经开始回话，补到的旧消息不必再画线。
  const listening = shown !== null || seen.pending !== null;
  useEffect(() => {
    if (!listening) return;
    const onInput = (event: Event) => {
      if (event.target instanceof Element && event.target.closest(".chat-compose, .managed-terminal")) dismiss();
    };
    document.addEventListener("beforeinput", onInput, true);
    return () => document.removeEventListener("beforeinput", onInput, true);
  }, [listening, dismiss]);

  return useMemo(() => ({ id: shown, dismiss }), [shown, dismiss]);
}

/** 时间线里的分隔线位置：Transcript / JournalTranscript 外面包一层，消息行和折叠栏按 id 认。 */
export const NewRowsContext = createContext<string | null>(null);

/** 这条消息是不是离开期间的第一条：是就在它上方画线。 */
export function NewRowsMark({ id }: { id: string }) {
  const marked = useContext(NewRowsContext);
  return marked !== null && marked === id ? <NewRowsDivider /> : null;
}

/** 收起的回合里藏着第一条新消息：线画在折叠栏上方（ids = 收起时看不见的条目）。 */
export function NewRowsFoldMark({ ids }: { ids: readonly string[] }) {
  const marked = useContext(NewRowsContext);
  return marked !== null && ids.includes(marked) ? <NewRowsDivider /> : null;
}

function NewRowsDivider() {
  const t = useT();
  return (
    <div className="chat-new-rows" role="separator" aria-label={t.chat.newRows} {...{ [MARKER_ATTR]: "" }}>
      <span>{t.chat.newRows}</span>
    </div>
  );
}
