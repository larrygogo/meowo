// 对话日志（宿主写、chat-journal 推送）的订阅：先拿快照，之后每收到一批就按条目 id 合并；漏了批次
// （游标对不上）用 since 补齐。手机页没有事件通道：兜底轮询带回的游标比手里新时用 since 补（cursorHint），
// 时间线与桌面同一套。对话会话页和终端会话页的「加载更早」都经这里往上翻。

import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { chatJournalSince, chatJournalSnapshot } from "../../api";
import { JournalTimeline } from "../../chat/journal";
import type { JournalBatch } from "../../generated/contracts/JournalBatch";
import type { JournalItem } from "../../generated/contracts/JournalItem";
import { useTauriEvent } from "../../hooks/useTauriEvent";
import { remoteUi } from "../../remoteMode";

type Options = {
  sessionId: number;
  /** 这条会话的内容来自日志（历史接口报 journal，且是当前会话）。 */
  live: boolean;
  /** 兜底轮询带回的日志游标（history.offset）。 */
  cursorHint: number;
  /** 快照到了（首屏可以画了）：hasMore 表示顶上还有更早的。 */
  onLoaded?: (hasMore: boolean) => void;
};

export type JournalState = {
  /** 仍在运行的跨页任务只进停靠栏，不把前一页的孤立工具插到正文顶部。 */
  dockList?: JournalItem[];
  /** 日志条目原样；不是日志会话或快照还没到时为 null。 */
  list: JournalItem[] | null;
  ready: boolean;
  /** 顶上还有更早的（长会话只读了尾部一页）。 */
  hasMore: boolean;
  /** 日志里有在跑的回合：宿主发出 prompt 时立刻写回合行并推送，比轮询带回的会话状态早一两秒。 */
  turnRunning: boolean;
  turnRunningRef: { readonly current: boolean };
  /** 往上翻一页。返回 null 表示不是日志会话；否则返回翻完之后顶上是否还有。 */
  loadEarlier: () => Promise<boolean | null>;
};

type OwnedJournal = {
  owner: number;
  dockList?: JournalItem[];
  list: JournalItem[] | null;
  ready: boolean;
  hasMore: boolean;
  turnRunning: boolean;
};

const emptyJournal = (owner: number): OwnedJournal => ({
  owner,
  list: null,
  ready: false,
  hasMore: false,
  turnRunning: false,
});

export function useJournal({ sessionId, live, cursorHint, onLoaded }: Options): JournalState {
  // 日志状态挂上归属（owner），与 useSessionTimeline 同口径：切会话那一帧 effect 还没跑，
  // 若不按归属屏蔽，下游的 useSessionActivity → useSessionChanges 会把上一会话改过的文件
  // 当成本会话的 touched 发给后端，把别的项目的仓库永久粘进本会话（2026-12-14 客户反馈）。
  // 手机返回列表时 ChatWindow 仍在，复用最近几条正文。只保存数据，旧请求不能改到新挂载的时间线。
  const [recent] = useState(() => new Map<number, JournalBatch>());
  const [state, setState] = useState<OwnedJournal>(() => emptyJournal(sessionId));
  const owns = live && state.owner === sessionId;
  const list = owns ? state.list : null;
  const ready = owns ? state.ready : false;
  const hasMore = owns ? state.hasMore : false;
  const turnRunning = owns ? state.turnRunning : false;
  const turnRunningRef = useRef(false);
  turnRunningRef.current = turnRunning;
  const timelineRef = useRef<JournalTimeline | null>(null);
  const sessionRef = useRef(sessionId);
  sessionRef.current = sessionId;
  const onLoadedRef = useRef(onLoaded);
  onLoadedRef.current = onLoaded;

  const render = useCallback((timeline: JournalTimeline) => {
    if (timelineRef.current !== timeline || sessionRef.current !== timeline.sessionId) return;
    const next = timeline.list();
    const floor = timeline.floor;
    const pinned = floor !== null && next.some((item) => item.ord < floor && item.body.kind === "tool_call");
    if (remoteUi() && timeline.ready && timeline.sessionId > 0) {
      const { sessionId: id, cursor, hasMore } = timeline;
      recent.delete(id);
      // 回合和仍在跑的跨页任务单独缓存，避免回放拉低下沿、翻页跳过中间内容。
      const turns = floor === null ? [] : next.filter((item) => item.ord < floor);
      const items = floor === null ? next : next.filter((item) => item.ord >= floor);
      recent.set(id, { sessionId: id, cursor, hasMore, items, ...(turns.length > 0 ? { turns } : {}), from: 0, reset: true });
      if (recent.size > 8) {
        const oldest = recent.keys().next().value;
        if (oldest !== undefined) recent.delete(oldest);
      }
    }
    const running = next.some((item) => item.body.kind === "turn" && item.body.state === "running");
    turnRunningRef.current = running;
    setState({
      owner: timeline.sessionId,
      list: pinned && floor !== null ? next.filter((item) => item.ord >= floor || item.body.kind === "turn") : next,
      dockList: pinned ? next : undefined,
      ready: timeline.ready,
      hasMore: timeline.hasMore,
      turnRunning: running,
    });
  }, [recent]);

  const pending = useRef<{ timeline: JournalTimeline; cursor: number } | null>(null);
  const catchUp = useCallback(async (timeline: JournalTimeline) => {
    if (pending.current?.timeline === timeline && pending.current.cursor === timeline.cursor) return;
    const request = { timeline, cursor: timeline.cursor };
    pending.current = request;
    try {
      const batch = await chatJournalSince(timeline.sessionId, timeline.cursor);
      if (timeline.apply(batch) === "applied") render(timeline);
    } catch {
      // 补不上就等下一批或兜底轮询发现游标落后再补。
    } finally {
      if (pending.current === request) pending.current = null;
    }
  }, [render]);

  // 在浏览器绘制空态前恢复缓存。
  useLayoutEffect(() => {
    if (!live) {
      setState(emptyJournal(sessionId));
      timelineRef.current = null;
      turnRunningRef.current = false;
      return;
    }
    const timeline = new JournalTimeline(sessionId);
    timelineRef.current = timeline;
    let retry: number | undefined;
    const load = () => {
      chatJournalSnapshot(sessionId)
        .then((batch) => {
          if (timelineRef.current !== timeline) return;
          const result = timeline.apply(batch);
          if (result !== "ignored") render(timeline);
          if (result === "gap") void catchUp(timeline);
          // 长会话只读了尾部一页：顶上给「加载更早」（6.14）。
          onLoadedRef.current?.(timeline.hasMore);
        })
        // 读库失败（锁、IO）：隔一秒再取，不让页面一直空着。
        .catch(() => {
          if (timelineRef.current === timeline) retry = window.setTimeout(load, 1000);
        });
    };
    const cached = recent.get(sessionId);
    if (cached) {
      timeline.apply(cached);
      render(timeline);
      onLoadedRef.current?.(timeline.hasMore);
      void catchUp(timeline);
    } else {
      setState(emptyJournal(sessionId));
      load();
    }
    return () => {
      window.clearTimeout(retry);
      if (timelineRef.current === timeline) timelineRef.current = null;
    };
  }, [live, sessionId, render, catchUp, recent]);

  useTauriEvent<JournalBatch>("chat-journal", (event) => {
    const timeline = timelineRef.current;
    if (!timeline) return;
    const result = timeline.apply(event.payload);
    if (result === "applied") render(timeline);
    else if (result === "gap") void catchUp(timeline);
  });

  // 兜底轮询带回的游标比手里的新：推送丢过，补齐。快照还没回来时不补：快照本身就是全量，和它并发的
  // since(0) 会和它抢先后；ready 在依赖里：轮询早于快照带回了最终游标时，快照到了也要补一次。
  useEffect(() => {
    const timeline = timelineRef.current;
    if (timeline?.ready && cursorHint > timeline.cursor) void catchUp(timeline);
  }, [cursorHint, ready, list, catchUp]);

  const loadEarlier = useCallback(async () => {
    const timeline = timelineRef.current;
    if (!timeline) return null;
    if (timeline.floor === null) return false;
    const batch = await chatJournalSnapshot(timeline.sessionId, timeline.floor);
    if (timelineRef.current !== timeline || sessionRef.current !== timeline.sessionId) return timeline.hasMore;
    timeline.prepend(batch);
    render(timeline);
    return timeline.hasMore;
  }, [render]);

  return { list, dockList: owns ? state.dockList : undefined, ready, hasMore, turnRunning, turnRunningRef, loadEarlier };
}
