import { describe, expect, it } from "vitest";
import { canContinueHere, isExternalSession } from "./externalSessions";

const row = (id: number, extra: Partial<{ external: boolean; background: boolean; foreign: boolean; cwd_missing: boolean }> = {}) => ({
  id, background: false, foreign: false, cwd_missing: false, ...extra,
});

describe("externalSessions", () => {
  it("只认后端给的 external 字段，旧后端缺字段按 false", () => {
    expect(isExternalSession({ external: true })).toBe(true);
    expect(isExternalSession({ external: false })).toBe(false);
    expect(isExternalSession({})).toBe(false);
  });

  it("后台会话、外库会话、目录已删的外部会话不给「继续」", () => {
    expect(canContinueHere(row(1, { external: true }))).toBe(true);
    expect(canContinueHere(row(2, { external: true, background: true }))).toBe(false);
    expect(canContinueHere(row(3, { external: true, foreign: true }))).toBe(false);
    expect(canContinueHere(row(4, { external: true, cwd_missing: true }))).toBe(false);
    expect(canContinueHere(row(5))).toBe(false);
  });
});
