import type { LiveSession } from "./api";
import { appConfirm } from "./confirm";
import type { Dict } from "./i18n/zh";

/**
 * 外部会话的前端读口：用户在 Meowo 之外的终端里起的、此刻还在跑的会话。
 *
 * 判据只在后端（session_query::is_external_session：pid 活着、不在托管终端里、不是对话界面会话、
 * 也不是 Meowo 拉进外部终端的）。前端只读 `external` 字段，不拿 pty_managed / connected 自己拼——
 * 对话界面会话没有托管终端，拼的话会被误判成外部会话（2026-12-05 排查）。
 *
 * 注意 `external` 只表示「此刻在外部终端里跑着」，给「继续」（接管）用；列表里显示不显示外部会话
 * 由后端按设置「显示外部会话」和持久的 created_in_meowo 标记决定，前端不再据此分组或过滤。
 */
export function isExternalSession(item: Pick<LiveSession, "external">): boolean {
  return item.external === true;
}

/**
 * 运行中的外部会话这一行给不给「继续」：走的是接管（结束外部进程、在 Meowo 里恢复）。
 * Agent 后台守护进程托管的会话接管不了（杀了会被拉回来），外库会话只有观察权，
 * 目录已删的会话恢复不了——这三类不给按钮，点开行仍可查看。
 */
export function canContinueHere(item: Pick<LiveSession, "external" | "background" | "foreign" | "cwd_missing">): boolean {
  return isExternalSession(item) && !item.background && !item.foreign && !item.cwd_missing;
}

/**
 * 侧栏外部会话「继续」的确认框，与对话页门卡、终端页的接管确认同一套文案（ChatWindow takeoverAndRetry、
 * ManagedTerminal takeover）。接管会结束用户自己终端里的进程，必须显式确认；后果写在正文里。
 */
export function confirmContinueHere(t: Dict): Promise<boolean> {
  return appConfirm(t.chat.terminalTakeoverConfirm, {
    title: t.chat.terminalTakeover,
    danger: true,
    confirmLabel: t.chat.terminalTakeover,
  });
}
