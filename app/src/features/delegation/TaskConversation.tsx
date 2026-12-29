import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { COMPACTING_ACTIVITY } from "../../activity";
import { getChatHistory, historyTone, historyTurnTone, type ChatHistory } from "../../api";
import type { TaskUpdateCache } from "../../chat/transcriptTodos";
import type { JournalItem } from "../../generated/contracts/JournalItem";
import { useVisibleInterval } from "../../hooks/useVisibleInterval";
import { useT } from "../../i18n";
import { ChatCwdContext } from "../../views/chat/chatCwd";
import { DockWork } from "../../views/chat/DockWork";
import { JumpToLatest } from "../../views/chat/JumpToLatest";
import { ChatSessionContext } from "../../views/chat/remoteImageGate";
import { runningActivityView, RunningBar, SnakeSpinner, useCliStatusStore } from "../../views/chat/RunningBar";
import { SessionAliveContext, turnActivityOf } from "../../views/chat/toolState";
import { useOverlayMetrics } from "../../views/chat/useOverlayMetrics";
import { useStickToBottom } from "../../views/chat/useStickToBottom";
import { JournalTranscript } from "../../views/chatsession/JournalTranscript";
import {
  journalCompacting, journalDockFacts, journalHasOutput, journalLiveTool, journalTurnStartedAt, journalUnseenKind,
} from "../../views/chatsession/journalFacts";
import { useJournal } from "../../views/chatsession/useJournal";
import { useEarlierSentinel } from "../timeline/useEarlierSentinel";
import { TaskRequests } from "./TaskRequests";

const NO_ITEMS: JournalItem[] = [];
const rowId = (item: JournalItem) => item.id;

/** 子会话的状态。内容走日志推送，这里只补连接状态和漏掉的游标。 */
function useChildHistory(sessionId: number) {
  const [history, setHistory] = useState<ChatHistory | null>(null);
  const [failed, setFailed] = useState(false);
  const offset = useRef(0);
  const busy = useRef(false);
  const alive = useRef(true);
  const refresh = useCallback(async () => {
    if (busy.current) return;
    busy.current = true;
    try {
      const next = await getChatHistory(sessionId, offset.current);
      if (!alive.current || next.sessionId !== sessionId) return;
      offset.current = next.offset;
      setHistory(next);
      setFailed(false);
    } catch {
      if (alive.current) setFailed(true);
    } finally {
      busy.current = false;
    }
  }, [sessionId]);
  useEffect(() => {
    alive.current = true;
    void refresh();
    return () => { alive.current = false; };
  }, [refresh]);
  useVisibleInterval(() => void refresh(), 2000);
  return { history, failed, refresh };
}

/**
 * 右侧面板里的子会话：实时对话，加上它自己的审批和提问。主会话留在原处。
 * 用的是对话页同一套日志、时间线和审批组件。没有输入框，补充和答复走任务操作。
 * 调用方按会话挂载（key），换任务即换一份。
 */
export function TaskConversation({ sessionId, owner, visible, onRequest, onHistory }: {
  sessionId: number;
  /** 读屏念审批卡时说明属于哪件子任务。 */
  owner: string;
  /** 看记录时只藏时间线，审批卡照常露出。 */
  visible: boolean;
  /** 审批或提问卡出现、收起。 */
  onRequest: (shown: boolean) => void;
  /** 把子会话最新状态回传给详情页输入框，复用同一次轮询的模型和思考档清单。 */
  onHistory?: (history: ChatHistory | null) => void;
}) {
  const t = useT();
  const { history, failed, refresh } = useChildHistory(sessionId);
  useEffect(() => {
    onHistory?.(history);
  }, [history, onHistory]);
  const journal = useJournal({ sessionId, live: !!history?.journal, cursorHint: history?.offset ?? 0 });
  const entries = journal.list ?? NO_ITEMS;
  const ready = history !== null && (journal.ready || !history.journal);
  const tone = historyTurnTone(history);
  const running = tone === "running" || journal.turnRunning;

  const scrollRef = useRef<HTMLDivElement>(null);
  const overlayRef = useRef<HTMLDivElement>(null);
  const view = useMemo(() => ({ items: entries, idOf: rowId, kind: journalUnseenKind }), [entries]);
  const { followRef, touchingRef, atBottom, onScroll, jumpToLatest, unseenCount } = useStickToBottom({ scrollRef, visible, view });
  useOverlayMetrics({ overlayRef, scrollRef, followRef, touchingRef });
  const [requestShown, setRequestShown] = useState(false);
  const onRequestRef = useRef(onRequest);
  onRequestRef.current = onRequest;
  const handleRequest = useCallback((shown: boolean) => {
    setRequestShown(shown);
    onRequestRef.current(shown);
  }, []);
  const [earlier, setEarlier] = useState<"idle" | "loading" | "failed">("idle");
  const loadEarlier = async () => {
    const el = scrollRef.current;
    if (earlier === "loading" || !el) return;
    setEarlier("loading");
    try {
      await journal.loadEarlier();
      // 前插后保持正在看的那一行不动。
      const distance = el.scrollHeight - el.scrollTop;
      followRef.current = false;
      requestAnimationFrame(() => {
        const behavior = el.style.scrollBehavior;
        el.style.scrollBehavior = "auto";
        el.scrollTop = el.scrollHeight - distance;
        el.style.scrollBehavior = behavior;
      });
      setEarlier("idle");
    } catch {
      setEarlier("failed");
    }
  };
  const sentinelRef = useEarlierSentinel({ scrollRef, followRef, loadEarlier, enabled: visible && journal.hasMore && earlier === "idle" });

  // 与主对话页共用同一套运行条、后台态和停靠栏口径（子任务 / 后台命令 / 计划 / 待办），
  // 但不传 cwd/ccSessionId，避免执行者面板误拉主会话的 Lead 状态。
  const status = useCliStatusStore();
  const compacting = useMemo(() => journalCompacting(entries), [entries]) || history?.currentActivity === COMPACTING_ACTIVITY;
  const liveTool = useMemo(() => journalLiveTool(entries, t), [entries, t]);
  const runningActivity = compacting ? null
    : liveTool ?? (history?.currentActivity ? runningActivityView(history.currentActivity, t.chat.compacting, t.chat.running) : null);
  const sessionWideTone = historyTone(history);
  const shellOnly = sessionWideTone === "background" && tone === "waiting";
  const backgroundOnly = !running && ((sessionWideTone === "running" && tone === "waiting") || shellOnly);
  const runningSinceRef = useRef<number | null>(null);
  if (!running) runningSinceRef.current = null;
  else runningSinceRef.current ??= Date.now();
  const turnStartedAt = useMemo(() => journalTurnStartedAt(entries), [entries]);
  const dockActivity = turnActivityOf(tone);
  const dockAlive = history?.connected ?? false;
  const dockLive = useMemo(() => ({ activity: dockActivity, alive: dockAlive }), [dockActivity, dockAlive]);
  const taskUpdateCacheRef = useRef<TaskUpdateCache>(new Map());
  useEffect(() => { taskUpdateCacheRef.current = new Map(); }, [sessionId]);
  const dockEntries = journal.dockList ?? entries;
  const dockFacts = useMemo(() => journalDockFacts(dockEntries, dockLive, taskUpdateCacheRef.current), [dockEntries, dockLive]);
  const dirs = useMemo(() => (history?.cwd ? [history.cwd] : []), [history?.cwd]);
  return (
    <ChatSessionContext.Provider value={sessionId}>
    <ChatCwdContext.Provider value={history?.cwd ?? null}>
      <div className="chat-scroll task-transcript" ref={scrollRef} onScroll={onScroll} hidden={!visible} tabIndex={0} role="region" aria-label={t.delegation.conversation}>
        {!ready ? (failed
          ? <div className="chat-load-earlier" role="alert">
            <span className="chat-send-error">{t.delegation.loadFailed}</span>
            <button type="button" onClick={() => void refresh()}>{t.chat.retryNow}</button>
          </div>
          : <div className="chat-loading" role="status"><span className="chat-model-spinner" aria-hidden="true" /><span>{t.chat.loadingConversation}</span></div>)
          : entries.length === 0 && !running ? <p className="side-panel-empty">{t.chat.empty}</p> : <>
            {journal.hasMore && <div ref={sentinelRef} className="chat-earlier-sentinel" aria-hidden="true" />}
            {earlier === "loading" && <div className="chat-load-earlier is-loading" role="status">{t.chat.loadingEarlier}</div>}
            {earlier === "failed" && <div className="chat-load-earlier" role="status">
              <span className="chat-send-error">{t.chat.loadEarlierFailed}</span>
              <button type="button" onClick={() => void loadEarlier()}>{t.chat.retryNow}</button>
            </div>}
            <SessionAliveContext.Provider value={history.connected}>
              <JournalTranscript sessionId={sessionId} items={entries} activity={dockActivity} foldTurns={false} />
            </SessionAliveContext.Provider>
            <JumpToLatest atBottom={atBottom} running={running} unseenCount={unseenCount} onJump={jumpToLatest} />
          </>}
        {ready && running && <RunningBar store={status} turnStartedAt={turnStartedAt ?? runningSinceRef.current}
          override={compacting ? t.chat.compacting : null}
          fallbackVerb={journalHasOutput(entries) ? t.chat.working : t.chat.requesting} activity={runningActivity} />}
        {ready && backgroundOnly && (
          <div className="chat-running is-background">
            <div className="chat-running-line">
              {!shellOnly && <SnakeSpinner />}
              <span className="chat-running-verb">{shellOnly ? t.chat.backgroundShellOnlyRunning : t.chat.backgroundOnlyRunning}</span>
            </div>
          </div>
        )}
        <div className="chat-overlay-spacer" aria-hidden="true" />
      </div>
      {/* 对话态走与主对话一致的底部浮层；记录态退回流内滚动，避免高度为 0 的浮层向上盖住面板标题栏。 */}
      <div
        ref={overlayRef}
        className={visible ? ("task-requests-overlay" + (requestShown ? " is-active" : "")) : "task-requests-record"}
      >
        <TaskRequests sessionId={sessionId} owner={owner} journal={journal.list} dirs={dirs} onShown={handleRequest} />
      </div>
      <div className="chat-dock" hidden={!visible}>
        <DockWork
          sessionId={sessionId}
          cwd={null}
          ccSessionId={null}
          facts={dockFacts}
          history={history}
          loading={!ready}
          live={dockLive}
          workers={null}
          onOpenWorker={null}
        />
      </div>
    </ChatCwdContext.Provider>
    </ChatSessionContext.Provider>
  );
}
