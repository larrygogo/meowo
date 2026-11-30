import { describe, expect, it } from "vitest";
import { chooseUsageRowLayout, pickCollapsedUsageChips, type UsageChipFacts, type UsageRowWidths } from "./usageRowLayout";

const facts = (provider: string, urgent = false): UsageChipFacts => ({ provider, urgent, percentage: [true, true, true] });
const widths = (available: number): UsageRowWidths => ({
  available,
  chipGap: 12,
  unitLabelWidth: 20,
  moreChipWidth: 24,
  chips: { claude: [200, 150, 40], codex: [100, 70, 40], kimi: [120, 90, 40] },
});
const chips = [facts("claude"), facts("codex"), facts("kimi")];

describe("状态条放不下几家时怎么收（照 Orca status-bar-usage-collapse）", () => {
  it("放得下就用最宽的一档，依次退到去掉进度条、只留一项", () => {
    // 完整：200+100+120+20（已用）+3×12 = 476，加 8px 余量。
    expect(chooseUsageRowLayout(widths(484), chips)).toEqual({ level: 0, collapsed: [] });
    expect(chooseUsageRowLayout(widths(483), chips)).toEqual({ level: 1, collapsed: [] });
    // 只留一项：40×3+20+36 = 176。
    expect(chooseUsageRowLayout(widths(200), chips)).toEqual({ level: 2, collapsed: [] });
  });

  it("最窄一档也放不下：从末尾起收进「+N」，用到 80% 以上的最后才收", () => {
    expect(chooseUsageRowLayout(widths(150), chips)).toEqual({ level: 2, collapsed: ["kimi", "codex"] });
    expect(chooseUsageRowLayout(widths(150), [facts("claude"), facts("codex"), facts("kimi", true)]).collapsed).toEqual(["codex", "claude"]);
  });

  it("没溢出不收；收光带百分比的格子时连「已用」一起省掉", () => {
    expect(pickCollapsedUsageChips([{ provider: "a", width: 10, urgent: false, percentage: true }], 0, 24, 12)).toEqual([]);
    const one = [{ provider: "a", width: 10, urgent: false, percentage: true }, { provider: "b", width: 10, urgent: false, percentage: true }];
    // 收 b 腾出 22，不够 5+24+12=41；再收 a 腾出 22 + 已用 20+12 → 够了。
    expect(pickCollapsedUsageChips(one, 5, 24, 12, 20)).toEqual(["b", "a"]);
  });
});
