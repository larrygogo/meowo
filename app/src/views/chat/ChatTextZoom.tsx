// 桌面对话区的文字大小：按住 Ctrl（macOS 上是 ⌘）滚轮缩放，Ctrl/⌘+0 回默认。
//
// 2026-12-05 用户决定：电脑上只要 Ctrl+滚轮这一个入口，暂不加滑杆。值存在 desktopChatText（与手机分开存），
// 只缩放对话内容（.chat-scroll 里的 --text-* 梯），输入框、标题栏、审批卡不跟着变。
//
// 监听挂在 .chat-scroll 元素上而不是 window：终端视图（xterm）不在这块区域里，它的 Ctrl+滚轮天然不受影响；
// 万一以后对话里嵌了 xterm，也按 .xterm 祖先放行。必须用原生 addEventListener + passive:false，
// React 的 onWheel 是 passive 的，preventDefault 拦不住 WebView 整页缩放。
import { useEffect, useRef, useState, type RefObject } from "react";
import { CHAT_TEXT_DEFAULT, desktopChatText } from "../../chatTextSize";
import { useT } from "../../i18n";
import { isMac } from "../../platform";
import { remoteUi } from "../../remoteMode";

/** 一档要累计的滚动像素。Chromium/WebView2 鼠标滚轮一格是 100px，一格正好一档；触控板一次手势会连发
 *  几十个小 delta，按累计 100px 才变一档，不会一抹就从 11 冲到 24。 */
export const WHEEL_STEP_PX = 100;
/** 行制 delta（deltaMode=1，Firefox/部分 macOS 鼠标）按一行 40px 折算，与终端 Shift+滚轮旁路同一换算。 */
const LINE_PX = 40;
/** 两次 wheel 间隔超过这么久，算新的一次滚动：第一下立刻变一档，手感跟手；同一串里才按累计量节流。
 *  250ms 远大于触控板连发的间隔（约 8–16ms），一次手势和它的惯性尾巴都算同一串。鼠标不受影响：
 *  拨得慢每格都是新的一串，拨得快每格累计 100px，都是一格一档。 */
export const WHEEL_BURST_GAP_MS = 250;
/** 提示停留时长，之后淡出。 */
export const HINT_MS = 1000;

function wheelPixels(event: WheelEvent): number {
  if (event.deltaMode === 1) return event.deltaY * LINE_PX;
  if (event.deltaMode === 2) return Math.sign(event.deltaY) * WHEEL_STEP_PX;
  return event.deltaY;
}

const zoomModifier = (event: KeyboardEvent | WheelEvent) => (isMac() ? event.metaKey : event.ctrlKey);
const inTerminal = (target: EventTarget | null) => target instanceof Element && target.closest(".xterm") !== null;

interface Hint { size: number; left: number; top: number }

export function ChatTextZoom({ scrollRef, active }: { scrollRef: RefObject<HTMLElement | null>; active: boolean }) {
  const t = useT();
  const [hint, setHint] = useState<Hint | null>(null);
  const [shown, setShown] = useState(false);
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    // 手机远程页走自己的滑杆和 --m-chat-* 变量，这里不接管。
    if (!active || remoteUi()) return;
    const el = scrollRef.current;
    if (!el) return;
    let acc = 0;
    let lastAt = Number.NEGATIVE_INFINITY;
    let lastDir = 0;

    const apply = (size: number) => {
      const next = desktopChatText.set({ size });
      // 提示居中在对话区上沿：按滚动区相对父容器（.chat-main，position: relative）的位置算，
      // 右侧开着侧栏时也落在对话列正中。
      const parent = el.parentElement;
      const box = el.getBoundingClientRect();
      const base = parent?.getBoundingClientRect() ?? { left: 0, top: 0 };
      setHint({ size: next.size, left: box.left - base.left + box.width / 2, top: box.top - base.top });
      setShown(true);
      if (timerRef.current) clearTimeout(timerRef.current);
      timerRef.current = setTimeout(() => setShown(false), HINT_MS);
    };

    const onWheel = (event: WheelEvent) => {
      if (!zoomModifier(event) || inTerminal(event.target)) return;
      event.preventDefault();
      const px = wheelPixels(event);
      if (!px) return;
      const now = Date.now();
      const dir = Math.sign(px);
      const fresh = now - lastAt > WHEEL_BURST_GAP_MS || dir !== lastDir;
      lastAt = now;
      lastDir = dir;
      acc = fresh ? px : acc + px;
      if (!fresh && Math.abs(acc) < WHEEL_STEP_PX) return;
      acc = 0;
      // 向上滚（deltaY < 0）放大，与浏览器、编辑器的 Ctrl+滚轮方向一致。
      apply(desktopChatText.prefs().size + (dir < 0 ? 1 : -1));
    };

    // Ctrl/⌘+0 回默认。全仓只有看图层（Lightbox）认「0」键，它在捕获段先处理并拦住传播，开着看图时
    // 按的是复位图片，不会落到这里。设置页等盖住对话时（祖先 hidden）不响应，免得改了看不见的字号。
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "0" || !zoomModifier(event) || event.shiftKey || event.altKey) return;
      if (inTerminal(event.target) || el.closest("[hidden]")) return;
      event.preventDefault();
      apply(CHAT_TEXT_DEFAULT);
    };

    el.addEventListener("wheel", onWheel, { passive: false });
    window.addEventListener("keydown", onKey);
    return () => {
      el.removeEventListener("wheel", onWheel);
      window.removeEventListener("keydown", onKey);
    };
  }, [active, scrollRef]);

  useEffect(() => () => {
    if (timerRef.current) clearTimeout(timerRef.current);
  }, []);

  if (!active || remoteUi()) return null;
  // 播报区常驻（先有空的 live region 再填字，读屏才稳定播报）；不拦鼠标，不挡下面的对话。
  return (
    <div
      className={shown ? "chat-text-zoom-hint is-shown" : "chat-text-zoom-hint"}
      role="status"
      aria-live="polite"
      style={hint ? { left: hint.left, top: hint.top } : undefined}
    >
      {hint && (hint.size === CHAT_TEXT_DEFAULT ? t.chat.textZoomDefault : t.chat.textZoom(hint.size))}
    </div>
  );
}
