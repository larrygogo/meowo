import { getLiveSessionsPage, type AgentId } from "../api";
import { appConfirm } from "../confirm";
import type { Dict } from "../i18n/zh";

// 更新会重装 CLI，设置页和状态栏都要先确认受影响的托管会话。
export async function confirmAgentUpdate(ids: AgentId[], t: Dict) {
  let managed = 0;
  try {
    let cursor = null;
    do {
      const page = await getLiveSessionsPage("all", null, cursor, 200);
      managed += page.items.filter((s) => s.connected && s.pty_managed && ids.includes(s.provider)).length;
      cursor = page.next_cursor;
    } while (cursor);
  } catch {
    // 沿用设置页的处理，查询失败时仍可更新。
  }
  if (!managed) return true;
  const multiple = ids.length > 1;
  const label = multiple ? t.account.updateAllCli : t.account.update;
  return appConfirm(multiple ? t.account.updateManyConfirm(managed) : t.account.updateConfirm(managed), {
    title: label,
    danger: true,
    confirmLabel: label,
  });
}
