/**
 * 「终端会话套对话页」（旧形态：读对话记录、识别屏幕，把 CLI 会话画成对话页）。2026-12-04 用户决定取消：
 * 能用的 CLI 会话桌面上只有终端画面，手机上是终端画面 + 按键（RemoteCliView）。
 *
 * 这套页面还有产品入口，不能直接删：恢复不了的五种 CLI 会话（目录已删、外部终端在跑、Agent 派出的后台会话、
 * 已被接替、已停用托管）仍用它做只读回看，带原来的出口（见 cliSurface.ts 的 cliTerminalOnly）。要删它，
 * 先把这五种迁到别的只读页面，否则 redteam-1 复现过的死路会回来。
 *
 * 这个开关只管「能用的 CLI 会话也走旧页」：截图工具（visual/）和官网嵌入的演示页（src/demo/*Embed.tsx）的
 * 假数据都是这种会话，迁到对话会话页之前由页面在启动时打开，免得几百张截图和官网演示变成一个空终端；
 * 老测试也显式打开它。
 */
export const LEGACY_TERMINAL_PAGE_FLAG = "__meowoLegacyTerminalPage";

export function legacyTerminalChatPage(): boolean {
  return (globalThis as Record<string, unknown>)[LEGACY_TERMINAL_PAGE_FLAG] === true;
}

export function enableLegacyTerminalChatPage(): void {
  (globalThis as Record<string, unknown>)[LEGACY_TERMINAL_PAGE_FLAG] = true;
}
