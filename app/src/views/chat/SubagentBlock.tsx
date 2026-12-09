import { createContext, memo, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { getSubagentTranscript, type ChatItem, type SubagentRun } from "../../api";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { reduceChatEvents } from "../../chat/reducer";
import { ChatMarkdown } from "../ChatMarkdown";
import { TodoBadge } from "./TodoBadge";
import { Transcript } from "./Transcript";
import { durationText } from "./shared";
import { useRememberedDetails, useRememberedOpen } from "./foldMemory";
import { SessionAliveContext, TurnLiveContext } from "./toolState";
import { Icon } from "../../icons/Icon";
import { icAgents, icChevronLeft } from "../../icons/glyphs.chat";
import { useRemotePhone } from "./useMediaQuery";
import { pushEscLayer } from "../../escLayers";
import { useHistoryLayer } from "../../hooks/useHistoryLayer";
import { OPEN_SUBAGENT_EVENT, type OpenSubagentDetail } from "./openSubagent";
import { useSubagentStep } from "./subagentActivity";
import { toolShortName } from "./ToolIcon";
import type { ToolCall } from "./toolSteps";

/// 一次子任务委派。子任务的过程不在主 transcript 里（住在 provider 的侧车流），
/// 故这里只在**用户展开时**才去取——一个会话可能派出几十个子任务，跟着历史轮询一起读
/// 毫无必要。取回后缓存在组件里，折叠再展开不会重复请求。
function statusText(status: string, t: ReturnType<typeof useT>): string {
  if (status === "completed") return t.chat.subagentCompleted;
  if (status === "failed") return t.chat.subagentFailed;
  return t.chat.subagentRunning;
}

/// 状态标记。图标与标题栏进度面板同一套徽章(TodoBadge,用户指定):进行中是旋转的
/// 绿色缺口圆环——静态文字看不出「还在动」，而这正是用户盯着它的原因。
/// 不再画胶囊底：行里只有标题该抢眼，状态靠徽章和状态色文字认。单个子任务跑完只留勾，
/// 「已完成」三个字和时长放在一起是重复的；一批的计数（「2 完成 · 1 失败」）照常写出来。
function StatusBadge({ tone, text, quiet }: { tone: string; text: string; quiet?: boolean }) {
  return (
    <span className={"chat-subagent-status is-" + tone}>
      {/* 已中断用待办同款的空圈：它没有完成，也不是失败。 */}
      <TodoBadge status={tone === "running" ? "in_progress" : tone === "interrupted" ? "pending" : tone} small />
      {quiet ? <span className="chat-subagent-sr">{text}</span> : text}
    </span>
  );
}

/// 侧车流开头那条用户消息是派活时的任务说明（主 agent 写给子代理的），不是用户说的话：
/// 抽出来单独画成说明卡，不按用户气泡靠右显示（2026-12-09 改版：原样塞进时间线，看着像用户自己发的）。
export function splitPrompt(items: ChatItem[]): { prompt: string | null; rest: ChatItem[] } {
  const first = items.findIndex((item) => item.type !== "meta");
  const head = first >= 0 ? items[first] : null;
  if (head?.type !== "user_text" || !head.text.trim()) return { prompt: null, rest: items };
  return { prompt: head.text, rest: [...items.slice(0, first), ...items.slice(first + 1)] };
}

/// 任务说明卡：默认收成三行，点一下看全文。说明往往是一大段要求，全铺开会把过程推远。
function SubagentPrompt({ text }: { text: string }) {
  const t = useT();
  const [full, setFull] = useState(false);
  return (
    <div className={"chat-subagent-prompt" + (full ? " is-full" : "")}>
      <div className="chat-subagent-section">{t.chat.subagentPrompt}</div>
      <button type="button" className="chat-subagent-prompt-text" aria-expanded={full} onClick={() => setFull((v) => !v)}>
        {text}
      </button>
    </div>
  );
}

/// 子任务时间线的容器：限高 + 内部滚动。子任务动辄几十上百条，直接铺开会把主对话
/// 挤到几屏之外，用户想收起时还得一路往回滚。
function SubagentTimeline({ sessionId, items, launchId, running }: { sessionId: number; items: ChatItem[]; launchId: string; running: boolean }) {
  const t = useT();
  const ancestors = useContext(SubagentAncestors);
  const chain = useMemo(() => new Set(ancestors).add(launchId), [ancestors, launchId]);
  const { prompt, rest } = useMemo(() => splitPrompt(items), [items]);
  if (items.length === 0) return <div className="chat-subagent-hint">{t.chat.subagentEmpty}</div>;
  return (
    <>
      {prompt && <SubagentPrompt text={prompt} />}
      {rest.length > 0 && (
        <div className="chat-subagent-scroll">
          <SubagentAncestors.Provider value={chain}>
            {/* 子任务自己的时间线：它还在跑时，里面没回执的调用才算在跑。 */}
            <Transcript sessionId={sessionId} items={rest} activity={running ? "running" : "idle"} />
          </SubagentAncestors.Provider>
        </div>
      )}
    </>
  );
}

/// 当前时间线所在的委派链（各层子任务块的调用 id）。fork 子任务的侧车会带着「派出自己」
/// 的那条调用（与主链同 id），后端已经滤掉（read_subagent_chat）；这里再兜一层：链上已有的
/// id 不再渲染子任务块，否则展开又拉回同一份侧车，自己套自己无限嵌套（用户实拍反馈）。
/// 侧车格式再变时宁可少显示一条回声，也不能把对话页撑爆。
const SubagentAncestors = createContext<ReadonlySet<string>>(new Set());

/// 结局统计 → 徽标。多个分支时报出数量，单个只说状态。
/// background_running：子代理交了结论、它派出的后台活儿还在跑（claude「is waiting on its own background
/// work」）。按完成算，另给次行小字 note；不算进行中——本机实拍 9 次里 4 次之后再无 finished（做空第二轮）。
/// interrupted：这个子任务被叫停了（codex 的 interrupt_agent），三个计数都是 0。没跑完，也不是失败。
export function outcomeBadge(
  outcome: { running: number; completed: number; failed: number; background_running?: boolean; interrupted?: boolean },
  t: ReturnType<typeof useT>,
): { tone: string; text: string; note?: string } | null {
  if (outcome.interrupted) return { tone: "interrupted", text: t.chat.interrupted };
  const badge = tallyBadge(outcome, t);
  return badge && outcome.background_running ? { ...badge, note: t.chat.subagentBackgroundRunning } : badge;
}

function tallyBadge(
  outcome: { running: number; completed: number; failed: number },
  t: ReturnType<typeof useT>,
): { tone: string; text: string } | null {
  const known = outcome.running + outcome.completed + outcome.failed;
  if (known === 0) return null;
  const one = (tone: string, single: string, many: (n: number) => string) =>
    ({ tone, text: known > 1 ? many(known) : single });
  if (outcome.failed === known) return one("failed", t.chat.subagentFailed, t.chat.subagentTallyFailed);
  if (outcome.completed === known) return one("completed", t.chat.subagentCompleted, t.chat.subagentTallyCompleted);
  if (outcome.running === known) return one("running", t.chat.subagentRunning, t.chat.subagentTallyRunning);
  const parts = [
    outcome.completed && t.chat.subagentTallyCompleted(outcome.completed),
    outcome.failed && t.chat.subagentTallyFailed(outcome.failed),
    outcome.running && t.chat.subagentTallyRunning(outcome.running),
  ].filter(Boolean);
  return { tone: outcome.running ? "running" : "failed", text: parts.join(" · ") };
}

/// memo 理由同 Message；它还持有局部状态与展开时的 3s 轮询，白重渲染的代价更高。
/// outcome 是 tool_result 条目上的对象，条目不变则引用不变，浅比较可命中。
type SubagentBlockProps = {
  sessionId: number;
  item: ToolCall;
  /// 主链回执带来的结局统计——**不必展开**就有，展开才拉的是时间线本身。
  outcome?: { running: number; completed: number; failed: number; background_running?: boolean; interrupted?: boolean } | null;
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
  return <SubagentBlockBody {...props} />;
});

/// 一批委派里的单个分支：开合按会话记住（与工具、思考、子任务本体同一套记忆）。
function SubagentBranch({ memoryKey, children }: { memoryKey: string; children: React.ReactNode }) {
  return <details className="chat-subagent-branch" {...useRememberedDetails(memoryKey)}>{children}</details>;
}

function SubagentBlockBody({ sessionId, item, outcome, settled, finishedAt, conclusion }: SubagentBlockProps) {
  const t = useT();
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
  // 看起来很不方便」）：卡内时间线限高 50vh、结论限高 30vh，手机屏上只剩一条小窗在滚，读不完一段报告；
  // 整页里结论与过程都按自然高度铺开、一起滚。右滑或左上返回回到对话原位。桌面宽度够，仍就地展开。
  const asPage = useRemotePhone();
  const [page, setPage] = useState(false);
  useHistoryLayer(page, () => setPage(false), asPage);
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
  // 子任务面板点了这一行：手机推整页，桌面就地展开并滚到眼前（见 openSubagent）。
  // 只滚对话区：scrollIntoView 会连带滚动 overflow:hidden 的外层，把整个对话窗往上拽走
  // （2026-12-07 用户：「点击了一个出错的子任务后，对话框的位置突然上移了」）。
  const detailsRef = useRef<HTMLDetailsElement>(null);
  const openRef = useRef<() => void>(() => {});
  openRef.current = () => {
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
  // 卸载后晚到的拉取结果不得再 setState（同文件 3s 轮询路径用局部 cancelled；
  // onToggle 触发的首次拉取在 effect 之外，只能用 ref）。
  const mountedRef = useRef(true);
  // 挂载时置回 true:StrictMode(dev)会挂-卸-挂各跑一遍 effect,只在卸载时置 false 的话
  // 第二次挂载后它永远是 false——ChatWindow 里粘贴落盘回来全被当成「已卸载」丢掉(dev 实测)。
  useEffect(() => {
    mountedRef.current = true;
    return () => { mountedRef.current = false; };
  }, []);
  const subagent = item.subagent;
  // 侧车流和主 transcript 一样是逐条事件（kimi 更是 chunk 级增量），必须走同一套归一化——
  // 直接渲染原始事件会把一句话散成几十个碎片气泡。
  const fetchRuns = useCallback(() => getSubagentTranscript(sessionId, item.id)
    .then((fetched) => fetched.map((run) => ({ ...run, items: reduceChatEvents([], run.items, true) }))),
    [sessionId, item.id]);
  const load = () => {
    if (runs || loading) return;
    setLoading(true);
    setError("");
    // 展开拉取由 onToggle 触发（不在 effect 里），卸载守卫用 mountedRef 而非局部 cancelled。
    fetchRuns()
      .then((fetched) => { if (mountedRef.current) setRuns(fetched); })
      .catch((e) => { if (mountedRef.current) setError(formatBackendError(e, t.locale)); })
      .finally(() => { if (mountedRef.current) setLoading(false); });
  };
  // 切会话回来时记忆里是展开的：没有 toggle 可等，挂载时自己拉一次。
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 只在挂载时按记住的展开态拉一次，之后由 onToggle 拉
  useEffect(() => { if (open) load(); }, []);
  // 展开着且还有分支在跑时定期重取：子任务边跑边写，静态快照会一直停在打开那一刻。
  // 收起或全部结束就停——不给已完结的子任务留一个永动的轮询。
  const hasRunning = runs?.some((run) => run.status === "running") ?? false;
  useEffect(() => {
    if (!(open || page) || !hasRunning) return;
    let cancelled = false;
    const timer = window.setInterval(() => {
      void fetchRuns().then((fresh) => { if (!cancelled) setRuns(fresh); }).catch(() => {});
    }, 3_000);
    return () => { cancelled = true; window.clearInterval(timer); };
  }, [open, page, hasRunning, fetchRuns]);
  const count = subagent?.count ?? 1;
  // 展开取过时用逐分支的实时状态；没展开则用主链回执带来的统计（这正是「不展开也能看状态」）。
  const summary = (() => {
    const interrupted: { tone: string; text: string; note?: string } = { tone: "interrupted", text: t.chat.interrupted };
    if (runs?.length) {
      const tally = { completed: 0, failed: 0, running: 0 };
      for (const run of runs) {
        if (run.status === "completed" || run.status === "failed" || run.status === "running") {
          tally[run.status] += 1;
        }
      }
      // 侧车里写着在跑，可会话进程已经没了：它不会再有进展。
      if (tally.running > 0 && !alive) return interrupted;
      // 「后台仍在运行」只在主链回执里有：侧车只记到子代理停手（正常 end_turn，读出来就是 completed），
      // 不知道它派出的截图/命令还在跑。不并进来的话，卡片展开过一次次行就永远没了（2026-12-07 实拍：
      // 截图回归跑到 360/1565，卡片只剩「已完成」，用户找不到还在跑的东西）。子代理续上在跑时不挂。
      const badge = outcomeBadge({ ...tally, background_running: tally.running === 0 && outcome?.background_running === true }, t);
      if (badge) return badge;
    }
    if (outcome) {
      // 后台委派的启动回执只说「派出去了」；进程没了，「进行中」就不成立。
      if (outcome.running > 0 && !alive) return interrupted;
      return outcomeBadge(outcome, t);
    }
    // 回执还没写进主链 = 这批子任务派出去了还没回来。一批 fan-out 的结局要等整批结束
    // 才落盘，若只认回执，正在跑的那段时间反而什么都不显示——那恰是最该显示的时候。
    // 但所在回合已经不在进行（被打断、进程没了）时，它等不到回执了：已中断，不再计时。
    if (!settled) return live === "idle" ? interrupted : outcomeBadge({ running: count, completed: 0, failed: 0 }, t);
    return null;
  })();
  const isRunning = summary?.tone === "running";
  // 在跑、被叫停的没有结论可给；回执正文为空也不占位。
  const conclusionText = conclusion ? conclusionBody(conclusion) : "";
  const showConclusion = !!conclusionText && settled !== false && !isRunning && summary?.tone !== "interrupted";
  const startMs = item.timestamp ? Date.parse(item.timestamp) : NaN;
  // 在跑时的已耗时滴答:定时器只为触发重渲染去取新的 Date.now(),结束/卸载即停,
  // 不给已完结的子任务留常驻定时器;没有委派时间戳时算不出时长,同样不起。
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
  const body = (
    <>
        {/* 已结束的先给结论：展开子任务多半是想知道它查出了什么，结论就在主链回执里、不用等侧车拉取；
            过程（侧车时间线）排在下面。结论自己限高内滚，长报告不把过程挤出视野。 */}
        {showConclusion && (
          <div className="chat-subagent-conclusion" data-testid="subagent-conclusion">
            <div className="chat-subagent-section">{t.chat.subagentConclusion}</div>
            <div className="chat-subagent-conclusion-body chat-md"><ChatMarkdown text={conclusionText} /></div>
          </div>
        )}
        {showConclusion && <div className="chat-subagent-section is-process">{t.chat.subagentProcess}</div>}
        {loading && <div className="chat-subagent-hint">{t.chat.subagentLoading}</div>}
        {error && <div className="chat-subagent-hint is-error" role="alert">{error}</div>}
        {runs && (runs.length === 0
          ? <div className="chat-subagent-hint">{t.chat.subagentEmpty}</div>
          // 单个分支直接铺开；一次派一批（swarm 可达十几个）则每个分支各自折叠，
          // 否则一次展开会把十几条完整时间线全部倒进页面。
          : runs.length === 1
          ? <SubagentTimeline sessionId={sessionId} items={runs[0].items} launchId={item.id} running={runs[0].status === "running" && alive} />
          : runs.map((run, index) => (
            <SubagentBranch memoryKey={`subagent:${item.id}:branch:${run.label ?? index}`} key={run.label ?? index}>
              <summary>
                <span className="chat-subagent-branch-label">{run.label ?? `#${index + 1}`}</span>
                {run.status && <StatusBadge tone={run.status} text={statusText(run.status, t)} />}
                <span className="chat-subagent-branch-count">{t.chat.subagentSteps(run.items.length)}</span>
                <span className="chat-tool-chevron">›</span>
              </summary>
              <SubagentTimeline sessionId={sessionId} items={run.items} launchId={item.id} running={run.status === "running" && alive} />
            </SubagentBranch>
          )))}
        {/* 子代理的类型（general-purpose、explore…）是给想深究的人看的：收在过程末尾一行灰字，不占折叠行。 */}
        {subagent?.agent_type && <div className="chat-subagent-meta">{t.chat.subagentType(subagent.agent_type)}</div>}
    </>
  );
  const title = subagent?.description || item.summary;
  const kindLabel = count > 1 ? t.chat.subagentBatch(count) : t.chat.subagent;
  // 在跑时它此刻在做的一步（停靠栏的会话级探测带回，见 subagentActivity）；没有就不占位。
  const liveActivity = isRunning ? activity : null;
  // 单个子任务跑完只留勾（文字和时长重复）；单个在跑且写出了当前一步，转圈加那一步就够了。
  // 一批的计数、失败、中断都要写出来。
  // 单个子任务跑完只留勾（时长就在旁边）。在跑时「运行中」照常写：窄了当前一步会被省略到看不见，
  // 只剩一个圆圈说明不了什么。
  const quietStatus = count <= 1 && summary?.tone === "completed";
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
        {/* 在跑时图标本体脉冲:折叠状态下扫一眼就能看出「里面有活儿」,不必凑近读徽标小字。
            「子任务」字样不再每行写一遍（图标已经说明），读屏仍念出来。 */}
        <span className={"chat-subagent-icon" + (isRunning ? " is-running" : "")} title={kindLabel}>
          <Icon glyph={icAgents} size={16} />
        </span>
        <span className="chat-subagent-sr">{kindLabel}</span>
        <span className="chat-subagent-desc">{title}</span>
        {/* 汇总状态要展开取过一次才有（状态与时间线同源，都在侧车流里）。 */}
        {summary && <StatusBadge tone={summary.tone} text={summary.text} quiet={quietStatus} />}
        {liveActivity && <span className="chat-subagent-activity">{liveActivity}</span>}
        {/* 执行时长:在跑=已耗时(逐秒),结束=委派到最终回执的用时。 */}
        {duration && <span className="chat-subagent-time">{duration}</span>}
        <span className="chat-tool-chevron">›</span>
        {/* 次行小字：结论已交、后台仍在运行（之后 finished 到了就没有了）。 */}
        {summary?.note && <span className="chat-subagent-note">{summary.note}</span>}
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

/// 回执正文里给主 agent 看的机器字段不是结论，去掉再显示：
/// - kimi 的子任务回执开头是 `agent_id: … status: … stop_reason: …` 几行，再一行 `[summary]`，之后才是报告（实拍回执）。
/// - claude 的 Agent 回执末尾可能附 `agentId: …（续接用）` 一行和 `<usage>…</usage>` 用量块。
/// 一律按行首锚定认：报告正文里引用到这些字样（比如在讲这段协议）时不能被误删。
export function conclusionBody(raw: string): string {
  let text = raw.replace(/\r\n/g, "\n");
  const head = /^(?:[ \t]*(?:[a-z_]+:[^\n]*)?\n)+[ \t]*\[summary\][ \t]*\n/.exec(text);
  if (head && /^[ \t]*agent_id:/.test(text)) text = text.slice(head[0].length);
  text = text.replace(/\n[ \t]*<usage>[\s\S]*?<\/usage>[ \t]*$/, "");
  text = text.replace(/\n[ \t]*agentId: [^\n]*$/, "");
  return text.trim();
}
