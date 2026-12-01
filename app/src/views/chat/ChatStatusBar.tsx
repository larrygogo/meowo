import { Fragment, useEffect, useLayoutEffect, useRef, useState } from "react";
import { useT } from "../../i18n";
import { usageName, getAccounts, getSettings, listProfiles, type AgentId, type ProfileView } from "../../api";
import { useAgents } from "../../useAgents";
import type { Dict } from "../../i18n/zh";
import { useDismissable } from "../../hooks/useDismissable";
import { busyProps } from "../../busyButton";
import { useSettingsEffect } from "../../hooks/useSettings";
import { isSignedIn, profileLabel } from "../../profileLabel";
import { openSettingsAt } from "../../settingsNav";
import { usageFailureText, type UsageFailure } from "../usage/usageView";
import {
  Lucide, ProviderIcon, UsageBar, chipLabel, chipOrder, chipParts, fmtDuration, groupName, metricLabel, panelLabel, planLabel, shown, tightest, timeAgo, usedSections,
  type OSection,
} from "../usage/orcaParts";
import {
  USAGE_ROW_LEVELS, chooseUsageRowLayout, type UsageChipFacts, type UsageRowLayout, type UsageRowWidths,
} from "../usage/usageRowLayout";
import {
  getUsageEntry, isUsageFetching, loadUsage, setUsageDisplay, setUsageMode, useAccountRoster, useChatAccountUsage,
  usageStateOf, useUsageCacheVersion, useUsageDisplay, useUsageMode, type UsageDisplay, type UsageEntry, type UsageMode, type UsageState,
} from "./chatAccountUsage";

type T = Dict;

/**
 * 对话窗底部常驻状态条 + 用量面板 + 账号面板，**照 Orca 源码逐个元素移植**（主人第三次打回：
 * 「同样的数据、同样的主题，放在一起看分不出是两个产品」）。三层分别对应：
 * - 状态条：StatusBarSurface（24px、titlebar/card 底、上边框）里的 StatusBarUsageArea + ProviderSegment；
 * - 点开：UsageRosterPanel（440px 无内边距菜单：标题行、详细/精简、每家一行、管理账号）；
 * - 悬停或点那一行：ClaudeSwitcherForOwner 的子菜单（ProviderIdentityCard + AccountSwitchList）。
 * 尺寸、字号、颜色以 Orca 夹具的计算样式为准（scratchpad 的 dump 对照），样式在 styles.css 的 .ou 块。
 *
 * 和 Orca 刻意不同的地方（各有理由，PR 里有对照表）：
 * - 用量面板这个对话的 agent 排第一（它的额度按这个对话所用的账号算），其余能查用量的 agent 跟在后面。
 * - 没有「使用详情与历史」：Meowo 没有 token 用量统计页，放一个点了没去处的入口是骗人。
 * - 账号行点了不切换账号：Orca 的状态条讲「当前账号」，Meowo 这条讲「这个对话」，切换只对之后新开的
 *   对话生效，放在这里点一下会让人以为当前对话也换了。所以行没有悬停底色（Orca 也只给能点的行上底色）。
 */
export function ChatStatusBar({ provider, profile, agentName: cliName, supportsAccount }: {
  provider: string;
  profile: string | null;
  agentName: string;
  /** 后端声明这家 agent 有账号额度（supports_account）；否则这一家只显示「--」并说明。 */
  supportsAccount: boolean;
}) {
  const t = useT();
  const { agents } = useAgents();
  // 状态条和面板照 Orca 叫服务名（Claude 而不是 Claude Code）；描述符没到之前先用传进来的名字。
  const agentName = usageName(agents ?? [], provider, cliName);
  const display = useUsageDisplay();
  const mode = useUsageMode();
  // 设置里关掉了某家的「用量轮询」：状态条不主动取，打开面板时才取。
  // 设置读到之前（null）谁也不取：不然开关关着时每开一个对话窗还是先打一次接口。
  const [pollingOff, setPollingOff] = useState<string[] | null>(null);
  useSettingsEffect((s) => setPollingOff(s.usage_polling_disabled ?? []));
  // 读不到设置（非 Tauri 环境等）就当轮询开着，不能因此永远不取额度。
  useEffect(() => { getSettings().catch(() => setPollingOff((v) => v ?? [])); }, []);
  const polls = (p: string) => pollingOff !== null && !pollingOff.includes(p);
  const usage = useChatAccountUsage(supportsAccount ? provider : null, profile, supportsAccount, polls(provider));
  useUsageCacheVersion();
  // 对话窗换了会话（比如从 Claude 换到 Antigravity）时，旧列表在重新读完之前还含着新会话那家，
  // 不滤掉状态条上就有两格 Antigravity（2026-11-30 装机实拍）。
  const others = useOtherProviders(provider).filter((o) => o.provider !== provider);
  const [open, setOpen] = useState(false);
  const openUsage = useRef(usage.open);
  openUsage.current = usage.open;
  const othersRef = useRef(others);
  othersRef.current = others;
  // 打开面板时每家都取一次（5 分钟内取过就用缓存）：轮询关掉的那几家靠这里取数。
  useEffect(() => {
    if (!open) return;
    openUsage.current();
    othersRef.current.forEach((o) => { void loadUsage(o.provider, o.profile, false); });
  }, [open]);
  const wrapRef = useRef<HTMLDivElement>(null);
  const btnRef = useRef<HTMLButtonElement>(null);
  useDismissable(wrapRef, { open, onClose: () => setOpen(false), escFocusReturn: () => btnRef.current });
  const now = useMinuteClock();
  const compactBar = mode === "compact";

  // 照 Orca：一行并排所有已登录 agent，按 Orca 的固定次序排（这个对话的 agent 额度按这个对话所用的账号算）。
  // 别的 agent 还没读到、或者根本查不了（未登录、没订阅）时不占位置（Orca isProviderConfigured）；
  // 读到过数字之后出错照样留着，带个警示号。
  const chips: Chip[] = [
    { provider, name: agentName, profile, state: usage, unsupported: !supportsAccount },
    ...others
      .map((o) => ({ provider: o.provider, name: o.name, profile: o.profile, state: usageStateOf(o.provider, o.profile), unsupported: false }))
      .filter((c) => chipVisible(c.state)),
  ].sort((a, b) => usageRank(a.provider) - usageRank(b.provider));
  const refreshing = chips.some((c) => c.state.fetching);
  const refreshAll = () => {
    if (supportsAccount) usage.retry();
    others.forEach((o) => { void loadUsage(o.provider, o.profile, true); });
  };

  return (
    <div className="chat-statusbar ou" data-testid="chat-statusbar" role="contentinfo">
      <UsageArea
        chips={chips}
        display={display}
        mode={mode}
        compactBar={compactBar}
        now={now}
        t={t}
        wrapRef={wrapRef}
        btnRef={btnRef}
        open={open}
        onToggle={() => setOpen((v) => !v)}
        refreshing={refreshing}
        onRefresh={refreshAll}
      >
        {open && (
          <Roster
            provider={provider}
            profile={profile}
            state={usage}
            supportsAccount={supportsAccount}
            others={others.filter((o) => getUsageEntry(o.provider, o.profile)?.failure?.kind !== "unsupported" || !!getUsageEntry(o.provider, o.profile)?.usage)}
            display={display}
            mode={mode}
            now={now}
            t={t}
            agentName={agentName}
            refreshing={refreshing}
            onRefreshAll={refreshAll}
            onClose={() => setOpen(false)}
          />
        )}
      </UsageArea>
      {others.map((o) => <UsagePoller key={o.provider} provider={o.provider} profile={o.profile} poll={polls(o.provider)} />)}
    </div>
  );
}

/** 状态条上的一家。 */
type Chip = { provider: string; name: string; profile: string | null; state: UsageState; unsupported: boolean };

/** 别的 agent 要不要占一格（Orca isProviderConfigured）：有数字就占；没数字时，还在读或查不了就不占，
 *  其余错误（过期、网络……）占一格带警示号，好让人知道它出了问题。 */
function chipVisible(state: UsageState): boolean {
  if (usedSections(state.usage?.lanes).length > 0) return true;
  return !!state.failure && state.failure.kind !== "unsupported";
}

/** 别的 agent 的当前账号常驻读（和这个对话的 agent 同一套节流：5 分钟内不重复、回到前台再读）。 */
function UsagePoller({ provider, profile, poll }: { provider: string; profile: string | null; poll: boolean }) {
  useChatAccountUsage(provider, profile, true, poll);
  return null;
}

/**
 * Orca StatusBarUsageArea：一个按钮里并排各家，放不下时按 usageRowLayout 的三档收窄、再收进「+N」。
 * 宽度从一排看不见的测量副本上读（三档各一份），选哪档不影响测出来的宽度，不会来回跳。
 */
function UsageArea({ chips, display, mode, compactBar, now, t, wrapRef, btnRef, open, onToggle, refreshing, onRefresh, children }: {
  chips: Chip[]; display: UsageDisplay; mode: UsageMode; compactBar: boolean; now: number; t: T;
  wrapRef: React.RefObject<HTMLDivElement>; btnRef: React.RefObject<HTMLButtonElement>;
  open: boolean; onToggle: () => void; refreshing: boolean; onRefresh: () => void; children: React.ReactNode;
}) {
  const areaRef = useRef<HTMLDivElement>(null);
  const measureRef = useRef<HTMLDivElement>(null);
  const refreshRef = useRef<HTMLButtonElement>(null);
  const [widths, setWidths] = useState<UsageRowWidths | null>(null);
  const levelMode = (level: number): UsageMode => (USAGE_ROW_LEVELS[level]?.tightestOnly ? "compact" : mode);
  const chipGap = compactBar ? 14 : 12;
  const measure = useRef(() => {});
  measure.current = () => {
    const area = areaRef.current;
    const box = measureRef.current;
    if (!area || !box) return;
    // 量不出宽度（窗口最小化、没有布局的测试环境）时不收：全收进「+N」比放不下更糟。
    if (area.clientWidth === 0) { setWidths(null); return; }
    const w = (el: Element | null) => (el ? el.getBoundingClientRect().width : 0);
    const next: UsageRowWidths = {
      // 按钮左右各 4px 内边距；刷新按钮和按钮之间隔 12px。
      available: area.clientWidth - 8 - (refreshRef.current ? w(refreshRef.current) + 12 : 0),
      chipGap,
      unitLabelWidth: w(box.querySelector("[data-measure-unit]")),
      moreChipWidth: w(box.querySelector("[data-measure-more]")),
      chips: Object.fromEntries(chips.map((c) => [c.provider, [0, 1, 2].map((l) => w(box.querySelector(`[data-measure-chip="${c.provider}"][data-measure-level="${l}"]`))) as unknown as readonly [number, number, number]])),
    };
    setWidths((prev) => (prev && JSON.stringify(prev) === JSON.stringify(next) ? prev : next));
  };
  useLayoutEffect(() => { measure.current(); });
  useEffect(() => {
    const area = areaRef.current;
    if (!area || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => measure.current());
    ro.observe(area);
    return () => ro.disconnect();
  }, []);
  const facts: UsageChipFacts[] = chips.map((c) => {
    const sections = usedSections(c.state.usage?.lanes);
    const head = tightest(sections, "all");
    return { provider: c.provider, urgent: !!head && head.used >= 80, percentage: [sections.length > 0, sections.length > 0, sections.length > 0] };
  });
  const layout: UsageRowLayout = widths ? chooseUsageRowLayout(widths, facts) : { level: 0, collapsed: [] };
  const rowMode = levelMode(layout.level);
  const narrow = USAGE_ROW_LEVELS[layout.level].narrow;
  const shownChips = chips.filter((c) => !layout.collapsed.includes(c.provider));
  const hiddenChips = chips.filter((c) => layout.collapsed.includes(c.provider));
  const showUnit = shownChips.some((c) => usedSections(c.state.usage?.lanes).length > 0);
  const segment = (c: Chip, segMode: UsageMode, segNarrow: boolean) => (
    <Segment provider={c.provider} state={c.state} sections={usedSections(c.state.usage?.lanes)} mode={segMode} narrow={segNarrow} unsupported={c.unsupported} agentName={c.name} display={display} now={now} t={t} />
  );
  return (
    // 面板放在会裁切的用量区外面（Orca 的面板走 portal，同样不受裁切）。
    <div className="ou-usage-wrap" ref={wrapRef}>
    <div className="ou-usage-area" ref={areaRef}>
      <div className="ou-usage-row">
        <button
          ref={btnRef}
          type="button"
          className={"ou-trigger" + (compactBar ? " is-compact" : "")}
          data-testid="chat-statusbar-usage"
          aria-label={t.chat.usageBarTitle}
          aria-haspopup="menu"
          aria-expanded={open}
          onClick={onToggle}
        >
          {showUnit && <UnitLabel display={display} compact={compactBar} t={t} />}
          {shownChips.map((c) => <Fragment key={c.provider}>{segment(c, rowMode, narrow)}</Fragment>)}
          {hiddenChips.length > 0 && (
            <MoreChip
              count={hiddenChips.length}
              total={chips.length}
              title={t.chat.usageAlsoHidden(hiddenChips.map((c) => chipTitle(c, display, t)).join(", "))}
            />
          )}
        </button>
        <button
          ref={refreshRef}
          type="button"
          className="ou-bar-refresh"
          data-testid="chat-statusbar-refresh"
          aria-label={t.chat.usageRefresh}
          title={t.chat.usageRefresh}
          {...busyProps(refreshing, onRefresh)}
        >
          <Lucide name="refresh" size={11} className={refreshing ? "is-spinning" : undefined} />
        </button>
      </div>
      {/* 测量副本：每家三档各一份，加上「已用」和「+N」，永远不显示（Orca 同样做法）。 */}
      <div className="ou-measure" aria-hidden="true" ref={measureRef}>
        <span data-measure-unit=""><UnitLabel display={display} compact={compactBar} t={t} /></span>
        {chips.flatMap((c) => USAGE_ROW_LEVELS.map((level, i) => (
          <span key={`${c.provider}-${i}`} data-measure-chip={c.provider} data-measure-level={i}>{segment(c, levelMode(i), level.narrow)}</span>
        )))}
        <span data-measure-more=""><MoreChip count={chips.length} total={chips.length} title="" /></span>
      </div>
    </div>
    {children}
    </div>
  );
}

/** Orca UsageOverflowChip：按最多能收几家预留宽度，收了几家都不改变宽度。 */
function MoreChip({ count, total, title }: { count: number; total: number; title: string }) {
  return (
    <span className="ou-more" title={title || undefined} data-testid="chat-statusbar-more">
      <span aria-hidden="true" className="ou-more-ghost">+{total}</span>
      <span className="ou-more-count">+{Math.max(1, count)}</span>
    </span>
  );
}

/** 收进「+N」的那家在提示里怎么写（Orca formatUsageChipTitle）：名字 + 最紧那一项。 */
function chipTitle(c: Chip, display: UsageDisplay, t: T): string {
  const head = tightest(usedSections(c.state.usage?.lanes), "all");
  return head ? `${c.name} ${panelLabel(head, t)} ${shown(head.used, display)}%` : c.name;
}

/** 倒计时按分钟走（Orca useResetCountdownClock 按标签边界刷新，分钟粒度看起来一样）。 */
function useMinuteClock(): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(id);
  }, []);
  return now;
}

/** Orca UsageUnitLabel：详细是一个灰字；精简多一根细竖线把它和数字隔开。 */
function UnitLabel({ display, compact, t }: { display: UsageDisplay; compact: boolean; t: T }) {
  const label = display === "used" ? t.chat.usageUsed : t.chat.usageRemaining;
  if (!compact) return <span className="ou-muted">{label}</span>;
  return <span className="ou-unit-compact ou-muted">{label}<i aria-hidden="true" /></span>;
}

/** Orca ProviderSegment。`narrow` 是状态条放不下时的窄版：去掉小进度条和出错文字（Orca compact）。 */
function Segment({ provider, state, sections, mode, narrow = false, unsupported = false, agentName, display, now, t }: {
  provider: string; state: UsageState; sections: OSection[]; mode: UsageMode; narrow?: boolean; unsupported?: boolean;
  agentName: string; display: UsageDisplay; now: number; t: T;
}) {
  const compact = mode === "compact";
  const head = tightest(sections, "all");
  if (unsupported) {
    return <span className="ou-seg ou-muted-50" title={t.chat.usageBarUnsupported(agentName)}><ProviderIcon provider={provider} /> --</span>;
  }
  // 首次读取：Orca 是静态的「···」（不闪，失焦窗口不重绘）。
  if (!head && (state.loading || (!state.usage && !state.failure))) {
    return <span className="ou-seg is-pending ou-muted"><ProviderIcon provider={provider} /><span>···</span></span>;
  }
  if (!head) {
    if (state.failure) {
      return (
        <span className="ou-seg is-pending ou-muted" title={`${agentName} · ${usageFailureText(state.failure, t, agentName)}`}>
          <ProviderIcon provider={provider} />
          <Lucide name="alert" size={11} className="ou-alert" />
          {!narrow && <span className="ou-seg-status">{shortFailure(state.failure, t)}</span>}
        </span>
      );
    }
    return <span className="ou-seg ou-muted-50"><ProviderIcon provider={provider} /> --</span>;
  }
  // 精简只留最紧那一项的百分比（时间窗口不写名字，Fable 这类留名字），窗口名和倒计时进悬停提示。
  const list = compact ? [head] : chipOrder(sections);
  const title = compact ? `${agentName} · ${panelLabel(head, t)} · ${shown(head.used, display)}%${head.resetsAt ? ` · ${resetsCaption(head.resetsAt, now, t)}` : ""}` : undefined;
  return (
    <span className={"ou-seg" + (compact ? " is-compact" : "")} title={title} data-provider={provider}>
      <ProviderIcon provider={provider} />
      {!compact && !narrow && <UsageBar used={head.used} display={display} className="ou-mini" />}
      {list.map((s, i) => {
        const parts = compact
          ? { prefix: !s.scoped && s.lane.label ? groupName(s.lane.label) : null, label: s.scoped && !narrow ? chipLabel(s, now) : "" }
          : chipParts(list, i, now, t);
        return (
          <Fragment key={`${s.lane.kind}-${i}`}>
            {i > 0 && !(parts.prefix && !compact) && <span className="ou-muted">·</span>}
            {compact ? (
              <span className="ou-num">
                {parts.prefix && <span className="ou-muted">{`${parts.prefix} `}</span>}
                <span className="ou-fg">{shown(s.used, display)}<span className="ou-unit">%</span></span>
                {parts.label && <span className="ou-muted">{` ${parts.label}`}</span>}
              </span>
            ) : (
              <>
                {parts.prefix && <span className="ou-group">{parts.prefix}</span>}
                <span className="ou-num">{`${shown(s.used, display)}% ${parts.label}`}</span>
              </>
            )}
          </Fragment>
        );
      })}
      {state.failure && <Lucide name="alert" size={11} className="ou-alert" />}
    </span>
  );
}

function shortFailure(f: UsageFailure, t: T): string {
  switch (f.kind) {
    case "expired": return t.chat.usageShortExpired;
    case "rateLimited": return t.chat.usageShortRateLimited;
    case "network": return t.chat.usageShortNetwork;
    case "server": return t.chat.usageShortServer;
    case "unsupported": return t.chat.usageShortUnsupported;
    default: return t.chat.usageShortUnknown;
  }
}

/** 面板里的时长：中文 2小时 43分钟，英文 2h 43m（Orca formatLocalizedResetDuration）。 */
function localDuration(at: number, now: number, t: T): string | null {
  return fmtDuration(at - now, (v, u) => t.chat.usageUnit[u](v));
}
/** 「2小时 43分钟后重置」（Orca formatResetsInCaption）。 */
function resetsCaption(at: number, now: number, t: T): string {
  const d = localDuration(at, now, t);
  return d == null ? t.chat.usageResetsNow : t.chat.usageResetsIn(d);
}

/** Orca UsageDisplayToggle：「已用 ⇅」，点一下在已用/剩余之间切。 */
function DisplayToggle({ display, t }: { display: UsageDisplay; t: T }) {
  const next: UsageDisplay = display === "used" ? "remaining" : "used";
  return (
    <button
      type="button"
      className="ou-toggle"
      data-testid="chat-statusbar-toggle"
      title={next === "remaining" ? t.chat.usageShowRemaining : t.chat.usageShowUsed}
      onClick={() => setUsageDisplay(next)}
    >
      {display === "used" ? t.chat.usageUsed : t.chat.usageRemaining}
      <Lucide name="updown" size={12} strokeWidth={1.5} />
    </button>
  );
}

/** Orca UsageRosterPanel（点开状态条的那一层）。 */
function Roster({ provider, profile, state, supportsAccount, others, display, mode, now, t, agentName, refreshing, onRefreshAll, onClose }: {
  provider: string; profile: string | null; state: UsageState; supportsAccount: boolean; others: OtherProvider[];
  display: UsageDisplay; mode: UsageMode; now: number; t: T; agentName: string;
  refreshing: boolean; onRefreshAll: () => void; onClose: () => void;
}) {
  const [panel, setPanel] = useState<string | null>(null);
  const [refreshTick, setRefreshTick] = useState(0);
  const rosterRef = useRef<HTMLDivElement>(null);
  const hoverTimer = useRef<number | null>(null);
  const manage = () => { onClose(); openSettingsAt("accounts"); };
  const clearHover = () => { if (hoverTimer.current != null) { window.clearTimeout(hoverTimer.current); hoverTimer.current = null; } };
  useEffect(() => clearHover, []);
  const rowProps = {
    display, mode, now, t, rosterRef, manage, refreshTick,
    openFor: (p: string) => panel === p,
    toggle: (p: string) => setPanel((v) => (v === p ? null : p)),
    hover: (p: string) => { clearHover(); hoverTimer.current = window.setTimeout(() => setPanel(p), 100); },
    unhover: clearHover,
  };

  return (
    <div className="ou-menu ou-roster" role="menu" aria-label={t.chat.usageBarTitle} data-testid="chat-statusbar-card" ref={rosterRef}>
      <div className="ou-roster-head">
        <div className="ou-roster-title ou-muted">
          <span className="ou-roster-name">{t.chat.usageRosterTitle}</span>
          <span className="ou-roster-scope">· {t.chat.usageRosterScope}</span>
          <button
            type="button"
            className="ou-item ou-icon-item"
            data-testid="chat-statusbar-refresh-all"
            aria-label={t.chat.usageRefresh}
            title={t.chat.usageRefresh}
            onClick={() => { onRefreshAll(); setRefreshTick((n) => n + 1); }}
          >
            <Lucide name="refresh" size={15} strokeWidth={1.5} className={refreshing ? "is-spinning" : undefined} />
          </button>
        </div>
        <DisplayToggle display={display} t={t} />
      </div>
      {/* 详细 / 精简（Orca SettingsSegmentedControl size="sm" equalWidth）：管状态条那一格和这一行的详略。 */}
      <div className="ou-roster-seg-wrap">
        <div className="ou-seg-ctl" role="radiogroup" aria-label={t.chat.usageModeLabel}>
          {(["detailed", "compact"] as const).map((m) => (
            <button
              key={m}
              type="button"
              role="radio"
              aria-checked={mode === m}
              data-testid={`chat-statusbar-mode-${m}`}
              className={mode === m ? "is-on" : undefined}
              title={m === "detailed" ? t.chat.usageModeDetailedTip : t.chat.usageModeCompactTip}
              onClick={() => setUsageMode(m)}
            >
              {m === "detailed" ? t.chat.usageModeDetailed : t.chat.usageModeCompact}
            </button>
          ))}
        </div>
      </div>
      <div className="ou-rule" />
      {/* 照 Orca「所有代理」：这个对话的 agent 在最上面，其余能查用量的 agent 跟在后面（主人 2026-11-30：
          「orca 上可以显示我的所有供应商账号，meowo 只显示了 claude」）。 */}
      {rosterOrder(supportsAccount ? { provider, state } : null, others).map((p) =>
        p === provider
          ? <ConversationProviderRow key={p} provider={provider} profile={profile} state={state} agentName={agentName} {...rowProps} />
          : (() => { const o = others.find((x) => x.provider === p)!; return <OtherProviderRow key={p} provider={p} profile={o.profile} agentName={o.name} {...rowProps} />; })())}
      <div className="ou-rule" />
      <button type="button" className="ou-item ou-roster-foot" onClick={manage} onPointerEnter={() => { clearHover(); setPanel(null); }}>
        {t.chat.usageManageAccounts}
        <Lucide name="chevron" size={14} strokeWidth={1.5} className="ou-chevron" />
      </button>
    </div>
  );
}

type OtherProvider = { provider: string; name: string; profile: string | null };

/** 状态条上各家的次序，照 Orca use-status-bar-controller 的 rosterProviders（Claude → Codex → Antigravity →
 *  OpenCode Go → Kimi，跟当前对话是哪家无关）。纯展示用的次序表；不认识的排在最后、保持原序。 */
const USAGE_BAR_ORDER = ["claude", "codex", "antigravity", "opencode", "kimi"];
function usageRank(provider: string): number {
  const i = USAGE_BAR_ORDER.indexOf(provider);
  return i < 0 ? USAGE_BAR_ORDER.length : i;
}

/** 用量面板里各家的次序（Orca UsageRosterPanel）：按最紧的普通窗口从高到低，Fable 这类模型窗口不算——
 *  用光的模型窗口不该把一家健康的 agent 顶到最上面。用量一样的保持原序（这个对话的在前）。 */
function rosterOrder(own: { provider: string; state: UsageState } | null, others: OtherProvider[]): string[] {
  const all = [...(own ? [own] : []), ...others.map((o) => ({ provider: o.provider, state: usageStateOf(o.provider, o.profile) }))];
  const used = (st: UsageState) => tightest(usedSections(st.usage?.lanes), "primary")?.used ?? -1;
  return all.map((e, i) => ({ p: e.provider, u: used(e.state), i })).sort((a, b) => b.u - a.u || a.i - b.i).map((e) => e.p);
}

/** 除这个对话以外、能查用量的 agent（已登录、有用量能力、没走中转），带上它当前用的账号。 */
function useOtherProviders(current: string): OtherProvider[] {
  const { agents } = useAgents();
  const [list, setList] = useState<{ provider: string; profile: string | null }[]>([]);
  useEffect(() => {
    let alive = true;
    getAccounts()
      .then((accts) => {
        const wanted = accts.filter((a) => a.provider !== current && a.account != null && (a.usage_supported_any ?? a.usage_supported) && !a.relay_enabled);
        return Promise.all(wanted.map((a) =>
          listProfiles(a.provider as AgentId)
            .then((rows) => {
              const active = rows.find((p) => p.active);
              // 当前账号得是登录着的：要重新登录的账号查了也只会回「需要登录」。
              return active && isSignedIn(active) ? { provider: a.provider, profile: active.id } : null;
            })
            .catch(() => ({ provider: a.provider, profile: null })),
        ));
      })
      .then((rows) => { if (alive) setList(rows.filter((r): r is { provider: string; profile: string | null } => r !== null)); })
      .catch(() => { if (alive) setList([]); });
    return () => { alive = false; };
  }, [current]);
  return list.map((o) => ({ ...o, name: usageName(agents ?? [], o.provider) }));
}

type RowShared = {
  display: UsageDisplay; mode: UsageMode; now: number; t: T;
  rosterRef: React.RefObject<HTMLDivElement | null>; manage: () => void; refreshTick: number;
  openFor: (p: string) => boolean; toggle: (p: string) => void; hover: (p: string) => void; unhover: () => void;
};

/** 这个对话的 agent：额度就是状态条那份（这个对话所用的账号）。 */
function ConversationProviderRow({ provider, profile, state, agentName, ...rest }: RowShared & {
  provider: string; profile: string | null; state: UsageState; agentName: string;
}) {
  const open = rest.openFor(provider);
  const roster = useAccountRoster(provider, profile, true, open);
  const refreshAll = useRef(roster.refreshAll);
  refreshAll.current = roster.refreshAll;
  useEffect(() => { if (rest.refreshTick > 0) refreshAll.current(); }, [rest.refreshTick]);
  return <ProviderRow provider={provider} profile={profile} state={state} rows={roster.rows} agentName={agentName} open={open} {...rest} />;
}

/** 别的 agent：看它当前账号的额度（状态条那一格同一份缓存）。账号列表在点开它的账号面板时才读。 */
function OtherProviderRow({ provider, profile, agentName, ...rest }: RowShared & { provider: string; profile: string | null; agentName: string }) {
  const open = rest.openFor(provider);
  const roster = useAccountRoster(provider, profile, true, open);
  const state = usageStateOf(provider, profile);
  const refreshAll = useRef(roster.refreshAll);
  refreshAll.current = roster.refreshAll;
  useEffect(() => { if (rest.refreshTick > 0) refreshAll.current(); }, [rest.refreshTick]);
  return <ProviderRow provider={provider} profile={profile} state={state} rows={roster.rows} agentName={agentName} open={open} {...rest} />;
}

/** 用量面板里的一家 agent（Orca UsageRosterRow），悬停或点开展开它的账号面板。 */
function ProviderRow({ provider, profile, state, rows, agentName, open, display, mode, now, t, rosterRef, manage, toggle, hover, unhover }: RowShared & {
  provider: string; profile: string | null; state: UsageState; rows: ProfileView[] | null; agentName: string; open: boolean;
}) {
  const rowRef = useRef<HTMLButtonElement>(null);
  const sections = usedSections(state.usage?.lanes);
  const plan = rows?.find((p) => p.id === profile)?.account?.plan ?? null;
  const detailed = mode === "detailed";
  const head = tightest(sections, "primary");
  const soonest = sections.map((s) => s.resetsAt).filter((x): x is number => x != null);
  const pending = soonest.filter((x) => x > now);
  const nextReset = soonest.length ? Math.min(...(pending.length ? pending : soonest)) : null;
  return (
    <>
      <button
        ref={rowRef}
        type="button"
        className={"ou-item ou-roster-row" + (open ? " is-open" : "")}
        data-testid="chat-statusbar-provider-row"
        data-provider={provider}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => toggle(provider)}
        onPointerEnter={() => hover(provider)}
        onPointerLeave={unhover}
      >
        <span className="ou-urow" data-usage-mode={detailed ? "verbose" : "compact"}>
          <span className="ou-urow-line">
            <span className="ou-urow-icon"><ProviderIcon provider={provider} /></span>
            <span className={"ou-urow-name" + (detailed && sections.length ? "" : " is-min")}>
              {agentName}
              {plan && <span className="ou-urow-plan"> · {planLabel(plan)}</span>}
            </span>
            {sections.length === 0 ? (
              <span className="ou-urow-status">
                {state.failure ? shortFailure(state.failure, t) : state.fetching || !state.usage ? t.chat.usageLoading : t.chat.usageNoData}
              </span>
            ) : detailed ? (
              nextReset != null && <span className="ou-urow-reset">{resetsCaption(nextReset, now, t)}</span>
            ) : head ? (
              <span className="ou-urow-summary">
                {head.resetsAt != null && <span className="ou-urow-reset">{localDuration(head.resetsAt, now, t) ?? t.chat.usageNow}</span>}
                <UsageBar used={head.used} display={display} className="ou-g30" />
                <span className="ou-urow-value">{shown(head.used, display)}%</span>
              </span>
            ) : (
              <span className="ou-urow-summary"><span className="ou-urow-status">{t.chat.usageNotChecked}</span></span>
            )}
          </span>
          {detailed && sections.length > 0 && (
            <span className="ou-urow-metrics">
              {sections.map((s, i) => (
                <span key={`${s.lane.kind}-${i}`} className="ou-metric" title={`${panelLabel(s, t)} · ${shown(s.used, display)}%`}>
                  <span className="ou-metric-label">{metricLabel(s, t)}</span>
                  <UsageBar used={s.used} display={display} className="ou-g28" />
                  <span className="ou-metric-value">{shown(s.used, display)}%</span>
                </span>
              ))}
            </span>
          )}
        </span>
        <Lucide name="chevron" size={14} strokeWidth={1.5} className="ou-chevron" />
      </button>
      {open && (
        <AccountPanel
          anchor={rowRef}
          roster={rosterRef}
          provider={provider}
          profile={profile}
          state={state}
          sections={sections}
          rows={rows}
          display={display}
          now={now}
          t={t}
          agentName={agentName}
          manage={manage}
        />
      )}
    </>
  );
}

/**
 * Orca ClaudeSwitcherForOwner 的子菜单：右侧贴着那一行展开（Radix SubContent：side right、alignOffset -5），
 * 右边放不下就翻到左边，两边都放不下就贴着窗口右缘（Radix 的 shift）。
 */
function AccountPanel({ anchor, roster, provider, profile, state, sections, rows, display, now, t, agentName, manage }: {
  anchor: React.RefObject<HTMLButtonElement | null>; roster: React.RefObject<HTMLDivElement | null>;
  provider: string; profile: string | null; state: UsageState; sections: OSection[]; rows: ProfileView[] | null;
  display: UsageDisplay; now: number; t: T; agentName: string; manage: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  useLayoutEffect(() => {
    const a = anchor.current?.getBoundingClientRect();
    const r = roster.current?.getBoundingClientRect();
    const me = ref.current?.getBoundingClientRect();
    if (!a || !r || !me) return;
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    let left = r.right;
    if (left + me.width > vw - 8) left = r.left - me.width >= 8 ? r.left - me.width : Math.max(8, vw - 8 - me.width);
    // 底部留出状态条（Orca collisionPadding bottom 32）。
    const top = Math.max(8, Math.min(a.top - 5, vh - 32 - me.height));
    setPos({ left: left - r.left, top: top - r.top });
  }, [anchor, roster, rows, sections.length]);
  const signedIn = (rows ?? []).filter(isSignedIn);
  const signedOut = (rows ?? []).filter((p) => !isSignedIn(p));
  const own = rows?.find((p) => p.id === profile);
  const { agents } = useAgents();
  const multiAccount = agents?.find((a) => a.id === provider)?.supports_profiles ?? true;
  return (
    <div
      ref={ref}
      className="ou-menu ou-panel"
      role="menu"
      data-testid="chat-statusbar-panel"
      style={pos ? { left: pos.left, top: pos.top } : { visibility: "hidden" }}
    >
      {/* 能有多个账号的 agent 照 Orca 的账号面板（身份卡 + 账号列表，Orca 给 Claude / Codex 的那种）；
          只有一个账号的（如 Antigravity）照 Orca ProviderDetailsMenu 里的 ProviderPanel：名字、更新于、
          分隔线、各窗口，没有账号列表和「管理账号」。按后端下发的 supports_profiles 分，不按 agent 身份。
          和 Orca 不同：Meowo 的 Kimi 能加多个账号，所以 Kimi 也走账号面板。 */}
      {multiAccount ? (
        <>
      <div className="ou-panel-pad">
        <div className="ou-idcard">
          <div className="ou-idcard-head">
            <div className="ou-idcard-provider"><ProviderIcon provider={provider} />{agentName}</div>
            <span className="ou-muted">{state.fetchedAt != null ? t.chat.usageUpdatedAgo(timeAgo(state.fetchedAt, t, now)) : t.chat.usageNotYetUpdated}</span>
          </div>
          <div className="ou-card">
            <div className="ou-card-body">
              <div className="ou-card-top">
                <div className="ou-card-label">{own ? profileLabel(own, t) : ""}</div>
                <DisplayToggle display={display} t={t} />
              </div>
              <CardUsage state={state} sections={sections} display={display} now={now} t={t} agentName={agentName} />
            </div>
          </div>
        </div>
      </div>
      {/* 账号列表（Orca AccountSwitchSection）：只有一个账号时它就是上面那张卡，改成「管理账号…」。 */}
      {(rows?.length ?? 0) > 1 && (
        <div className="ou-acct-list" data-testid="chat-statusbar-roster">
          <div className="ou-label ou-label-row">
            <span className="ou-label-name">{t.chat.usageAccounts}</span>
            <span className="ou-label-col">{display === "used" ? t.chat.usageUsed : t.chat.usageRemaining}</span>
          </div>
          <div className="ou-acct-scroll">
            {signedIn.map((p) => (
              <AccountRow
                key={p.id ?? ""}
                p={p}
                t={t}
                display={display}
                agentName={agentName}
                current={p.id === profile}
                entry={p.id === profile ? { usage: state.usage, failure: state.failure, at: 0, fetchedAt: state.fetchedAt } : getUsageEntry(provider, p.id)}
                fetching={isUsageFetching(provider, p.id)}
              />
            ))}
            {signedOut.length > 0 && (
              <>
                <div className="ou-label ou-label-group">{t.chat.usageSignedOut}</div>
                {signedOut.map((p) => (
                  <div key={p.id ?? ""} className="ou-acct" data-testid="chat-statusbar-acct">
                    <div className="ou-acct-item">
                      <span className="ou-acct-check" />
                      <span className="ou-acct-name">
                        <span className="ou-acct-label">{profileLabel(p, t)}</span>
                        <span className="ou-acct-detail">{[p.account ? t.chat.usageLoginExpired : t.chat.usageSignedOut, orgOf(p, t)].filter(Boolean).join(" · ")}</span>
                      </span>
                    </div>
                    <button type="button" className="ou-signin" aria-label={`${t.chat.usageSignIn}: ${profileLabel(p, t)}`} onClick={manage}>{t.chat.usageSignIn}</button>
                  </div>
                ))}
              </>
            )}
          </div>
        </div>
      )}
      <div className="ou-sep" />
      <button type="button" className="ou-item ou-panel-manage" onClick={manage}>{t.chat.usageManageAccounts}</button>
        </>
      ) : (
        <div className="ou-panel-pad" data-testid="chat-statusbar-provider-panel">
          <div className="ou-pp">
            <div>
              <div className="ou-pp-head">
                <div className="ou-pp-name"><ProviderIcon provider={provider} />{agentName}</div>
                <DisplayToggle display={display} t={t} />
              </div>
              <div className="ou-pp-updated">{state.fetchedAt != null ? t.chat.usageUpdatedAgo(timeAgo(state.fetchedAt, t, now)) : t.chat.usageNotYetUpdated}</div>
            </div>
            <div className="ou-pp-rule" />
            <CardUsage state={state} sections={sections} display={display} now={now} t={t} agentName={agentName} />
          </div>
        </div>
      )}
    </div>
  );
}

/** 卡片里这个账号的各窗口（Orca ProviderPanel embedded）或出错说明（ErrorMessage）。 */
function CardUsage({ state, sections, display, now, t, agentName }: {
  state: UsageState; sections: OSection[]; display: UsageDisplay; now: number; t: T; agentName: string;
}) {
  if (state.loading) {
    return <div className="ou-skeleton" aria-label={t.chat.chatUsageLoading}><i /><i /></div>;
  }
  if (sections.length === 0) {
    if (!state.failure) return <span className="ou-muted">{t.chat.usageNoData}</span>;
    return (
      <div className="ou-err" role="status" title={usageFailureText(state.failure, t, agentName)}>
        <div className="ou-err-label">{shortFailure(state.failure, t)}</div>
        <div className="ou-muted">{usageFailureText(state.failure, t, agentName)}</div>
      </div>
    );
  }
  return (
    <div className="ou-windows">
      {sections.map((s, i) => (
        <div key={`${s.lane.kind}-${i}`} className="ou-window" data-usage-window={panelLabel(s, t)}>
          <div className="ou-window-top">
            <span className="ou-window-name">
              <span className="ou-window-label">{panelLabel(s, t)}</span>
              {s.resetsAt != null && <span className="ou-muted">{` · ${resetsCaption(s.resetsAt, now, t)}`}</span>}
            </span>
            <span className="ou-window-value">{shown(s.used, display)}%</span>
          </div>
          {/* 色阶始终按已用算（Orca：Tone always follows consumption）。 */}
          <UsageBar used={s.used} display={display} tone="health" className="ou-window-bar" />
        </div>
      ))}
      {state.failure && (
        <div className="ou-err" role="status">
          <div className="ou-err-label">{t.chat.usageRefreshFailedCached}</div>
          <div className="ou-muted">{usageFailureText(state.failure, t, agentName)}</div>
        </div>
      )}
    </div>
  );
}

/** 账号行副标题：组织名，没有就「个人」；系统默认不写（Orca buildClaudeStatusSwitchGroups）。 */
function orgOf(p: ProfileView, t: T): string | null {
  if (p.id === null) return null;
  return p.account?.organization?.trim() || t.chat.usagePersonal;
}

/** Orca AccountSwitchRowItem + AccountUsageGauge。 */
function AccountRow({ p, t, display, agentName, current, entry, fetching }: {
  p: ProfileView; t: T; display: UsageDisplay; agentName: string;
  current: boolean; entry: UsageEntry | undefined; fetching: boolean;
}) {
  const sections = usedSections(entry?.usage?.lanes);
  const head = tightest(sections, "primary");
  let right: React.ReactNode;
  if (head) {
    right = (
      <div className={"ou-gauge" + (fetching ? " is-fetching" : "")} role="img" aria-label={`${shown(head.used, display)}%`}>
        <UsageBar used={head.used} display={display} tone="health" className="ou-g30" />
        <span className="ou-gauge-value">{shown(head.used, display)}%</span>
      </div>
    );
  } else if (fetching && !entry?.usage) {
    right = <div className="ou-skeleton ou-skeleton-row"><i /><i /></div>;
  } else if (entry?.failure && entry.failure.kind === "expired") {
    right = <span className="ou-acct-signin-note" title={usageFailureText(entry.failure, t, agentName)}>{t.chat.usageSignInToSee}</span>;
  } else if (entry?.failure) {
    right = <span className="ou-acct-signin-note" title={usageFailureText(entry.failure, t, agentName)}>{shortFailure(entry.failure, t)}</span>;
  } else {
    // 还没读过（Orca「未检查」：原因放提示里，不占一行字）。
    right = <span className="ou-not-checked" data-usage-not-checked="" title={t.chat.usageNotCheckedTip}>{t.chat.usageNotChecked}</span>;
  }
  const detail = orgOf(p, t);
  const label = profileLabel(p, t);
  return (
    <div className="ou-acct" data-current={current ? "true" : undefined} data-testid="chat-statusbar-acct" aria-current={current ? "true" : undefined}>
      <div className="ou-acct-item" title={detail ? `${label}\n${detail}` : label}>
        <span className="ou-acct-check">
          {current && <Lucide name="check" size={14} strokeWidth={1.5} />}
        </span>
        <span className="ou-acct-name">
          <span className="ou-acct-label">{label}</span>
          {detail && <span className="ou-acct-detail">{detail}</span>}
        </span>
        <div className="ou-acct-usage">{right}</div>
      </div>
    </div>
  );
}
