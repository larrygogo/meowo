import { useEffect, useState, type ReactNode } from "react";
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
  const hit = hitRate(sum);
  const max = Math.max(...slots.map(totalTokens));
  const weekday = new Intl.DateTimeFormat(t.locale, { weekday: "short" });
  const date = new Intl.DateTimeFormat(t.locale, { month: "short", day: "numeric", weekday: "short" });
  const hour = new Intl.DateTimeFormat(t.locale, { hour: "numeric" });
  const today = new Date(now).toDateString();
  const when = (s: TokenSlot) =>
    range === "today" ? hour.format(s.startMs) : new Date(s.startMs).toDateString() === today ? t.account.tokenRangeToday : date.format(s.startMs);
  const short = (s: TokenSlot) => (new Date(s.startMs).toDateString() === today ? t.account.tokenRangeToday : weekday.format(s.startMs));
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
  return (
    <>
      <div className="tok-total">
        <span className="tok-total-num">{fmtTokens(totalTokens(sum))}</span>
        <span className="tok-total-unit">{t.account.tokenUnit}</span>
        {hit != null && (
          <span className={"tok-hit" + (hit < 0.9 ? " is-low" : "")} data-tip={t.chat.tokenHitTip}>
            {t.chat.tokenHit(fmtPct(hit))}
          </span>
        )}
      </div>
      <div
        className={"tok-chart" + (range === "week" ? "" : " is-dense")}
        role="img"
        aria-label={range === "today" ? t.account.tokenChartToday : t.account.tokenChartDays(slots.length)}
      >
        {slots.map((s) => {
          const all = totalTokens(s);
          return (
            <div key={s.startMs} className="tok-col" data-tip={tipOf(s)}>
              <div className="tok-col-plot">
                <div className="tok-col-bar" style={{ height: `${max ? (all / max) * 100 : 0}%` }}>
                  {LANES.filter((k) => s[k] > 0).map((k) => <i key={k} className={"tok-seg-" + k} style={{ flexGrow: s[k] }} />)}
                </div>
              </div>
              {range === "week" && <span className="tok-col-label">{short(s)}</span>}
            </div>
          );
        })}
      </div>
      {range === "today" && (
        <div className="tok-axis" aria-hidden="true">
          {[0, 6, 12, 18, 24].map((h) => <span key={h}>{h}</span>)}
        </div>
      )}
      {/* 读屏用：柱子只有悬停提示，键盘和读屏读这一份。 */}
      <ul className="chat-sronly">
        {slots.filter((s) => totalTokens(s) > 0).map((s) => <li key={s.startMs}>{tipOf(s)}</li>)}
      </ul>
      <dl className="tok-legend">
        {LANES.map((k) => (
          <div key={k} className="tok-legend-row">
            <dt><i className={"tok-dot tok-seg-" + k} />{names[k]}</dt>
            <dd>{fmtTokens(sum[k])}</dd>
          </div>
        ))}
      </dl>
    </>
  );
}
