/**
 * 「终端会话套对话页」（旧形态：读对话记录、识别屏幕，把 CLI 会话画成对话页）已经不在任何入口上出现：
 * 桌面上 CLI 会话只有终端画面，手机上是终端画面 + 按键（RemoteCliView）。2026-12-04 用户决定取消这层对话页。
 * 这套代码和它的测试还在，测试显式打开这个开关；之后连同代码一起删掉。
 */
export function legacyTerminalChatPage(): boolean {
  return false;
}
