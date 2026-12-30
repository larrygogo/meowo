/// Lead 工作流（停靠栏的 Lead 入口 + 关卡卡片）。
///
/// 数据只来自 `lead_task_snapshot`：后端按约定读 `.lead/active` 指向的任务目录（手机端也走
/// 同一命令，远程桥放行理由见 remote.rs「例外（2026-11-09）」）。前端不直接读文件。
///
/// 关卡卡片的作答只写 gate.json（answer_lead_gate），答复由 agent 侧的 asyncRewake 后台
/// hook 看到后唤醒模型——卡片不往终端写字，所以 Meowo 重启、手机断线都不会丢答复。

import { busyProps } from "../../busyButton";
import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type MutableRefObject, type ReactNode, type RefObject } from "react";
import { answerLeadGate, leadTaskSnapshot, retryLeadGateDelivery, type LeadGateDto, type LeadQuestionAnswerDto, type LeadTaskDto } from "../../api";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { useVisibleInterval } from "../../hooks/useVisibleInterval";
import { ChatMarkdown } from "../ChatMarkdown";
import { LeadDecisions, LeadProgress } from "./LeadNotes";
import { ApprovalCard } from "./ApprovalCard";
import { BottomSheet } from "./BottomSheet";
import { createPortal } from "react-dom";
import { useRemotePhone } from "./useMediaQuery";
import { useTablist } from "../useTablist";
import { Icon } from "../../icons/Icon";
import { icCircle, icClock, icFlag, icMinus, icSidebarRight } from "../../icons/glyphs.chat";
import { icAlert, icCheck } from "../../icons/glyphs";

/// 轮询间隔：任务文件由 agent 随手改写，没有推送通道；读的是本地几个小文件，开销可忽略。
const POLL_MS = 4000;
/// 已有任务快照时，连续失败达到此次数才把 `lead/snapshot_stale` 并入 `issues` 提示（与远程轮询 C-18 口径一致）：
/// P2P 建连/重连偶发失败 1～2 次时只保留上次快照继续后台轮询，免得和后端真实的数据问题混在一起闪「数据待更新」。
const STALE_ISSUE_AFTER = 3;

/// 拉取会话 cwd 所在项目的 Lead 任务；没有任务为 null。cwd 为空（会话还没起来）时不请求。
/// session：当前会话的 cc_session_id。还不知道（会话历史没到）时先不查，免得别的会话的任务闪一下。
export function useLeadTask(cwd: string | null | undefined, session?: string | null): [LeadTaskDto | null, () => void, string | null] {
  // undefined 表示历史未到，null 表示已确认没有原生编号，后者仍能看到未认领任务。
  const key = JSON.stringify([cwd, session, session === undefined]);
  const [state, setState] = useState<{ key: string; task: LeadTaskDto | null }>({ key, task: null });
  const [failure, setFailure] = useState<{ key: string; reason: string } | null>(null);
  const current = useRef<{ key: string; latest: number; pending: boolean; failures: number } | null>(null);
  useLayoutEffect(() => {
    current.current = { key, latest: 0, pending: false, failures: 0 };
    return () => { current.current = null; };
  }, [key]);
  const refresh = useCallback(() => {
    // 切到另一会话后，旧卡片的作答回调不能作废新会话的快照。
    const scope = current.current;
    if (scope?.key !== key) return;
    const mine = ++scope.latest;
    if (!cwd || session === undefined) {
      setState({ key, task: null });
      setFailure(null);
      return;
    }
    scope.pending = true;
    (session ? leadTaskSnapshot(cwd, session) : leadTaskSnapshot(cwd))
      .then((next) => {
        if (scope !== current.current || mine !== scope.latest) return;
        scope.pending = false;
        scope.failures = 0;
        setFailure(null);
        setState((previous) => {
          const old = previous.key === key && previous.task?.slug === next?.slug ? previous.task : null;
          const issues = next?.issues ?? [];
          const task = next && old ? {
            ...next,
            checks: issues.includes("lead/acceptance_invalid") ? old.checks : next.checks,
            gate: issues.includes("lead/gate_invalid") ? old.gate : next.gate,
          } : next;
          return { key, task };
        });
      })
      .catch(() => {
        if (scope !== current.current || mine !== scope.latest) return;
        scope.pending = false;
        scope.failures += 1;
        setFailure({ key, reason: "lead/snapshot_stale" });
        const showStale = scope.failures >= STALE_ISSUE_AFTER;
        setState((previous) => previous.key === key && previous.task
          ? (showStale
            ? { key, task: { ...previous.task, issues: [...new Set([...(previous.task.issues ?? []), "lead/snapshot_stale"])] } }
            : previous)
          : { key, task: null });
      });
  }, [cwd, session, key]);
  useEffect(() => {
    refresh();
    if (!cwd || session === undefined) return;
    window.addEventListener("online", refresh);
    return () => window.removeEventListener("online", refresh);
  }, [cwd, session, refresh]);
  // 窗口隐藏时不拉：关卡等的是 leader，看不见的时候拉了也没人看；重新可见那刻立即补一次。
  useVisibleInterval(() => {
    // 慢网下每轮重新作废上一轮会一直看不到任务。只有作答、重连等主动刷新可以抢先读取。
    if (cwd && session !== undefined && !current.current?.pending) refresh();
  }, POLL_MS);
  return [state.key === key ? state.task : null, refresh, cwd && session !== undefined && failure?.key === key ? failure.reason : null];
}

/// 关卡是否在等 leader：只有 pending 需要作答；answered 表示已答、等 agent 接手。
export function gateWaiting(task: LeadTaskDto | null): boolean {
  return task?.gate?.status === "pending";
}

/// 进度不算豁免项：leader 已经决定不做的条目留在分母里，任务就永远差几条（实测三个任务带红收工）。
/// 已通过的条目即使还挂着豁免原因（先豁免、后来又做完了），也按通过算，与后端 failing() 一致（PR #156 审查）。
export function leadProgress(task: LeadTaskDto): { passed: number; total: number } {
  const live = task.checks.filter((c) => c.passes || !c.waived);
  return { passed: live.filter((c) => c.passes).length, total: live.length };
}

/// 排序权重：还要 agent 做的 → 只差实测、等你授权的 → 等 leader 验收的 → 已通过 → 已豁免。同组保持原顺序。
function checkRank(c: LeadTaskDto["checks"][number]): number {
  if (c.passes) return 3;
  if (c.waived) return 4;
  if (c.leader) return 2;
  return c.blocked ? 1 : 0;
}

/// 只差环境实测或授权的条目数（已通过、已豁免的不算）。
export function leadBlockedCount(task: LeadTaskDto): number {
  // 要 leader 亲自验收的以 leader 为准：hook 不为它催关卡 D，面板也只标「待你验收」（做空审查：两边都不管）。
  return task.checks.filter((c) => !c.passes && !c.waived && !c.leader && c.blocked).length;
}

function LeadIcon({ className }: { className: string }) {
  return (
    <Icon glyph={icFlag} size={16} className={className} />
  );
}

/// useLeadTask 的结果打包成一份，好在对话窗里取一次、同时交给停靠区和侧边面板的 Lead 页签：
/// 两处各拉各的话，一边作答后只有自己那份立刻刷新，另一边要等下一拍轮询才对上。
export type LeadTaskState = { task: LeadTaskDto | null; refresh: () => void; failure: string | null };

/// inPanel：任务已在侧边面板的 Lead 页签里开着。胶囊此时是「跳到那个页签」的入口，不再弹停靠面板，
/// 末尾挂一个侧栏小图标说明去向。
export function LeadPill({ task, active, onClick, inPanel = false }: { task: LeadTaskDto; active: boolean; onClick: () => void; inPanel?: boolean }) {
  const t = useT();
  const { passed, total } = leadProgress(task);
  // 面板收起时 leader 先扫到的是这颗胶囊：只写「5/18」会被读成只做了三成，待实测的也报出来（做空审查）。
  const blockedCount = leadBlockedCount(task);
  return (
    <button type="button" className={"ui-pill" + (active ? " is-active" : "")} onClick={onClick} data-tip={inPanel ? t.chat.leadInPanelTip : undefined}>
      <LeadIcon className="ui-pill-icon" />
      {t.chat.leadEntry}
      {!!task.issues?.length && <span className="ui-pill-meta" title={task.issues.map((issue) => formatBackendError(issue, t.locale)).join("\n")}>{t.chat.leadDataIssue}</span>}
      <span className="ui-pill-meta">{total > 0 ? `${passed}/${total}` : t.chat.leadPhase(task.phase)}</span>
      {/* 待拍板时让位给「待拍板」：手机上三段字把胶囊行挤成两行；待实测的数在面板头部还看得到。 */}
      {blockedCount > 0 && !gateWaiting(task) && <span className="ui-pill-meta">{t.chat.leadPillBlocked(blockedCount)}</span>}
      {/* 验收卡收进了面板（用户 2026-12-05：常驻卡挡对话），胶囊就是唯一的提醒：写出字，不只一个小点。 */}
      {gateWaiting(task) && <span className="ui-pill-meta lead-pill-waiting"><span className="lead-pill-dot" aria-hidden="true" />{t.chat.leadGateWaiting}</span>}
      {/* 已答复、agent 还没接手：答复已落盘，agent 醒来或会话被恢复后会接着做。会话没能自动恢复时
          （安装器杀了等待进程、外部终端会话），这就是界面上的降级提示（做空审查第二轮 M2）。 */}
      {task.gate?.status === "answered" && <span className="ui-pill-meta lead-pill-answered">{t.chat.leadGateAnswered}</span>}
      {inPanel && <Icon glyph={icSidebarRight} size={14} className="ui-pill-meta lead-pill-in-panel" />}
    </button>
  );
}

/// 标题行右侧的小进度环（用户选定 2026-11-09：进度并进标题行，去掉单独的细长进度条）。
function LeadRing({ passed, total }: { passed: number; total: number }) {
  const r = 6;
  const c = 2 * Math.PI * r;
  const done = total > 0 ? passed / total : 0;
  return (
    <svg className="lead-ring" width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
      <circle cx="8" cy="8" r={r} fill="none" stroke="var(--fill-selected)" strokeWidth="2" />
      <circle cx="8" cy="8" r={r} fill="none" stroke="var(--cc-ok-vivid)" strokeWidth="2" strokeLinecap="round"
        strokeDasharray={`${c * done} ${c}`} transform="rotate(-90 8 8)" />
    </svg>
  );
}

const CHECK_ICONS = {
  pass: <Icon glyph={icCheck} size={14} />,
  pending: <Icon glyph={icCircle} size={14} />,
  waived: <Icon glyph={icMinus} size={14} />,
  blocked: <Icon glyph={icClock} size={14} />,
};

type LeadCheck = LeadTaskDto["checks"][number];

/// 验收的一行。有可展开的内容才是按钮：有证据，或正文 / 说明（待实测、豁免原因）真的被折叠截断了
///（收起时正文两行、说明一行，按实际是否溢出判断，同关卡卡片的「展开全部」）。
/// 原先每行都是 <button aria-expanded>，没有证据的点开是空的（leader 2026-11-19：「无论条目展开有没有内容都可以展开」）；
/// 短说明也做成按钮，点开没有新东西（独立复核）。其余是普通的一行字：不可聚焦、没有展开态与箭头、悬停不变色。
function LeadCheckRow({ check: c, index, open, onToggle }: { check: LeadCheck; index: number; open: boolean; onToggle: () => void }) {
  const t = useT();
  const state = c.passes ? "pass" : c.waived ? "waived" : c.blocked && !c.leader ? "blocked" : "pending";
  const label = state === "pass" ? t.chat.leadCheckPass : state === "waived" ? t.chat.leadCheckWaived
    : state === "blocked" ? t.chat.leadCheckBlocked : t.chat.leadCheckPending;
  const note = state === "waived" ? t.chat.leadCheckWaivedReason(c.waived ?? "") : state === "blocked" ? t.chat.leadCheckBlockedReason(c.blocked ?? "") : null;
  const hasEvidence = !!c.evidence?.length;
  const textRef = useRef<HTMLSpanElement>(null);
  const noteRef = useRef<HTMLSpanElement>(null);
  const [clipped, setClipped] = useState(false);
  // 宽度会变（面板拉宽拉窄、手机横竖屏），挂 ResizeObserver 跟着重量。展开时不量：全文摊开了，量出来总是不溢出。
  useLayoutEffect(() => {
    if (open) return;
    const els = [textRef.current, noteRef.current].filter((el): el is HTMLSpanElement => !!el);
    const measure = () => setClipped(els.some((el) => el.scrollHeight > el.clientHeight + 1));
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    for (const el of els) observer.observe(el);
    return () => observer.disconnect();
  }, [open, c.check, note, hasEvidence, clipped]);
  const expandable = hasEvidence || clipped;
  const isOpen = expandable && open;
  const inner = (
    <>
      <span className="lead-check-mark" role="img" aria-label={label}>{CHECK_ICONS[state]}</span>
      <span className="lead-check-id">{c.id || index + 1}</span>
      <span className="lead-check-body">
        <span ref={textRef} className="lead-check-text">{c.check}</span>
        {note && <span ref={noteRef} className={"lead-check-note" + (state === "blocked" ? " is-blocked" : "")}>{note}</span>}
        {hasEvidence && <span className="lead-check-note">{t.chat.leadEvidenceCount(c.evidence!.length)}</span>}
      </span>
      {expandable && <span className="lead-check-caret" aria-hidden="true">›</span>}
    </>
  );
  return (
    <>
      {/* 可展开的行靠 <button aria-expanded>：原先是 <li onClick>，键盘到不了、读屏不知道能展开（调研 i11）。
          图标 role="img" 才让 aria-label 生效。 */}
      {expandable ? (
        <button type="button" className={"lead-check is-" + state + (isOpen ? " is-open" : "")}
          aria-expanded={isOpen} title={note ? `${c.check}\n${note}` : c.check} onClick={onToggle}>
          {inner}
        </button>
      ) : <div className={"lead-check is-static is-" + state}>{inner}</div>}
      {isOpen && c.evidence?.map((evidence, i) => (
        <div key={i} className="lead-check-evidence">
          <p className="lead-check-note">{t.chat.leadReviewRevision(evidence.revision)}</p>
          <dl>
            <dt>{t.chat.leadEvidenceCommand}</dt><dd className="lead-evidence-command"><code>{evidence.command}</code></dd>
            <dt>{t.chat.leadEvidenceResult}</dt><dd>{evidence.result}</dd>
            <dt>{t.chat.leadEvidenceReference}</dt><dd>{evidence.reference}</dd>
            <dt>{t.chat.leadEvidenceLimitations}</dt><dd>{evidence.limitations}</dd>
          </dl>
        </div>
      ))}
    </>
  );
}

const LEAD_SECTIONS = ["checks", "spec", "decisions", "progress"] as const;

/// 流程阶段，顺序即 skill 的 1→6。blocked / unknown 不在条上，单独标。
export const LEAD_STAGES = ["interview", "spec", "design", "implement", "verify", "done"] as const;

/// 任务名：SPEC 第一个 `#` 标题，去掉末尾括号里的目录名（skill 惯例写成「标题（slug）」）；取不到用目录名。
/// 面板原先只写「Lead · 出方案」，同一项目几个任务轮着做时看不出是哪个（2026-11-12 优化）。
export function leadTaskTitle(task: Pick<LeadTaskDto, "spec" | "slug">): string {
  const m = /^#\s+(.+?)\s*$/m.exec(task.spec);
  if (!m) return task.slug;
  const title = m[1].replace(/\s*[（(]\s*[\w.-]+\s*[）)]\s*$/, "").trim();
  return title || task.slug;
}

/// agent 最近在做什么：progress.md 最后一条**顶层**的行（去掉列表符号和勾选框）。缩进的子条目是上一条的细节，
/// 不是「最近在做什么」；`phase:`、标题、代码块围栏、表格行也跳过（做空审查：曾显示成子条目、``` 和 |---|）。
export function leadLatest(progress: string): string | null {
  let fenced = false;
  const lines = progress.split(/\r?\n/).filter((l) => {
    const t = l.trim();
    if (t.startsWith("```")) {
      fenced = !fenced;
      return false;
    }
    return !fenced && t && !/^\s/.test(l) && !/^phase\s*:/i.test(t) && !t.startsWith("#") && !t.startsWith("|");
  });
  const last = lines.at(-1)?.trim();
  if (!last) return null;
  const text = last.replace(/^[-*+]\s+/, "").replace(/^\d+\.\s+/, "").replace(/^\[[ xX]\]\s+/, "").trim();
  return text || null;
}

function LeadStages({ phase }: { phase: string }) {
  const t = useT();
  const at = (LEAD_STAGES as readonly string[]).indexOf(phase);
  return (
    <div className="lead-stages-row">
      <ol className="lead-stages" aria-label={t.chat.leadStagesLabel}>
        {LEAD_STAGES.map((stage, i) => {
          // done 是终点：走到这里整条都算完成，没有「当前」。
          const state = phase === "done" || (at >= 0 && i < at) ? "is-done" : i === at ? "is-current" : "";
          return (
            <li key={stage} className={("lead-stage " + state).trim()} aria-current={i === at && phase !== "done" ? "step" : undefined}>
              {t.chat.leadStage(stage)}
            </li>
          );
        })}
      </ol>
      {phase === "blocked" && <span className="lead-stage-flag is-blocked">{t.chat.leadPhase("blocked")}</span>}
      {/* 解析不到、或 agent 写了约定外的阶段名：六段全灰会被看成「还没开始」，标出来（做空审查）。 */}
      {phase !== "blocked" && at < 0 && <span className="lead-stage-flag">{t.chat.leadPhaseOther(phase)}</span>}
    </div>
  );
}

/// onClose：停靠浮层的「×」；侧边面板的页签自己有关闭叉，不给。
/// onOpenInPanel：「在侧边面板打开」。只有桌面端对话窗给（手机远程页没有右侧面板，给了就是点了没反应的按钮）。
/// inPanel：渲染在侧边面板页签里，高度跟面板走（见 styles.css 的 .panel-lead.is-in-panel）。
export const LeadPanel = memo(function LeadPanel({ task, onClose, onOpenInPanel, inPanel = false, gate }: {
  task: LeadTaskDto;
  onClose?: () => void;
  /** 停靠浮层里等作答的关卡卡片：放在验收清单最上面，和清单一起滚。 */
  gate?: ReactNode;
  onOpenInPanel?: () => void;
  inPanel?: boolean;
}) {
  const t = useT();
  const { passed, total } = leadProgress(task);
  const [section, setSection] = useState<(typeof LEAD_SECTIONS)[number]>("checks");
  const tabs = useTablist({ keys: LEAD_SECTIONS, active: section, onSelect: setSection });
  // 展开看全文的验收项（默认两行截断）。
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const [showSettled, setShowSettled] = useState(false);
  useEffect(() => { setOpen(new Set()); setShowSettled(false); setSection("checks"); }, [task.slug]);
  const [retrying, setRetrying] = useState(false);
  const [deliveryError, setDeliveryError] = useState<string | null>(null);
  useEffect(() => setDeliveryError(null), [task.slug, task.gate?.id]);
  const retryDelivery = async () => {
    if (!task.delivery || !task.gate || retrying) return;
    setRetrying(true);
    setDeliveryError(null);
    try { await retryLeadGateDelivery(task.delivery.cwd, task.gate.id); }
    catch (error) { setDeliveryError(formatBackendError(error, t.locale)); }
    finally { setRetrying(false); }
  };
  // 还要做的排前面，豁免的沉底：一眼看到剩下的事。
  const checks = [...task.checks].sort((a, b) => checkRank(a) - checkRank(b));
  const settledCount = checks.filter((check) => check.passes || check.waived).length;
  const visibleChecks = showSettled ? checks : checks.filter((check) => !check.passes && !check.waived);
  const group = (check: LeadTaskDto["checks"][number]) => check.passes || check.waived ? "settled" : check.leader ? "review" : "work";
  const groupLabels = { settled: t.chat.leadSettled, review: t.chat.leadCheckLeader, work: t.chat.leadRemaining };
  const title = leadTaskTitle(task);
  const latest = leadLatest(task.progress);
  // 「5/18」只数实测过的。代码写完、只差实测的条目单独报个数，免得 leader 以为只做了三成
  //（2026-11-12 leader 看某项目第三期：「为什么都已经到了验证阶段进度却才 5/18」）。
  const blockedCount = leadBlockedCount(task);
  return (
    <div className={"dock-work-panel panel-lead" + (inPanel ? " is-in-panel" : "")}>
      <div className="dock-work-head">
        <span className="dock-work-title lead-title" title={title}>
          <LeadIcon className="dock-work-title-icon" />
          <span className="lead-title-text">{title}</span>
        </span>
        <span className="lead-head-end">
          {blockedCount > 0 && <span className="lead-blocked-count">{t.chat.leadBlockedCount(blockedCount)}</span>}
          {total > 0 && (
            <span className="lead-progress" role="progressbar" aria-valuemin={0} aria-valuemax={total} aria-valuenow={passed}
              aria-label={t.chat.leadChecksProgress(passed, total)}>
              <LeadRing passed={passed} total={total} />
              {passed}/{total}
            </span>
          )}
          {onOpenInPanel && (
            <button type="button" className="dock-work-close" aria-label={t.chat.leadOpenInPanel} data-tip={t.chat.leadOpenInPanel} onClick={onOpenInPanel}>
              <Icon glyph={icSidebarRight} size={14} />
            </button>
          )}
          {onClose && <button type="button" className="dock-work-close" aria-label={t.chat.close} onClick={onClose}>×</button>}
        </span>
      </div>
      <div className="lead-overview">
        {/* 当前阶段和最近进展是打开面板后最先要确认的状态，放在迁移提示与错误信息之前。 */}
        <LeadStages phase={task.phase} />
        {latest && <p className="lead-latest lead-current" title={latest}><span className="lead-latest-label">{t.chat.leadLatest}</span>{latest}</p>}
        {(task.issues ?? []).map((issue) => <p key={issue} className="lead-gate-error" role="status">{formatBackendError(issue, t.locale)}</p>)}
        {task.legacyKept && <p className="lead-latest" title={task.legacyKept}>{t.chat.leadLegacyKept(task.legacyKept)}</p>}
      </div>
      {task.delivery && task.gate?.status !== "pending" && (
        <div className="lead-delivery" role="status">
          <span>{task.gate?.status === "consumed" ? t.chat.leadDeliveryHandled : t.chat.leadDeliveryState(task.delivery.state)}</span>
          {task.gate?.status !== "consumed" && task.delivery.reason && <div>{formatBackendError(task.delivery.reason, t.locale)}</div>}
          {task.gate?.status !== "consumed" && task.delivery.canRetry && <button type="button" className="ns-btn" disabled={retrying} onClick={() => void retryDelivery()}>{t.chat.leadDeliveryRetry}</button>}
          {deliveryError && <div role="alert">{deliveryError}</div>}
        </div>
      )}
      <div className="lead-tabs" {...tabs.listProps}>
        {LEAD_SECTIONS.map((key) => (
          <button key={key} type="button" {...tabs.tabProps(key)}
            className={"lead-tab" + (section === key ? " is-active" : "")} onClick={() => setSection(key)}>
            {key === "checks" ? t.chat.leadSection.checks : t.chat.leadSection[key]}
          </button>
        ))}
      </div>
      <div className="dock-work-body" {...tabs.panelProps}>
        {section === "checks" && gate}
        {section === "checks" && (
          checks.length === 0
            // 清单读坏了不是「还没有」：上面已经写了格式有误，这里不再说一句相反的（2026-12-10 用户截图）。
            ? (task.issues?.includes("lead/acceptance_invalid") ? null : <div className="chat-tasks-empty">{t.chat.leadChecksEmpty}</div>)
            : (
              <ul className="lead-checks">
                {visibleChecks.map((c, index) => (
                  <li key={c.id}>
                    {(index === 0 || group(visibleChecks[index - 1]) !== group(c)) && <div className="lead-check-group">{groupLabels[group(c)]}</div>}
                    <LeadCheckRow check={c} index={index} open={open.has(c.id)}
                      onToggle={() => setOpen((prev) => { const next = new Set(prev); if (next.has(c.id)) next.delete(c.id); else next.add(c.id); return next; })} />
                  </li>
                ))}
                {settledCount > 0 && <li>
                  <button type="button" className="lead-check-toggle" aria-expanded={showSettled} onClick={() => setShowSettled((value) => !value)}>
                    {t.chat.leadSettledCount(settledCount)}<span className="lead-check-caret" aria-hidden="true">›</span>
                  </button>
                </li>}
              </ul>
            )
        )}
        {section !== "checks" && (
          <div className="chat-plan-doc">
            {section === "spec"
              ? <div className="chat-md"><ChatMarkdown text={task.spec || t.chat.leadSectionEmpty} /></div>
              : section === "decisions" ? <LeadDecisions text={task.decisions} /> : <LeadProgress text={task.progress} slug={task.slug} resume={task.resumeSummary} />}
          </div>
        )}
      </div>
    </div>
  );
});

/// 侧边面板里的 Lead 页签：关卡卡片（在等作答时）+ 完整的 Lead 面板，整页一起滚。
/// 页签开着时停靠区不再放关卡卡片（见 DockWork），作答只在这里一处，免得两张同样的卡各答一次。
/// 没有任务（任务被清掉、换了会话目录、还没读到）时如实说一句，读失败就报原因，不留空白。
export function LeadPanelTab({ cwd, lead, escOverrideRef }: { cwd: string; lead: LeadTaskState; escOverrideRef?: MutableRefObject<(() => void) | null> }) {
  const t = useT();
  const { task, refresh, failure } = lead;
  if (!task) {
    return (
      <div className="side-panel-lead">
        <p className="side-panel-empty" role="status">{failure ? formatBackendError(failure, t.locale) : t.chat.leadTabEmpty}</p>
      </div>
    );
  }
  return (
    <div className="side-panel-lead">
      {task.gate?.status === "pending" && (
        <LeadGateCard key={task.gate.id} cwd={cwd} gate={task.gate} onAnswered={refresh} onStale={refresh} escOverrideRef={escOverrideRef} />
      )}
      <LeadPanel task={task} inPanel />
    </div>
  );
}

/// A、C、D 的选项固定（与 reporter 的 fixed_choices 一致，后端会再校验一次）；B、Q 用 agent 写进 gate.json 的选项。
/// negative：否定类（要改 / 驳回 / 不允许）。点了不提交，先展开意见框：要改什么得说清楚，而且本仓有「回车即误拒」
/// 的前科，否定动作不能一步到位。
type GateChoice = { id: string; label: string; recommended?: boolean; detail?: string; requiresNote?: boolean; negative?: boolean; primary?: boolean };

/// 固定选项的关卡直接给动作按钮（对标 GitHub 的 Approve and Submit：决定和提交是一步）。原先要先点单选再点提交，
/// 确认、验收这类最常见的作答也得两下（2026-11-12 优化）。
const DIRECT_KINDS = new Set(["A", "C", "D"]);

/// 两个版本标识是不是同一个：去空白、不分大小写后相同，或者都是 7 位以上的十六进制、一个是另一个的前缀（短 SHA 对长 SHA）。
function sameRevision(a: string, b: string): boolean {
  const x = a.trim().toLowerCase();
  const y = b.trim().toLowerCase();
  if (!x || !y) return false;
  if (x === y) return true;
  const sha = /^[0-9a-f]{7,40}$/;
  return sha.test(x) && sha.test(y) && (x.startsWith(y) || y.startsWith(x));
}

/// C 卡冻结的验收项里，标了通过、有证据，但没有一条证据是在交付版本（review.revision）上取得的那些。
/// 试跑（2026-11-24）：审查之后主会话又改了代码，C 卡仍写「独立审查全部通过」，leader 以为当前代码审过了。
/// lead skill 要求审查结论也记一条证据、版本写审查时的版本，这里把对不上的项摆到 leader 眼前。
/// 没有证据的项不算：旧任务没有证据记录，不凭空报警。
export function staleReviewChecks(review: NonNullable<LeadGateDto["review"]>): { id: string; check: string; revisions: string[] }[] {
  return review.checks
    .filter((check) => check.passes && check.evidence?.length && !check.evidence.some((e) => sameRevision(e.revision, review.revision)))
    .map((check) => ({ id: check.id, check: check.check, revisions: [...new Set(check.evidence!.map((e) => e.revision.trim()))] }));
}

function gateChoices(gate: LeadGateDto, t: ReturnType<typeof useT>): GateChoice[] {
  if (gate.kind === "A") return [{ id: "revise", label: t.chat.leadGateRevise, requiresNote: true, negative: true }, { id: "confirm", label: t.chat.leadGateConfirm, primary: true }];
  if (gate.kind === "C") return [{ id: "reject", label: t.chat.leadGateReject, requiresNote: true, negative: true }, { id: "accept", label: t.chat.leadGateAccept, primary: true }];
  if (gate.kind === "D") return [{ id: "deny", label: t.chat.leadGateDeny, negative: true }, { id: "done", label: t.chat.leadGateDone }, { id: "approve", label: t.chat.leadGateApprove, primary: true }];
  const own = gate.options.map((o) => ({ id: o.id, label: o.label, recommended: o.recommended, detail: o.detail }));
  // Q 是访谈：开放式问题常常没有合适的选项，留一个「其他」只写意见作答（做空审查第 1 轮：选项为空时卡片提交不了）。
  // agent 自己写了 id 为 other 的选项就不再追加，免得 key 重复、语义打架（做空审查第 2 轮）。
  const addOther = gate.kind === "Q" && !own.some((o) => o.id === "other");
  return addOther ? [...own, { id: "other", label: t.chat.leadGateOther, requiresNote: true }] : own;
}

/// 关卡卡片。固定选项（A、C、D）是一排动作按钮：肯定类一步提交，否定类先写意见；B、Q 是选项列表加「提交」。
/// 意见框默认收起：选了必须写意见的项、或者点了「附加意见」才出现（原先常驻两行，是卡片里最占地方的一块）。
/// 提交被拒、且原因是「卡片已经过时」的几种：关卡改了、选项不属于它、关卡没了或已答过、还只是没发布的草稿。
/// 这时卡上的内容本身就是旧的，就地重读一次关卡，用户看到的就是最新的卡（走查 C-11：
/// 此前 gate_bad_choice 只说「请刷新后重选」，可对话窗里没有刷新入口，F5 会重载整个窗口）。
const STALE_GATE = /^lead\/gate_(?:changed|bad_choice|missing|closed|unpublished)$/;

/// returnFocusTo：提交成功、卡片随轮询收起时焦点的去处（输入框），同审批卡。
/// onStale：提交被拒且原因是卡片过时（STALE_GATE），就地重读关卡。不复用 onAnswered：那是「答上了」。
/// 证据版本与交付版本对不上的提醒（2026-11-24 第四轮，对照过三版，见 PR #224）：整块提醒色底 + 图标 + 一句结论当标题，
/// 下面一句怎么办、逐项列出。跟 GitHub 合并框里「审查之后又有新提交」、Primer 的 warning Flash 一样，内容直接摊开，
/// 不收进「查看」（leader 不点开就不知道是哪项）。颜色用提醒色（--cc-warn-vivid 10% 底），不用报错红；
/// 不拦「验收通过」：这是提醒，接受与否由 leader 定。role="note" + 文字结论，读屏和色弱都不靠颜色。
function LeadStaleNotice({ stale, revision }: { stale: ReturnType<typeof staleReviewChecks>; revision: string }) {
  const t = useT();
  if (stale.length === 0) return null;
  return (
    <div className="lead-stale" role="note">
      <p className="lead-stale-head"><Icon glyph={icAlert} size={14} /><strong className="lead-stale-title">{t.chat.leadReviewStaleTitle(stale.length, revision)}</strong></p>
      <p className="lead-stale-hint">{t.chat.leadReviewStaleHint}</p>
      <ul className="lead-stale-list" aria-label={t.chat.leadReviewStaleList}>
        {stale.map((item) => (
          <li key={item.id}>
            <span className="lead-stale-id">{item.id}</span> {item.check}
            <span className="lead-stale-rev">{t.chat.leadReviewStaleRevision(item.revisions.join(", "))}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

/// 关卡意见草稿，按「项目目录|关卡 id」记在内存里。卡片收在 Lead 面板里，关面板就卸载了卡片：
/// 写了一半的驳回理由不能跟着丢（此前常驻卡的「暂时收起」只藏不卸，靠这个保住草稿）。答完即清。
const gateNoteDrafts = new Map<string, string>();

type GateCardProps = {
  cwd: string;
  gate: LeadGateDto;
  onAnswered: () => void;
  onStale?: () => void;
  returnFocusTo?: RefObject<HTMLElement | null>;
  escOverrideRef?: MutableRefObject<(() => void) | null>;
};

function noteKeyDown(event: ReactKeyboardEvent<HTMLTextAreaElement>, onSubmit?: () => void, onCancel?: () => void) {
  if (event.nativeEvent.isComposing) return;
  if (event.key === "Enter" && (event.ctrlKey || event.metaKey) && onSubmit) {
    event.preventDefault();
    onSubmit();
  } else if (event.key === "Escape" && onCancel) {
    // 驳回/意见框里按 Esc 只退出编辑态，不收起外层停靠面板或右侧面板。
    event.preventDefault();
    event.stopPropagation();
    onCancel();
  }
}

/// 多题卡（gate.questions）走逐题作答；其余照旧。
export function LeadGateCard(props: GateCardProps) {
  return props.gate.questions?.length ? <LeadQuestionsCard {...props} /> : <LeadSingleGateCard {...props} />;
}

/// 一题一决定（照 Orca 的「One decision per --ask」）：每题单选或自己写，没答的算跳过，点「提交」才发。
/// 推荐项只标出来、不预选；选了「自己写」且没写字的题也算没答。PR2 会按样稿重做成一次展开一题。
type QuestionDraft = { choice: string | null; text: string };
const OWN = "\u0000own";

function LeadQuestionsCard({ cwd, gate, onAnswered, onStale, returnFocusTo }: GateCardProps) {
  const t = useT();
  const questions = gate.questions ?? [];
  const [drafts, setDrafts] = useState<Record<string, QuestionDraft>>({});
  const [busy, setBusy] = useState(false);
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => setSubmitted(false), [gate.id, gate.version]);
  const update = (id: string, next: Partial<QuestionDraft>) =>
    setDrafts((old) => ({ ...old, [id]: { ...(old[id] ?? { choice: null, text: "" }), ...next } }));
  const answers: LeadQuestionAnswerDto[] = questions.flatMap((q) => {
    const d = drafts[q.id];
    const own = !q.options.length || d?.choice === OWN;
    if (own) return d?.text.trim() ? [{ question: q.id, choice: "", text: d.text.trim() }] : [];
    return d?.choice && q.options.some((o) => o.id === d.choice) ? [{ question: q.id, choice: d.choice, text: "" }] : [];
  });
  const send = () => {
    if (busy || submitted || !answers.length) return;
    setBusy(true);
    setError(null);
    answerLeadGate(cwd, gate.id, "answers", "", gate.version, { answers })
      .then(() => { setSubmitted(true); onAnswered(); })
      .catch((e) => {
        setError(formatBackendError(e, t.locale));
        if (STALE_GATE.test(e instanceof Error ? e.message : String(e ?? ""))) onStale?.();
      })
      .finally(() => setBusy(false));
  };
  const kindLabel = t.chat.leadGateKind[gate.kind as keyof typeof t.chat.leadGateKind] ?? gate.kind;
  // 计数放在提交钮旁边：正文区限高内滚，排在最后会被滚出视野（实拍）。
  const actions = (
    <>
      <span className="lead-gate-count" role="status">{t.chat.leadGateQuestionsAnswered(answers.length, questions.length)}</span>
      <button type="button" className="btn-primary" disabled={!answers.length} {...busyProps(busy, send)}>
        {busy ? t.chat.leadGateSending : t.chat.leadGateSubmit}
      </button>
    </>
  );
  return (
    <ApprovalCard returnFocusTo={returnFocusTo} className="lead-gate-card is-questions" title={`${kindLabel} · ${gate.title}`} actions={actions}>
      {gate.summary && (
        <div className="lead-gate-summary chat-md">
          <ChatMarkdown text={gate.summary} />
        </div>
      )}
      <ol className="lead-gate-questions">
        {questions.map((q, i) => {
          const d = drafts[q.id];
          const writing = !q.options.length || d?.choice === OWN;
          const promptId = `gate-${gate.id}-q-${q.id}`;
          return (
            <li key={q.id} className="lead-gate-question">
              <p className="lead-gate-question-prompt" id={promptId}><span className="lead-gate-question-n">{i + 1}</span>{q.prompt}</p>
              {q.detail && <p className="lead-gate-question-detail">{q.detail}</p>}
              {!!q.options.length && (
                <div className="lead-gate-options" role="radiogroup" aria-labelledby={promptId}>
                  {[...q.options, { id: OWN, label: t.chat.leadGateWriteOwn, detail: "", recommended: false }].map((o) => (
                    <label key={o.id} className={"lead-gate-option" + (d?.choice === o.id ? " is-picked" : "")}>
                      <input type="radio" name={promptId} value={o.id} checked={d?.choice === o.id} onChange={() => update(q.id, { choice: o.id })} />
                      <span className="lead-gate-option-label">{o.label}</span>
                      {o.recommended && <span className="lead-gate-rec">{t.chat.leadGateRecommended}</span>}
                      {o.detail && <span className="lead-gate-option-detail">{o.detail}</span>}
                    </label>
                  ))}
                </div>
              )}
              {writing && (
                <textarea className="lead-gate-note" rows={2} placeholder={t.chat.leadGateOwnAnswer} aria-labelledby={promptId}
                  value={d?.text ?? ""} onChange={(e) => update(q.id, { text: e.target.value })}
                  onKeyDown={(e) => noteKeyDown(e, send)} />
              )}
            </li>
          );
        })}
      </ol>
      {submitted && <div className="lead-gate-submitted" role="status">{t.chat.leadGateAnswered}</div>}
      {error && <div className="lead-gate-error" role="alert">{error}</div>}
    </ApprovalCard>
  );
}

/// 驳回验收时逐项写意见：只列这次要 leader 签的项，空着的不发。
function LeadCheckNotes({ items, notes, onChange, onSubmit, onCancel }: {
  items: { id: string; check: string }[]; notes: Record<string, string>; onChange: (id: string, value: string) => void;
  onSubmit?: () => void; onCancel?: () => void;
}) {
  const t = useT();
  if (!items.length) return null;
  return (
    <ul className="lead-check-notes">
      {items.map((item) => (
        <li key={item.id}>
          <span className="lead-check-notes-t">{item.check}</span>
          <textarea className="lead-gate-note" rows={1} placeholder={t.chat.leadGateCheckNote} aria-label={`${item.check} · ${t.chat.leadGateCheckNote}`}
            value={notes[item.id] ?? ""} onChange={(e) => onChange(item.id, e.target.value)}
            onKeyDown={(e) => noteKeyDown(e, onSubmit, onCancel)} />
        </li>
      ))}
    </ul>
  );
}

function LeadSingleGateCard({ cwd, gate, onAnswered, onStale, returnFocusTo, escOverrideRef }: GateCardProps) {
  const t = useT();
  const direct = DIRECT_KINDS.has(gate.kind);
  const stale = gate.kind === "C" && gate.review ? staleReviewChecks(gate.review) : [];
  // B、Q：选中的选项；A、C、D：点了否定按钮、正在写意见的那一项。不预选推荐项：复盘里关卡多是一路点过去的。
  const [choice, setChoice] = useState<string | null>(null);
  const draftKey = `${cwd}|${gate.id}`;
  const [note, setNoteState] = useState(() => gateNoteDrafts.get(draftKey) ?? "");
  const setNote = (value: string) => {
    setNoteState(value);
    if (value) gateNoteDrafts.set(draftKey, value); else gateNoteDrafts.delete(draftKey);
  };
  const [noteOpen, setNoteOpen] = useState(false);
  const [checkNotes, setCheckNotes] = useState<Record<string, string>>({});
  const setCheckNote = (id: string, value: string) => setCheckNotes((old) => ({ ...old, [id]: value }));
  const scope = gate.kind === "C" && gate.review ? gate.review.checks.filter((check) => check.leader && !check.waived && !check.passes) : [];
  const [busy, setBusy] = useState(false);
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => setSubmitted(false), [gate.id, gate.version]);
  const noteRef = useRef<HTMLTextAreaElement>(null);
  const choices = gateChoices(gate, t);
  // 哪个选项要求写意见由 gateChoices 一处决定，这里和提示语都只读这个标记（PR #156 审查：条件写了三遍）。
  const picked = choices.find((c) => c.id === choice);
  const needsNote = picked?.requiresNote === true;
  const writing = direct && picked?.negative === true;
  const showNote = noteOpen || needsNote || writing;
  // 手机上驳回 / 不批准时，意见在底部面板里写：卡片正文限高 44vh 内滚，意见框排在最下面，键盘一弹只剩
  // 一条缝能打字（2026-12-05 用户：「在手机上点了之后，输入理由很不方便」）。面板高度跟着键盘上方的可视区，
  // 输入框大、按钮就在手边。关掉面板 = 取消驳回，写了的字留着，再点驳回还在。
  const phone = useRemotePhone();
  const noteInSheet = writing && phone;
  // 重读后选中的那项已不在新卡上（gate_bad_choice 之后最常见）：清掉选择，提交钮随之回到不可用，
  // 不让用户对着一个看不见的旧选项再提交一次。意见草稿保留。
  useEffect(() => {
    if (choice && !choices.some((c) => c.id === choice)) setChoice(null);
  }, [choice, choices]);
  // 意见框总是用户点出来的（否定按钮、附加意见、选了「其他」），出现就把焦点给它，接着打字。
  useEffect(() => {
    if (showNote) noteRef.current?.focus({ preventScroll: true });
  }, [showNote]);
  // 桌面端 inline 取消只退编辑态，保留 gateNoteDrafts（与手机 BottomSheet 一致）。
  const cancelNote = useCallback(() => {
    if (writing) setChoice(null);
    else if (noteOpen) setNoteOpen(false);
    setError(null);
  }, [writing, noteOpen]);
  useEffect(() => {
    if (!escOverrideRef || !showNote || noteInSheet || (!writing && !noteOpen)) return;
    escOverrideRef.current = cancelNote;
    return () => { if (escOverrideRef.current === cancelNote) escOverrideRef.current = null; };
  }, [escOverrideRef, showNote, noteInSheet, writing, noteOpen, cancelNote]);
  // 正在提交的那一项：一步提交的按钮也要显示「提交中」，手机中继慢时不然像没点上（做空审查）。
  const [sending, setSending] = useState<string | null>(null);
  const send = (id: string) => {
    const want = choices.find((c) => c.id === id);
    if (busy || submitted || (want?.requiresNote && !note.trim())) return;
    setBusy(true);
    setSending(id);
    setError(null);
    // 只发看得见的意见。意见框藏起来时（取消驳回后点通过、改选了不需要意见的项）文字还留在状态里，
    // 原先照发：「通过 + 别合」「允许 + 别花钱」这种自相矛盾的答复会送到 agent（做空审查复现）。
    const perCheck = id === "reject" ? Object.entries(checkNotes).filter(([, v]) => v.trim()).map(([checkId, v]) => ({ id: checkId, note: v.trim() })) : [];
    const sent = showNote ? note.trim() : "";
    (perCheck.length ? answerLeadGate(cwd, gate.id, id, sent, gate.version, { checkNotes: perCheck }) : answerLeadGate(cwd, gate.id, id, sent, gate.version))
      .then(() => { gateNoteDrafts.delete(draftKey); setSubmitted(true); onAnswered(); })
      .catch((e) => {
        setError(formatBackendError(e, t.locale));
        if (STALE_GATE.test(e instanceof Error ? e.message : String(e ?? ""))) onStale?.();
      })
      .finally(() => { setBusy(false); setSending(null); });
  };
  const placeholder = gate.kind === "Q" && needsNote ? t.chat.leadGateAnswerRequired : needsNote ? t.chat.leadGateNoteRequired : t.chat.leadGateNoteOptional;
  const kindLabel = t.chat.leadGateKind[gate.kind as keyof typeof t.chat.leadGateKind] ?? gate.kind;
  let actions: ReactNode;
  if (!direct) {
    actions = (
      // 提交在途用 aria-disabled（走查 C-3、做空第一轮 #4）：disabled 会把正聚焦的这颗钮的焦点踢走，
      // 失败时焦点留在这里可原地重按。没选项 / 缺意见时焦点本就不在这颗钮上，照旧 disabled。
      <button type="button" className="btn-primary" disabled={!choice || (needsNote && !note.trim())} {...busyProps(busy, () => choice && send(choice))}>
        {busy ? t.chat.leadGateSending : t.chat.leadGateSubmit}
      </button>
    );
  } else if (writing && picked) {
    actions = (
      <>
        <button type="button" {...busyProps(busy, cancelNote)}>{t.chat.leadGateCancel}</button>
        <button type="button" className="btn-primary" disabled={needsNote && !note.trim()} {...busyProps(busy, () => send(picked.id))}>
          {busy ? t.chat.leadGateSending : t.chat.leadGateSend}
        </button>
      </>
    );
  } else {
    actions = choices.map((c) => (
      // 否定类挂 is-deny：键盘 Tab 进卡的首个落点是它（见 ApprovalCard），它只展开意见框，空格、回车都不会误提交。
      <button key={c.id} type="button" disabled={gate.kind === "C" && c.id === "accept" && !gate.review} className={c.negative ? "is-deny" : c.primary ? "btn-primary" : undefined}
        {...busyProps(busy, () => (c.negative ? setChoice(c.id) : send(c.id)))}>
        {sending === c.id ? t.chat.leadGateSending : c.label}
      </button>
    ));
  }
  return (
    <ApprovalCard returnFocusTo={returnFocusTo} className={"lead-gate-card" + (direct ? " is-direct" : "")} title={`${kindLabel} · ${gate.title}`} actions={actions}>
      {gate.kind === "C" && !gate.review && (
        <div className="lead-gate-error" role="status">{formatBackendError("lead/review_reissue", t.locale)}</div>
      )}
      {gate.kind === "C" && gate.review && (
        <div className="lead-gate-summary chat-md is-expanded">
          <p>{t.chat.leadReviewRevision(gate.review.revision)}</p>
          <ul aria-label={t.chat.leadReviewScope}>
            {scope.map((check) => (
              <li key={check.id}>{check.id} · {check.check}</li>
            ))}
          </ul>
          <LeadStaleNotice stale={stale} revision={gate.review.revision} />
        </div>
      )}
      {/* 摘要整段摊开，不再自己限高加「展开全部」：卡片正文外层已经限高内滚，里面再收一层，
          每次点开还得在卡里再点一次展开（2026-12-05 用户）。 */}
      {gate.summary && (
        <div className="lead-gate-summary chat-md">
          <ChatMarkdown text={gate.summary} />
        </div>
      )}
      {!direct && (
        <div className="lead-gate-options" role="radiogroup">
          {choices.map((c) => (
            <label key={c.id} className={"lead-gate-option" + (choice === c.id ? " is-picked" : "")}>
              <input type="radio" name={`gate-${gate.id}`} value={c.id} checked={choice === c.id} onChange={() => setChoice(c.id)} />
              <span className="lead-gate-option-label">{c.label}</span>
              {c.recommended && <span className="lead-gate-rec">{t.chat.leadGateRecommended}</span>}
              {c.detail && <span className="lead-gate-option-detail">{c.detail}</span>}
            </label>
          ))}
        </div>
      )}
      {noteInSheet && picked ? createPortal(
        // 挂到 body：留在卡片里会被停靠区的层叠上下文压在工作条和输入框下面，卡片的按钮样式也会串进来（截图实测）。
        <BottomSheet title={picked.label} onClose={() => { setChoice(null); setError(null); }}>
          <div className="lead-note-sheet">
            <textarea ref={noteRef} className="lead-gate-note" rows={5} placeholder={placeholder} aria-label={placeholder} autoFocus
              value={note} onChange={(e) => setNote(e.target.value)}
              onKeyDown={(e) => noteKeyDown(e, () => send(picked.id), cancelNote)} />
            {picked.id === "reject" && <LeadCheckNotes items={scope} notes={checkNotes} onChange={setCheckNote} onSubmit={() => send(picked.id)} onCancel={cancelNote} />}
            {submitted && <div className="lead-gate-submitted" role="status">{t.chat.leadGateAnswered}</div>}
            {error && <div className="lead-gate-error" role="alert">{error}</div>}
            <div className="lead-note-sheet-actions">
              <button type="button" {...busyProps(busy, cancelNote)}>{t.chat.leadGateCancel}</button>
              <button type="button" className="btn-primary" disabled={needsNote && !note.trim()} {...busyProps(busy, () => send(picked.id))}>
                {busy ? t.chat.leadGateSending : t.chat.leadGateSend}
              </button>
            </div>
          </div>
        </BottomSheet>,
        document.body,
      ) : showNote ? (
        <>
          <textarea ref={noteRef} className="lead-gate-note" rows={2} placeholder={placeholder} aria-label={placeholder}
            value={note} onChange={(e) => setNote(e.target.value)}
            onKeyDown={(e) => noteKeyDown(e, () => { if (writing && picked) send(picked.id); else if (!direct && choice) send(choice); }, writing || noteOpen ? cancelNote : undefined)} />
          {writing && picked?.id === "reject" && <LeadCheckNotes items={scope} notes={checkNotes} onChange={setCheckNote} onSubmit={picked ? () => send(picked.id) : undefined} onCancel={cancelNote} />}
          {/* 自己点开的可选意见可以收回（收回即清空，免得藏着的字被发出去）。 */}
          {noteOpen && !needsNote && !writing && (
            <button type="button" className="lead-gate-more lead-gate-add-note" onClick={() => { setNoteOpen(false); setNote(""); }}>{t.chat.leadGateRemoveNote}</button>
          )}
        </>
      ) : !direct && (
        <button type="button" className="lead-gate-more lead-gate-add-note" onClick={() => setNoteOpen(true)}>{t.chat.leadGateAddNote}</button>
      )}
      {submitted && <div className="lead-gate-submitted" role="status">{t.chat.leadGateAnswered}</div>}
      {error && <div className="lead-gate-error" role="alert">{error}</div>}
    </ApprovalCard>
  );
}
