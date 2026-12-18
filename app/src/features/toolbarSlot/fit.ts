/// 插槽的纯计算：排序过滤、按实测宽度收进 ⋯、纯信息先收。
/// 收起算法搬自标题栏的 fitTitleBar / planTitleBar（views/chat/titleOverflow，原注释与实测出处见
/// features/titleBar/titleOverflow），只是把写死的 TitleOverflowKey 联合类型换成贡献项自己的 id 和 collapse，
/// 不可收起项（原 fixed 数组）也带上 id，信息档省下的宽度直接记在 id 头上。
import type { SlotPlacement } from "./types";

/** 去掉 when=false 的项，按 group → order 排好（VS Code 同款：navigation 组最前，其余按组名）。
 *  Array.prototype.sort 是稳定排序，order 相同时保持贡献的先后。 */
export function arrangeSlot<T extends SlotPlacement>(entries: readonly T[]): T[] {
  const rank = (group: string) => (group === "navigation" ? 0 : 1);
  return entries
    .filter((entry) => entry.when)
    .sort((a, b) => rank(a.group) - rank(b.group) || (a.group < b.group ? -1 : a.group > b.group ? 1 : 0) || a.order - b.order);
}

export type SlotLayoutItem = { id: string; width: number; collapse: number | null };

export type SlotLayout = {
  /** 容器内容盒宽（扣掉左右 padding）。≤0 表示还没量到（jsdom、首帧），一律留在栏上。 */
  available: number;
  /** 容器的 column-gap。 */
  gap: number;
  /** 标题区保底宽度；没有标题区的插槽给 0。 */
  titleMin: number;
  /** 栏上除标题区外每一项的自然宽度，含永不收的（collapse=null）和插槽外的固定元素。 */
  items: readonly SlotLayoutItem[];
};

/** 按 collapse 从小到大收，直到标题保底宽 + 其余各项 + 间距都放进内容盒。返回的集合按收起先后排列。 */
export function fitSlot(layout: SlotLayout): Set<string> {
  const out = new Set<string>();
  if (!(layout.available > 0)) return out;
  const need = () => {
    let sum = layout.titleMin;
    let count = 1;
    for (const item of layout.items) if (!out.has(item.id)) { sum += item.width; count++; }
    return sum + layout.gap * (count - 1);
  };
  const order = layout.items
    .filter((item): item is SlotLayoutItem & { collapse: number } => item.collapse != null)
    .sort((a, b) => a.collapse - b.collapse);
  for (const item of order) {
    // 留 0.5px 余量：各宽度是带小数的实测值，累加误差不该让最后一颗按钮压线出界。
    if (need() <= layout.available - 0.5) break;
    out.add(item.id);
  }
  return out;
}

export type SlotCompactSaving = {
  step: string;
  /** 这一档省下的宽度记在谁头上：某一项的 id，或标题区自己（"title"）。 */
  owner: string;
  saving: number;
};

export type SlotPlanLayout = SlotLayout & {
  /** 标题区完整显示要的宽度；各宽度一律按「一档都没收」时的自然值给。 */
  titleWant: number;
  /** 信息档的收起先后，排在前面的先收。 */
  compactOrder: readonly string[];
  savings: readonly SlotCompactSaving[];
};

export type SlotPlan = { compact: Set<string>; hidden: Set<string> };

/** 完整收纳顺序：标题最后才省略。
 *  第一段：标题显示不全时，按 compactOrder 逐档收纯信息，收到标题能完整显示为止。
 *  第二段：信息全收完，标题连保底宽都不够，才按 fitSlot 把可收起项收进 ⋯。 */
export function planSlot(layout: SlotPlanLayout): SlotPlan {
  const compact = new Set<string>();
  const hidden = new Set<string>();
  if (!(layout.available > 0)) return { compact, hidden };
  const others = layout.items.reduce((a, b) => a + b.width, 0) + layout.gap * layout.items.length;
  let title = Math.max(layout.titleMin, layout.titleWant);
  let rest = others;
  for (const step of layout.compactOrder) {
    if (Math.max(layout.titleMin, title) + rest <= layout.available - 0.5) return { compact, hidden };
    compact.add(step);
    for (const s of layout.savings) {
      if (s.step !== step) continue;
      if (s.owner === "title") title -= s.saving; else rest -= s.saving;
    }
  }
  if (Math.max(layout.titleMin, title) + rest <= layout.available - 0.5) return { compact, hidden };
  // 可收起项按收完信息之后的宽度算（如分支胶囊只剩图标和改动数，结束会话只剩图标）。
  const saved = (owner: string) => layout.savings.reduce((a, s) => (s.owner === owner ? a + s.saving : a), 0);
  const items = layout.items.map((item) => ({ ...item, width: Math.max(0, item.width - saved(item.id)) }));
  return { compact, hidden: fitSlot({ ...layout, items }) };
}

export function sameSet<T>(a: ReadonlySet<T>, b: ReadonlySet<T>): boolean {
  if (a.size !== b.size) return false;
  for (const key of a) if (!b.has(key)) return false;
  return true;
}
