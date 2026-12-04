import type { ChatHistory } from "../api";

/**
 * 这个 CLI 会话能不能只给终端画面（后端 chat.rs 的 cli_terminal_only 是它的镜像，改一端要同步）。
 *
 * 能：Meowo 正托管着它的终端（ptyManaged、临时 id），或者它已经停了、能在原目录恢复。
 * 不能：目录已删、外部终端在跑、Agent 派出的后台会话、已被接替、已停用托管。这几种终端画面要么开不起来、
 * 要么「恢复」必然失败，照旧给只读回看和原来的出口（门卡、前往新会话、守护进程送话）。
 * redteam-1：一律给终端时这几类在桌面和手机上都成了死路，目录已删的老会话历史在哪都看不到。
 */
export function cliTerminalOnly(
  history: Pick<ChatHistory, "ptyManaged" | "connected" | "status" | "cwdMissing" | "background" | "supersededBy" | "retiredManaged"> | null,
  sessionId: number,
  /** 这个窗口见过它由 Meowo 托管终端。 */
  managedHere = false,
): boolean {
  if (sessionId < 0) return true;
  if (!history) return false;
  if (history.ptyManaged) return true;
  // 外部终端在跑：进程连着、库里还没记结束。刚退出的会话在宽限期内 connected 仍为真，但状态已是 ended，
  // 不能因此闪一下只读页再切回终端。
  // 这个窗口见过它被托管：托管终端刚退出时 pty-exit 先到、库里过一会儿才记结束，这段时间进程看着还「连着」，
  // 不是外部在跑，不能把画面翻成只读页（redteam-2）。
  const externallyRunning = !managedHere && history.connected && history.status !== "ended";
  return !externallyRunning && !history.cwdMissing && !history.background
    && history.supersededBy == null && !history.retiredManaged;
}
