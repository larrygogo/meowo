import type { ITheme } from "@xterm/xterm";

// 托管终端、面板终端与手机终端共用的 xterm 配色。xterm 只认具体色值、不认 CSS 变量，
// 所以从 :root 的 --term-* 读实时值，并在 data-theme 切换时经 subscribeTerminalTheme 热同步。
// 兜底值与 styles.css 深浅两套 --term-* 一致：jsdom 测试与样式未加载首帧也保持正确配色。
const DARK_FALLBACK = {
  background: "#101112",
  foreground: "rgba(255, 255, 255, 0.9)",
  cursor: "#d4f64c",
  selectionBackground: "rgba(212, 246, 76, 0.25)",
} as const;

const LIGHT_FALLBACK = {
  background: "#fdfdfe",
  foreground: "rgba(16, 17, 20, 0.92)",
  cursor: "#151618",
  selectionBackground: "rgba(21, 22, 24, 0.16)",
  selectionInactiveBackground: "rgba(21, 22, 24, 0.09)",
} as const;

// 浅色 ANSI 16 色板：xterm 内置默认色板面向纯黑底（yellow/white/brightGreen/brightCyan 在浅底上
// 对比度仅 1.1–2.3:1 几乎不可读）。这里按 Meowo 浅色语法/状态色族压深，主色在 #fdfdfe 上均 ≥4.79:1；
// brightWhite 留作中浅灰（若被 TUI 当背景底色仍可读，当字色时由 minimumContrastRatio 提到 ≥4.5:1）。
const LIGHT_ANSI: ITheme = {
  black: "#1f2328",
  red: "#c42b3b",
  green: "#0e7a5f",
  yellow: "#8f5c00",
  blue: "#1259b8",
  magenta: "#8b3699",
  cyan: "#0b6a80",
  white: "#636973",
  brightBlack: "#59606b",
  brightRed: "#b52030",
  brightGreen: "#1a7f37",
  brightYellow: "#7a4d00",
  brightBlue: "#0969da",
  brightMagenta: "#9a3088",
  brightCyan: "#0c7c92",
  brightWhite: "#88909c",
};

export function isLightTheme(): boolean {
  return typeof document !== "undefined" && document.documentElement.getAttribute("data-theme") === "light";
}

/** 浅色下开启 xterm 最小对比度保护（WCAG AA 4.5:1），防止 CLI 输出面向深底的 256 色 / RGB 浅字发白；
 *  深色维持默认 1，不改动既有暗色 TUI 视觉。 */
export function terminalContrastRatio(): number {
  return isLightTheme() ? 4.5 : 1;
}

export function terminalTheme(): ITheme {
  const light = isLightTheme();
  const fallback = light ? LIGHT_FALLBACK : DARK_FALLBACK;
  const css = typeof document === "undefined" ? null : getComputedStyle(document.documentElement);
  const read = (name: string, fb: string) => css?.getPropertyValue(name).trim() || fb;
  const background = read("--term-bg", fallback.background);
  return {
    ...(light ? LIGHT_ANSI : undefined),
    background,
    foreground: read("--term-fg", fallback.foreground),
    cursor: read("--term-cursor", fallback.cursor),
    cursorAccent: background,
    selectionBackground: read("--term-selection", fallback.selectionBackground),
    ...(light ? { selectionInactiveBackground: LIGHT_FALLBACK.selectionInactiveBackground } : undefined),
  };
}

/** 订阅文档明暗切换（data-theme 属性变化），用于热同步已挂载的 xterm 实例。 */
export function subscribeTerminalTheme(onChange: () => void): () => void {
  if (typeof MutationObserver === "undefined" || typeof document === "undefined") return () => {};
  const observer = new MutationObserver(() => onChange());
  observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
  return () => observer.disconnect();
}
