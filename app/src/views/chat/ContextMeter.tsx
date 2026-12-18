import { useEffect, useRef, useState } from "react";
import { useT } from "../../i18n";
import { useDismissable } from "../../hooks/useDismissable";
import { usageTone } from "../usage/usageView";
import type { TokenUsageDto } from "../../generated/contracts/TokenUsageDto";

type T = ReturnType<typeof useT>;

/**
 * 输入框旁的上下文圆环 + 悬停卡片（照 Orca 的 NativeChatContextUsageRing）。
 *
 * 圆环本身不变：16px，60%↑黄、85%↑红；`pct` 为 null = 这家 CLI 不上报用量，只画底圈（走查输入 C6）。
 * 悬停 150ms 或点击弹出卡片：上下文「已用 / 窗口」和进度条。
 * 账号额度照 Orca 的分工放在窗口底部常驻状态条（ChatStatusBar），这里不再重复——
 * 之前两处都显示，主人看新版时问「状态条呢」，按 Orca 拆开：圆环管上下文，状态条管额度。
 */
export function ContextMeter({ pct, window, t, usage = null, usageSupported = true, onCompact = null, compactBlocked = false }: {
  pct: number | null;
  window: number | null;
  t: T;
  /** 本会话累计的 token 去向；null 且 usageSupported 时这一节不出（还没有调用记录）。 */
  usage?: TokenUsageDto | null;
  /** 这家 CLI 的日志里读得到拆分用量。 */
  usageSupported?: boolean;
  /** 发这家声明的压缩命令；null = 不出按钮。 */
  onCompact?: (() => void) | null;
  /** 回合进行中、发送中等不能发命令的时候。 */
  compactBlocked?: boolean;
}) {
  const used = pct ?? 0;
  const clamped = Math.min(100, Math.max(0, used));
  const R = 8;
  const C = 2 * Math.PI * R;
  const tone = pct == null ? "is-unsupported" : used >= 85 ? "is-full" : used >= 60 ? "is-warn" : "";
  const tip = pct == null ? t.chat.contextUnsupported
    : window ? t.chat.contextTip(pct, Math.round(window / 1000)) : t.chat.contextShort(pct);

  const wrapRef = useRef<HTMLSpanElement>(null);
  const btnRef = useRef<HTMLButtonElement>(null);
  // hover：指针在上面时开；pinned：点开的，指针离开也不关，点外 / Esc 关。
  const [hover, setHover] = useState(false);
  const [pinned, setPinned] = useState(false);
  const timer = useRef<number | null>(null);
  const open = hover || pinned;
  const clearTimer = () => { if (timer.current != null) { window_.clearTimeout(timer.current); timer.current = null; } };
  useEffect(() => clearTimer, []);
  const canHover = () => typeof window_.matchMedia !== "function" || window_.matchMedia("(hover: hover)").matches;
  useDismissable(wrapRef, { open, onClose: () => { clearTimer(); setPinned(false); setHover(false); }, escFocusReturn: () => btnRef.current });

  return (
    <span
      ref={wrapRef}
      className="chat-context-wrap"
      onMouseEnter={() => { if (!canHover()) return; clearTimer(); timer.current = window_.setTimeout(() => setHover(true), 150); }}
      onMouseLeave={() => { if (!canHover()) return; clearTimer(); timer.current = window_.setTimeout(() => setHover(false), 150); }}
    >
      <button
        ref={btnRef}
        type="button"
        className={"chat-context " + tone}
        aria-label={tip}
        aria-expanded={open}
        aria-haspopup="dialog"
        data-testid="chat-context"
        onClick={() => {
          clearTimer();
          if (pinned) { setPinned(false); setHover(false); }
          else setPinned(true);
        }}
      >
        <span className="chat-context-ring" aria-hidden="true">
          <svg width="16" height="16" viewBox="0 0 20 20">
            <circle className="chat-context-ring-bg" cx="10" cy="10" r={R} fill="none" strokeWidth="2.5" />
            <circle
              className="chat-context-ring-fg" cx="10" cy="10" r={R} fill="none" strokeWidth="2.5"
              strokeLinecap="round" strokeDasharray={C}
              strokeDashoffset={C * (1 - clamped / 100)} transform="rotate(-90 10 10)"
            />
          </svg>
        </span>
      </button>
      {open && (
        <div className="chat-context-card" role="dialog" aria-label={t.chat.contextCardTitle} data-testid="chat-context-card">
          <section className="chat-context-sec">
            <div className="chat-context-row">
              <span className="chat-context-title">{t.chat.contextCardTitle}</span>
              {pct != null && window ? (
                <span className="chat-context-amount">{t.chat.contextCardAmount(fmtTokens(Math.round((clamped / 100) * window)), fmtTokens(window))}</span>
              ) : pct != null ? (
                <span className="chat-context-amount">{t.chat.contextCardPct(pct)}</span>
              ) : null}
            </div>
            {pct != null ? (
              <>
                <div className={"chat-context-bar" + usageTone(clamped)}><i style={{ width: `${clamped}%` }} /></div>
                {/* 照 Orca：有窗口时只留「已用/窗口」和条，不另写百分比；CLI 没给窗口才补一句。 */}
                {!window && <div className="chat-context-note">{t.chat.contextCardNoWindow}</div>}
              </>
            ) : (
              <div className="chat-context-note">{t.chat.contextUnsupported}</div>
            )}
          </section>
          {(usage || !usageSupported || onCompact) && (
            <TokenSection usage={usage} supported={usageSupported} onCompact={onCompact} blocked={compactBlocked} t={t} />
          )}
        </div>
      )}
    </span>
  );
}

/** 本会话 token 去向 + 缓存还热不热 + 压缩入口。 */
function TokenSection({ usage, supported, onCompact, blocked, t }: {
  usage: TokenUsageDto | null;
  supported: boolean;
  onCompact: (() => void) | null;
  blocked: boolean;
  t: T;
}) {
  const now = useNow(usage?.cacheTtlSecs != null && usage.lastCallMs != null);
  const cache = usage ? cacheState(usage, now) : null;
  const hit = usage ? hitRate(usage) : null;
  // 缓存还热、上下文又大：这时压缩只读一遍热缓存，比闲置过期后再压缩省。
  const compactNow = !!onCompact && !!cache && !cache.expired && usage!.lastPrompt >= COMPACT_HINT_TOKENS;
  const rows: [string, number][] = usage ? [
    [t.chat.tokenCacheRead, usage.cacheRead],
    [t.chat.tokenCacheWrite, usage.cacheWrite],
    [t.chat.tokenInput, usage.input],
    [t.chat.tokenOutput, usage.output],
  ] : [];
  return (
    <section className="chat-context-sec" data-testid="chat-context-tokens">
      <div className="chat-context-row">
        <span className="chat-context-title">{t.chat.tokenTitle}</span>
        {hit != null && (
          <span className={"chat-context-amount" + (hit < HIT_TARGET ? " is-low" : "")} data-tip={t.chat.tokenHitTip} data-testid="chat-context-hit">
            {t.chat.tokenHit(fmtPct(hit))}
          </span>
        )}
      </div>
      {usage ? (
        <dl className="chat-context-tokens">
          {rows.map(([label, n]) => (
            <div key={label} className="chat-context-token-row">
              <dt>{label}</dt>
              <dd>{fmtTokens(n)}</dd>
            </div>
          ))}
        </dl>
      ) : !supported ? (
        <div className="chat-context-note">{t.chat.tokenUnsupported}</div>
      ) : null}
      {cache && (
        <div className={"chat-context-note" + (cache.expired ? " is-cold" : "")} data-testid="chat-context-cache">
          {cache.expired ? t.chat.tokenCacheCold(fmtTokens(usage!.lastPrompt))
            : compactNow ? t.chat.tokenCacheWarmCompact(cache.minutesLeft) : t.chat.tokenCacheWarm(cache.minutesLeft)}
        </div>
      )}
      {onCompact && (
        <button
          type="button"
          className="chat-context-compact btn-secondary"
          disabled={blocked}
          data-tip={blocked ? t.chat.tokenCompactBusy : t.chat.tokenCompactTip}
          data-testid="chat-context-compact"
          onClick={onCompact}
        >
          {t.chat.tokenCompact}
        </button>
      )}
    </section>
  );
}

/** 日常命中率的目标线：低于它时数字标成提醒色。 */
const HIT_TARGET = 0.9;
/** 上下文到这么大、缓存还热时，提示现在压缩更省。 */
const COMPACT_HINT_TOKENS = 100_000;

/** 命中率 = 读缓存 ÷ 全部输入（未缓存 + 读缓存 + 写缓存）。没有输入时为 null。 */
export function hitRate(usage: TokenUsageDto): number | null {
  const total = usage.input + usage.cacheRead + usage.cacheWrite;
  return total > 0 ? usage.cacheRead / total : null;
}

/** 98.6%：一位小数、向下取（89.97% 显示 89.9%，不和提醒色打架），整数不带 .0。 */
function fmtPct(ratio: number): string {
  return `${Math.floor(ratio * 1000) / 10}%`;
}

/** 缓存从最近一次调用起算；过了保留时长，下一条消息要把整段上下文重写一遍。 */
export function cacheState(usage: TokenUsageDto, now: number): { expired: boolean; minutesLeft: number } | null {
  if (usage.cacheTtlSecs == null || usage.lastCallMs == null) return null;
  const left = usage.lastCallMs + usage.cacheTtlSecs * 1000 - now;
  return { expired: left <= 0, minutesLeft: Math.max(1, Math.ceil(left / 60_000)) };
}

/** 卡片开着时每 30 秒刷新一次「还剩几分钟」。 */
function useNow(active: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    const id = window_.setInterval(() => setNow(Date.now()), 30_000);
    return () => window_.clearInterval(id);
  }, [active]);
  return now;
}

// 组件里的 `window` 参数遮住了全局 window。
const window_ = globalThis.window;

/** 607.7k / 1M：千位一位小数，百万同理；整数不带 .0。 */
export function fmtTokens(n: number): string {
  if (n >= 1_000_000) return `${+(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1_000) return `${+(n / 1_000).toFixed(1)}k`;
  return String(n);
}
