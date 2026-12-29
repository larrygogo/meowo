import { memo, useCallback, useContext, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { getSubagentTranscript, type SubagentRun } from "../../api";
import { reduceChatEvents } from "../../chat/reducer";
import { pushEscLayer } from "../../escLayers";
import { useHistoryLayer } from "../../hooks/useHistoryLayer";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { Icon } from "../../icons/Icon";
import { icAgents, icChevronLeft } from "../../icons/glyphs.chat";
import { useRememberedOpen } from "./foldMemory";
import { OPEN_SUBAGENT_EVENT, type OpenSubagentDetail } from "./openSubagent";
import { durationText } from "./shared";
import { useSubagentStep } from "./subagentActivity";
import {
  computeSubagentSummary, conclusionBody, outcomeBadge, splitPrompt, StatusBadge, SubagentAncestors, SubagentDetailBody,
  type SubagentOutcome,
} from "./SubagentDetail";
import { useSubagentFocus } from "./SubagentFocus";
import { toolShortName } from "./ToolIcon";
import { SessionAliveContext, TurnLiveContext } from "./toolState";
import type { ToolCall } from "./toolSteps";
import { useRemotePhone } from "./useMediaQuery";

export { conclusionBody, outcomeBadge, splitPrompt };

/// 一次子任务委派。子任务的过程不在主 transcript 里（住在 provider 的侧车流），
/// 故这里只在**用户查看时**才去取——一个会话可能派出几十个子任务，跟着历史轮询一起读
/// 毫无必要。
///
/// 桌面且挂了 SubagentFocusProvider 时，点行直接把对话区切成「主会话 / 子任务」标签视图；
/// 手机仍推进整页；没有 provider（独立单测、执行者侧栏等）则就地展开 <details>。
type SubagentBlockProps = {
  sessionId: number;
  item: ToolCall;
  /// 主链回执带来的结局统计——**不必展开**就有，查看过程才拉侧车。
  outcome?: SubagentOutcome | null;
  /// 主链上是否已有这次委派的回执。没有 = 还没回来 = 在跑。
  settled?: boolean;
  /// 最终回执的时间戳(TaskOutput 拉取的结局已按 task_id 归回)。与委派时刻相减得
  /// 执行时长;在跑时不用它,用滴答的当前时刻算已耗时。
  finishedAt?: string | null;
  /// 结束时交回的结论（主链回执正文，见 collectSubagentReceipts 的 conclusions）。在跑时不用。
  conclusion?: string | null;
};

export const SubagentBlock = memo(function SubagentBlock(props: SubagentBlockProps) {
  const ancestors = useContext(SubagentAncestors);
  if (ancestors.has(props.item.id)) return null;
  return <SubagentBlockBody {...props} ancestors={ancestors} />;
});

function SubagentBlockBody({
  sessionId, item, outcome, settled, finishedAt, conclusion, ancestors,
}: SubagentBlockProps & { ancestors: ReadonlySet<string> }) {
  const t = useT();
  const focus = useSubagentFocus();
  // 所在回合此刻的活动态，与会话进程是否还活着（Transcript 注入）。
  const live = useContext(TurnLiveContext);
  const alive = useContext(SessionAliveContext);
  const step = useSubagentStep(sessionId, item.id);
  const activity = step ? `${toolShortName(step.name, step.kind, t)} ${step.summary}`.trim() : null;
  const [runs, setRuns] = useState<SubagentRun[] | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [open, setOpen] = useRememberedOpen(`subagent:${item.id}`, false);
  // 手机上不在对话流里就地展开，而是推进一整页（2026-12-05 用户：「只能在创建的那个位置上看到里面的内容，
  // 看起来很不方便」）；桌面挂了视图切换器时切标签，否则回退就地展开。
  const asPage = useRemotePhone();
  const useFocusTabs = !!focus && !asPage;
  const [page, setPage] = useState(false);
  useHistoryLayer(page, () => setPage(false), asPage);

  // 已打开的子任务标签实时同步主链最新元数据，切换视图后状态和结论不会停在旧快照。
  useEffect(() => {
    if (!useFocusTabs || !focus) return;
    focus.updateMeta(item.id, { item, outcome, settled, finishedAt, conclusion, live, alive, ancestors });
  }, [useFocusTabs, focus, item, outcome, settled, finishedAt, conclusion, live, alive, ancestors]);

  // 整页打开时注册 Esc 层（外接键盘按 Esc 退回对话，不落穿误拒审批）。
  useEffect(() => {
    if (!page) return;
    const popLayer = pushEscLayer();
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      event.preventDefault();
      event.stopPropagation();
      setPage(false);
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      popLayer();
      window.removeEventListener("keydown", onKey, true);
    };
  }, [page]);

  // 卸载后晚到的拉取结果不得再 setState（同文件 3s 轮询路径用局部 cancelled；
  // onToggle 触发的首次拉取在 effect 之外，只能用 ref）。
  const mountedRef = useRef(true);
  // 挂载时置回 true:StrictMode(dev)会挂-卸-挂各跑一遍 effect,只在卸载时置 false 的话
  // 第二次挂载后它永远是 false——ChatWindow 里粘贴落盘回来全被当成「已卸载」丢掉(dev 实测)。
  useEffect(() => {
    mountedRef.current = true;
    return () => { mountedRef.current = false; };
  }, []);

  // 侧车流和主 transcript 一样是逐条事件（kimi 更是 chunk 级增量），必须走同一套归一化——
  // 直接渲染原始事件会把一句话散成几十个碎片气泡。
  const fetchRuns = useCallback(() => getSubagentTranscript(sessionId, item.id)
    .then((fetched) => fetched.map((run) => ({ ...run, items: reduceChatEvents([], run.items, true) }))),
    [sessionId, item.id]);
  const load = () => {
    if (runs || loading) return;
    setLoading(true);
    setError("");
    fetchRuns()
      .then((fetched) => { if (mountedRef.current) setRuns(fetched); })
      .catch((e) => { if (mountedRef.current) setError(formatBackendError(e, t.locale)); })
      .finally(() => { if (mountedRef.current) setLoading(false); });
  };

  // 子任务面板点了这一行：有桌面标签切换器时直接切过去；手机推整页；否则就地展开并滚到眼前。
  const detailsRef = useRef<HTMLDetailsElement>(null);
  const openRef = useRef<() => void>(() => {});
  openRef.current = () => {
    if (useFocusTabs && focus) {
      focus.open({ item, outcome, settled, finishedAt, conclusion, live, alive, ancestors });
      return;
    }
    if (asPage) setPage(true);
    else {
      setOpen(true);
      const card = detailsRef.current;
      const scroller = card?.closest<HTMLElement>(".chat-scroll");
      if (card && scroller) {
        const offset = card.getBoundingClientRect().top - scroller.getBoundingClientRect().top;
        scroller.scrollTo({ top: scroller.scrollTop + offset, behavior: "smooth" });
      }
    }
    load();
  };
  useEffect(() => {
    const onOpen = (event: Event) => {
      const detail = (event as CustomEvent<OpenSubagentDetail>).detail;
      if (detail?.id !== item.id || detail.handled) return;
      detail.handled = true;
      openRef.current();
    };
    window.addEventListener(OPEN_SUBAGENT_EVENT, onOpen);
    return () => window.removeEventListener(OPEN_SUBAGENT_EVENT, onOpen);
  }, [item.id]);

  // 切会话回来时记忆里是展开的：没有 toggle 可等，挂载时自己拉一次。
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 只在挂载时按记住的展开态拉一次，之后由 onToggle 拉
  useEffect(() => { if (!useFocusTabs && open) load(); }, []);

  // 展开着且还有分支在跑时定期重取：子任务边跑边写，静态快照会一直停在打开那一刻。
  // 切换视图态由 SubagentFocus 负责只在激活时轮询。
  const hasRunning = runs?.some((run) => run.status === "running") ?? false;
  useEffect(() => {
    if (useFocusTabs || !(open || page) || !hasRunning) return;
    let cancelled = false;
    const timer = window.setInterval(() => {
      void fetchRuns().then((fresh) => { if (!cancelled) setRuns(fresh); }).catch(() => {});
    }, 3_000);
    return () => { cancelled = true; window.clearInterval(timer); };
  }, [useFocusTabs, open, page, hasRunning, fetchRuns]);

  const count = item.subagent?.count ?? 1;
  const tabRuns = useFocusTabs ? (focus?.tabs.find((tab) => tab.id === item.id)?.runs ?? null) : runs;
  const summary = computeSubagentSummary({ runs: tabRuns, outcome, settled, count, live, alive, t });
  const isRunning = summary?.tone === "running";
  const startMs = item.timestamp ? Date.parse(item.timestamp) : NaN;
  const ticking = isRunning && Number.isFinite(startMs);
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
  const title = item.subagent?.description || item.summary;
  const kindLabel = count > 1 ? t.chat.subagentBatch(count) : t.chat.subagent;
  const liveActivity = isRunning ? activity : null;
  const quietStatus = count <= 1 && summary?.tone === "completed";

  const rowContent = (
    <>
      {/* 在跑时图标本体脉冲:折叠状态下扫一眼就能看出「里面有活儿」,不必凑近读徽标小字。
          「子任务」字样不再每行写一遍（图标已经说明），读屏仍念出来。 */}
      <span className={"chat-subagent-icon" + (isRunning ? " is-running" : "")} title={kindLabel}>
        <Icon glyph={icAgents} size={16} />
      </span>
      <span className="chat-subagent-sr">{kindLabel}</span>
      <span className="chat-subagent-desc">{title}</span>
      {summary && <StatusBadge tone={summary.tone} text={summary.text} quiet={quietStatus} />}
      {liveActivity && <span className="chat-subagent-activity">{liveActivity}</span>}
      {duration && <span className="chat-subagent-time">{duration}</span>}
      <span className="chat-tool-chevron">›</span>
      {summary?.note && <span className="chat-subagent-note">{summary.note}</span>}
    </>
  );

  if (useFocusTabs && focus) {
    return (
      <button
        type="button"
        className={"chat-subagent chat-subagent-row" + (summary?.note ? " has-note" : "")}
        data-enter-id={item.id}
        onClick={() => focus.open({ item, outcome, settled, finishedAt, conclusion, live, alive, ancestors })}
      >
        {rowContent}
      </button>
    );
  }

  const body = (
    <SubagentDetailBody
      sessionId={sessionId}
      item={item}
      runs={runs}
      loading={loading}
      error={error}
      settled={settled}
      conclusion={conclusion}
      summary={summary}
      alive={alive}
      ancestors={ancestors}
    />
  );

  return (
    <>
      <details ref={detailsRef} className="chat-subagent" data-enter-id={item.id} open={open || undefined} onToggle={(event) => {
        // 带着记忆里的展开态挂载时浏览器也会派发一次 toggle（next === open），不重复拉取。
        const next = event.currentTarget.open;
        if (next === open) return;
        setOpen(next);
        if (next) load();
      }}>
        <summary
          className={summary?.note ? "has-note" : undefined}
          onClick={asPage ? (event) => {
            // 手机：不开合 details，改推整页；首次推入时拉侧车。
            event.preventDefault();
            setPage(true);
            load();
          } : undefined}
        >
          {rowContent}
        </summary>
        {!asPage && <div className="chat-subagent-body">{body}</div>}
      </details>
      {page && createPortal(
        // 挂到 body：对话滚动区是滚动容器，fixed 定位的整页放在里面会被裁、会跟着滚。
        <section className="m-subagent-page" role="dialog" aria-modal="true" aria-label={title}>
          <header className="m-subagent-page-bar">
            <button type="button" className="m-subagent-page-back" aria-label={t.chat.subagentBack} onClick={() => setPage(false)}>
              <Icon glyph={icChevronLeft} size={20} />
            </button>
            <div className="m-subagent-page-head">
              <h2 className="m-subagent-page-title">{title}</h2>
              <div className="m-subagent-page-meta">
                <span className="chat-subagent-kind">{kindLabel}</span>
                {summary && <StatusBadge tone={summary.tone} text={summary.text} />}
                {liveActivity && <span className="chat-subagent-activity">{liveActivity}</span>}
                {duration && <span className="chat-subagent-time">{duration}</span>}
              </div>
              {summary?.note && <div className="m-subagent-page-note">{summary.note}</div>}
            </div>
          </header>
          <div className="m-subagent-page-scroll chat-subagent-body">{body}</div>
        </section>,
        document.body,
      )}
    </>
  );
}
