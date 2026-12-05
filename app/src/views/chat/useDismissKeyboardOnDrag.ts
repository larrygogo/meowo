import { useEffect, type RefObject } from "react";

/** 手指拖过这么远才算「在滚对话」：点按、轻触时手指的抖动不收键盘。 */
const DRAG_PX = 10;

function isEditable(el: Element | null): el is HTMLElement {
  if (!(el instanceof HTMLElement)) return false;
  if (el.isContentEditable) return true;
  if (el instanceof HTMLTextAreaElement) return true;
  return el instanceof HTMLInputElement && !["button", "checkbox", "radio", "range", "submit", "reset", "file", "color"].includes(el.type);
}

/**
 * 手机上键盘弹着时，手指拖动对话就收起键盘（iOS 信息、微信、Telegram 同款，UIKit 的
 * keyboardDismissMode = onDrag）。2026-12-05 用户要求。
 *
 * 只认手指真的在对话区里拖动（touchmove 位移超过 DRAG_PX）：自动跟到底部、键盘弹起把页面顶上去
 * 这类程序滚动不触发 touch 事件，不会把刚弹出的键盘又收回去。鼠标、触控板滚动也不触发。
 * 收键盘靠让输入框失焦，草稿留在输入框里不受影响。拖动从输入框本身开始（比如在多行输入里
 * 拖选文字）时不收。
 */
export function useDismissKeyboardOnDrag(scrollRef: RefObject<HTMLElement | null>): void {
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    let startY: number | null = null;
    let done = false;
    const onStart = (event: TouchEvent) => {
      const focused = document.activeElement;
      // 拖动从正在输入的那个框里开始：是在框里拖选或滚动，不是在滚对话。
      if (!isEditable(focused) || (event.target instanceof Node && focused.contains(event.target))) {
        startY = null;
        return;
      }
      startY = event.touches[0]?.clientY ?? null;
      done = false;
    };
    const onMove = (event: TouchEvent) => {
      if (startY === null || done) return;
      const y = event.touches[0]?.clientY;
      if (y === undefined || Math.abs(y - startY) < DRAG_PX) return;
      done = true;
      const focused = document.activeElement;
      if (isEditable(focused)) focused.blur();
    };
    el.addEventListener("touchstart", onStart, { passive: true });
    el.addEventListener("touchmove", onMove, { passive: true });
    return () => {
      el.removeEventListener("touchstart", onStart);
      el.removeEventListener("touchmove", onMove);
    };
  }, [scrollRef]);
}
