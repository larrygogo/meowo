/**
 * 「终端会话套对话页」（旧形态：读对话记录、识别屏幕，把 CLI 会话画成对话页）已经不在任何入口上出现：
 * 桌面上 CLI 会话只有终端画面，手机上是终端画面 + 按键（RemoteCliView）。2026-12-04 用户决定取消这层对话页。
 * 这套代码和它的测试还在，测试显式打开这个开关；之后连同代码一起删掉。
 * 截图工具（visual/）和官网嵌入的演示页（src/demo/*Embed.tsx）的假数据都是这种会话，迁到对话会话页之前
 * 由页面在启动时设 LEGACY_TERMINAL_PAGE_FLAG 打开，免得几百张截图和官网演示变成一个空终端。
 */
export const LEGACY_TERMINAL_PAGE_FLAG = "__meowoLegacyTerminalPage";

export function legacyTerminalChatPage(): boolean {
  return (globalThis as Record<string, unknown>)[LEGACY_TERMINAL_PAGE_FLAG] === true;
}

export function enableLegacyTerminalChatPage(): void {
  (globalThis as Record<string, unknown>)[LEGACY_TERMINAL_PAGE_FLAG] = true;
}
