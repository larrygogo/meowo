import { lazy, Suspense, useLayoutEffect, useRef, type ComponentProps, type Dispatch, type RefObject, type SetStateAction, type UIEvent } from "react";
import { type ChatHistory, type ChatItem, type ChatUi, type SessionTone } from "../../api";
import { busyProps } from "../../busyButton";
import { deliveryStatusLabel } from "../../i18n/statusVocab";
import { formatBackendError } from "../../i18n/errors";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icAlert, icClose, icRefreshCw } from "../../icons/glyphs";
import { icUndo } from "../../icons/glyphs.chat";
import { remoteUi } from "../../remoteMode";
import { CardAnnouncer } from "../../views/chat/cardAnnouncer";
import { ChatActionsContext } from "../../views/chat/chatActions";
import { ChatTextZoom } from "../../views/chat/ChatTextZoom";
import { focusAfterRemoval } from "../../views/chat/focusAfterRemoval";
import { ImageReplyContext } from "../../views/chat/imageReply";
import { NewRowsContext } from "../../views/chat/newRows";
import { EchoActionsContext, EchoPhaseContext } from "../../views/chat/outgoingPrompts";
import { QuoteSelection } from "../../views/chat/QuoteSelection";
import { RemoteCliView } from "../../views/chat/RemoteCliView";
import { RemoteTerminalKeys } from "../../views/chat/RemoteTerminalKeys";
import { RevealChangeContext, RevealFileContext } from "../../views/chat/panelReveal";
import { RunningBar, SnakeSpinner, TurnAnnouncer, runningActivityView, useCliStatusStore } from "../../views/chat/RunningBar";
import { runningReceipt, runningSendMode } from "../../views/chat/sendCopy";
import { ChatCwdContext } from "../../views/chat/ToolActivity";
import { turnActivityOf } from "../../views/chat/toolState";
import { TerminalReplies } from "../../views/chat/TerminalReplies";
import { Transcript, type TranscriptAgent } from "../../views/chat/Transcript";
import { TranscriptSearch } from "../../views/chat/TranscriptSearch";
import { UserMessageNav } from "../../views/chat/UserMessageNav";
import { WelcomePanel, type WelcomeInfo } from "../../views/chat/WelcomePanel";
import { JumpToLatest } from "../../views/chat/JumpToLatest";
import { SubagentFocusedPane, SubagentViewBar, useSubagentFocus } from "../../views/chat/SubagentFocus";
import { ChatSessionPage } from "../../views/chatsession/ChatSessionPage";
import type { OutgoingQueue } from "../send/useOutgoingQueue";
import type { SendPipeline } from "../send/useSendPipeline";
import type { SessionTimeline } from "../timeline/useSessionTimeline";
import { RequestCards } from "../requestCards/RequestCards";
import type { SessionView } from "../terminalView/useSessionView";
import { useStartingSlow } from "./useConversationDisplay";

// xterm 留在独立 chunk；这里搬迁挂载点，不把懒加载并回 ChatWindow。
const ManagedTerminal = lazy(() => import("../../views/ManagedTerminal").then((m) => ({ default: m.ManagedTerminal })));

type T = ReturnType<typeof useT>;

export type ConversationViewProps = {
  chatPage: boolean;
  chatPageProps: Omit<ComponentProps<typeof ChatSessionPage>, "foldTurns">;
  contexts: {
    cwd: string | null;
    replyWithImage: ComponentProps<typeof ImageReplyContext.Provider>["value"];
    revealChange: ComponentProps<typeof RevealChangeContext.Provider>["value"];
    revealFile: ComponentProps<typeof RevealFileContext.Provider>["value"];
    chatActions: ComponentProps<typeof ChatActionsContext.Provider>["value"];
    echoPhases: ComponentProps<typeof EchoPhaseContext.Provider>["value"];
    echoActions: ComponentProps<typeof EchoActionsContext.Provider>["value"];
  };
  sessionId: number;
  history: ChatHistory | null;
  chatUi: ChatUi | null;
  t: T;
  view: SessionView;
  setView: Dispatch<SetStateAction<SessionView>>;
  cliView: boolean;
  chatShown: boolean;
  terminalMounted: boolean;
  timeline: SessionTimeline;
  timelineItems: ChatItem[];
  provisional: ChatItem[];
  transcriptAgent: TranscriptAgent | null;
  awaitingFirstMessage: boolean;
  welcomeInfo: WelcomeInfo | null;
  welcomeCommands: string[];
  pickStarter: (text: string) => void;
  quoteIntoPrompt: (text: string) => void;
  scroll: {
    scrollRef: RefObject<HTMLDivElement>;
    onScroll: (event: UIEvent<HTMLDivElement>) => void;
    atBottom: boolean;
    jumpToLatest: () => void;
    unseenCount: number;
  };
  newRowsId: string | null;
  searchOpen: boolean;
  onCloseSearch: () => void;
  running: {
    tone: SessionTone;
    liveTurnHasOutput: boolean;
    runningActivity: ReturnType<typeof runningActivityView> | null;
    runningOverride: string | null;
    turnStartedAt: number | null;
    backgroundOnly: boolean;
    shellOnly: boolean;
    cliStatusStore: ReturnType<typeof useCliStatusStore>;
  };
  queue: OutgoingQueue;
  send: SendPipeline;
  sendMode: ReturnType<typeof runningSendMode>;
  canInterrupt: boolean;
  promptInputRef: RefObject<HTMLTextAreaElement>;
  onRetry: () => void;
  earlierSentinelRef: RefObject<HTMLDivElement>;
  loadEarlier: () => Promise<void>;
  showHandoffNote: boolean;
  cardProps: ComponentProps<typeof RequestCards>;
  hasOverlayCard: boolean;
  overlayRef: RefObject<HTMLDivElement>;
  remoteCliProps: ComponentProps<typeof RemoteCliView>;
  terminalProps: Omit<ComponentProps<typeof ManagedTerminal>, "sessionId" | "visible">;
  terminalApproval: { present: boolean; timedOut: boolean; countdown: string | null };
  copyNotice: { text: string; long?: boolean } | null;
};

export function ConversationView(props: ConversationViewProps) {
  const {
    chatPage, chatPageProps, contexts, sessionId, history, chatUi, t, view, setView, cliView, chatShown, terminalMounted,
    timeline, timelineItems, provisional, transcriptAgent, awaitingFirstMessage, welcomeInfo, welcomeCommands,
    pickStarter, quoteIntoPrompt, scroll, newRowsId, searchOpen, onCloseSearch, running, queue, send, sendMode,
    canInterrupt, promptInputRef, cardProps, hasOverlayCard, overlayRef,
    remoteCliProps, terminalProps, terminalApproval, copyNotice,
  } = props;
  const { items, loading, loadingShown, failed, syncLost, loadReason, hasEarlier, loadingEarlier, earlierError } = timeline;
  const { scrollRef } = scroll;
  const { tone, liveTurnHasOutput, runningActivity, runningOverride, turnStartedAt, backgroundOnly, shellOnly, cliStatusStore } = running;
  const { queuedShown, queuedPending } = queue;
  const {
    retryOutgoing, restoreOutgoing, dismissQueued, sendInterrupt, interrupting,
  } = send;
  const startingSlow = useStartingSlow(sessionId);
  const subagentFocus = useSubagentFocus();
  const viewingSubagent = !!subagentFocus?.activeId;
  const mainVisible = chatShown && !viewingSubagent;
  // 终端会话的 useStickToBottom 只看 chatShown；切去子任务隐藏主滚动区时，这里自己记下位置并在切回时恢复。
  const savedMainScrollRef = useRef<{ top: number; atBottom: boolean } | null>(null);
  const wasMainVisibleRef = useRef(mainVisible);
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (mainVisible && !wasMainVisibleRef.current && el && savedMainScrollRef.current) {
      const saved = savedMainScrollRef.current;
      const behavior = el.style.scrollBehavior;
      el.style.scrollBehavior = "auto";
      el.scrollTop = saved.atBottom ? el.scrollHeight : saved.top;
      el.style.scrollBehavior = behavior;
    }
    wasMainVisibleRef.current = mainVisible;
  }, [mainVisible, scrollRef]);
  const onMainScroll = (event: UIEvent<HTMLDivElement>) => {
    const el = event.currentTarget;
    if (!el.hidden) {
      const gap = el.scrollHeight - el.clientHeight - el.scrollTop;
      savedMainScrollRef.current = { top: el.scrollTop, atBottom: gap <= 64 };
    }
    scroll.onScroll(event);
  };
  const retryNow = <button type="button" className="chat-retry-now" onClick={props.onRetry}>{t.chat.retryNow}</button>;

  return <>
    <ChatCwdContext.Provider value={contexts.cwd}>
    <ImageReplyContext.Provider value={contexts.replyWithImage}>
    <RevealChangeContext.Provider value={contexts.revealChange}>
    <RevealFileContext.Provider value={contexts.revealFile}>
    {chatPage ? (
      <ChatSessionPage key={sessionId} {...chatPageProps} foldTurns={false} />
    ) : <>
    <ChatActionsContext.Provider value={contexts.chatActions}>
    <EchoPhaseContext.Provider value={contexts.echoPhases}>
    <EchoActionsContext.Provider value={contexts.echoActions}>
    <SubagentViewBar />
    <main className="chat-scroll" ref={scrollRef} onScroll={onMainScroll} hidden={!mainVisible}>
      {sessionId !== 0 && mainVisible && <QuoteSelection root={scrollRef} onQuote={quoteIntoPrompt} />}
      {failed && items.length > 0 && (
        syncLost
          ? <div className="chat-sync-warn is-lost" role="alert">{t.chat.syncInterrupted}{retryNow}</div>
          : <div className="chat-sync-warn" role="status">{t.chat.loadError}{retryNow}</div>
      )}
      {sessionId === 0 ? <div className="chat-empty">{t.chat.pickSession}</div>
        : loading ? (loadingShown
          ? <div className="chat-loading" role="status"><span className="chat-model-spinner" aria-hidden="true" /><span>{t.chat.loadingConversation}</span></div>
          : null)
        : failed && items.length === 0 ? (
          <div className="chat-empty is-error">
            <Icon glyph={icAlert} size={20} className="chat-empty-error-icon" />
            <div className="chat-empty-error-title">{syncLost ? t.chat.syncInterrupted : t.chat.loadError}</div>
            {syncLost && loadReason && <div className="chat-load-reason">{formatBackendError(loadReason.error, t.locale)}</div>}
            {retryNow}
          </div>
        )
        : history && !history.supported ? (
          provisional.length > 0
            ? <><Transcript sessionId={sessionId} items={provisional} agent={transcriptAgent} /><div className="chat-empty is-note">{t.chat.unsupported}</div></>
            : <div className="chat-empty">{t.chat.unsupported}</div>
        )
        : timelineItems.length === 0 ? (
          provisional.length > 0
            ? <Transcript sessionId={sessionId} items={provisional} agent={transcriptAgent} />
            : sessionId > 0 && tone === "running" ? null
            : <div className="chat-empty">{sessionId < 0
                ? <div>
                    <div>{awaitingFirstMessage ? t.chat.awaitingFirstMessage : t.chat.emptyStarting}</div>
                    {startingSlow && !awaitingFirstMessage && !remoteUi() && (
                      <button type="button" className="chat-empty-cta" onClick={() => setView("terminal")}>{t.chat.goTerminal}</button>
                    )}
                    {startingSlow && !awaitingFirstMessage && remoteUi() && (<>
                      <div className="chat-remote-hint">{t.chat.startingStuckRemote}</div>
                      <RemoteTerminalKeys sessionId={sessionId} />
                    </>)}
                  </div>
                : welcomeInfo ? <WelcomePanel info={welcomeInfo} commands={welcomeCommands} mention={chatUi?.attachment_mention ?? false} onPick={pickStarter} />
                : t.chat.empty}</div>
        )
        : <>
          {hasEarlier && <>
            <div ref={props.earlierSentinelRef} className="chat-earlier-sentinel" aria-hidden="true" />
            {/* 平常不占位：滚到顶自动补，只在加载中和失败时露一行。失败不静默，就地给重试。 */}
            {loadingEarlier && <div className="chat-load-earlier is-loading" role="status">{t.chat.loadingEarlier}</div>}
            {earlierError && !loadingEarlier && (
              <div className="chat-load-earlier" role="status">
                <span className="chat-send-error">{t.chat.loadEarlierFailed}</span>
                <button type="button" onClick={() => void props.loadEarlier()}>{t.chat.retryNow}</button>
              </div>
            )}
          </>}
          {props.showHandoffNote && !hasEarlier && (
            <div className="chat-empty is-note">{t.chat.handoffContinued}</div>
          )}
          <NewRowsContext.Provider value={newRowsId}>
            <Transcript sessionId={sessionId} items={timelineItems} agent={transcriptAgent} activity={turnActivityOf(tone)} alive={history?.connected ?? false} foldTurns={false} />
          </NewRowsContext.Provider>
          <JumpToLatest atBottom={scroll.atBottom} running={tone === "running"} unseenCount={scroll.unseenCount} onJump={scroll.jumpToLatest} />
        </>}
      <TurnAnnouncer running={!loading && tone === "running"} sessionId={sessionId} />
      <CardAnnouncer />
      {!loading && sessionId !== 0 && !(failed && items.length === 0) && tone === "running" && (
        <RunningBar
          store={cliStatusStore}
          turnStartedAt={turnStartedAt}
          override={runningOverride}
          fallbackVerb={liveTurnHasOutput ? t.chat.working : t.chat.requesting}
          activity={runningActivity}
        />
      )}
      {!loading && sessionId !== 0 && backgroundOnly && (
        <div className="chat-running is-background">
          <div className="chat-running-line">
            {!shellOnly && <SnakeSpinner />}
            <span className="chat-running-verb">{shellOnly ? t.chat.backgroundShellOnlyRunning : t.chat.backgroundOnlyRunning}</span>
          </div>
        </div>
      )}
      {!loading && queuedShown.length > 0 && (
        <section className="chat-queued-stack" aria-label={t.chat.queueLabel}>
          <div className="chat-queued-head">
            <span>{runningReceipt(t, sendMode, queuedPending)}</span>
            {canInterrupt && queuedPending > 0 && (
              <button type="button" className="chat-queued-interrupt" data-tip={t.chat.interjectNowTip} aria-disabled={interrupting || undefined}
                onClick={() => {
                  if (interrupting) return;
                  if (!remoteUi()) promptInputRef.current?.focus();
                  sendInterrupt();
                }}>
                {interrupting ? t.chat.interrupting : t.chat.interjectNow}
              </button>
            )}
          </div>
          {queuedShown.map((item) => (
            <div key={item.id} className={"chat-queued-turn" + (item.phase === "failed" || item.phase === "uncertain" ? " is-failed" : "")}>
              <div className="chat-queued-bubble chat-queue-bubble">
                <div className="chat-queue-text">
                  <div className="chat-queue-body">{item.text}</div>
                  {item.phase === "sending" && <span className="chat-queued-tag" role="status"><span className="chat-model-spinner" aria-hidden="true" />{deliveryStatusLabel(t, "sending")}</span>}
                  {item.phase === "accepted" && <span className="chat-queued-tag" data-tip={t.chat.echoQueuedTip}>{deliveryStatusLabel(t, "accepted")}</span>}
                  {item.phase === "uncertain" && <span className="chat-queued-tag is-warn" role="status" data-tip={t.chat.echoUncertainTip}>{deliveryStatusLabel(t, "uncertain")}</span>}
                  {item.phase === "failed" && <span className="chat-queued-tag is-warn" role="alert">{deliveryStatusLabel(t, "failed")}</span>}
                </div>
                <span className="chat-queue-tools">
                  {(item.phase === "uncertain" || item.phase === "failed") && <>
                    {item.phase === "failed" && <button type="button" className="chat-queue-tool" aria-label={t.chat.echoRetry} data-tip={t.chat.echoRetry} onClick={() => retryOutgoing(item.id)}><Icon glyph={icRefreshCw} size={14} /></button>}
                    <button type="button" className="chat-queue-tool" aria-label={t.chat.echoRestore} data-tip={t.chat.echoRestore} onClick={() => restoreOutgoing(item.id)}><Icon glyph={icUndo} size={14} /></button>
                  </>}
                  <button
                    type="button"
                    className="chat-queue-tool chat-queued-dismiss"
                    aria-label={t.chat.queuedDismiss}
                    data-tip={t.chat.queuedDismissTip}
                    onClick={(event) => {
                      focusAfterRemoval(event.currentTarget, { list: ".chat-queued-stack", item: ".chat-queued-dismiss", fallback: () => promptInputRef.current });
                      dismissQueued(item.id);
                    }}
                  ><Icon glyph={icClose} size={14} /></button>
                </span>
              </div>
            </div>
          ))}
        </section>
      )}
      <div className="chat-overlay-spacer" aria-hidden="true" />
    </main>
    <SubagentFocusedPane active={chatShown} />
    <ChatTextZoom scrollRef={scrollRef} active={mainVisible} />
    </EchoActionsContext.Provider>
    </EchoPhaseContext.Provider>
    </ChatActionsContext.Provider>
    </>}
    </RevealFileContext.Provider>
    </RevealChangeContext.Provider>
    </ImageReplyContext.Provider>
    </ChatCwdContext.Provider>
    {!chatPage && <>
    {searchOpen && mainVisible && !loading && timelineItems.length > 0 && (
      <TranscriptSearch scrollRef={scrollRef} onClose={onCloseSearch} />
    )}
    {mainVisible && !loading && timelineItems.length > 0 && (
      <UserMessageNav key={sessionId} items={timelineItems} scrollRef={scrollRef}
        history={{ hasEarlier, loadingEarlier, earlierError, loadEarlier: props.loadEarlier }} />
    )}
    <div ref={overlayRef} className={"chat-approval-overlay" + (hasOverlayCard && chatShown ? " is-active" : "")}>
      <RequestCards {...cardProps} />
    </div>
    {cliView && remoteUi() && <RemoteCliView {...remoteCliProps} />}
    {terminalMounted && (
      <div
        ref={(el) => { el?.toggleAttribute("inert", view !== "terminal"); }}
        className={`chat-terminal-pane${view !== "terminal" ? " is-background" : ""}`}
        aria-hidden={view !== "terminal"}
      >
        {view === "terminal" && <TerminalReplies key={sessionId} items={timelineItems} t={t} />}
        {view === "terminal" && !cliView && terminalApproval.present && !chatUi?.permission_prompt_races_hook && (
          <div className="chat-terminal-approval" role="status">
            <span>{t.chat.terminalApprovalBanner}{terminalApproval.timedOut ? ` · ${t.chat.approvalTimedOut}` : terminalApproval.countdown ? ` · ${terminalApproval.countdown}` : ""}</span>
            <button type="button" onClick={() => setView("chat")}>{t.chat.terminalApprovalGo}</button>
          </div>
        )}
        {view === "terminal" && copyNotice && (
          <div className="chat-terminal-approval" role="status"><span>{copyNotice.text}</span></div>
        )}
        <Suspense fallback={null}>
          <ManagedTerminal {...terminalProps} sessionId={sessionId} visible={view === "terminal"} />
        </Suspense>
        {view === "terminal" && !loading && sessionId !== 0 && backgroundOnly && (
          <div className="chat-terminal-status" role="status">
            <span className="chat-terminal-status-dot" aria-hidden="true" />
            <span>{shellOnly ? t.chat.backgroundShellOnlyRunning : t.chat.backgroundOnlyRunning}</span>
          </div>
        )}
      </div>
    )}
    </>}
  </>;
}
