import { useEffect, useRef, type MutableRefObject } from "react";
import { pushEscLayer } from "../../escLayers";

/**
 * 面板开着时 Esc 收起面板（桌面侧栏、手机面板共用）。
 *
 * 挂捕获段并拦住传播：对话窗有「Esc = 拒绝审批」的全局监听，焦点又可能在输入框里——那里的 Esc
 * 处理器不查层栈，只有捕获段截停才拦得住；同时注册 Esc 层作为统一让位判据（与灯箱同一套双保险）。
 * 收起期间不挂：面板不可见时 Esc 归对话页原语义。
 *
 * 这些情况让给别人：终端（vim、less 要 Esc）、地址栏（撤销输入）、页内弹层（重命名、截图标注…）、
 * 面板里的菜单（文件右键菜单）。评论框开着时只关评论框：页签往返回的 ref 里放关闭函数。
 */
export function usePanelEsc(collapsed: boolean, onCollapse: () => void): MutableRefObject<(() => void) | null> {
  const overrideRef = useRef<(() => void) | null>(null);
  useEffect(() => {
    if (collapsed) return;
    const popLayer = pushEscLayer();
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      const target = event.target instanceof Element ? event.target : null;
      if (target?.closest(".shell-term, .browser-pane-url")) return;
      if (document.querySelector(".chat-modal-overlay, .chat-lightbox, .chat-view.is-zoomed, .chat-sheet")) return;
      // 对话链接的右键菜单挂在 body 下，Esc 应先关菜单，别顺带收起面板。
      if (document.querySelector('.chat-diff-panel [role="menu"], .ctx-menu[role="menu"]')) return;
      event.stopPropagation();
      if (overrideRef.current) overrideRef.current();
      else onCollapse();
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      popLayer();
      window.removeEventListener("keydown", onKey, true);
    };
  }, [collapsed, onCollapse]);
  return overrideRef;
}
