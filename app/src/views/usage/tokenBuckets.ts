import type { TokenBucket } from "../../api";

/** 一段时间的 token：未缓存输入、读缓存、写缓存、输出。 */
export type TokenSum = { input: number; cacheRead: number; cacheWrite: number; output: number };
/** 图上的一根柱子：起点（本地时间）和这段时间的用量。 */
export type TokenSlot = TokenSum & { startMs: number };

export const ZERO_TOKENS: TokenSum = { input: 0, cacheRead: 0, cacheWrite: 0, output: 0 };

export function addTokens(a: TokenSum, b: TokenSum): TokenSum {
  return { input: a.input + b.input, cacheRead: a.cacheRead + b.cacheRead, cacheWrite: a.cacheWrite + b.cacheWrite, output: a.output + b.output };
}

export function totalTokens(t: TokenSum): number {
  return t.input + t.cacheRead + t.cacheWrite + t.output;
}

/**
 * 把后端的 15 分钟桶落进连续的时段：第 i 段是 [starts[i], starts[i+1])，最后一段到 `end`。
 * 时段边界按本地时间算（遇上夏令时一天不是 24 小时，所以不按等长推算）；没有用量的时段补 0。
 */
function slotsOf(buckets: TokenBucket[], starts: number[], end: number): TokenSlot[] {
  const slots: TokenSlot[] = starts.map((startMs) => ({ startMs, ...ZERO_TOKENS }));
  for (const b of buckets) {
    if (b.startMs < starts[0] || b.startMs >= end) continue;
    let i = slots.length - 1;
    while (i > 0 && b.startMs < slots[i].startMs) i--;
    slots[i] = { ...addTokens(slots[i], b), startMs: slots[i].startMs };
  }
  return slots;
}

/** 今天 0 点到 24 点，每小时一段（本地时间）。 */
export function byHour(buckets: TokenBucket[], now: number): TokenSlot[] {
  const d = new Date(now);
  const at = (h: number) => new Date(d.getFullYear(), d.getMonth(), d.getDate(), h).getTime();
  return slotsOf(buckets, Array.from({ length: 24 }, (_, h) => at(h)), at(24));
}

/** 最近 `days` 天（最后一项是今天），每天一段（本地时间）。 */
export function byDay(buckets: TokenBucket[], now: number, days: number): TokenSlot[] {
  const d = new Date(now);
  const at = (offset: number) => new Date(d.getFullYear(), d.getMonth(), d.getDate() + offset).getTime();
  return slotsOf(buckets, Array.from({ length: days }, (_, i) => at(i - (days - 1))), at(1));
}

export function sumSlots(slots: TokenSum[]): TokenSum {
  return slots.reduce<TokenSum>((acc, s) => addTokens(acc, s), ZERO_TOKENS);
}
