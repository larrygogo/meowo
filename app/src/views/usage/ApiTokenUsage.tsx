import { useEffect, useId, useState, type ReactNode } from "react";
import { profileTokenUsage, type AgentId, type ProfileTokenUsage } from "../../api";
import { useT } from "../../i18n";
import { Segmented } from "../settings/widgets";
import { fmtTokens } from "../chat/ContextMeter";
import { byDay, byHour, sumSlots, totalTokens, type TokenSum, type TokenSlot } from "./tokenBuckets";

type Range = "today" | "week" | "month";
type Lane = "cacheRead" | "cacheWrite" | "input" | "output";
/** 柱子从下往上、图例从左往右的顺序：读缓存通常占大头，放最底下。 */
const LANES: Lane[] = ["cacheRead", "cacheWrite", "input", "output"];
/** 开着页面时多久重读一次：读的是本机日志的缓存结果，不联网。 */
const POLL_MS = 60_000;

/** 读缓存占全部输入的比例（与对话页的命中率同一口径）。 */
function hitRate(t: TokenSum): number | null {
  const all = t.input + t.cacheRead + t.cacheWrite;
  return all > 0 ? t.cacheRead / all : null;
}
/** 一位小数、向下取：89.97% 显示 89.9%，不和 90% 的提醒线打架。 */
const fmtPct = (r: number) => `${Math.floor(r * 1000) / 10}%`;
/** 单调三次 Hermite 曲线（Fritsch-Carlson）：空档贴平基线、峰谷不过冲，不会画出负数或假尖峰。 */
function monotoneAreaPaths(values: number[], max: number, w = 1000, h = 100, padTop = 6): { line: string; area: string; ys: number[] } {
  const n = values.length;
  const ys = values.map((v) => (max > 0 ? padTop + (1 - v / max) * (h - padTop) : h));
  if (n === 0) return { line: "", area: "", ys };
  if (n === 1) {
    const y = ys[0];
    return { line: `M 0 ${y} L ${w} ${y}`, area: `M 0 ${h} L 0 ${y} L ${w} ${y} L ${w} ${h} Z`, ys };
  }
  const dx = w / (n - 1);
  const xs = values.map((_, i) => i * dx);
  const m: number[] = [];
  for (let i = 0; i < n - 1; i++) m.push((ys[i + 1] - ys[i]) / dx);
  const d = new Array<number>(n).fill(0);
  d[0] = m[0];
  d[n - 1] = m[n - 2];
  for (let i = 1; i < n - 1; i++) {
    if (m[i - 1] * m[i] > 0) d[i] = (m[i - 1] + m[i]) / 2;
  }
  for (let i = 0; i < n - 1; i++) {
    if (m[i] === 0) {
      d[i] = 0;
      d[i + 1] = 0;
      continue;
    }
    const a = d[i] / m[i];
    const b = d[i + 1] / m[i];
    const s = a * a + b * b;
    if (s > 9) {
      const k = 3 / Math.sqrt(s);
      d[i] = k * a * m[i];
      d[i + 1] = k * b * m[i];
    }
  }
  const fmt = (v: number) => v.toFixed(2);
  let line = `M ${fmt(xs[0])} ${fmt(ys[0])}`;
  for (let i = 0; i < n - 1; i++) {
    const cp1x = xs[i] + dx / 3;
    const cp1y = ys[i] + (d[i] * dx) / 3;
    const cp2x = xs[i + 1] - dx / 3;
    const cp2y = ys[i + 1] - (d[i + 1] * dx) / 3;
    line += ` C ${fmt(cp1x)} ${fmt(cp1y)}, ${fmt(cp2x)} ${fmt(cp2y)}, ${fmt(xs[i + 1])} ${fmt(ys[i + 1])}`;
  }
  const area = `${line} L ${w} ${h} L 0 ${h} Z`;
  return { line, area, ys };
}

/**
 * API 账号的用量卡：中转拿不到官方额度，就按会话日志统计这个账号用了多少 token。
 * 今天按小时、7 天和 30 天按天画堆叠柱，下面是四类明细。桌面设置页与手机页共用。
 */
export function ApiTokenUsage({ provider, profile, title, scopeTip, scopeNote, agentName, now = Date.now }: {
  provider: AgentId;
  profile: string;
  /** 卡片标题（「xx · 用量」）；外面已有标题时（手机页）不传。 */
  title?: string;
  /** 标题旁说明统计口径的 ⓘ（桌面传 InfoTip）。不在本组件里引用：手机页被入口静态引用，
   *  InfoTip 会把设置页的图标注册表拖进入口包（icons.test 守着）。 */
  scopeTip?: ReactNode;
  /** 没有 ⓘ 可点的地方（手机页），把口径写成图下一行小字。 */
  scopeNote?: string;
  /** Agent 的显示名，用在「暂不支持统计」里。 */
  agentName: string;
  /** 测试注入当前时刻。 */
  now?: () => number;
}) {
  const t = useT();
  const [range, setRange] = useState<Range>("week");
  const [data, setData] = useState<ProfileTokenUsage | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    let alive = true;
    setData(null);
    setFailed(false);
    const load = () =>
      profileTokenUsage(provider, profile)
        .then((next) => {
          if (!alive) return;
          setData(next);
          setFailed(false);
        })
        .catch(() => {
          if (alive) setFailed(true);
        });
    void load();
    const timer = window.setInterval(load, POLL_MS);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [provider, profile]);

  const at = now();
  const slots: TokenSlot[] = data
    ? range === "today" ? byHour(data.buckets, at) : byDay(data.buckets, at, range === "week" ? 7 : 30)
    : [];
  const sum = sumSlots(slots);
  const anyUsage = data != null && data.buckets.some((b) => totalTokens(b) > 0);
  const showChart = data?.supported && anyUsage;

  const head = (
    <div className="usage-bar-head">
      {title && <span className="usage-card-title">{title}</span>}
      {scopeTip}
      {showChart && (
        <span className="tok-range">
          <Segmented
            label={t.account.tokenRange}
            value={range}
            onChange={setRange}
            options={[
              { value: "today", label: t.account.tokenRangeToday },
              { value: "week", label: t.account.tokenRangeWeek },
              { value: "month", label: t.account.tokenRangeMonth },
            ]}
          />
        </span>
      )}
    </div>
  );

  let body;
  if (failed && !data) body = <div className="usage-stale" role="alert">{t.account.tokenLoadFailed}</div>;
  else if (!data) body = <div className="usage-stale">{t.account.loading}</div>;
  else if (!data.supported) body = <div className="usage-stale">{t.account.tokenUnsupported(agentName)}</div>;
  else if (!anyUsage) body = <div className="usage-stale">{t.account.tokenEmpty}</div>;
  else body = <TokenChart slots={slots} sum={sum} range={range} now={at} />;

  return (
    <div className="provider-usage tok-usage" data-testid={`token-usage-${provider}`}>
      {head}
      {body}
      {showChart && scopeNote && <div className="tok-scope-note">{scopeNote}</div>}
    </div>
  );
}

function TokenChart({ slots, sum, range, now }: { slots: TokenSlot[]; sum: TokenSum; range: Range; now: number }) {
  const t = useT();
  const gradId = useId();
  const total = totalTokens(sum);
  const hit = hitRate(sum);
  const values = slots.map(totalTokens);
  const max = Math.max(0, ...values);
  const { line, area, ys } = monotoneAreaPaths(values, max);
  const weekday = new Intl.DateTimeFormat(t.locale, { weekday: "short" });
  const shortDate = new Intl.DateTimeFormat(t.locale, { month: "short", day: "numeric" });
  const date = new Intl.DateTimeFormat(t.locale, { month: "short", day: "numeric", weekday: "short" });
  const hour = new Intl.DateTimeFormat(t.locale, { hour: "numeric" });
  const today = new Date(now).toDateString();
  const isToday = (s: TokenSlot) => new Date(s.startMs).toDateString() === today;
  const when = (s: TokenSlot) =>
    range === "today" ? hour.format(s.startMs) : isToday(s) ? t.account.tokenRangeToday : date.format(s.startMs);
  const short = (s: TokenSlot) => (isToday(s) ? t.account.tokenRangeToday : weekday.format(s.startMs));
  const tipOf = (s: TokenSlot) => {
    const all = totalTokens(s);
    if (!all) return t.account.tokenSlotEmpty(when(s));
    const h = hitRate(s);
    return t.account.tokenSlot(when(s), fmtTokens(all)) + (h == null ? "" : `，${t.chat.tokenHit(fmtPct(h))}`);
  };
  const names: Record<Lane, string> = {
    cacheRead: t.chat.tokenCacheRead,
    cacheWrite: t.chat.tokenCacheWrite,
    input: t.chat.tokenInput,
    output: t.chat.tokenOutput,
  };
  const n = slots.length;
  const step = n > 1 ? 100 / (n - 1) : 100;
  const midIdx = Math.floor((n - 1) / 2);
  return (
    <>
      <div className="tok-total">
        <div className="tok-total-main">
          <span className="tok-total-num">{fmtTokens(total)}</span>
          <span className="tok-total-unit">{t.account.tokenUnit}</span>
        </div>
        {hit != null && (
          <span className={"tok-hit" + (hit < 0.9 ? " is-low" : "")} data-tip={t.chat.tokenHitTip}>
            {t.chat.tokenHit(fmtPct(hit))}
          </span>
        )}
      </div>
      <div className="tok-area-wrap">
        <div className="tok-area-stage">
          <svg className="tok-area-svg" viewBox="0 0 1000 100" preserveAspectRatio="none" aria-hidden="true">
            <defs>
              <linearGradient id={gradId} x1="0" y1="0" x2="0" y2="1">
                <stop offset="0%" stopColor="var(--tok-line)" stopOpacity="var(--tok-fill-alpha)" />
                <stop offset="100%" stopColor="var(--tok-line)" stopOpacity="0" />
              </linearGradient>
            </defs>
            {area && <path d={area} fill={`url(#${gradId})`} />}
            {line && (
              <path
                d={line}
                fill="none"
                stroke="var(--tok-line)"
                strokeWidth="1.75"
                strokeLinecap="round"
                strokeLinejoin="round"
                vectorEffect="non-scaling-stroke"
              />
            )}
          </svg>
          <div
            className="tok-chart"
            role="img"
            aria-label={range === "today" ? t.account.tokenChartToday : t.account.tokenChartDays(n)}
          >
            {slots.map((s, i) => {
              const all = values[i];
              const left = n <= 1 ? 0 : i === 0 ? 0 : (i - 0.5) * step;
              const width = n <= 1 ? 100 : i === 0 || i === n - 1 ? step / 2 : step;
              const markerX = n <= 1 ? "50%" : i === 0 ? "0%" : i === n - 1 ? "100%" : "50%";
              return (
                <div
                  key={s.startMs}
                  className={"tok-pt" + (all > 0 ? " has-val" : "")}
                  style={{ left: `${left}%`, width: `${width}%` }}
                  data-tip={tipOf(s)}
                >
                  <i className="tok-pt-guide" style={{ left: markerX }} />
                  {all > 0 && <span className="tok-pt-dot" style={{ left: markerX, top: `${ys[i]}%` }} />}
                </div>
              );
            })}
          </div>
        </div>
        <div className="tok-axis" aria-hidden="true">
          {range === "week"
            ? slots.map((s) => (
                <span key={s.startMs} className={isToday(s) ? "is-today" : undefined}>{short(s)}</span>
              ))
            : range === "today"
              ? ["0:00", "6:00", "12:00", "18:00", "24:00"].map((h) => <span key={h}>{h}</span>)
              : (
                <>
                  <span>{shortDate.format(slots[0].startMs)}</span>
                  <span>{shortDate.format(slots[midIdx].startMs)}</span>
                  <span className="is-today">{t.account.tokenRangeToday}</span>
                </>
              )}
        </div>
      </div>
      {/* 读屏用：曲线只有悬停提示，键盘和读屏读这一份。 */}
      <ul className="chat-sronly">
        {slots.filter((s) => totalTokens(s) > 0).map((s) => <li key={s.startMs}>{tipOf(s)}</li>)}
      </ul>
      <dl className="tok-legend">
        {LANES.map((k) => (
          <div key={k} className="tok-legend-row">
            <dt>{names[k]}</dt>
            <dd>{fmtTokens(sum[k])}</dd>
          </div>
        ))}
      </dl>
    </>
  );
}
