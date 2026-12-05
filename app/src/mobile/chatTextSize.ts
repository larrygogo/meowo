// 手机页对话的文字大小与行距：只存这台手机的浏览器（localStorage），不写回电脑。
//
// 落地方式：把字号写成根元素上的 --m-chat-font（无单位数字）、行距倍数写成 --m-chat-line，
// mobile.css 在 .chat-scroll 里拿它们重算 --text-* 字号梯和 --leading-body。不用 zoom（破 100dvh 布局），
// 也不碰 --cc-ui（贴纸窗专用缩放）；文字按新字号重排，不是整页放大。
import { useSyncExternalStore } from "react";

/** 范围 11–24：11 再小手机上已难读，24 时 375 宽一行还能放下十来个汉字。 */
export const CHAT_TEXT_MIN = 11;
export const CHAT_TEXT_MAX = 24;
/** 默认 14：手机页对话正文、用户气泡当前实测都是 14px（--text-base），默认即现在的观感。 */
export const CHAT_TEXT_DEFAULT = 14;

export type ChatLineSpacing = "compact" | "default" | "relaxed";
export interface ChatTextPrefs { size: number; spacing: ChatLineSpacing }

/** 行距三档相对默认 22/14 的倍数。紧凑 ×0.9 仍有 1.41 倍行高，宽松 ×1.15 到 1.81 倍，再大段落就散了。 */
export const CHAT_LINE_FACTOR: Record<ChatLineSpacing, number> = { compact: 0.9, default: 1, relaxed: 1.15 };

const KEY = "meowo-remote-chat-text";
const DEFAULTS: ChatTextPrefs = { size: CHAT_TEXT_DEFAULT, spacing: "default" };

/** 取整并夹到 11–24；非数字回默认。捏合、滑杆都只认整数字号。 */
export function clampChatTextSize(size: number): number {
  if (!Number.isFinite(size)) return CHAT_TEXT_DEFAULT;
  return Math.min(CHAT_TEXT_MAX, Math.max(CHAT_TEXT_MIN, Math.round(size)));
}

function isSpacing(v: unknown): v is ChatLineSpacing {
  return v === "compact" || v === "default" || v === "relaxed";
}

function read(): ChatTextPrefs {
  try {
    const raw = localStorage.getItem(KEY);
    if (!raw) return DEFAULTS;
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null) return DEFAULTS;
    const { size, spacing } = parsed as Record<string, unknown>;
    // 逐项回退：存坏一项不连累另一项。
    return {
      size: typeof size === "number" ? clampChatTextSize(size) : DEFAULTS.size,
      spacing: isSpacing(spacing) ? spacing : DEFAULTS.spacing,
    };
  } catch {
    return DEFAULTS;
  }
}

// 本次打开内的值。隐私模式写不进 localStorage 时靠它让这次照样生效。
let current: ChatTextPrefs | null = null;
const listeners = new Set<() => void>();

export function chatTextPrefs(): ChatTextPrefs {
  return (current ??= read());
}

/** 只改页面上的显示，不存、不通知。捏合过程中每变一档调一次，松手才存。 */
export function previewChatText(prefs: ChatTextPrefs): void {
  const root = document.documentElement.style;
  root.setProperty("--m-chat-font", String(prefs.size));
  root.setProperty("--m-chat-line", String(CHAT_LINE_FACTOR[prefs.spacing]));
}

/** 启动时套上存过的值。 */
export function bootChatText(): void {
  previewChatText(chatTextPrefs());
}

export function setChatTextPrefs(patch: Partial<ChatTextPrefs>): ChatTextPrefs {
  const prev = chatTextPrefs();
  const next: ChatTextPrefs = {
    size: patch.size == null ? prev.size : clampChatTextSize(patch.size),
    spacing: patch.spacing ?? prev.spacing,
  };
  previewChatText(next);
  if (next.size === prev.size && next.spacing === prev.spacing) return prev;
  current = next;
  try {
    localStorage.setItem(KEY, JSON.stringify(next));
  } catch {
    /* 写不进去只影响下次打开 */
  }
  listeners.forEach((l) => l());
  return next;
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** 设置页和文字大小面板共用：任一处改了（含捏合），另一处跟着变。 */
export function useChatTextPrefs(): ChatTextPrefs {
  return useSyncExternalStore(subscribe, chatTextPrefs, chatTextPrefs);
}

/** 测试用：丢掉内存里的值，下次重新读 localStorage。 */
export function resetChatTextPrefsForTest(): void {
  current = null;
}
