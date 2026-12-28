import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { profileLabel } from "../profileLabel";
import {
  getSettings,
  applyActiveProfileToSessions,
  getAccounts,
  listProfiles,
  refreshProfileUsage,
  savedProfileUsage,
  refreshUsage,
  sessionsOffActiveProfileCount,
  setActiveProfile,
  type ProfileView,
  type ProviderAccountPayload,
  type ProviderUsage,
  type UsageLane,
  listAgents,
  profileTokenUsage,
  type AgentDescriptor,
} from "../api";
import { appConfirm } from "../confirm";
import { formatBackendError } from "../i18n/errors";
import { useT } from "../i18n";
import type { Dict } from "../i18n/zh";
import { agentAssets, tintStyle } from "../providers";
import { Icon } from "../icons/Icon";
import { icRefreshCw } from "../icons/glyphs";
import { icChevronRight } from "../icons/glyphs.chat";
import { busyProps } from "../busyButton";
import { fmtUpdatedAt } from "../views/usage/usageView";
import { ApiTokenUsage } from "../views/usage/ApiTokenUsage";
import { byHour, sumSlots, totalTokens } from "../views/usage/tokenBuckets";
import { fmtTokens } from "../views/chat/ContextMeter";

function providerLabel(provider: string): string {
  return provider ? provider[0].toUpperCase() + provider.slice(1) : provider;
}

/** 各家的名字取后端名单（与电脑设置页的账号卡同名），名单没到之前退回首字母大写。 */
export function useAgentLabel(): (id: string) => string {
  const [agents, setAgents] = useState<AgentDescriptor[] | null>(null);
  useEffect(() => {
    let live = true;
    listAgents().then((list) => { if (live && Array.isArray(list)) setAgents(list); }).catch(() => {});
    return () => { live = false; };
  }, []);
  return (id) => agents?.find((a) => a.id === id)?.display_name ?? providerLabel(id);
}

function fmtResetIn(iso: string, t: Dict): string {
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return "";
  const now = Date.now();
  const diffMs = ts - now;
  if (diffMs <= 0) return t.account.resetSoon;
  const startOf = (ms: number) => {
    const d = new Date(ms);
    return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  };
  const dayDiff = Math.round((startOf(ts) - startOf(now)) / 86_400_000);
  if (dayDiff <= 0) {
    const min = Math.round(diffMs / 60000);
    if (min < 1) return t.account.resetSoon;
    if (min < 60) return t.account.resetInMin(min);
    const h = Math.floor(min / 60);
    const m = min % 60;
    return m > 0 ? t.account.resetInHourMin(h, m) : t.account.resetInHour(h);
  }
  const r = new Date(ts);
  const clock = new Intl.DateTimeFormat(t.locale, { hour: "numeric", minute: "2-digit" }).format(r);
  if (dayDiff === 1) return t.account.resetTomorrow(clock);
  if (dayDiff === 2) return t.account.resetDayAfter(clock);
  const date = new Intl.DateTimeFormat(t.locale, { month: "short", day: "numeric" }).format(r);
  return t.account.resetOnDate(date, clock);
}

function laneLabel(lane: UsageLane, t: Dict): string {
  switch (lane.kind) {
    case "five_hour": return lane.label ? t.account.laneGroupFiveHour(lane.label) : t.account.laneFiveHour;
    case "seven_day": return t.account.laneSevenDay;
    case "opus": return t.account.laneOpus;
    case "weekly": return lane.label ? t.account.laneModelWeekly(lane.label) : t.account.laneWeekly;
    case "model_weekly": return lane.label ? t.account.laneModelWeekly(lane.label) : t.account.laneWeekly;
    case "balance": return t.account.laneBalance;
    default: return lane.kind;
  }
}

function renderNote(note: string, t: Dict): string {
  if (note === "extra_usage_enabled") return t.account.extraUsage;
  if (note.startsWith("credits:")) return t.account.credits(note.slice("credits:".length));
  return note;
}

function UsageBar({ lane, label }: { lane: UsageLane; label: string }) {
  const t = useT();
  if (lane.used_pct != null) {
    const pct = Math.max(0, Math.min(100, lane.used_pct));
    return (
      <div className="usage-row">
        <div className="usage-head">
          <span className="usage-label">{label}</span>
          <span className="usage-pct">{pct.toFixed(0)}%</span>
        </div>
        <div className="usage-track" role="progressbar" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(pct)}>
          <i style={{ width: `${pct}%` }} />
        </div>
        {lane.resets_at && <div className="usage-reset">{fmtResetIn(lane.resets_at, t)}</div>}
      </div>
    );
  }
  const valText = lane.used != null ? `${lane.used}${lane.unit ? ` ${lane.unit}` : ""}` : "—";
  return (
    <div className="usage-row">
      <div className="usage-head">
        <span className="usage-label">{label}</span>
        <span className="usage-pct">{valText}</span>
      </div>
    </div>
  );
}

type UsageError = "unsupported" | "error";

const usageErrorKind = (error: unknown): UsageError =>
  String(error).includes("USAGE_UNSUPPORTED") ? "unsupported" : "error";

/** 默认账号在前端的行 key：后端给的 id 是 null（同桌面 ProfileList 的 DEFAULT_KEY）。 */
const DEFAULT_KEY = "__default__";
const profileKey = (p: ProfileView) => p.id ?? DEFAULT_KEY;

function UsageLanes({ usage }: { usage: ProviderUsage }) {
  const t = useT();
  return (
    <>
      {usage.lanes.map((lane, index) => (
        <UsageBar key={`${lane.kind}-${index}`} lane={lane} label={laneLabel(lane, t)} />
      ))}
      {usage.note && <div className="usage-extra">{renderNote(usage.note, t)}</div>}
    </>
  );
}

/// 远程设置里的账号与用量。打开时只读桌面缓存 + 每家一次本地 list_profiles，不逐家联网；
/// 用户点刷新或点开非当前账号才查用量（后端仍有 60s 限频）。
/// 账号切换在手机上放开（2026-11-15 leader：「手机上也能看到多个账号，以及切换」）；
/// 登录、退出、新建、删除、改名、合并要交互式终端或不可逆，仍只在电脑上做。
export function RemoteUsage({ activeProfiles, provider: only, onOpen, onReturnToSession }: {
  /** 电脑设置里各家的活跃账号 id（设置轮询带来）。别处切了账号时据此重载那一家。 */
  activeProfiles?: Partial<Record<string, string>>;
  /** 只显示这一家（设置里点进某家的子页）。 */
  provider?: string;
  /** 给了就只画每家一行的入口（设置首页）：图标、名字、用得最多的那条额度，点进去是这家的子页。
   *  原来所有家的账号和用量条都摊在设置首页，三四家就占满几屏（2026-12-05 用户：「现在所有都堆在一起」）。 */
  onOpen?: (provider: string) => void;
  /** 从对话跳来切账号时给的返回出口。 */
  onReturnToSession?: () => void;
} = {}) {
  const t = useT();
  const agentLabel = useAgentLabel();
  const mounted = useRef(true);
  const [accounts, setAccounts] = useState<ProviderAccountPayload[] | null>(null);
  const [loadFailed, setLoadFailed] = useState(false);
  // 每家切换一次 +1，作为小节 key 的一部分：切完整节重挂载，旧账号的用量、刷新时刻、
  // 正在看的账号一并清掉，不会把旧额度挂在新账号头上。
  const [generation, setGeneration] = useState<Record<string, number>>({});
  // 「账号已切、重启会话失败」的错误由这里保管：小节重挂载后仍要就地显示。
  const [switchErrors, setSwitchErrors] = useState<Record<string, string | undefined>>({});
  // 「还在干活、完成当前任务后再换」的会话数说明，同样要挺过小节重挂载。
  const [switchNotices, setSwitchNotices] = useState<Record<string, string | undefined>>({});
  // 因 keep 或取消重启而仍停在旧账号的会话数，重挂载后保留提示与「立即切换」入口。
  const [offProfileCounts, setOffProfileCounts] = useState<Record<string, number>>({});
  // 刚换过账号的那几家：重挂载后自动拉一次新账号的用量。后端切换时清了缓存，不拉就是一片
  // 「暂无缓存」——而换账号正是因为额度用完，切完第一眼要看新账号还剩多少（桌面同样自动刷新；
  // 独立审查 2026-11-15）。
  const [refreshOnMount, setRefreshOnMount] = useState<Record<string, boolean>>({});

  const load = useCallback(
    () =>
      getAccounts()
        .then((list) => {
          if (!mounted.current) return;
          setLoadFailed(false);
          setAccounts(list);
        })
        .catch(() => {
          if (mounted.current) setLoadFailed(true);
        }),
    [],
  );

  useEffect(() => {
    mounted.current = true;
    load();
    return () => { mounted.current = false; };
  }, [load]);

  const onSwitchStart = (provider: string) =>
    setSwitchErrors((current) => ({ ...current, [provider]: undefined }));
  // 新快照到手后才重挂载：先重挂载再等快照，新小节会先顶着旧账号的缓存额度闪一下，
  // 自动刷新回来的新值还会被随后到达的快照（缓存已清 = 空）盖掉。
  const remount = (provider: string, error: string | null) => {
    void load().then(() => {
      if (!mounted.current) return;
      setSwitchErrors((current) => ({ ...current, [provider]: error ?? undefined }));
      setRefreshOnMount((current) => ({ ...current, [provider]: true }));
      setGeneration((current) => ({ ...current, [provider]: (current[provider] ?? 0) + 1 }));
    });
  };

  // 上次见到的各家活跃账号（"" = 默认账号）。手机远程收不到桌面事件，只能靠设置轮询发现
  // 别处切了账号（独立审查 2026-11-15）；自己切的在 onSwitched 里先记下，轮询回来不重复重载。
  const seenActive = useRef<Record<string, string> | null>(null);
  useEffect(() => {
    if (!activeProfiles) return;
    const next: Record<string, string> = {};
    for (const [provider, id] of Object.entries(activeProfiles)) next[provider] = id ?? "";
    const prev = seenActive.current;
    seenActive.current = { ...prev, ...next };
    if (!prev) return;
    const changed = new Set([...Object.keys(prev), ...Object.keys(next)]);
    for (const provider of changed) {
      if ((prev[provider] ?? "") !== (next[provider] ?? "")) {
        seenActive.current[provider] = next[provider] ?? "";
        remount(provider, null);
      }
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- 只看活跃账号映射的变化；remount 每次渲染新建
  }, [JSON.stringify(activeProfiles ?? null)]);

  const onSwitched = (provider: string, newId: string | null, error: string | null, notice: string | null = null, offCount = 0) => {
    if (seenActive.current) seenActive.current = { ...seenActive.current, [provider]: newId ?? "" };
    setSwitchNotices((prev) => ({ ...prev, [provider]: notice ?? undefined }));
    setOffProfileCounts((prev) => ({ ...prev, [provider]: offCount }));
    remount(provider, error);
  };

  const applyPending = async (provider: string) => {
    const count = offProfileCounts[provider] ?? 0;
    if (count <= 0) return;
    setSwitchErrors((current) => ({ ...current, [provider]: undefined }));
    try {
      const mode = (await getSettings().catch(() => null))?.profile_switch_running ?? "ask";
      const ok = mode === "restart" || (await appConfirm(t.account.switchRestartConfirm(count), {
        title: t.account.switchProfile,
        danger: true,
        confirmLabel: t.account.switchRestartConfirmLabel,
      }));
      if (!ok || !mounted.current) return;
      const moved = await applyActiveProfileToSessions(provider);
      if (!mounted.current) return;
      setOffProfileCounts((prev) => ({ ...prev, [provider]: 0 }));
      setSwitchNotices((prev) => ({ ...prev, [provider]: moved.deferred > 0 ? t.account.switchDeferred(moved.deferred) : undefined }));
    } catch (e) {
      if (mounted.current) setSwitchErrors((current) => ({ ...current, [provider]: formatBackendError(e, t.locale) }));
    }
  };

  // API 账号没有官方额度：首页行尾写今天用了多少 token（按会话日志统计，不联网）。
  const [apiToday, setApiToday] = useState<Record<string, number>>({});
  const apiKeys = (accounts ?? []).filter((a) => a.active_is_api && a.active_profile_id).map((a) => `${a.provider}:${a.active_profile_id}`).join(",");
  useEffect(() => {
    if (!onOpen || !apiKeys) return;
    let alive = true;
    for (const key of apiKeys.split(",")) {
      const [provider, profile] = [key.slice(0, key.indexOf(":")), key.slice(key.indexOf(":") + 1)];
      profileTokenUsage(provider as ProviderAccountPayload["provider"], profile)
        .then((usage) => {
          if (!alive || !usage.supported) return;
          const today = totalTokens(sumSlots(byHour(usage.buckets, Date.now())));
          setApiToday((prev) => ({ ...prev, [key]: today }));
        })
        .catch(() => {});
    }
    return () => {
      alive = false;
    };
  }, [onOpen, apiKeys]);

  if (onOpen) {
    return (
      <>
        <div className="remote-settings-group">{t.remote.usageTitle}</div>
        <div className="remote-settings-card">
          {loadFailed ? (
            <div className="usage-stale remote-inline-retry">
              <span role="alert">{t.account.accountsLoadFailed}</span>
              <button type="button" className="provider-card-action provider-card-action-sm" onClick={() => void load()}>{t.settings.retry}</button>
            </div>
          ) : accounts == null ? (
            <div className="usage-stale">{t.account.loading}</div>
          ) : accounts.length === 0 ? (
            <div className="usage-stale">{t.remote.usageEmpty}</div>
          ) : accounts.map((account) => {
            const { Icon: ProviderIcon } = agentAssets(account.provider);
            return (
              <SettingsNavRow
                key={account.provider}
                icon={<span className="remote-usage-logo" style={tintStyle(account.provider)}><ProviderIcon /></span>}
                label={agentLabel(account.provider)}
                value={usageSummary(account, t, apiToday[`${account.provider}:${account.active_profile_id}`])}
                onClick={() => onOpen(account.provider)}
              />
            );
          })}
        </div>
      </>
    );
  }

  const shown = only ? accounts?.filter((account) => account.provider === only) ?? null : accounts;
  return (
    <>
      {!only && <div className="remote-settings-group">{t.remote.usageTitle}</div>}
      {onReturnToSession && (
        <button type="button" className="remote-usage-back-session" onClick={onReturnToSession}>
          {t.remote.backToLastSession}
        </button>
      )}
      <div className="remote-settings-card remote-usage-card">
        {loadFailed ? (
          <div className="usage-stale remote-inline-retry">
            <span role="alert">{t.account.accountsLoadFailed}</span>
            <button type="button" className="provider-card-action provider-card-action-sm" onClick={() => void load()}>{t.settings.retry}</button>
          </div>
        ) : accounts == null ? (
          <div className="usage-stale">{t.account.loading}</div>
        ) : !shown || shown.length === 0 ? (
          <div className="usage-stale">{t.remote.usageEmpty}</div>
        ) : shown.map((account) => (
          <ProviderUsageSection
            key={`${account.provider}#${generation[account.provider] ?? 0}`}
            account={account}
            name={agentLabel(account.provider)}
            switchError={switchErrors[account.provider] ?? null}
            switchNotice={switchNotices[account.provider] ?? null}
            offProfileCount={offProfileCounts[account.provider] ?? 0}
            refreshOnMount={!!refreshOnMount[account.provider]}
            onSwitchStart={() => onSwitchStart(account.provider)}
            onSwitched={(newId, error, notice, offCount) => onSwitched(account.provider, newId, error, notice, offCount)}
            onApplyPending={() => void applyPending(account.provider)}
          />
        ))}
      </div>
      {!only && <div className="remote-usage-hint">{t.remote.profilesDesktopOnly}</div>}
    </>
  );
}

/** 首页行尾的一句摘要：用得最多的那条额度（百分比），没有就说明为什么没有。只读缓存，不联网。 */
function usageSummary(account: ProviderAccountPayload, t: Dict, apiTodayTokens?: number): string | undefined {
  if (account.active_is_api) return apiTodayTokens != null ? t.remote.usageApiToday(fmtTokens(apiTodayTokens)) : t.remote.usageApi;
  if (account.account == null) return t.remote.usageNotLoggedIn;
  if (account.relay_enabled) return t.remote.usageRelay;
  const pcts = (account.usage?.lanes ?? []).map((lane) => lane.used_pct).filter((pct): pct is number => pct != null);
  if (pcts.length === 0) return undefined;
  return t.remote.usageUsedPct(Math.round(Math.max(0, Math.min(100, Math.max(...pcts)))));
}

/** 设置里的导航行：图标 + 名字 + 当前值 + ›，点了进子页（同 iOS 设置）。 */
export function SettingsNavRow({ icon, label, value, onClick }: {
  icon: ReactNode;
  label: string;
  value?: string;
  onClick: () => void;
}) {
  return (
    <button type="button" className="remote-settings-row remote-settings-nav" onClick={onClick}>
      <span className="remote-settings-icon" aria-hidden="true">{icon}</span>
      <span className="remote-settings-text"><span className="remote-settings-label">{label}</span></span>
      {value && <span className="remote-settings-value">{value}</span>}
      <Icon glyph={icChevronRight} size={16} className="remote-settings-chevron" />
    </button>
  );
}

function ProviderUsageSection({ account, name, switchError, switchNotice, offProfileCount, refreshOnMount, onSwitchStart, onSwitched, onApplyPending }: {
  account: ProviderAccountPayload;
  /** 这家的显示名。 */
  name: string;
  switchError: string | null;
  switchNotice: string | null;
  offProfileCount: number;
  /** 刚换过账号：挂载即拉一次新账号的用量。 */
  refreshOnMount: boolean;
  onSwitchStart: () => void;
  /** 账号已切到 newId（error 非空 = 切了但重启会话失败）。由父级重载这一家。 */
  onSwitched: (newId: string | null, error: string | null, notice?: string | null, offCount?: number) => void;
  onApplyPending: () => void;
}) {
  const t = useT();
  const provider = account.provider;
  const { Icon: ProviderIcon } = agentAssets(provider);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  // 当前账号：缓存 + 手动刷新。
  const [usage, setUsage] = useState<ProviderUsage | null>(account.usage);
  const [error, setError] = useState<UsageError | undefined>(undefined);
  const [refreshing, setRefreshing] = useState(false);
  const [updatedAt, setUpdatedAt] = useState<number | null>(null);
  // 换账号靠父级换 key 重挂载拿新缓存；这里不跟随 account.usage 变化——别家切换时父级会重读
  // 整份快照，跟随的话刚刷新到的新值会被缓存旧值盖回去。

  // 账号列表：只读本地文件。多于一条才出列表（antigravity 这类单账号家恒为一条）。
  const [profiles, setProfiles] = useState<ProfileView[] | null>(null);
  const [profilesFailed, setProfilesFailed] = useState(false);
  const loadProfiles = useCallback(() => {
    listProfiles(provider)
      .then((rows) => {
        if (!mounted.current) return;
        setProfilesFailed(false);
        setProfiles(rows);
      })
      .catch(() => {
        if (mounted.current) setProfilesFailed(true);
      });
  }, [provider]);
  useEffect(() => {
    loadProfiles();
  }, [loadProfiles]);

  // 正在看的非当前账号（null = 看当前账号）。它的用量只住在这一节，不写当前账号缓存。
  const [viewing, setViewing] = useState<ProfileView | null>(null);
  const [viewUsage, setViewUsage] = useState<ProviderUsage | null>(null);
  const [viewError, setViewError] = useState<UsageError | null>(null);
  const [viewLoading, setViewLoading] = useState(false);
  const [viewUpdatedAt, setViewUpdatedAt] = useState<number | null>(null);
  const viewRequest = useRef(0);

  const [switching, setSwitching] = useState(false);
  const [localSwitchError, setLocalSwitchError] = useState<string | null>(null);

  const refreshActive = () => {
    if (refreshing) return;
    setRefreshing(true);
    setError(undefined);
    refreshUsage(provider)
      .then((next) => {
        if (!mounted.current) return;
        setUsage(next);
        setUpdatedAt(Date.now());
      })
      .catch((e) => {
        if (mounted.current) setError(usageErrorKind(e));
      })
      .finally(() => {
        if (mounted.current) setRefreshing(false);
      });
  };

  useEffect(() => {
    if (refreshOnMount && account.account != null && account.usage_supported && !account.relay_enabled) refreshActive();
    // eslint-disable-next-line react-hooks/exhaustive-deps -- 只在（换账号后的）挂载时拉一次
  }, []);

  const loadViewUsage = (profile: ProfileView) => {
    const request = ++viewRequest.current;
    setViewLoading(true);
    setViewError(null);
    // 先摆上次成功的数字和时刻：账号在用不便刷新、或刷新失败时接着显示它。
    let fresh = false;
    savedProfileUsage(provider, profile.id)
      .then((saved) => {
        if (fresh || !saved || !mounted.current || viewRequest.current !== request) return;
        setViewUsage((cur) => cur ?? saved.usage);
        setViewUpdatedAt((cur) => cur ?? saved.fetchedAt);
      })
      .catch(() => {});
    refreshProfileUsage(provider, profile.id)
      .then((next) => {
        fresh = true;
        if (!mounted.current || viewRequest.current !== request) return;
        setViewUsage(next);
        setViewUpdatedAt(Date.now());
      })
      .catch((e) => {
        if (mounted.current && viewRequest.current === request) setViewError(usageErrorKind(e));
      })
      .finally(() => {
        if (mounted.current && viewRequest.current === request) setViewLoading(false);
      });
  };

  const view = (profile: ProfileView) => {
    // 作废进行中的查询：快速连点两个账号时，先发的结果不许盖住后点的那个。
    viewRequest.current += 1;
    setViewUsage(null);
    setViewError(null);
    setViewLoading(false);
    setViewUpdatedAt(null);
    if (profile.active) {
      setViewing(null);
      return;
    }
    setViewing(profile);
    // 未登录的账号没有用量可查，不白发一次请求。
    if (profile.account) loadViewUsage(profile);
  };

  /**
   * 切换活跃账号：与桌面 ProfileList.switchTo 同一套——先切设置，再问后端有几个运行中的
   * 会话不在新账号上（搬不了会话的家后端恒回 0，于是不问），点头才重启。重启失败不连累
   * 切换：设置已写进去，照常整页重载，错误交给父级保管、就地显示。
   */
  const switchTo = async (profile: ProfileView) => {
    if (switching || profile.active) return;
    setSwitching(true);
    setLocalSwitchError(null);
    onSwitchStart();
    try {
      await setActiveProfile(provider, profile.id);
    } catch (e) {
      // 没切成：账号原样，留在本节说明。
      if (mounted.current) {
        setLocalSwitchError(formatBackendError(e, t.locale));
        setSwitching(false);
      }
      return;
    }
    let restartError: string | null = null;
    let notice: string | null = null;
    let offCount = 0;
    try {
      // 与桌面同一份设置「切换后运行中的会话」：留在原账号 → 不碰但记下待切数；直接重启 → 不问。
      // 读不到设置按「每次问」，最保守。
      const mode = (await getSettings().catch(() => null))?.profile_switch_running ?? "ask";
      // 必须切完再问：判据是「和当前活跃账号不同」。
      const running = await sessionsOffActiveProfileCount(provider);
      if (mode === "keep") {
        offCount = running;
      } else if (running > 0 && mounted.current) {
        const ok =
          mode === "restart" ||
          (await appConfirm(t.account.switchRestartConfirm(running), {
            title: t.account.switchProfile,
            // 会杀进程（正在生成的那一轮回答会丢），按危险操作办。
            danger: true,
            confirmLabel: t.account.switchRestartConfirmLabel,
          }));
        if (ok) {
          const moved = await applyActiveProfileToSessions(provider);
          if (moved.deferred > 0) notice = t.account.switchDeferred(moved.deferred);
        } else {
          offCount = running;
        }
      } else if (running > 0) {
        offCount = running;
      }
    } catch (e) {
      restartError = formatBackendError(e, t.locale);
    }
    onSwitched(profile.id, restartError, notice, offCount);
  };

  const multi = profiles != null && profiles.length > 1;
  const viewingKey = viewing ? profileKey(viewing) : null;
  const activeProfile = profiles?.find((p) => p.active) ?? null;
  const canRefresh = viewing
    ? viewing.account != null && !viewing.api && !account.relay_enabled
    : account.account != null && account.usage_supported && !account.relay_enabled && !account.active_is_api;
  const isRefreshing = viewing ? viewLoading : refreshing;
  const refreshDisabled = viewing ? viewError === "unsupported" : error === "unsupported";
  const shownUpdatedAt = viewing ? viewUpdatedAt : updatedAt;
  const shownSwitchError = localSwitchError ?? switchError;

  let body: ReactNode;
  if (viewing) {
    // API 账号没有官方额度，也不是「未登录」。
    body = viewing.api && viewing.id ? (
      <ApiTokenUsage provider={provider} profile={viewing.id} agentName={name} scopeNote={t.account.tokenScopeTip} />
    ) : !viewing.account ? (
      <div className="usage-stale">{t.account.notLoggedIn}</div>
    ) : account.relay_enabled ? (
      <div className="usage-stale">{t.account.relayActive}</div>
    ) : viewUsage ? (
      <>
        <UsageLanes usage={viewUsage} />
        {viewError === "error" && (
          <div className="usage-stale remote-inline-retry">
            <span role="alert">{t.account.refreshFailed}</span>
            <button type="button" className="provider-card-action provider-card-action-sm" onClick={() => loadViewUsage(viewing)}>{t.settings.retry}</button>
          </div>
        )}
      </>
    ) : viewError === "unsupported" ? (
      <div className="usage-stale">{t.account.usageUnsupported}</div>
    ) : viewError === "error" ? (
      <div className="usage-stale remote-inline-retry">
        <span role="alert">{t.account.usageUnavailable}</span>
        <button type="button" className="provider-card-action provider-card-action-sm" onClick={() => loadViewUsage(viewing)}>{t.settings.retry}</button>
      </div>
    ) : (
      <div className="usage-stale">{t.account.loading}</div>
    );
  } else {
    body = account.active_is_api && account.active_profile_id ? (
      <ApiTokenUsage provider={provider} profile={account.active_profile_id} agentName={name} scopeNote={t.account.tokenScopeTip} />
    ) : account.active_is_api ? (
      <div className="usage-stale">{t.account.apiActive}</div>
    ) : account.account == null ? (
      <div className="usage-stale">{t.account.notLoggedIn}</div>
    ) : account.relay_enabled ? (
      <div className="usage-stale">{t.account.relayActive}</div>
    ) : usage ? (
      <>
        <UsageLanes usage={usage} />
        {error === "error" && (
          <div className="usage-stale remote-inline-retry">
            <span role="alert">{t.account.refreshFailed}</span>
            <button type="button" className="provider-card-action provider-card-action-sm" onClick={refreshActive}>{t.settings.retry}</button>
          </div>
        )}
      </>
    ) : !account.usage_supported || error === "unsupported" ? (
      <div className="usage-stale">{t.account.usageUnsupported}</div>
    ) : error === "error" ? (
      <div className="usage-stale remote-inline-retry">
        <span role="alert">{t.account.usageUnavailable}</span>
        <button type="button" className="provider-card-action provider-card-action-sm" onClick={refreshActive}>{t.settings.retry}</button>
      </div>
    ) : (
      <div className="usage-stale">{t.remote.usageNoCache}</div>
    );
  }

  return (
    <section className="remote-usage-provider" aria-label={name}>
      <div className="remote-usage-head">
        <span className="remote-usage-logo" style={tintStyle(provider)}><ProviderIcon /></span>
        <span className="remote-usage-name">{name}</span>
        {canRefresh && (
          <button
            type="button"
            className="remote-usage-refresh"
            aria-label={t.remote.usageRefreshProvider(name)}
            data-tip={t.remote.usageRefreshProvider(name)}
            disabled={refreshDisabled}
            {...busyProps(isRefreshing, () => (viewing ? loadViewUsage(viewing) : refreshActive()))}
          >
            <Icon glyph={icRefreshCw} size={14} className={isRefreshing ? "spin" : undefined} />
          </button>
        )}
      </div>
      {multi && (
        <div className="remote-profile-list" role="group" aria-label={t.remote.profilesOf(name)}>
          {profiles.map((p) => {
            const key = profileKey(p);
            const label = profileLabel(p, t);
            // 描述行说「这是哪个账号」，套餐是徽章（同桌面 ProfileList）。
            // 未登录的账号手机上登不了：切过去（还可能把会话重启过去）就是一条手机上修不好的路，
            // 不给切换，描述行说清去哪登录（桌面同一行就有「登录」，手机没有；独立审查 2026-11-15）。
            // API 账号说地址和默认模型；没存 Key 的手机上补不了，同样指去桌面。
            const desc = p.api
              ? p.api.has_secret ? [p.api.host, p.api.model].filter(Boolean).join(" · ") : t.account.apiNoSecret
              : p.account?.email ?? p.account?.display_name ?? p.account?.login_label ?? t.remote.profileLoginOnDesktop;
            const selected = viewingKey ? viewingKey === key : p.active;
            return (
              <div key={key} className={"remote-profile-row" + (selected ? " is-selected" : "")}>
                {/* 点行＝看这个账号的用量（无副作用，大热区）；切换是行尾独立按钮——触屏滚动时
                    误触行的概率高，切换会改全局账号还可能引出重启确认（decisions.md 2026-11-15）。 */}
                <button
                  type="button"
                  className="remote-profile-main"
                  aria-pressed={selected}
                  aria-label={t.account.viewProfileUsage(label)}
                  onClick={() => view(p)}
                >
                  <span className="remote-profile-name-row">
                    <span className="remote-profile-name">{label}</span>
                    {p.account?.plan && <span className="profile-badge profile-badge-plan">{p.account.plan}</span>}
                    {p.api && <span className="profile-badge profile-badge-plan">{t.account.apiBadge}</span>}
                  </span>
                  <span className="remote-profile-desc">{desc}</span>
                </button>
                {p.active ? (
                  <span className="profile-badge">{t.account.activeProfile}</span>
                ) : !(p.api ? p.api.has_secret : p.account) ? null : (
                  <button
                    type="button"
                    className="provider-card-action provider-card-action-sm remote-profile-switch"
                    aria-label={t.remote.switchToProfile(label)}
                    {...busyProps(switching, () => void switchTo(p))}
                  >
                    {t.remote.switchProfile}
                  </button>
                )}
              </div>
            );
          })}
        </div>
      )}
      {profilesFailed && (
        <div className="usage-stale remote-inline-retry">
          <span role="alert">{t.remote.profilesLoadFailed}</span>
          <button type="button" className="provider-card-action provider-card-action-sm" onClick={loadProfiles}>{t.settings.retry}</button>
        </div>
      )}
      {shownSwitchError && <div className="remote-settings-error" role="alert">{shownSwitchError}</div>}
      {switchNotice && !shownSwitchError && <div className="remote-settings-note" role="status">{switchNotice}</div>}
      {offProfileCount > 0 && (
        <div className="remote-settings-note remote-inline-retry" role="status">
          <span>{t.remote.sessionsOffProfileNotice(offProfileCount)}</span>
          <button type="button" className="provider-card-action provider-card-action-sm" onClick={onApplyPending}>{t.remote.sessionsOffProfileApply}</button>
        </div>
      )}
      {multi && (
        <div className="remote-usage-for">
          {t.account.usageFor(viewing ? profileLabel(viewing, t) : activeProfile ? profileLabel(activeProfile, t) : t.account.systemDefault)}
        </div>
      )}
      <div className="remote-usage-body">{body}</div>
      {shownUpdatedAt != null && (
        <div className="remote-usage-updated">
          {fmtUpdatedAt(shownUpdatedAt, t)}
        </div>
      )}
    </section>
  );
}
