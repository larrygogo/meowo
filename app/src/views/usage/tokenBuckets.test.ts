import { describe, expect, it } from "vitest";
import { byDay, byHour, sumSlots, totalTokens } from "./tokenBuckets";

const at = (y: number, mo: number, d: number, h = 0, mi = 0) => new Date(y, mo - 1, d, h, mi).getTime();
const bucket = (startMs: number, input: number, cacheRead = 0, cacheWrite = 0, output = 0) => ({ startMs, input, cacheRead, cacheWrite, output });

describe("token 时段切分（本地时间）", () => {
  const now = at(2026, 12, 11, 15, 20);
  const buckets = [
    bucket(at(2026, 11, 1, 9), 999), // 30 天外
    bucket(at(2026, 12, 4, 23, 45), 1), // 7 天外（12-05 起算）
    bucket(at(2026, 12, 5, 0, 0), 2, 20),
    bucket(at(2026, 12, 10, 23, 45), 4, 0, 0, 1),
    bucket(at(2026, 12, 11, 0, 0), 8, 80, 8),
    bucket(at(2026, 12, 11, 9, 15), 16),
    bucket(at(2026, 12, 11, 9, 45), 32, 0, 0, 2),
  ];

  it("7 天：最后一根是今天，落在本地日期上，窗口外的不算", () => {
    const days = byDay(buckets, now, 7);
    expect(days).toHaveLength(7);
    expect(days[0].startMs).toBe(at(2026, 12, 5));
    expect(days[6].startMs).toBe(at(2026, 12, 11));
    expect(days.map(totalTokens)).toEqual([22, 0, 0, 0, 0, 5, 146]);
    expect(sumSlots(days)).toEqual({ input: 62, cacheRead: 100, cacheWrite: 8, output: 3 });
  });

  it("30 天：包含 7 天外、30 天内的", () => {
    const days = byDay(buckets, now, 30);
    expect(days[0].startMs).toBe(at(2026, 11, 12));
    expect(totalTokens(sumSlots(days))).toBe(1 + 22 + 5 + 146);
  });

  it("今天：24 个小时，15 分钟桶归到所在小时，昨天的不算", () => {
    const hours = byHour(buckets, now);
    expect(hours).toHaveLength(24);
    expect(hours[0].startMs).toBe(at(2026, 12, 11, 0));
    expect(totalTokens(hours[0])).toBe(96);
    expect(totalTokens(hours[9])).toBe(16 + 34);
    expect(totalTokens(sumSlots(hours))).toBe(146);
  });

  it("没有数据时全是 0", () => {
    expect(byDay([], now, 7).every((d) => totalTokens(d) === 0)).toBe(true);
  });
});
