import type { LiveSession } from "./api";
import { appConfirm } from "./confirm";
import type { Dict } from "./i18n/zh";

/**
 * 外部会话的前端读口：用户在 Meowo 之外的终端里起的、此刻还在跑的会话。
 *
 * 判据只在后端（session_query::is_external_session：pid 活着、不在托管终端里、不是对话界面会话、
 * 也不是 Meowo 拉进外部终端的）。前端只读 `external` 字段，不拿 pty_managed / connected 自己拼——
 * 对话界面会话没有托管终端，拼的话会被误收进外部分组（2026-12-05 排查）。
 */
export function isExternalSession(item: Pick<LiveSession, "external">): boolean {
  return item.external === true;
}

/** 把侧栏列表拆成正常会话与外部会话，两边各自保持原有顺序。 */
export function splitExternalSessions<T extends Pick<LiveSession, "external">>(items: readonly T[]): { local: T[]; external: T[] } {
  const local: T[] = [];
  const external: T[] = [];
  for (const item of items) (isExternalSession(item) ? external : local).push(item);
  return { local, external };
}

/**
 * 外部分组里这一行给不给「继续」：走的是接管（结束外部进程、在 Meowo 里恢复）。
 * Agent 后台守护进程托管的会话接管不了（杀了会被拉回来），外库会话只有观察权，
 * 目录已删的会话恢复不了——这三类不给按钮，点开行仍可查看。
 */
export function canContinueHere(item: Pick<LiveSession, "external" | "background" | "foreign" | "cwd_missing">): boolean {
  return isExternalSession(item) && !item.background && !item.foreign && !item.cwd_missing;
}

/**
 * 侧栏外部分组「继续」的确认框，与对话页门卡、终端页的接管确认同一套文案（ChatWindow takeoverAndRetry、
 * ManagedTerminal takeover）。接管会结束用户自己终端里的进程，必须显式确认；后果写在正文里。
 */
export function confirmContinueHere(t: Dict): Promise<boolean> {
  return appConfirm(t.chat.terminalTakeoverConfirm, {
    title: t.chat.terminalTakeover,
    danger: true,
    confirmLabel: t.chat.terminalTakeover,
  });
}
