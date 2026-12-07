/// 输入框底栏（.chat-compose-actions）这个插槽实例（D9 补充：用户「底部的工具栏也参考这个的思路」）。
/// 贡献项：＋ 菜单（features/composer）、模式胶囊、上下文圆环、模型（features/modelMode）、发送钮（features/send）。
/// 底栏现在没有溢出逻辑，各项 collapse 都是 null：插槽不包外壳、不量宽，直接按 group → order 摆 render 的结果，
/// 所以 `.chat-compose-actions > .chat-model-select` 这类直接子代选择器与改前一样命中。
import { useRef } from "react";
import { ToolbarSlotItems, useToolbarSlot } from "../toolbarSlot/ToolbarSlot";
import type { ToolbarItem } from "../toolbarSlot/types";

export function ComposeActions({ items }: { items: readonly ToolbarItem[] }) {
  const ref = useRef<HTMLDivElement>(null);
  const slot = useToolbarSlot(ref, items);
  return (
    <div className="chat-compose-actions" ref={ref}>
      <ToolbarSlotItems items={slot.items} hidden={slot.hidden} />
    </div>
  );
}
