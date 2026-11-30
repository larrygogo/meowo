import { describe, expect, it } from "vitest";
import { planLabel, usedSections } from "./orcaParts";
import type { UsageLane } from "../../api";

const lane = (kind: string, used: number, label?: string) => ({ kind, used_pct: used, label: label ?? null }) as unknown as UsageLane;

describe("窗口次序与套餐名（照 Orca）", () => {
  it("单组额度按 5 小时 → 周 → 模型周限排，后端给的周在前也一样", () => {
    const got = usedSections([lane("weekly", 2), lane("model_weekly", 23), lane("five_hour", 0)]).map((s) => s.lane.kind);
    expect(got).toEqual(["five_hour", "weekly", "model_weekly"]);
  });

  it("带组名的多组额度照接口原序", () => {
    const got = usedSections([lane("weekly", 23, "Gemini"), lane("five_hour", 0, "Gemini")]).map((s) => s.lane.kind);
    expect(got).toEqual(["weekly", "five_hour"]);
  });

  it("全小写套餐首字母大写，本来有大写的不动", () => {
    expect(planLabel("pro")).toBe("Pro");
    expect(planLabel("Max 5x")).toBe("Max 5x");
  });
});
