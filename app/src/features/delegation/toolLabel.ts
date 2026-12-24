import type { useT } from "../../i18n";
import { taskName } from "./taskList";

// 只有宿主注册的工具用执行者文案。不能把其他 MCP 服务的同名工具误标成自己的操作。
const names = [
  ["mcp__lead__dispatch", "dispatch"], ["meowo_dispatch", "dispatch"],
  ["mcp__lead__reply", "reply"], ["meowo_reply", "reply"],
  ["mcp__lead__status", "status"], ["meowo_status", "status"],
  ["mcp__lead__meowo_ask", "ask"], ["meowo_ask", "ask"],
  ["mcp__lead__meowo_submit", "submit"], ["meowo_submit", "submit"],
  ["mcp__lead__meowo_progress", "progress"], ["meowo_progress", "progress"],
  ["mcp__lead__read", "read"], ["mcp__lead__write", "write"], ["mcp__lead__list", "list"],
] as const;
const byName = new Map<string, (typeof names)[number][1]>(names);

export function delegationTool(name: string) {
  return byName.get(name);
}

export function taskToolSummary(raw: string) {
  try {
    const args = JSON.parse(raw);
    // 一次派出几个时把各自的目标接在一起。
    const goals = Array.isArray(args.tasks) ? args.tasks.flatMap((task: { goal?: unknown }) => (typeof task?.goal === "string" ? [taskName(task.goal)] : [])) : [];
    const subject = goals.length > 0 ? goals.join(" · ") : args.goal ?? args.body ?? args.question ?? args.summary ?? args.path;
    return typeof subject === "string" ? subject : "";
  } catch {
    // 流式工具参数可能暂时不完整。保留在展开详情中，不把半个对象当成任务要求。
    return "";
  }
}

export function replyLabel(raw: string, t: ReturnType<typeof useT>) {
  try {
    const action = JSON.parse(raw).action;
    if (typeof action === "string" && Object.prototype.hasOwnProperty.call(t.delegation.replies, action)) {
      return t.delegation.replies[action as keyof typeof t.delegation.replies];
    }
  } catch { /* 保留通用的更新文案，等参数补齐。 */ }
  return t.delegation.tools.reply;
}
