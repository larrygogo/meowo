/**
 * 状态条一行放不下几家 agent 时怎么收（照 Orca status-bar-usage-collapse.ts 逐行移植）。
 *
 * 三档从宽到窄：完整 → 去掉小进度条 → 每家只留最紧那一项；最窄一档还放不下，就从末尾起把不紧张的
 * 几家收进「+N」，用到 80% 以上的最后才收。宽度从一排看不见的测量副本上读，选哪一档不会反过来改变
 * 测出来的宽度。
 */

/** 0 完整、1 去掉小进度条、2 每家只留一项。 */
export type UsageRowLevel = 0 | 1 | 2;
export const USAGE_ROW_LEVELS = [
  { narrow: false, tightestOnly: false },
  { narrow: true, tightestOnly: false },
  { narrow: true, tightestOnly: true },
] as const;

export type UsageRowWidths = {
  /** 留给各格的宽度：用量区减去按钮内边距和刷新按钮。 */
  available: number;
  chipGap: number;
  unitLabelWidth: number;
  moreChipWidth: number;
  /** 每家在三档下各自的宽度。 */
  chips: Record<string, readonly [number, number, number]>;
};

export type UsageChipFacts = {
  provider: string;
  /** 用到 80% 以上：空间不够时最后才收（Orca isUsageUrgent）。 */
  urgent: boolean;
  /** 这一档有没有百分比数字：有才需要前面那个「已用/剩余」。 */
  percentage: readonly [boolean, boolean, boolean];
};

export type UsageRowLayout = { level: UsageRowLevel; collapsed: string[] };

// 测量副本的倒计时不走，实时那份可能多一个字符（Orca STALE_LABEL_SLACK_PX）。
const STALE_LABEL_SLACK_PX = 8;

function rowWidth(widths: UsageRowWidths, chips: readonly UsageChipFacts[], level: UsageRowLevel): number {
  const items = chips.map((chip) => widths.chips[chip.provider]?.[level] ?? 0);
  if (chips.some((chip) => chip.percentage[level])) items.push(widths.unitLabelWidth);
  return items.reduce((sum, w) => sum + w, 0) + widths.chipGap * Math.max(0, items.length - 1);
}

/** 放得下的最宽一档；都放不下就用最窄一档，再把几家收进「+N」。 */
export function chooseUsageRowLayout(widths: UsageRowWidths, chips: readonly UsageChipFacts[]): UsageRowLayout {
  const room = widths.available - STALE_LABEL_SLACK_PX;
  for (const level of [0, 1, 2] as const) {
    if (rowWidth(widths, chips, level) <= room) return { level, collapsed: [] };
  }
  const collapsed = pickCollapsedUsageChips(
    chips.map((chip) => ({
      provider: chip.provider,
      width: widths.chips[chip.provider]?.[2] ?? 0,
      urgent: chip.urgent,
      percentage: chip.percentage[2],
    })),
    rowWidth(widths, chips, 2) - room,
    widths.moreChipWidth,
    widths.chipGap,
    widths.unitLabelWidth,
  );
  return { level: 2, collapsed };
}

/** 从末尾起先收不紧张的、再收紧张的，直到溢出的宽度加上「+N」那一格都放得下。 */
export function pickCollapsedUsageChips(
  chips: readonly { provider: string; width: number; urgent: boolean; percentage: boolean }[],
  overflowPx: number,
  moreChipWidth: number,
  chipGap: number,
  unitLabelWidth = 0,
): string[] {
  if (overflowPx <= 0) return [];
  // 收第一家时「+N」和它的间距一起进来。
  const needed = overflowPx + moreChipWidth + chipGap;
  const dropOrder = [...chips.filter((c) => !c.urgent).reverse(), ...chips.filter((c) => c.urgent).reverse()];
  const collapsed: string[] = [];
  let freed = 0;
  let remainingPercentageChips = chips.filter((c) => c.percentage).length;
  for (const chip of dropOrder) {
    if (freed >= needed) break;
    collapsed.push(chip.provider);
    freed += chip.width + chipGap;
    if (chip.percentage) {
      remainingPercentageChips -= 1;
      if (remainingPercentageChips === 0 && unitLabelWidth > 0) freed += unitLabelWidth + chipGap;
    }
  }
  return collapsed;
}
