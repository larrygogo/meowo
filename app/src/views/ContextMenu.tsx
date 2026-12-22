import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import { useDismissable } from "../hooks/useDismissable";
import { restoreFocus, useFocusOrigin } from "../focusRestore";
import { moveMenuFocus } from "./menu";

export type ContextMenuItem = { key: string; label: string; icon: ReactNode; onSelect: () => void; /** 右侧的快捷键提示。 */ hint?: string };

/** 右键菜单：fixed 定位 + 钳位，点外/Esc/失焦/滚动关闭，roving focus——
 *  行为对齐 CardContextMenu（那份注释里的踩坑理由这里全部适用，不再复述）。 */
export function ContextMenu({ x, y, items, onClose }: {
  x: number;
  y: number;
  items: (ContextMenuItem | "sep")[];
  onClose: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  // 打开前的焦点（「更多操作」按钮）在渲染阶段记，同 AppModal（walkthrough P-2）。
  const prev = useFocusOrigin();
  const [pos, setPos] = useState({ left: x, top: y });
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const pad = 4;
    setPos({
      left: Math.max(pad, Math.min(x, window.innerWidth - el.offsetWidth - pad)),
      top: Math.max(pad, Math.min(y, window.innerHeight - el.offsetHeight - pad)),
    });
  // 预览能力和打开方式异步返回，菜单增高后还要避开窗口底边。
  }, [x, y, items.length]);
  // 关闭语义走 useDismissable（P2-6，与 CardContextMenu 同一组选项）：点外用 click 捕获段并拦下
  // （不穿透到下层行）、他处右键只关不拦、Esc（登记 Esc 层）/ 窗口失焦 / 菜单外滚动关闭。
  useDismissable(ref, {
    onClose,
    outsideEvent: "click",
    interceptOutsideClick: true,
    closeOnContextMenu: true,
    closeOnBlur: true,
    closeOnScroll: true,
  });
  useEffect(() => {
    ref.current?.querySelector<HTMLElement>('[role="menuitem"]')?.focus();
    return () => {
      // 「更多操作」按钮在菜单收起后 display:none（行失去 focus-within、aria-expanded 变 false），直接 focus()
      // 无效，焦点落到 body（walkthrough P-11，wk3b-rowmore）。restoreFocus 先点亮同一行再还给它。
      // eslint-disable-next-line react-hooks/exhaustive-deps -- 关闭时读当下的菜单节点判断焦点在不在菜单里；节点挂载期内不变，读当下值与挂载时快照等价
      if (document.activeElement === document.body || ref.current?.contains(document.activeElement)) {
        restoreFocus(prev);
      }
    };
  }, [prev]);
  const onMenuKeyDown = (e: ReactKeyboardEvent) => {
    moveMenuFocus(e, Array.from(ref.current?.querySelectorAll<HTMLElement>('[role="menuitem"]') ?? []));
  };
  return (
    <div ref={ref} className="ctx-menu" role="menu" style={pos} onClick={(e) => e.stopPropagation()} onKeyDown={onMenuKeyDown}>
      {items.map((item, index) =>
        item === "sep" ? (
          <div key={`sep-${index}`} className="ctx-sep" role="separator" />
        ) : (
          <button
            key={item.key}
            type="button"
            role="menuitem"
            className="ctx-item"
            onClick={() => {
              item.onSelect();
              onClose();
            }}
          >
            {item.icon}
            {item.label}
            {item.hint && <kbd className="ctx-hint">{item.hint}</kbd>}
          </button>
        ),
      )}
    </div>
  );
}
