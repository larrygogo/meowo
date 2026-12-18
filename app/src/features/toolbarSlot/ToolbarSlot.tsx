/// 通用工具栏插槽（D9 补充：标题栏与输入框底栏各是一个实例）。
/// 插槽不画容器：容器（.chat-bar、.chat-compose-actions）连同插槽外的元素（标题栏的 leading、标题）
/// 归实例，插槽只把排好的贡献项一个个摆进去。不参与量宽的项直接渲染 render 的结果，不加任何包裹，
/// 所以 `.chat-compose-actions > .chat-model-select` 这类直接子代选择器照旧命中；可收起项和身上有
/// 「hide」信息档的项包一层实例给的外壳（标题栏是 .chat-bar-slot，原来就有）——外壳是量宽的单位：
/// 手机上的改动胶囊永不收，但分支名、领先数照样按档收，改前它也一直包着外壳（slotWrapped）。
/// 收起时外壳留在 DOM 里照常排版量宽度，但退出排版流、不可见、不可聚焦
/// （inert：React 18 不认 inert prop，直写属性，同 AppModal）。
import { Fragment, type RefObject } from "react";
import { arrangeSlot } from "./fit";
import type { SlotMenuItem, ToolbarItem } from "./types";
import { useSlotOverflow, type SlotOverflowOptions, type SlotOverflowPlan } from "./useSlotOverflow";

export type ToolbarSlotState = SlotOverflowPlan & {
  /** 此刻在栏上（含收起着、只是不可见）的项，已按 group → order 排好。 */
  items: readonly ToolbarItem[];
  /** 收起的项按栏上从左到右的顺序展开成的菜单行，给 ⋯ 菜单。 */
  menu: SlotMenuItem[];
};

/** 这一项要不要包量宽外壳：可收起，或身上有要在外壳里找元素的信息档（selector 型）。 */
export function slotWrapped(item: ToolbarItem): boolean {
  return item.collapse != null || (item.compact ?? []).some((part) => "selector" in part);
}

/** 收起的项展开成菜单行：按栏上顺序，一项可以展开成多行，也可以没有。 */
export function slotMenu(items: readonly ToolbarItem[], hidden: ReadonlySet<string>): SlotMenuItem[] {
  const out: SlotMenuItem[] = [];
  for (const item of items) {
    if (!hidden.has(item.id) || !item.menu) continue;
    for (const entry of item.menu()) out.push({ ...entry, group: entry.group ?? item.id });
  }
  return out;
}

export function useToolbarSlot(ref: RefObject<HTMLElement | null>, contributions: readonly ToolbarItem[], options?: SlotOverflowOptions): ToolbarSlotState {
  // 全部贡献（含 when=false）交给量宽 hook：它只看收起配置，项的出现与消失靠 DOM 观察。
  const plan = useSlotOverflow(ref, contributions, options);
  const items = arrangeSlot(contributions);
  return { ...plan, items, menu: slotMenu(items, plan.hidden) };
}

export function ToolbarSlotItems({ items, hidden, wrapperClassName }: {
  items: readonly ToolbarItem[];
  hidden: ReadonlySet<string>;
  /** 可收起项外壳的类名（实例的 CSS 管收起时退出排版流）。 */
  wrapperClassName?: string;
}) {
  return (
    <>
      {items.map((item) => {
        if (!slotWrapped(item)) return <Fragment key={item.id}>{item.render()}</Fragment>;
        const off = hidden.has(item.id);
        return (
          <span key={item.id} className={wrapperClassName} data-overflow-key={item.id} aria-hidden={off || undefined} {...(off ? { inert: "" } : {})}>
            {item.render()}
          </span>
        );
      })}
    </>
  );
}
