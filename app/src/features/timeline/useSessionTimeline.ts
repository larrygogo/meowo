// 对话页的时间线（终端会话的旧对话页与手机页）：消息列表与它属于哪个会话、加载/失败/同步中断、
// 「加载更早」的状态、transcript 的读取位置。分三个 hook，各在 ChatWindow 里原来那段代码的位置调用，
// effect 的注册先后不变：
// - useSessionTimeline（本文件）：状态本体、按归属写入（setItemsFor）、切会话时切归属并读快照（enter）。
// - useTimelineItems：渲染序列（乐观回显、接续会话的前序段）。
// - useTimelineSync：轮询与事件合流、首读预取、快照回写、向上翻页与顶部哨兵。
//
// 会话级的状态（加载中、失败、同步中断、加载更早、送达回执、读取位置）登记在 sessionScope，换会话时由
// 装配层的 scope.reset() 一并归零；切归属与读快照要带上新会话的 id，由 resetTo 在归零之后调 enter(id)。
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ChatItem } from "../../api";
import { logChatEvent } from "../../views/chat/chatDiag";
import type { PromptAck } from "../../views/chat/outgoingPrompts";
import { forgetHistory, recallHistory, type HistorySnapshot } from "../../views/chat/historyCache";
import { useSessionRef, useSessionState, type SessionScope } from "../../views/chat/sessionScope";

/** 列表不属于当前会话时渲染的空表（固定引用，免得下游 memo 每轮失效）。 */
export const NO_ITEMS: ChatItem[] = [];

export function useSessionTimeline({ sessionId, scope }: {
  sessionId: number;
  /** 会话级状态的归零登记处（ChatWindow 的 sessionScope）。 */
  scope: SessionScope;
}) {
  // 消息列表带上它属于哪个会话（owner）：渲染、增量合并、写快照只认 owner === 当前会话的那份。
  // 2026-11-26 用户实拍：新建会话的第一条消息上方出现了同工作区另一个会话 14:29 的旧回复
  // （新会话 transcript 干净、后端按 id 精确读取，内容与那个会话的前端快照吻合），具体是哪条
  // 异步路径把别的会话的内容写进来没能复现。所以不逐个补 guard，而是让所有写入口经 setItemsFor
  // 声明归属：别的会话的内容即便迟到落进来，也显示不到当前会话上，并写一行 foreign_timeline 日志。
  const [timeline, setTimeline] = useState<{ owner: number; items: ChatItem[] }>(() => ({ owner: sessionId, items: [] }));
  const items = timeline.owner === sessionId ? timeline.items : NO_ITEMS;
  const timelineRef = useRef(timeline);
  timelineRef.current = timeline;
  /** 写某个会话的消息列表。列表此刻不归这个会话（已经换走了）就丢弃这次写入：替换掉会把当前会话的列表清空，
   *  它之后的增量又从已推进的位置续读，已显示的历史就丢了（做空审查指出）。换会话只由 resetTo 切归属。 */
  const setItemsFor = useCallback((owner: number, next: ChatItem[] | ((prev: ChatItem[]) => ChatItem[])) => {
    const current = timelineRef.current;
    if (current.owner !== owner) {
      // 正常流程里写入前都有「还是不是这个会话」的同步守卫，走到这里就是那条没定位的竞态。
      logChatEvent(current.owner, { kind: "foreign_timeline", reason: "write_dropped", detail: { from: owner } });
    }
    setTimeline((prev) => {
      if (prev.owner !== owner) return prev;
      const value = typeof next === "function" ? next(prev.items) : next;
      return value === prev.items ? prev : { owner, items: value };
    });
  }, []);
  // 渲染时发现手上的列表属于别的会话（被藏起来了）：记一次，便于定位是谁写进来的。每对 (持有者, 当前会话) 只记一次。
  const foreignLoggedRef = useRef("");
  useEffect(() => {
    if (sessionId === 0 || timeline.owner === sessionId || timeline.items.length === 0) return;
    const key = `${timeline.owner}>${sessionId}`;
    if (foreignLoggedRef.current === key) return;
    foreignLoggedRef.current = key;
    logChatEvent(sessionId, { kind: "foreign_timeline", reason: "hidden_foreign", detail: { from: timeline.owner, count: timeline.items.length } });
  }, [sessionId, timeline]);
  // CLI 的送达回执（claude 入队记录）：不进时间线，只喂给发出消息的对账。按会话归零。
  const [queueAcks, setQueueAcks] = useSessionState<readonly PromptAck[]>(scope, () => []);
  // 异步流程里读最新消息（撤回要等被撤的那条从对话里消失）。
  const itemsRef = useRef(items);
  itemsRef.current = items;
  const [loading, setLoading] = useSessionState(scope, true);
  // 加载占位延后 250ms 才显示（Kimi ChatPane 同值）：本地会话首读通常一发轮询内完成，
  // 立刻渲染占位只会「闪一下」造成整屏三段跳；真慢（远程/超长会话首读）才值得给骨架屏。
  const [loadingShown, setLoadingShown] = useState(false);
  useEffect(() => {
    if (!loading) {
      setLoadingShown(false);
      return;
    }
    const timer = window.setTimeout(() => setLoadingShown(true), 250);
    return () => window.clearTimeout(timer);
  }, [loading]);
  const [failed, setFailed] = useSessionState(scope, false);
  // 同步中断（C-18）：轮询 IPC 连续失败 ≥3 次（≈2s）才单列为「同步中断」——一次瞬时
  // 抖动只配通用「读取失败，正在重试」。它与 tone 解耦：tone 讲 agent 进程（connected），
  // syncLost 只讲「窗口与后端的通道断了」，两种事实不再共用一套措辞。
  const [syncLost, setSyncLost] = useSessionState(scope, false);
  // 最近一次读取失败的原因：连续失败（syncLost）时写在错误行下面，只说「正在重试」用户无从判断
  // 是该等还是该做点什么（UI 调研 chat #13，参照 C-18 的分级）。换会话不清（原样）：只在 syncLost 时显示。
  const [loadReason, setLoadReason] = useState<{ error: unknown } | null>(null);
  const failStreakRef = useSessionRef(scope, 0);
  // 首读裁剪掉的更早消息：hasMore 只在首读那一发为 true，轮询会把它带回 false，
  // 所以单独存一份状态，别直接读 history.hasMore（提示会闪一下就没）。
  const [hasEarlier, setHasEarlier] = useSessionState(scope, false);
  const [loadingEarlier, setLoadingEarlier] = useSessionState(scope, false);
  // 「加载更早」的失败提示：此前 catch 是空块，失败了按钮只是默默复原，像没点上。
  const [earlierError, setEarlierError] = useSessionState(scope, false);
  // transcript 已读到的字节偏移（增量轮询从这里续）。换会话归零，看过的会话由 enter 从快照续上。
  const offsetRef = useSessionRef(scope, 0);
  // 轮询从 transcript 尾部累计读到的条目数，只增不减。「问题已了结」的收卡判定拿它
  // 判断有没有新内容落盘，不受「加载更早」前插旧历史影响（见 observeTranscriptForDismiss 调用处）。
  const tailGrowthRef = useRef(0);
  // 已加载窗口首行在 transcript 里的字节偏移：「加载更早」向上翻页的上界
  //（后端整读/翻页响应里的 earliest）。0 = 还没首读或已翻到文件头。
  const earliestRef = useSessionRef(scope, 0);
  // 轮询与「加载更早」共用的在途闸：两者都会写 items，交叉执行时先返回的一方会被后返回的覆盖。
  const busyRef = useMemo(() => ({ current: false, sessionId }), [sessionId]);

  /** 切到会话 id：列表归属切过去，看过的会话直接用快照出画面。必须在 scope.reset() 之后调——
   *  同一批更新里后写的生效，快照要盖过归零。返回快照，history 等时间线以外的部分由调用方写。 */
  const enter = useCallback((id: number): HistorySnapshot | undefined => {
    // 归属与 sessionId 同一批切过去：之后哪个写入方还拿着旧会话的 id 写，都落不到这个会话上。
    setTimeline({ owner: id, items: NO_ITEMS });
    // 看过的会话直接用快照出画面（对照 Kimi 的会话池），不清屏、不出骨架屏；随后的增量
    // 轮询从快照的 offset 续读，期间的新消息照常补上。
    let snapshot = recallHistory(id);
    // 快照按会话 id 存，内容也得是这个会话的：对不上就扔掉、照常加载（串内容事故的兜底之一）。
    if (snapshot && snapshot.history.sessionId !== id) {
      logChatEvent(id, { kind: "foreign_timeline", reason: "snapshot_mismatch", detail: { from: snapshot.history.sessionId, count: snapshot.items.length } });
      forgetHistory(id);
      snapshot = undefined;
    }
    if (snapshot) {
      offsetRef.current = snapshot.offset;
      earliestRef.current = snapshot.earliest;
      setTimeline({ owner: id, items: snapshot.items });
      setHasEarlier(snapshot.hasEarlier);
      setLoading(false);
    }
    return snapshot;
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 都是本 hook 的 ref 与 useState setter，引用稳定
  }, []);

  return {
    timeline, items, itemsRef, timelineRef, setItemsFor, enter,
    queueAcks, setQueueAcks,
    loading, setLoading, loadingShown,
    failed, setFailed, syncLost, setSyncLost, loadReason, setLoadReason, failStreakRef,
    hasEarlier, setHasEarlier, loadingEarlier, setLoadingEarlier, earlierError, setEarlierError,
    offsetRef, earliestRef, tailGrowthRef, busyRef,
  };
}

export type SessionTimeline = ReturnType<typeof useSessionTimeline>;
