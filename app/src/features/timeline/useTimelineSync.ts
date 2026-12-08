// 时间线与后端同步：快照回写、读取（refresh）、兜底轮询（手机 650ms / 桌面 2s）、事件合流（pty-output、
// chat-transcript 共用 200ms 窗口）、会话列表的首屏预取、向上翻页（loadEarlier）与顶部哨兵。
// 在 ChatWindow 原来 refresh 那段代码的位置调用；快照回写与哨兵两个 effect 跟着搬到这里（理由见 impl-4 报告：
// 它们与中间那些 effect 互不读写，先后不可观察）。
import { useCallback, useEffect, useRef, type Dispatch, type MutableRefObject, type RefObject, type SetStateAction } from "react";
import { getChatHistory, type ChatHistory } from "../../api";
import { useTauriEvent } from "../../hooks/useTauriEvent";
import { useVisibleInterval } from "../../hooks/useVisibleInterval";
import { reduceChatEvents } from "../../chat/reducer";
import { remoteUi } from "../../remoteMode";
import { logChatEvent } from "../../views/chat/chatDiag";
import { prefetchPending, recallHistory, rememberHistory, takePrefetch, trackPrefetch } from "../../views/chat/historyCache";
import { sameHistoryMeta } from "../../views/chat/historyMeta";
import type { PromptAck } from "../../views/chat/outgoingPrompts";
import { ANCHOR_PX, countsAsUnseen } from "../../views/chat/useStickToBottom";
import { REMOTE_LAST_SESSION_KEY, takeRestoredSession } from "./restoredSession";
import type { SessionTimeline } from "./useSessionTimeline";

/// C-14 收尾：流式刷新已事件驱动（托管会话 pty-output + 后端 transcript 文件 watch
/// 推送 chat-transcript，见下），兜底定时器降级为最终兜底——事件在窗口重挂间隙丢失、
/// watcher 重建等缝隙靠它补回，故桌面端从 650ms 降到 2s。远程模式没有 Tauri 事件桥，
/// 两条事件通道都收不到，轮询仍是唯一驱动，保持 650ms。单测（MODE==="test"，与
/// DevBadge 同一开关）也保持 650ms：一批历史测试的真实定时器等待是按这个节奏写的。
export function fallbackPollMs(): number {
  return remoteUi() || import.meta.env.MODE === "test" ? 650 : 2000;
}

export function useTimelineSync({
  sessionId, setSessionId, timeline, history, setHistory, setCapabilityOffset,
  activeSessionRef, switchedFromRef, undoPendingRef,
  scrollRef, followRef, awayCountRef, setAtBottom, onPtyOutput,
}: {
  sessionId: number;
  setSessionId: Dispatch<SetStateAction<number>>;
  timeline: SessionTimeline;
  history: ChatHistory | null;
  setHistory: Dispatch<SetStateAction<ChatHistory | null>>;
  setCapabilityOffset: Dispatch<SetStateAction<number>>;
  /** 当前会话 id 的实时镜像：晚到的响应据此作废。 */
  activeSessionRef: MutableRefObject<number>;
  /** 上一次换会话是从哪个会话换过来的（串内容日志的线索）。 */
  switchedFromRef: MutableRefObject<number>;
  /** 撤回等待期间为 true：refresh 据此采信「撤掉唯一一轮」的空重灌。 */
  undoPendingRef: MutableRefObject<boolean>;
  scrollRef: RefObject<HTMLDivElement | null>;
  /** 以下三项来自 useStickToBottom：翻页保位要跳过一次吸底、抬高未读快照、按落位重算吸底状态。 */
  followRef: MutableRefObject<boolean>;
  awayCountRef: MutableRefObject<number | null>;
  setAtBottom: Dispatch<SetStateAction<boolean>>;
  /** 本会话的 pty-output 帧到达（建议回复等订阅者，见 ChatWindow 的 subscribePtyOutput）。 */
  onPtyOutput: () => void;
}) {
  const {
    items, setItemsFor, timelineRef, offsetRef, earliestRef, tailGrowthRef, busyRef, failStreakRef,
    loading, setLoading, setFailed, setSyncLost, setLoadReason, setQueueAcks,
    hasEarlier, setHasEarlier, loadingEarlier, setLoadingEarlier, earlierError, setEarlierError,
  } = timeline;
  // 每次拿到新内容就刷新本会话的快照（historyCache），换走再切回时直接用它出画面。
  // 只记「已加载完、且确属当前会话」的状态：加载中/切换瞬间的半成品记进去，下次恢复就是错的。
  useEffect(() => {
    if (loading || sessionId <= 0 || !history || history.sessionId !== sessionId) return;
    rememberHistory(sessionId, { history, items, offset: offsetRef.current, earliest: earliestRef.current, hasEarlier });
  // eslint-disable-next-line react-hooks/exhaustive-deps -- offsetRef / earliestRef 是时间线 hook 的 ref，引用稳定
  }, [sessionId, history, items, hasEarlier, loading]);

  // 会话列表项按下/悬停即预取首屏（对照 Kimi 的 prefetchMainTranscript）：手机上从按下到
  // 点击生效、桌面上从悬停到点击都有一段空档，先读起来，点进去时多半已在快照里，直接出画面。
  // 已有快照、正在看、已在读的都跳过；读回来时人已经切过去了，就交给 refresh 记快照。
  const prefetchSession = useCallback((id: number) => {
    if (id <= 0 || id === activeSessionRef.current || recallHistory(id) || prefetchPending(id)) return;
    const request = getChatHistory(id, 0);
    trackPrefetch(id, request);
    request.then((next) => {
      if (activeSessionRef.current === id || (next.reset && next.items.length === 0)) return;
      if (next.sessionId !== id) {
        logChatEvent(id, { kind: "foreign_timeline", reason: "response_mismatch", detail: { from: next.sessionId, via: "prefetch" } });
        return;
      }
      rememberHistory(id, {
        history: { ...next, agentModes: next.agentModes ?? [] },
        // 对话会话的内容只读日志（useJournal 自己拉），预取不把后端换好的 ChatItem 记进快照，免得切过去时
        // 写进外壳的时间线（同轮询处 journalOwned；redteam-f6-2 指出的残留）。
        items: next.journal ? [] : reduceChatEvents([], next.items, true),
        offset: next.offset,
        earliest: next.earliest,
        hasEarlier: next.hasMore,
      });
    }).catch(() => {});
  // eslint-disable-next-line react-hooks/exhaustive-deps -- activeSessionRef 是装配层的 ref，引用稳定
  }, []);

  const refresh = useCallback(async () => {
    if (sessionId <= 0 || busyRef.current) {
      // 0(远程未选会话)与负数(冷启动临时 id)都不该停留在加载态——0 漏掉的话
      // 骨架屏占位会永远挂着。
      if (sessionId <= 0) setLoading(false);
      return;
    }
    busyRef.current = true;
    try {
      // 首读若已在列表上预取（按下/悬停时发出），直接接过那一发，不重复读。
      const requested = offsetRef.current;
      const prefetched = requested === 0 ? takePrefetch(sessionId) : undefined;
      const next = await (prefetched ?? getChatHistory(sessionId, requested));
      if (activeSessionRef.current !== sessionId) {
        // 人已经切走：这一发作废。带着消息的才记一行（切会话时常有，空批次不记，免得刷屏），串内容再发生时
        // 能对上「谁的结果晚到了」。
        if (next.items.length > 0) logChatEvent(activeSessionRef.current, { kind: "foreign_timeline", reason: "late_discarded", detail: { from: sessionId, count: next.items.length, via: "poll" } });
        return;
      }
      // 响应里写的会话和请求的不是同一个：一条都不收（O(1) 比较，做空审查 P3）。
      if (next.sessionId !== sessionId) {
        logChatEvent(sessionId, { kind: "foreign_timeline", reason: "response_mismatch", detail: { from: next.sessionId, count: next.items.length, via: "poll" } });
        return;
      }
      // 空批次的 reset 不采信:transcript 暂不可解析(换 profile 的路径切换途中、compaction
      // 重写期间 resolve 不到文件)时,后端会回 reset=true + items=[] + offset 原值。照单清屏
      // 会把整段历史抹掉,而 offset 不回 0,之后只拿增量,历史永久丢失。忽略这一发(消息、
      // offset、agentModes 全都不动),真正的「文件重建」reset 随后必然带全量 items 再来,
      // 到时再清不迟;offset 保持原值也让「文件确实变小」的场景在下一轮触发带内容的 reset。
      // 例外：CLI 撤回了最近几轮（undone，或我们正等着撤回生效——opencode 撤回靠换代重导，
      // 后端不标 undone），撤掉唯一一轮时整读结果确实为空，照单清屏。
      const emptyReset = next.reset && next.items.length === 0 && !next.undone && !undoPendingRef.current;
      const reset = next.reset && !emptyReset;
      if (!emptyReset) {
        setCapabilityOffset(next.offset);
        // hasMore 只有整读那一发才可能为 true，后续增量恒为 false——单独记下来。reset 重读
        // 按这一发重定（撤回后剩下的不满一屏时，「加载更早」不能还挂着）。
        // 桌面的日志会话按自己的时间线窗口判断（快照和往上翻时设），轮询带回的是手机页的窗口。
        if (!next.journal || remoteUi()) {
          if (reset) setHasEarlier(next.hasMore);
          else if (next.hasMore) setHasEarlier(true);
        }
        // 整读（首读/reset 重读）才采信 earliest：增量响应里它无意义（恒 0）。
        if (reset || offsetRef.current === 0) earliestRef.current = next.earliest;
        offsetRef.current = next.offset;
      }
      // 保留旧引用（而非无条件 setHistory）——稳态下这些字段一轮都不变，但 next 每次
      // 都是新对象，无脑 set 会让整个窗口每一轮都重渲染一次。items 已在下面单独短路。
      setHistory((prev) => {
        // mode 只在 transcript 出现新模式记录时随增量返回。普通增量为 null 时保留上次观测；
        // 文件 reset 则必须采信全量重读结果，避免沿用旧 transcript 的状态。
        const updates = next.agentModes ?? [];
        const agentModes = reset || prev?.sessionId !== next.sessionId
          ? updates
          : [...(prev?.agentModes ?? [])];
        if (!reset && prev?.sessionId === next.sessionId) {
          for (const update of updates) {
            const index = agentModes.findIndex((mode) => mode.dimension === update.dimension);
            if (index >= 0) agentModes[index] = update;
            else agentModes.push(update);
          }
        }
        // 刚切成功、还没有新回复的模型由宿主在快照里给出（session_settings::pinned_history_model，最终做空
        // P1/P2），这里照收，前端不另存钉子。
        const merged = { ...next, agentModes };
        return sameHistoryMeta(prev, merged) ? prev : merged;
      });
      // 从头读（offset 0）的这一发就是这个会话的全部内容：此前手上不该有任何消息（看过的会话走快照，
      // offset 不为 0）。真有，就是别处混进来的（串内容事故的兜底之二）——以这一发为准整段替换，并记一行。
      // 日志会话的内容由 chat-journal 推送先到，手上有条目是正常的，不算残留（redteam-3 N5）。
      // 手机页没有推送，日志靠轮询带回的游标补齐（useJournal 的 cursorHint），内容同样只读日志：
      // 轮询带回的 ChatItem 不再写进外壳的时间线（原先手机上 `&& !remoteUi()`，外壳拿它喂导航和停靠栏）。
      const journalOwned = next.journal;
      const leftover = !journalOwned && requested === 0 && timelineRef.current.owner === sessionId ? timelineRef.current.items.length : 0;
      if (leftover > 0) {
        // 残留的出处未知：记下这次是从哪个会话切过来的，以及残留首末两条的时间（不记正文），够对照 transcript 认出是谁的。
        const left = timelineRef.current.items;
        logChatEvent(sessionId, { kind: "foreign_timeline", reason: "first_read_leftover", detail: {
          from: switchedFromRef.current, count: leftover, first: left[0]?.timestamp, last: left[left.length - 1]?.timestamp,
        } });
      }
      const replace = reset || leftover > 0;
      // 内容来自对话日志的会话：桌面订阅 chat-journal 推送拿内容（见下面的 journalRef），这里只收元数据。
      if (!journalOwned) {
        setItemsFor(sessionId, (prev) => next.items.length || replace ? reduceChatEvents(prev, next.items, replace) : prev);
        // reset 整读回来的是全量历史，不是新落盘的内容，计进去同样会误判「答案已送达」。
        if (!reset) tailGrowthRef.current += next.items.length;
      }
      if (!emptyReset) {
        const acks = next.items.filter((item): item is PromptAck => item.type === "prompt_queued");
        if (reset) setQueueAcks(acks);
        else if (acks.length > 0) setQueueAcks((prev) => [...prev, ...acks]);
      }
      setLoading(false);
      setFailed(false);
      failStreakRef.current = 0;
      setSyncLost(false);
      setLoadReason(null);
      // 存储恢复的会话加载成功:解除恢复标记,此后的瞬时失败按普通失败处理。
      takeRestoredSession(sessionId);
    } catch (error) {
      // 远程从 localStorage 恢复的会话可能已被删/归档:恒失败会卡在「读取失败」,
      // 空态与自动拉抽屉都进不去。首败即放弃恢复回「选会话」空态(误伤瞬时网络
      // 抖动可接受——抽屉在场,点回去即可);用户手选的会话不受此影响。
      if (takeRestoredSession(sessionId)) {
        try {
          localStorage.removeItem(REMOTE_LAST_SESSION_KEY);
        } catch {
          /* ignore */
        }
        setSessionId(0);
        setLoading(false);
        return;
      }
      setLoading(false);
      setFailed(true);
      setLoadReason({ error });
      failStreakRef.current += 1;
      if (failStreakRef.current >= 3) setSyncLost(true);
    } finally {
      busyRef.current = false;
    }
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 其余都是 ref 与 useState setter，引用稳定；依赖同原来只认 sessionId 与 setItemsFor
  }, [sessionId, setItemsFor]);

  // 页面隐藏时跳过、重新可见立即补拉（useVisibleInterval）。换会话时 refresh 换引用，
  // 那一刻也要立刻拉一次——此前靠 effect 依赖 refresh 重跑做到，这里保留同样的行为。
  useEffect(() => {
    void refresh();
  }, [refresh]);
  useVisibleInterval(() => void refresh(), fallbackPollMs());

  // 事件驱动的提前刷新（C-14）：两条事件通道共用同一个 200ms 合流窗口——
  // - pty-output：托管会话的输出帧，agent 打印时 transcript 多半同步在写；
  // - chat-transcript：后端 watch 到 transcript 文件写入的推送（真·push），
  //   外部终端会话没有 pty-output，这条是它的实时通道。
  // 把「流式蹦字」的感知节奏压到输出帧粒度；兜底轮询见上。
  const outputRefreshTimerRef = useRef(0);
  const refreshRef = useRef(refresh);
  const scheduleEventRefresh = useCallback(() => {
    if (outputRefreshTimerRef.current) return; // 合流：高频输出下最多 200ms 一次
    outputRefreshTimerRef.current = window.setTimeout(() => {
      outputRefreshTimerRef.current = 0;
      void refreshRef.current?.();
    }, 200);
  }, []);
  useTauriEvent<{ sessionId: number }>("pty-output", (event) => {
    if (event.payload.sessionId !== activeSessionRef.current) return;
    scheduleEventRefresh();
    onPtyOutput();
  });
  useTauriEvent<{ sessionId: number }>("chat-transcript", (event) => {
    if (event.payload.sessionId !== activeSessionRef.current) return;
    scheduleEventRefresh();
  });
  refreshRef.current = refresh;
  useEffect(() => () => window.clearTimeout(outputRefreshTimerRef.current), []);

  /// 向上翻一屏被首读裁掉的更早消息，并保持用户当前看的那一行不动。
  /// 增量翻页：before = 当前窗口首行字节（earliestRef），后端只解析还没展示过的那段，
  /// 长会话反复上翻不再是整文件重读；翻到文件头（hasMore=false）后哨兵撤掉，翻页次数不限。
  /// 直接前插 items 会让滚动位置塌到顶部——记下加载前的 scrollHeight，补回增量即可。
  /// 与轮询共用 busyRef：两者都会写 items，交叉执行时先返回的一方会被后返回的
  /// 覆盖——轮询刚追加的新消息会被这里的前插抹掉（下一轮才补回来，表现为闪烁）。
  const loadEarlier = async () => {
    if (loadingEarlier || busyRef.current) return;
    busyRef.current = true;
    setLoadingEarlier(true);
    setEarlierError(false);
    const el = scrollRef.current;
    const prevHeight = el?.scrollHeight ?? 0;
    const prevTop = el?.scrollTop ?? 0;
    try {
      const page = await getChatHistory(sessionId, 0, undefined, earliestRef.current);
      if (activeSessionRef.current !== sessionId) {
        if (page.items.length > 0) logChatEvent(activeSessionRef.current, { kind: "foreign_timeline", reason: "late_discarded", detail: { from: sessionId, count: page.items.length, via: "earlier" } });
        return;
      }
      if (page.sessionId !== sessionId) {
        logChatEvent(sessionId, { kind: "foreign_timeline", reason: "response_mismatch", detail: { from: page.sessionId, count: page.items.length, via: "earlier" } });
        return;
      }
      // 前插：本屏是现有头部之前的一段。两条 reduce 接缝处的相邻去重（同戳同文 user_text
      // 等）由 reduceChatEvents 的既有规则顺带处理。
      // 与轮询共用 busyRef，此处 items 闭包就是当前值，可以先算合并结果再一次性落。
      const merged = reduceChatEvents(reduceChatEvents([], page.items, true), items, false);
      setItemsFor(sessionId, merged);
      // 前插的是旧消息，不算未读：未读快照同步抬高，否则「加载更早」会把徽章灌大。
      // 增量按 countsAsUnseen 同一口径数，与徽章计数一致。
      if (awayCountRef.current !== null) {
        awayCountRef.current += merged.filter(countsAsUnseen).length - items.filter(countsAsUnseen).length;
      }
      earliestRef.current = page.earliest;
      setHasEarlier(page.hasMore);
      // 跳过一次自动吸底，否则用户会被弹回最新消息。
      followRef.current = false;
      requestAnimationFrame(() => {
        const node = scrollRef.current;
        if (!node) return;
        // 保位是程序化定位：必须瞬移，smooth 会把「保持原位」动画成一次上下滑动。
        const behavior = node.style.scrollBehavior;
        node.style.scrollBehavior = "auto";
        node.scrollTop = prevTop + (node.scrollHeight - prevHeight);
        node.style.scrollBehavior = behavior;
        // 按落位重算吸底状态。内容不足一屏时 scrollTop 仍是 0，不会有 scroll 事件来
        // 恢复 followRef，漏掉这一步会让之后的新消息再也不自动滚到底。
        const at = node.scrollHeight - node.scrollTop - node.clientHeight <= ANCHOR_PX;
        followRef.current = at;
        setAtBottom(at);
      });
    } catch {
      // 失败不清空已有消息：顶部挂一行错误文案和重试按钮（此前静默吞掉）。
      // 哨兵在出错期间停摆，免得滚到顶就反复重试。
      setEarlierError(true);
    } finally {
      busyRef.current = false;
      setLoadingEarlier(false);
    }
  };

  // loadEarlier 每轮重建（它吃 items 的最新引用），观察者只建一次，靠这份 ref 取当下
  // 那一版——否则闭包里留着首帧的 items，前插会把刚追加的新消息整批丢掉。
  const loadEarlierRef = useRef(loadEarlier);
  loadEarlierRef.current = loadEarlier;
  // 「加载更早」的顶部哨兵：渲染在时间线最上方。
  const earlierSentinelRef = useRef<HTMLDivElement>(null);
  // 顶部哨兵：滚到离顶不到 200px 就把更早的一段补上，不用等人去点按钮（阈值与 Kimi
  // ChatPane 的 rootMargin 同值）。只在「人已离开底部」时翻页——贴着底部说明正在读最新
  // 消息，不打扰。不再摆「加载更早」按钮（用户要求去掉）：失败时才露一个重试。
  useEffect(() => {
    const node = earlierSentinelRef.current;
    if (!node || typeof IntersectionObserver !== "function" || earlierError) return;
    const observer = new IntersectionObserver((entries) => {
      if (!entries.some((entry) => entry.isIntersecting)) return;
      if (!hasEarlier || loadingEarlier || loading) return;
      // 贴底时不翻页，除非内容还不满一屏：那时既滚不动也离不开底部，不补就再也看不到更早的。
      const root = scrollRef.current;
      if (followRef.current && root && root.scrollHeight > root.clientHeight) return;
      void loadEarlierRef.current();
    }, { root: scrollRef.current ?? null, rootMargin: "200px 0px 0px 0px" });
    observer.observe(node);
    return () => observer.disconnect();
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 来自聊天滚动 hook 的 ref 对象，引用稳定
  }, [hasEarlier, loadingEarlier, earlierError, loading]);

  return { refresh, refreshRef, prefetchSession, loadEarlier, earlierSentinelRef };
}
