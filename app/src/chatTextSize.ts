// 对话文字大小与行距：手机远程页（滑杆）和桌面对话窗（Ctrl/⌘+滚轮）共用的读写与规则。
//
// 两边各存一份（2026-12-05 用户决定）：手机和电脑屏幕尺寸、看的距离都不同，一个值套两边总有一边不合适。
// 范围、默认、取整夹取共用，两边的档位感受一致。都只存在本机浏览器（localStorage），不写回后端。
//
// 落地方式：把字号写成根元素上的一个无单位数字变量、行距倍数写成另一个变量，各自的 CSS 在 .chat-scroll
// 里拿它们按「字号/14」重算 --text-* 字号梯和 --leading-body。不用 zoom（手机上破 100dvh 布局，桌面上连
// 留白、图片一起放大），文字按新字号重排，不是整页放大。
import { useSyncExternalStore } from "react";

/** 范围 11–24：11 再小手机上已难读，24 时 375 宽一行还能放下十来个汉字。 */
export const CHAT_TEXT_MIN = 11;
export const CHAT_TEXT_MAX = 24;
/** 默认 14：对话正文、用户气泡当前都是 14px（--text-base），默认即现在的观感。 */
export const CHAT_TEXT_DEFAULT = 14;

export type ChatLineSpacing = "compact" | "default" | "relaxed";
export interface ChatTextPrefs { size: number; spacing: ChatLineSpacing }

/** 行距三档相对默认 22/14 的倍数。紧凑 ×0.9 仍有 1.41 倍行高，宽松 ×1.15 到 1.81 倍，再大段落就散了。 */
export const CHAT_LINE_FACTOR: Record<ChatLineSpacing, number> = { compact: 0.9, default: 1, relaxed: 1.15 };

const DEFAULTS: ChatTextPrefs = { size: CHAT_TEXT_DEFAULT, spacing: "default" };

/** 取整并夹到 11–24；非数字回默认。只认整数字号。 */
export function clampChatTextSize(size: number): number {
  if (!Number.isFinite(size)) return CHAT_TEXT_DEFAULT;
  return Math.min(CHAT_TEXT_MAX, Math.max(CHAT_TEXT_MIN, Math.round(size)));
}

function isSpacing(v: unknown): v is ChatLineSpacing {
  return v === "compact" || v === "default" || v === "relaxed";
}

export interface ChatTextStore {
  prefs(): ChatTextPrefs;
  /** 只改页面上的显示，不存、不通知。 */
  preview(prefs: ChatTextPrefs): void;
  /** 启动时套上存过的值，并跟上同一台机器其他窗口里的修改。 */
  boot(): void;
  set(patch: Partial<ChatTextPrefs>): ChatTextPrefs;
  subscribe(listener: () => void): () => void;
  /** 测试用：丢掉内存里的值，下次重新读 localStorage。 */
  resetForTest(): void;
}

interface StoreOptions { storageKey: string; fontVar: string; lineVar: string }

export function createChatTextStore({ storageKey, fontVar, lineVar }: StoreOptions): ChatTextStore {
  // 本次打开内的值。隐私模式写不进 localStorage 时靠它让这次照样生效。
  let current: ChatTextPrefs | null = null;
  const listeners = new Set<() => void>();

  const read = (): ChatTextPrefs => {
    try {
      const raw = localStorage.getItem(storageKey);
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
  };

  const prefs = () => (current ??= read());

  const preview = (p: ChatTextPrefs) => {
    const root = document.documentElement.style;
    root.setProperty(fontVar, String(p.size));
    root.setProperty(lineVar, String(CHAT_LINE_FACTOR[p.spacing]));
  };

  const set = (patch: Partial<ChatTextPrefs>): ChatTextPrefs => {
    const prev = prefs();
    const next: ChatTextPrefs = {
      size: patch.size == null ? prev.size : clampChatTextSize(patch.size),
      spacing: patch.spacing ?? prev.spacing,
    };
    preview(next);
    if (next.size === prev.size && next.spacing === prev.spacing) return prev;
    current = next;
    try {
      localStorage.setItem(storageKey, JSON.stringify(next));
    } catch {
      /* 写不进去只影响下次打开 */
    }
    listeners.forEach((l) => l());
    return next;
  };

  return {
    prefs,
    preview,
    boot: () => {
      preview(prefs());
      // 桌面可能同时开着几个对话窗：一个窗里 Ctrl+滚轮改了，别的窗收到 storage 事件跟着变，不必重开。
      window.addEventListener("storage", (event) => {
        if (event.key !== storageKey) return;
        current = null;
        preview(prefs());
        listeners.forEach((l) => l());
      });
    },
    set,
    subscribe: (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    resetForTest: () => { current = null; },
  };
}

/** 手机远程页：沿用最早的存储键和 --m-chat-* 变量，已调过的手机升级后不丢设置。 */
export const remoteChatText = createChatTextStore({
  storageKey: "meowo-remote-chat-text",
  fontVar: "--m-chat-font",
  lineVar: "--m-chat-line",
});

/** 桌面对话窗：独立的键和变量，与手机互不影响。暂时只有 Ctrl/⌘+滚轮改字号，行距停在默认。 */
export const desktopChatText = createChatTextStore({
  storageKey: "meowo-desktop-chat-text",
  fontVar: "--chat-font",
  lineVar: "--chat-line",
});

/** 订阅某一份设置：手机上设置页和文字大小面板任一处改了，另一处跟着变。 */
export function useChatTextPrefs(store: ChatTextStore): ChatTextPrefs {
  return useSyncExternalStore(store.subscribe, store.prefs, store.prefs);
}
