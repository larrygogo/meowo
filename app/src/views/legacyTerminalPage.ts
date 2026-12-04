import { remoteUi } from "../remoteMode";

/**
 * 「终端会话套对话页」（旧形态：读对话记录、识别屏幕，把 CLI 会话画成对话页）现在只剩手机页在用——远程没有
 * xterm，暂时还靠它显示 CLI 会话。桌面上 CLI 会话只有终端画面（2026-12-04 用户决定取消这层对话页）。
 * 手机页换成终端画面以后（任务 20261204-cancel-terminal-mode 的 A7），连同这套代码和它的测试一起删掉。
 */
export function legacyTerminalChatPage(): boolean {
  return remoteUi();
}
