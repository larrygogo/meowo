// 打开窗口时先看哪个会话：桌面开窗恒带 ?sessionId；手机刷新后回到上次看的会话（存在 localStorage）。
// 存储恢复的目标可能已被删/归档，首次加载失败要放弃恢复回空态，而不是卡在「读取失败」（自审 M4），
// 所以记下「这个 id 是从存储恢复的」，由时间线的首读结果（useTimelineSync 的 refresh）认领或放弃。
import { remoteUi } from "../../remoteMode";

/** 远程刷新后回到上次看的会话(桌面开窗恒带 ?sessionId,不落到这条)。 */
export const REMOTE_LAST_SESSION_KEY = "meowo-remote-last-session";
/** initialSessionId 若用了存储恢复,记下该 id:恢复目标可能已被删/归档,首次加载
 *  失败要放弃恢复回空态,而不是卡在「读取失败」(自审 M4)。 */
let restoredSessionId = 0;

export function initialSessionId(): number {
  const value = new URLSearchParams(window.location.search).get("sessionId");
  const id = Number(value);
  if (Number.isSafeInteger(id) && id !== 0) return id;
  if (remoteUi()) {
    const stored = Number(localStorage.getItem(REMOTE_LAST_SESSION_KEY));
    if (Number.isSafeInteger(stored) && stored > 0) {
      restoredSessionId = stored;
      return stored;
    }
  }
  // 0 = 尚未选中任何会话：窄屏远程渲染全屏列表，宽屏远程保留「去侧栏选会话」空态。
  return 0;
}

/** 这个会话是存储恢复的那条：是就解除恢复标记并返回 true（此后的失败按普通失败处理）。 */
export function takeRestoredSession(sessionId: number): boolean {
  if (restoredSessionId !== sessionId) return false;
  restoredSessionId = 0;
  return true;
}

/** 用户自己回到列表：不再有「恢复的会话」。 */
export function clearRestoredSession(): void {
  restoredSessionId = 0;
}
