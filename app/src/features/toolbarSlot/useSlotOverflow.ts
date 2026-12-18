/// 量插槽所在的栏、算哪些信息先收、哪些项进 ⋯（规则见 fit.planSlot）。
/// 泛化自标题栏原来的 useTitleBarOverflow（ChatTitleBar.tsx），量法一行没改，只是：
/// - 可收起项认 data-overflow-key（插槽给 collapse 非 null 的项包的外壳），id 就是贡献项的 id；
/// - 信息档的元素由贡献项自己声明（ToolbarItem.compact），不再是写死的 COMPACT_PARTS 表；
/// - 标题区怎么量由实例传入（measureTitle），插槽本身不认识标题栏的类名。
///
/// 收起的东西都不卸载：可收起项加 aria-hidden 退出排版流，信息档由栏上的 data-compact 让对应元素
/// 退出排版流，所以每样东西的自然宽度随时量得到：不用「先全显示量一遍、再收、再量」，没有来回抖。
/// 交给 planSlot 的宽度一律折回「一档都没收」时的自然值，所以收不收都算出同一组，结果收敛，
/// setState 原样返回不重渲染。「结束会话」这类收成图标后内边距也换了的项，字样两侧的留白量不到，
/// 沿用上次带字时量到的差值。
/// 首帧在 layout effect 里同步量；之后栏宽、各项尺寸（语言、--cc-ui 缩放、PR/改动数到达）
/// 变化走 ResizeObserver，增删子项与改名走 MutationObserver，都用 flushSync 赶在绘制前收好，
/// 不让出界的一帧闪出来。jsdom 没有布局，宽度都是 0，按「全部放得下」处理。
import { useLayoutEffect, useRef, useState, type RefObject } from "react";
import { flushSync } from "react-dom";
import { planSlot, sameSet, type SlotCompactSaving, type SlotLayoutItem } from "./fit";
import type { ToolbarItem } from "./types";

export type SlotOverflowPlan = { hidden: ReadonlySet<string>; compact: ReadonlySet<string> };

export const NO_PLAN: SlotOverflowPlan = { hidden: new Set(), compact: new Set() };

/** 标题区的量法（由实例提供）：认出标题区返回保底宽、完整显示要的宽和它自己的信息档，不是标题区返回 null。 */
export type MeasureTitle = (child: HTMLElement, gapOf: (el: Element | null) => number) =>
  { min: number; want: number; savings: readonly { step: string; saving: number }[] } | null;

export type SlotOverflowOptions = {
  /** 信息档的收起先后。 */
  compactOrder?: readonly string[];
  /** 选择器，量的时候观察它们的尺寸（标题、项目名：没省略时改名会改它的宽度，而标题区 flex:1 的宽度不变）。 */
  observe?: string;
  measureTitle?: MeasureTitle;
};

export function useSlotOverflow(ref: RefObject<HTMLElement | null>, items: readonly ToolbarItem[], options: SlotOverflowOptions = {}): SlotOverflowPlan {
  const [plan, setPlan] = useState(NO_PLAN);
  const latest = useRef({ items, options });
  latest.current = { items, options };
  // 只有收起配置变了（如手机 / 桌面切换改了某项的 collapse）才重挂观察器；
  // 项的出现与消失由 MutationObserver 接住，同原 useTitleBarOverflow。
  const signature = items.map((item) => `${item.id}:${item.collapse ?? "-"}:${(item.compact ?? []).map((part) => part.step).join(",")}`).join("|")
    + "#" + (options.compactOrder ?? []).join(",");
  // 全部永不收、也没有信息档（如输入框底栏）：什么都不用量。
  const enabled = items.some((item) => item.collapse != null || (item.compact?.length ?? 0) > 0);
  useLayoutEffect(() => {
    const bar = ref.current;
    if (!bar || !enabled) return;
    // 收成图标的项：带字时「按钮宽 - 字样宽」；只剩图标时的按钮宽。两种形态各只能量到一个，互相记着。
    const shrink = new Map<string, { extra: number; icon: number }>();
    const compute = () => {
      const { items: current, options: opts } = latest.current;
      const byId = new Map(current.map((item) => [item.id, item]));
      const labelParts = current.flatMap((item) => (item.compact ?? []).flatMap((part) => ("host" in part ? [{ id: item.id, ...part }] : [])));
      const style = getComputedStyle(bar);
      const applied = new Set((bar.dataset.compact ?? "").split(" ").filter(Boolean));
      const available = bar.getBoundingClientRect().width - (parseFloat(style.paddingLeft) || 0) - (parseFloat(style.paddingRight) || 0);
      const measured: SlotLayoutItem[] = [];
      const savings: SlotCompactSaving[] = [];
      let titleMin = 0;
      let titleWant = 0;
      let fixedCount = 0;
      const widthOf = (el: Element) => el.getBoundingClientRect().width;
      const gapOf = (el: Element | null) => (el ? parseFloat(getComputedStyle(el).columnGap) || 0 : 0);
      for (const child of Array.from(bar.children) as HTMLElement[]) {
        const id = child.dataset.overflowKey;
        let width = widthOf(child);
        const title = id ? null : opts.measureTitle?.(child, gapOf) ?? null;
        const label = id || title ? undefined : labelParts.find((part) => child.matches(part.host));
        if (id) {
          for (const part of byId.get(id)?.compact ?? []) {
            if (!("selector" in part)) continue;
            for (const el of Array.from(child.querySelectorAll(part.selector))) {
              const w = widthOf(el);
              if (!(w > 0)) continue; // display:none（手机上的分支名）：本来就不占位置
              const saving = w + gapOf(el.parentElement);
              savings.push({ step: part.step, owner: id, saving });
              if (applied.has(part.step)) width += saving;
            }
          }
          measured.push({ id, width, collapse: byId.get(id)?.collapse ?? null });
        } else if (title) {
          titleMin = title.min;
          titleWant = title.want;
          for (const s of title.savings) savings.push({ step: s.step, owner: "title", saving: s.saving });
        } else if (label) {
          const memo = shrink.get(label.id) ?? { extra: 0, icon: 0 };
          shrink.set(label.id, memo);
          const text = child.querySelector(label.label);
          const labelWidth = text ? widthOf(text) : 0;
          if (applied.has(label.step)) { memo.icon = width; width = labelWidth + memo.extra; }
          else memo.extra = width - labelWidth;
          // 还没见过图标形态时按按钮高度估（图标形态是正方形）；估偏了下一轮会用实测值再算一遍。
          const icon = memo.icon || child.getBoundingClientRect().height;
          if (labelWidth > 0 && width > icon) savings.push({ step: label.step, owner: label.id, saving: width - icon });
          measured.push({ id: label.id, width, collapse: null });
        } else if (width > 0 && getComputedStyle(child).position !== "absolute") {
          measured.push({ id: `fixed:${fixedCount++}`, width, collapse: null });
        }
      }
      const next = planSlot({ available, gap: parseFloat(style.columnGap) || 0, titleMin, titleWant, items: measured, savings, compactOrder: opts.compactOrder ?? [] });
      return (prev: SlotOverflowPlan) => (sameSet(prev.hidden, next.hidden) && sameSet(prev.compact, next.compact) ? prev : next);
    };
    setPlan(compute());
    if (typeof ResizeObserver !== "function") return;
    const update = () => { const apply = compute(); flushSync(() => setPlan(apply)); };
    const resize = new ResizeObserver(update);
    const observeAll = () => {
      resize.disconnect();
      resize.observe(bar);
      for (const child of Array.from(bar.children)) resize.observe(child);
      const extra = latest.current.options.observe;
      if (extra) for (const el of Array.from(bar.querySelectorAll(extra))) resize.observe(el);
    };
    observeAll();
    const mutation = typeof MutationObserver === "function" ? new MutationObserver(() => { observeAll(); update(); }) : null;
    // subtree + characterData：标题省略着的时候改名，谁的盒子都不变，只有文字节点变了。
    mutation?.observe(bar, { childList: true, subtree: true, characterData: true });
    return () => { resize.disconnect(); mutation?.disconnect(); };
  }, [ref, signature, enabled]);
  return enabled ? plan : NO_PLAN;
}
