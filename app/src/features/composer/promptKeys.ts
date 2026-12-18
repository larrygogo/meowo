// 输入框的共用按键规则：对话页（ChatComposer）、终端会话（ComposerInput）、新建页（NewSessionPage）
// 三个输入框都走这里。以前各写各的，改一处漏两处（手机回车换行只修了两个，新建页漏了）。
// 补全菜单（斜杠、@ 文件）开着时的按键仍由各自的菜单先拦，菜单不拦的才轮到这里。

import { useCallback, useRef, type KeyboardEvent, type RefObject } from "react";
import { enterSends, imeComposing } from "../../ime";

/** 这一下回车要做什么。`null` = 交给浏览器：换行，或输入法在选词。 */
export type EnterIntent = "send" | "modSend" | null;

/**
 * 输入框里按下回车的意图：
 * - Ctrl/⌘+Enter → `modSend`：任何设备都发送；回合在跑、能中断时由调用方决定先中断再发。
 * - 裸 Enter → `send`；手机触屏上留给换行（软键盘没有 Shift），返回 `null`。
 * - Shift+Enter、输入法组字中的回车 → `null`。
 */
export function enterIntent(event: KeyboardEvent<HTMLElement>): EnterIntent {
  if (event.key !== "Enter" || imeComposing(event)) return null;
  if (event.ctrlKey || event.metaKey) return "modSend";
  if (event.shiftKey || !enterSends()) return null;
  return "send";
}

/** 软键盘回车键上显示的字，跟 enterIntent 的裸回车语义一致。 */
export function enterKeyHint(): "send" | "enter" {
  return enterSends() ? "send" : "enter";
}

/**
 * ↑ / ↓ 召回自己发过的话。按下的键归召回处理时返回 true（调用方就此 return）。
 * 空框（或已在浏览态）时 ↑ 往前翻，↓ 往回，翻回最新回到空框。有草稿时 ↑ 保持原生光标语义，
 * 不抢多行编辑。浏览态下也只在光标位于首行时才翻上一条、末行时才翻下一条（shell 与 Claude Code
 * CLI 惯例）：召回一条多行提示词想改中间一行，按 ↑ 就被换成另一条（UI 调研 chat #12）。
 * 按逻辑行（换行符）判，不按软换行。
 */
export function useHistoryRecall({ history, idle, apply, inputRef }: {
  history: readonly string[];
  /** 输入框算「空」（没有草稿）时才允许从 ↑ 开始翻。 */
  idle: boolean;
  /** 把召回的那条写进输入框；翻回最新时传空串。 */
  apply: (text: string) => void;
  inputRef: RefObject<HTMLTextAreaElement | null>;
}) {
  const navRef = useRef<{ index: number } | null>(null);
  const show = (text: string) => {
    apply(text);
    requestAnimationFrame(() => {
      const el = inputRef.current;
      el?.setSelectionRange(el.value.length, el.value.length);
    });
  };
  const recallKey = (event: KeyboardEvent<HTMLTextAreaElement>): boolean => {
    if (imeComposing(event)) return false;
    const box = event.currentTarget;
    const onFirstLine = !box.value.slice(0, box.selectionStart).includes("\n");
    const onLastLine = !box.value.slice(box.selectionEnd).includes("\n");
    if (event.key === "ArrowUp" && history.length > 0 && (navRef.current !== null || idle) && onFirstLine) {
      // 换会话或 /undo 让 history 变短时先钳住游标，避免 history[at - 1] 为 undefined 传进 show() 崩掉引用拆分。
      const at = navRef.current === null
        ? history.length
        : Math.max(0, Math.min(navRef.current.index, history.length));
      if (at > 0) {
        const prev = history[at - 1];
        if (prev !== undefined) {
          event.preventDefault();
          navRef.current = { index: at - 1 };
          show(prev);
        }
      }
      return true;
    }
    if (event.key === "ArrowDown" && navRef.current !== null && onLastLine) {
      event.preventDefault();
      const clamped = Math.max(0, Math.min(navRef.current.index, history.length));
      const next = clamped + 1;
      const entry = next < history.length ? history[next] : undefined;
      if (entry === undefined) {
        navRef.current = null;
        apply("");
      } else {
        navRef.current = { index: next };
        show(entry);
      }
      return true;
    }
    return false;
  };
  /** 手动编辑退出浏览态。 */
  const leaveRecall = useCallback(() => { navRef.current = null; }, []);
  return { recallKey, leaveRecall };
}
