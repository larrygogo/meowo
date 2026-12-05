// 对话里双指捏合改字号：按整点变，过程中实时重排，松手才存。
//
// 和浏览器整页缩放（7M-11 放开的无障碍缩放）的分工：只有两根手指都落在对话滚动区（.chat-scroll）里
// 才接管；顶栏、输入框、会话列表、设置页上捏合仍是整页缩放。mobile.css 给 .chat-scroll 挂了
// touch-action: pan-x pan-y，浏览器在这块区域本就不做双指缩放；这里的 preventDefault 和 iOS 的
// gesture* 拦截是给不认 touch-action 的老内核兜底。
import { chatTextPrefs, clampChatTextSize, previewChatText, setChatTextPrefs } from "./chatTextSize";

const SCROLL_SELECTOR = ".chat-scroll";

/** 捏合换算：起手字号 × 两指间距的缩放比，取整夹到范围内。 */
export function pinchedSize(base: number, startDistance: number, distance: number): number {
  if (!(startDistance > 0)) return clampChatTextSize(base);
  return clampChatTextSize((base * distance) / startDistance);
}

function inChat(target: EventTarget | null): HTMLElement | null {
  return target instanceof Element ? (target.closest(SCROLL_SELECTOR) as HTMLElement | null) : null;
}

function distance(touches: TouchList): number {
  const a = touches[0];
  const b = touches[1];
  return Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY);
}

export function installChatPinch(root: Document | HTMLElement = document): () => void {
  let scroller: HTMLElement | null = null;
  let base = 0;
  let startDistance = 0;
  let live = 0;

  const onStart = (event: TouchEvent) => {
    if (event.touches.length !== 2) return;
    const el = inChat(event.touches[0].target);
    // 两指要落在同一个对话区里：一指在输入框上的捏合交给浏览器。
    if (!el || inChat(event.touches[1].target) !== el) return;
    scroller = el;
    base = live = chatTextPrefs().size;
    startDistance = distance(event.touches);
  };

  const onMove = (event: TouchEvent) => {
    if (!scroller || event.touches.length < 2) return;
    event.preventDefault();
    const next = pinchedSize(base, startDistance, distance(event.touches));
    if (next === live) return;
    // 字号一变，上方内容整体长高或变矮，不补偿的话两指之间的那段文字会被顶走。按两指中点所在的
    // 内容位置占全文的比例，重排后把同一比例的位置放回中点下面。
    const rect = scroller.getBoundingClientRect();
    const midY = (event.touches[0].clientY + event.touches[1].clientY) / 2 - rect.top;
    const ratio = scroller.scrollHeight > 0 ? (scroller.scrollTop + midY) / scroller.scrollHeight : 0;
    live = next;
    previewChatText({ ...chatTextPrefs(), size: next });
    const top = ratio * scroller.scrollHeight - midY;
    // .chat-scroll 是 scroll-behavior: smooth，直接赋值会动画着追，跟不上手指。
    if (typeof scroller.scrollTo === "function") scroller.scrollTo({ top, behavior: "instant" });
    else scroller.scrollTop = top;
  };

  const onEnd = (event: TouchEvent) => {
    if (!scroller || event.touches.length >= 2) return;
    scroller = null;
    // 字号没变也走一遍：预览过程中可能来回捏过，最终落回原值时把显示复位。
    setChatTextPrefs({ size: live });
  };

  // iOS Safari 的双指缩放走 gesturestart/gesturechange，旧版本不认 touch-action 时靠拦它。
  const onGesture = (event: Event) => {
    if (inChat(event.target)) event.preventDefault();
  };

  const opts: AddEventListenerOptions = { passive: false, capture: true };
  root.addEventListener("touchstart", onStart as EventListener, opts);
  root.addEventListener("touchmove", onMove as EventListener, opts);
  root.addEventListener("touchend", onEnd as EventListener, opts);
  root.addEventListener("touchcancel", onEnd as EventListener, opts);
  root.addEventListener("gesturestart", onGesture, opts);
  root.addEventListener("gesturechange", onGesture, opts);
  return () => {
    root.removeEventListener("touchstart", onStart as EventListener, opts);
    root.removeEventListener("touchmove", onMove as EventListener, opts);
    root.removeEventListener("touchend", onEnd as EventListener, opts);
    root.removeEventListener("touchcancel", onEnd as EventListener, opts);
    root.removeEventListener("gesturestart", onGesture, opts);
    root.removeEventListener("gesturechange", onGesture, opts);
  };
}
