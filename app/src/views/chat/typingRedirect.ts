import { useEffect, useRef, type RefObject } from "react";
import { hasEscLayers } from "../../escLayers";
import { imeComposing } from "../../ime";
import { isMac } from "../../platform";

/// 对话区「打字即进输入框」：焦点不在可输入控件上时（点了一下消息、复制完代码、滚动过记录），
/// 直接敲字会落空，要先点回输入框。这里在按键那一刻把字送进输入框，不丢第一个字。

type KeyLike = {
  key: string;
  ctrlKey: boolean;
  metaKey: boolean;
  shiftKey?: boolean;
  altKey?: boolean;
  defaultPrevented: boolean;
  isComposing?: boolean;
  keyCode?: number;
  target: EventTarget | null;
};

// 普通按钮、链接只吃空格和回车，其余可打印字符照样转给输入框。
const PRESSABLE = "a[href], button, [role='button'], summary";

// 自己要接键的元素：输入控件、菜单项、选项、开关，以及终端（xterm 的输入层是 textarea，这里再兜一层）。
// data-typing-redirect-ignore 给以后要自己处理字母键的区域留口子。
const KEY_OWNER = [
  "input",
  "select",
  "textarea",
  "[contenteditable]:not([contenteditable='false'])",
  "[role='checkbox']",
  "[role='combobox']",
  "[role='listbox']",
  "[role='menu']",
  "[role='menuitem']",
  "[role='menuitemcheckbox']",
  "[role='menuitemradio']",
  "[role='option']",
  "[role='radio']",
  "[role='slider']",
  "[role='switch']",
  "[role='tab']",
  "[role='textbox']",
  "[role='dialog']",
  "[role='alertdialog']",
  ".managed-terminal",
  "[data-typing-redirect-ignore='true']",
].join(",");

function element(target: EventTarget | null): Element | null {
  if (!target || typeof target !== "object") return null;
  const node = target as { closest?: unknown; parentElement?: Element | null };
  if (typeof node.closest === "function") return target as Element;
  return node.parentElement ?? null;
}

const matches = (target: EventTarget | null, selector: string) => element(target)?.closest(selector) != null;

const blocked = (event: KeyLike) => event.defaultPrevented || imeComposing(event) || matches(event.target, KEY_OWNER);

/** 可打印字符：带 Ctrl/Meta 的组合键不拦；Alt 在 macOS 上是打特殊字符的 Option，其他平台是快捷键。
 *  「?」留给快捷键速查表（输入框外按 ? 打开它，见 ChatWindow）。 */
export function shouldRedirectTyping(event: KeyLike, mac: boolean): boolean {
  if (blocked(event) || event.ctrlKey || event.metaKey || (event.altKey === true && !mac)) return false;
  if (event.key.length !== 1 || event.key === "?") return false;
  // 空格在按钮上是「按下」，在滚动区上是翻页。
  return event.key !== " " || !matches(event.target, PRESSABLE + ", .chat-scroll");
}

/** 不带修饰的 Backspace / Delete：只把焦点交给输入框，不删字（删哪里由用户看着光标再决定）。 */
export function shouldFocusForEditingKey(event: KeyLike): boolean {
  if (blocked(event) || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return false;
  return event.key === "Backspace" || event.key === "Delete";
}

/** 粘贴键：先聚焦输入框，随后到来的原生粘贴就落在输入框里（图片附件也走输入框自己的粘贴处理）。 */
export function shouldFocusForPaste(event: KeyLike, mac: boolean): boolean {
  if (blocked(event) || event.altKey) return false;
  const chord = mac
    ? event.metaKey && !event.ctrlKey && event.key.toLowerCase() === "v"
    : (event.ctrlKey && !event.metaKey && event.key.toLowerCase() === "v")
      || (event.shiftKey === true && !event.ctrlKey && !event.metaKey && event.key === "Insert");
  return chord;
}

/** 在光标处插入一个字：走 insertText 保住输入框的撤销记录；不支持时退回改值并补发 input 事件，React 照样收到 onChange。 */
export function insertIntoTextarea(input: HTMLTextAreaElement, text: string) {
  // 没点过的输入框（草稿是程序填进去的）光标停在开头，接着打字会插到草稿最前面，放到末尾。
  const untouched = document.activeElement !== input && input.selectionStart === 0 && input.selectionEnd === 0 && input.value.length > 0;
  input.focus({ preventScroll: true });
  if (untouched) input.setSelectionRange(input.value.length, input.value.length);
  if (typeof document.execCommand === "function" && document.execCommand("insertText", false, text)) return;
  const start = input.selectionStart ?? input.value.length;
  const end = input.selectionEnd ?? start;
  const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set;
  const next = input.value.slice(0, start) + text + input.value.slice(end);
  if (setter) setter.call(input, next);
  else input.value = next;
  input.setSelectionRange(start + text.length, start + text.length);
  input.dispatchEvent(new Event("input", { bubbles: true }));
}

/**
 * 挂在对话列上：root 是对话列（不含右侧面板），input 是输入框。
 * active() 为 false 时整体让位（终端视图、设置页、手机页）。
 * 有待处理的审批卡、提问卡时也让位：卡片的数字键、Esc 是窗口级快捷键，焦点在空白处时同样生效。
 */
export function useTypingRedirect(root: RefObject<HTMLElement | null>, input: RefObject<HTMLTextAreaElement | null>, active: () => boolean) {
  // 每次渲染取最新的判据，监听只挂一次。
  const activeRef = useRef(active);
  activeRef.current = active;
  useEffect(() => {
    // 焦点落在 body 上时（点了消息正文这类不可聚焦的地方）看不出人在哪一栏，按最近一次按下的位置判断：
    // 刚点过右侧的文件、终端面板，打字不能被拽回对话框。
    let pointerInside = true;
    const onPointer = (event: PointerEvent) => {
      pointerInside = !!root.current && event.target instanceof Node && root.current.contains(event.target);
    };
    const onKey = (event: KeyboardEvent) => {
      const box = root.current;
      const field = input.current;
      if (!box || !field || !activeRef.current() || hasEscLayers()) return;
      if (field.disabled || field.readOnly || field.closest("[hidden]") || box.closest("[hidden]")) return;
      const target = event.target;
      const onBody = target === document.body || target === document.documentElement;
      if (onBody ? !pointerInside : !(target instanceof Node && box.contains(target))) return;
      if (box.querySelector(".chat-approval-overlay.is-active")) return;
      const mac = isMac();
      if (shouldFocusForEditingKey(event) || shouldFocusForPaste(event, mac)) {
        field.focus({ preventScroll: true });
        return;
      }
      if (!shouldRedirectTyping(event, mac)) return;
      event.preventDefault();
      insertIntoTextarea(field, event.key);
    };
    document.addEventListener("pointerdown", onPointer, true);
    window.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("pointerdown", onPointer, true);
      window.removeEventListener("keydown", onKey);
    };
  }, [root, input]);
}
