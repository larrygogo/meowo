import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { getChatHistory, historyTurnTone, type ChatHistory } from "../../api";
import type { JournalItem } from "../../generated/contracts/JournalItem";
import { useVisibleInterval } from "../../hooks/useVisibleInterval";
import { useT } from "../../i18n";
import { ChatCwdContext } from "../../views/chat/chatCwd";
import { JumpToLatest } from "../../views/chat/JumpToLatest";
import { ChatSessionContext } from "../../views/chat/remoteImageGate";
import { RunningBar, useCliStatusStore } from "../../views/chat/RunningBar";
import { SessionAliveContext, turnActivityOf } from "../../views/chat/toolState";
import { useStickToBottom } from "../../views/chat/useStickToBottom";
import { JournalTranscript } from "../../views/chatsession/JournalTranscript";
import { journalHasOutput, journalLiveTool, journalTurnStartedAt, journalUnseenKind } from "../../views/chatsession/journalFacts";
import { RequestDock, type RequestDockState } from "../../views/chatsession/RequestDock";
import { useJournal } from "../../views/chatsession/useJournal";
import { useEarlierSentinel } from "../timeline/useEarlierSentinel";

const NO_ITEMS: JournalItem[] = [];
const rowId = (item: JournalItem) => item.id;
const NO_INPUT = { current: null };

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
export function TaskConversation({ sessionId, owner, visible, onRequest }: {
  sessionId: number;
  /** 审批卡上写明属于哪个子任务。 */
  owner: string;
  /** 看记录时只藏时间线，审批卡照常露出。 */
  visible: boolean;
  /** 审批或提问卡出现、收起。 */
  onRequest: (shown: boolean) => void;
}) {
  const t = useT();
  const { history, failed, refresh } = useChildHistory(sessionId);
  const journal = useJournal({ sessionId, live: !!history?.journal, cursorHint: history?.offset ?? 0 });
  const entries = journal.list ?? NO_ITEMS;
  const ready = history !== null && (journal.ready || !history.journal);
  const tone = historyTurnTone(history);
  const running = tone === "running" || journal.turnRunning;
  const [error, setError] = useState("");
  const [card, setCard] = useState<RequestDockState>({ approval: false, question: false });
  const shown = card.approval || card.question;
  const onRequestRef = useRef(onRequest);
  onRequestRef.current = onRequest;
  useEffect(() => { onRequestRef.current(shown); }, [shown]);

  const scrollRef = useRef<HTMLDivElement>(null);
  const view = useMemo(() => ({ items: entries, idOf: rowId, kind: journalUnseenKind }), [entries]);
  const { followRef, atBottom, onScroll, jumpToLatest, unseenCount } = useStickToBottom({ scrollRef, visible, view });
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

  const status = useCliStatusStore();
  const activity = useMemo(() => journalLiveTool(entries, t), [entries, t]);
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
              <JournalTranscript sessionId={sessionId} items={entries} activity={turnActivityOf(tone)} foldTurns />
            </SessionAliveContext.Provider>
            <JumpToLatest atBottom={atBottom} running={running} unseenCount={unseenCount} onJump={jumpToLatest} />
          </>}
        {ready && running && <RunningBar store={status} turnStartedAt={journalTurnStartedAt(entries)} override={null}
          fallbackVerb={journalHasOutput(entries) ? t.chat.working : t.chat.requesting} activity={activity} />}
      </div>
      <div className="task-requests">
        <RequestDock sessionId={sessionId} owner={owner} journal={journal.list} returnFocusTo={NO_INPUT} active dirs={dirs}
          onError={setError} onState={(next) => { setCard(next); if (next.approval || next.question) setError(""); }} />
        {error && <div className="chat-send-error" role="alert">{error}</div>}
      </div>
    </ChatCwdContext.Provider>
    </ChatSessionContext.Provider>
  );
}
