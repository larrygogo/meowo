import { createContext, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { getSubagentTranscript, type SubagentRun } from "../../api";
import { reduceChatEvents } from "../../chat/reducer";
import { pushEscLayer, topEscLayer } from "../../escLayers";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { Icon } from "../../icons/Icon";
import { icClose } from "../../icons/glyphs";
import { icAgents, icMessage } from "../../icons/glyphs.chat";
import { ChatTextZoom } from "./ChatTextZoom";
import { durationText } from "./shared";
import { useSubagentStep } from "./subagentActivity";
import { computeSubagentSummary, StatusBadge, SubagentDetailBody, type SubagentOutcome } from "./SubagentDetail";
import { TodoBadge } from "./TodoBadge";
import { toolShortName } from "./ToolIcon";
import { SessionAliveContext, type TurnActivity } from "./toolState";
import type { ToolCall } from "./toolSteps";

export type SubagentFocusMeta = {
  item: ToolCall;
  outcome?: SubagentOutcome | null;
  settled?: boolean;
  finishedAt?: string | null;
  conclusion?: string | null;
  live: TurnActivity;
  alive: boolean;
  ancestors: ReadonlySet<string>;
};

export type SubagentTabEntry = {
  id: string;
  sessionId: number;
  meta: SubagentFocusMeta;
  runs: SubagentRun[] | null;
  loading: boolean;
  error: string;
};

export type SubagentFocusController = {
  sessionId: number;
  tabs: readonly SubagentTabEntry[];
  activeId: string | null;
  open: (meta: SubagentFocusMeta) => void;
  updateMeta: (id: string, meta: SubagentFocusMeta) => void;
  select: (id: string | null) => void;
  close: (id: string) => void;
};

export const SubagentFocusContext = createContext<SubagentFocusController | null>(null);

export function useSubagentFocus(): SubagentFocusController | null {
  return useContext(SubagentFocusContext);
}

const EMPTY_TABS: SubagentTabEntry[] = [];

type FocusState = {
  sessionId: number;
  tabs: SubagentTabEntry[];
  activeId: string | null;
};

function sameMeta(a: SubagentFocusMeta, b: SubagentFocusMeta): boolean {
  return Object.is(a.item, b.item)
    && Object.is(a.outcome, b.outcome)
    && a.settled === b.settled
    && a.finishedAt === b.finishedAt
    && a.conclusion === b.conclusion
    && a.live === b.live
    && a.alive === b.alive;
}

function sameAncestors(a: ReadonlySet<string>, b: ReadonlySet<string>): boolean {
  if (a === b) return true;
  if (a.size !== b.size) return false;
  for (const id of a) if (!b.has(id)) return false;
  return true;
}

function tabTitle(item: ToolCall): string {
  return item.subagent?.description || item.summary;
}

function badgeStatus(tone: string): string {
  return tone === "running" ? "in_progress" : tone === "interrupted" ? "pending" : tone;
}

export function useSubagentFocusState({
  sessionId, active, enabled,
}: {
  sessionId: number;
  active: boolean;
  enabled: boolean;
}): SubagentFocusController | null {
  const t = useT();
  const localeRef = useRef(t.locale);
  localeRef.current = t.locale;
  const [state, setState] = useState<FocusState>(() => ({ sessionId, tabs: [], activeId: null }));
  const sessionRef = useRef(sessionId);
  sessionRef.current = sessionId;
  const mountedRef = useRef(true);
  const runsCacheRef = useRef<Map<string, SubagentRun[]>>(new Map());
  const inFlightRef = useRef<Set<string>>(new Set());

  useEffect(() => {
    mountedRef.current = true;
    return () => { mountedRef.current = false; };
  }, []);

  // 切会话时同步清缓存和标签，渲染侧也按 sessionId 判定，避免旧标签闪一帧。
  useEffect(() => {
    runsCacheRef.current.clear();
    inFlightRef.current.clear();
    setState((prev) => (prev.sessionId === sessionId && prev.tabs.length === 0 && prev.activeId === null
      ? prev
      : { sessionId, tabs: [], activeId: null }));
  }, [sessionId]);

  const fetchTabRuns = useCallback((sid: number, tabId: string, silent: boolean) => {
    const key = `${sid}:${tabId}`;
    if (inFlightRef.current.has(key)) return;
    inFlightRef.current.add(key);
    if (!silent) {
      setState((prev) => prev.sessionId !== sid ? prev : {
        ...prev,
        tabs: prev.tabs.map((tab) => (tab.id === tabId ? { ...tab, loading: true, error: "" } : tab)),
      });
    }
    getSubagentTranscript(sid, tabId)
      .then((fetched) => fetched.map((run) => ({ ...run, items: reduceChatEvents([], run.items, true) })))
      .then((normalized) => {
        if (!mountedRef.current || sessionRef.current !== sid) return;
        runsCacheRef.current.set(key, normalized);
        setState((prev) => prev.sessionId !== sid ? prev : {
          ...prev,
          tabs: prev.tabs.map((tab) => (tab.id === tabId ? { ...tab, runs: normalized, loading: false, error: "" } : tab)),
        });
      })
      .catch((error) => {
        if (!mountedRef.current || sessionRef.current !== sid || silent) return;
        const message = formatBackendError(error, localeRef.current);
        setState((prev) => prev.sessionId !== sid ? prev : {
          ...prev,
          tabs: prev.tabs.map((tab) => (tab.id === tabId ? { ...tab, loading: false, error: message } : tab)),
        });
      })
      .finally(() => {
        inFlightRef.current.delete(key);
      });
  }, []);

  const open = useCallback((meta: SubagentFocusMeta) => {
    if (!enabled) return;
    const sid = sessionRef.current;
    const id = meta.item.id;
    const cached = runsCacheRef.current.get(`${sid}:${id}`) ?? null;
    const needsFetch = !cached || !meta.settled || cached.some((run) => run.status === "running");
    setState((prev) => {
      const baseTabs = prev.sessionId === sid ? prev.tabs : [];
      const idx = baseTabs.findIndex((tab) => tab.id === id);
      const nextTabs = idx >= 0
        ? baseTabs.map((tab, i) => (i === idx
          ? {
              ...tab,
              meta: sameMeta(tab.meta, meta) && sameAncestors(tab.meta.ancestors, meta.ancestors) ? tab.meta : meta,
              runs: tab.runs ?? cached,
              loading: tab.loading || (needsFetch && !(tab.runs ?? cached)),
              error: needsFetch && !(tab.runs ?? cached) ? "" : tab.error,
            }
          : tab))
        : [...baseTabs, {
            id,
            sessionId: sid,
            meta,
            runs: cached,
            loading: needsFetch && !cached,
            error: "",
          }];
      return { sessionId: sid, tabs: nextTabs, activeId: id };
    });
    if (needsFetch) fetchTabRuns(sid, id, cached !== null);
  }, [enabled, fetchTabRuns]);

  const updateMeta = useCallback((id: string, meta: SubagentFocusMeta) => {
    const sid = sessionRef.current;
    setState((prev) => {
      if (prev.sessionId !== sid) return prev;
      const idx = prev.tabs.findIndex((tab) => tab.id === id);
      if (idx < 0) return prev;
      const current = prev.tabs[idx].meta;
      if (sameMeta(current, meta) && sameAncestors(current.ancestors, meta.ancestors)) return prev;
      const nextTabs = prev.tabs.slice();
      nextTabs[idx] = { ...prev.tabs[idx], meta };
      return { ...prev, tabs: nextTabs };
    });
  }, []);

  const select = useCallback((id: string | null) => {
    setState((prev) => (prev.activeId === id ? prev : { ...prev, activeId: id }));
  }, []);

  const close = useCallback((id: string) => {
    setState((prev) => {
      const idx = prev.tabs.findIndex((tab) => tab.id === id);
      if (idx < 0) return prev;
      const nextTabs = prev.tabs.filter((tab) => tab.id !== id);
      const nextActive = prev.activeId === id
        ? (prev.tabs[idx - 1]?.id ?? prev.tabs[idx + 1]?.id ?? null)
        : prev.activeId;
      return { ...prev, tabs: nextTabs, activeId: nextActive };
    });
  }, []);

  const visibleTabs = state.sessionId === sessionId ? state.tabs : EMPTY_TABS;
  const activeId = state.sessionId === sessionId ? state.activeId : null;
  const activeTab = activeId ? visibleTabs.find((tab) => tab.id === activeId) ?? null : null;
  const hasRunning = activeTab?.runs?.some((run) => run.status === "running") ?? false;

  // 只在用户正盯着这个还在跑的子任务时轮询；切回主会话或切走后立刻停。
  useEffect(() => {
    if (!enabled || !active || !activeTab || !hasRunning || !activeTab.meta.alive) return;
    const timer = window.setInterval(() => {
      fetchTabRuns(sessionId, activeTab.id, true);
    }, 3_000);
    return () => window.clearInterval(timer);
  }, [enabled, active, activeTab, hasRunning, sessionId, fetchTabRuns]);

  // 停在子任务视图时按 Esc 只切回主会话（保留标签），不落穿误拒审批。
  useEffect(() => {
    if (!enabled || !active || activeId === null) return;
    const token = Symbol("subagent-focus");
    const popLayer = pushEscLayer(token);
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || !topEscLayer(token)) return;
      event.preventDefault();
      event.stopPropagation();
      select(null);
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      popLayer();
      window.removeEventListener("keydown", onKey, true);
    };
  }, [enabled, active, activeId, select]);

  return useMemo<SubagentFocusController | null>(() => (
    enabled ? { sessionId, tabs: visibleTabs, activeId, open, updateMeta, select, close } : null
  ), [enabled, sessionId, visibleTabs, activeId, open, updateMeta, select, close]);
}

export function SubagentFocusProvider({
  sessionId, active, enabled, children,
}: {
  sessionId: number;
  active: boolean;
  enabled: boolean;
  children: ReactNode;
}) {
  const controller = useSubagentFocusState({ sessionId, active, enabled });
  return (
    <SubagentFocusContext.Provider value={controller}>
      {children}
    </SubagentFocusContext.Provider>
  );
}

/// 切换条只在打开了至少一个子任务标签时出现，平时不占高度。
export function SubagentViewBar() {
  const t = useT();
  const focus = useSubagentFocus();
  if (!focus || focus.tabs.length === 0) return null;
  const mainActive = focus.activeId === null;
  return (
    <div className="chat-subagent-tabs" role="tablist" aria-label={t.chat.subagentTabsLabel}>
      <button
        type="button"
        role="tab"
        aria-selected={mainActive}
        className={"chat-subagent-tab is-main" + (mainActive ? " is-active" : "")}
        onClick={() => focus.select(null)}
      >
        <Icon glyph={icMessage} size={14} />
        <span className="chat-subagent-tab-title">{t.chat.subagentMainSession}</span>
      </button>
      <span className="chat-subagent-tabs-sep" aria-hidden="true" />
      {focus.tabs.map((tab) => {
        const isActive = focus.activeId === tab.id;
        const title = tabTitle(tab.meta.item);
        const summary = computeSubagentSummary({
          runs: tab.runs,
          outcome: tab.meta.outcome,
          settled: tab.meta.settled,
          count: tab.meta.item.subagent?.count ?? 1,
          live: tab.meta.live,
          alive: tab.meta.alive,
          t,
        });
        return (
          <div key={`${tab.sessionId}:${tab.id}`} className={"chat-subagent-tab-item" + (isActive ? " is-active" : "")}>
            <button
              type="button"
              role="tab"
              aria-selected={isActive}
              className="chat-subagent-tab"
              title={title}
              onClick={() => focus.select(tab.id)}
              onAuxClick={(event) => {
                if (event.button !== 1) return;
                event.preventDefault();
                focus.close(tab.id);
              }}
            >
              {summary ? <TodoBadge status={badgeStatus(summary.tone)} small /> : <Icon glyph={icAgents} size={14} />}
              <span className="chat-subagent-tab-title">{title}</span>
            </button>
            <button
              type="button"
              className="chat-subagent-tab-close"
              aria-label={t.chat.subagentCloseTab(title)}
              data-tip={t.chat.subagentCloseTab(title)}
              onClick={() => focus.close(tab.id)}
            >
              <Icon glyph={icClose} size={12} />
            </button>
          </div>
        );
      })}
    </div>
  );
}

function SubagentTabPane({
  tab, visible, isActive,
}: {
  tab: SubagentTabEntry;
  visible: boolean;
  isActive: boolean;
}) {
  const t = useT();
  const paneRef = useRef<HTMLDivElement>(null);
  const savedTopRef = useRef(0);
  const wasVisibleRef = useRef(visible);
  // 隐藏（display: none）后部分浏览器会清零 scrollTop，切回来时按最后一次可见位置还原。
  useLayoutEffect(() => {
    const el = paneRef.current;
    if (visible && !wasVisibleRef.current && el) {
      const behavior = el.style.scrollBehavior;
      el.style.scrollBehavior = "auto";
      el.scrollTop = savedTopRef.current;
      el.style.scrollBehavior = behavior;
    }
    wasVisibleRef.current = visible;
  }, [visible]);

  const { item, outcome, settled, finishedAt, conclusion, live, alive, ancestors } = tab.meta;
  const count = item.subagent?.count ?? 1;
  const title = tabTitle(item);
  const kindLabel = count > 1 ? t.chat.subagentBatch(count) : t.chat.subagent;
  const step = useSubagentStep(tab.sessionId, item.id);
  const activity = step ? `${toolShortName(step.name, step.kind, t)} ${step.summary}`.trim() : null;
  const summary = computeSubagentSummary({ runs: tab.runs, outcome, settled, count, live, alive, t });
  const isRunning = summary?.tone === "running";
  const liveActivity = isRunning ? activity : null;
  const startMs = item.timestamp ? Date.parse(item.timestamp) : NaN;
  const ticking = isActive && isRunning && Number.isFinite(startMs);
  const [, setTick] = useState(0);
  useEffect(() => {
    if (!ticking) return;
    const timer = window.setInterval(() => setTick((n) => n + 1), 1_000);
    return () => window.clearInterval(timer);
  }, [ticking]);
  const endMs = isRunning ? Date.now() : finishedAt ? Date.parse(finishedAt) : NaN;
  const duration = Number.isFinite(startMs) && Number.isFinite(endMs) && endMs >= startMs
    ? durationText(endMs - startMs, t)
    : null;

  return (
    <>
      <main
        ref={paneRef}
        className="chat-scroll chat-subagent-view"
        aria-label={title}
        hidden={!visible}
        onScroll={(event) => {
          if (!event.currentTarget.hidden) savedTopRef.current = event.currentTarget.scrollTop;
        }}
      >
        <header className="chat-subagent-view-head">
          <h2 className="chat-subagent-view-title">{title}</h2>
          <div className="chat-subagent-view-meta">
            <span className="chat-subagent-kind">{kindLabel}</span>
            {summary && <StatusBadge tone={summary.tone} text={summary.text} />}
            {liveActivity && <span className="chat-subagent-activity">{liveActivity}</span>}
            {duration && <span className="chat-subagent-time">{duration}</span>}
          </div>
          {summary?.note && <div className="chat-subagent-view-note">{summary.note}</div>}
        </header>
        <div className="chat-subagent-body">
          <SessionAliveContext.Provider value={alive}>
            <SubagentDetailBody
              sessionId={tab.sessionId}
              item={item}
              runs={tab.runs}
              loading={tab.loading}
              error={tab.error}
              settled={settled}
              conclusion={conclusion}
              summary={summary}
              alive={alive}
              ancestors={ancestors}
            />
          </SessionAliveContext.Provider>
        </div>
        <div className="chat-overlay-spacer" aria-hidden="true" />
      </main>
      <ChatTextZoom scrollRef={paneRef} active={isActive} />
    </>
  );
}

export function SubagentFocusedPane({ active }: { active: boolean }) {
  const focus = useSubagentFocus();
  if (!focus || focus.tabs.length === 0) return null;
  return (
    <>
      {focus.tabs.map((tab) => (
        <SubagentTabPane
          key={`${tab.sessionId}:${tab.id}`}
          tab={tab}
          visible={active && focus.activeId === tab.id}
          isActive={active && focus.activeId === tab.id}
        />
      ))}
    </>
  );
}

/// 子任务视图只读且不属于主会话：切到子任务时整块收起底栏（含「N 个子任务」停靠条、排队区与输入框），
/// 避免主会话的「1 个子任务」被误认成当前子任务的子任务；保留挂载以维持草稿与后台探测。
export function MainSessionDock({ children }: { children: ReactNode }) {
  const focus = useSubagentFocus();
  const viewingSubagent = !!focus?.activeId;
  return (
    <div className="chat-dock" hidden={viewingSubagent}>
      {children}
    </div>
  );
}
