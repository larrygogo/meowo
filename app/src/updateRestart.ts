import { getLiveSessionsPage } from "./api";

/**
 * 重启更新会中断几个运行中的会话：退出收尾会关掉全部托管终端和对话界面的进程（lib.rs on_before_exit）。
 * 桌面更新窗口和手机「软件更新」共用这一个口径。
 *
 * 用 endable（后端 session_endable）而不是只看 pty_managed：对话界面的会话没有 PTY，重启同样会断，
 * 原来只数托管终端，确认框里的数字偏小。后台会话（supervisor 会拉回）和外库卡 endable 恒 false，不算。
 * 查询失败按 0 处理，不挡更新。
 */
export async function sessionsInterruptedByRestart(): Promise<number> {
  try {
    const page = await getLiveSessionsPage("all", null, null, 200);
    return page.items.filter((l) => l.connected && l.endable).length;
  } catch {
    return 0;
  }
}
