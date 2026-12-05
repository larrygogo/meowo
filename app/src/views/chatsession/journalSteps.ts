// 日志条目 → 展示组件认的工具调用与过程步骤（views/chat/toolSteps.ts）。新时间线的行、过程折叠、回合尾部
// 都从这里拿入参，不经 ChatItem。字段规则与后端 journal::to_chat_items、前端 journalToChatItems 相同
// （手机页和页面级的导航、搜索还读那两份），journalSteps.test.ts 逐条对过三者画出来是同一张卡。

import { planTitle } from "../../chat/journal";
import type { JournalItem } from "../../generated/contracts/JournalItem";
import type { JournalToolState } from "../../generated/contracts/JournalToolState";
import type { ToolKind } from "../../generated/contracts/ToolKind";
import type { ProcessStep, ToolCall, ToolOutcome, ToolStep } from "../chat/toolSteps";

/** 条目时间 → 卡片用的时间串（秒级 ISO，和后端写进 ChatItem 的一致）。 */
export function journalStamp(ms: number): string {
  return new Date(ms).toISOString().replace(/\.\d{3}Z$/, "Z");
}

/** 派了几个子线程：input 里记的 receiverThreadIds（Codex），没有按 1 个算。 */
function delegatedCount(input: string | null | undefined): number {
  try {
    const ids = input ? (JSON.parse(input) as { receiverThreadIds?: unknown }).receiverThreadIds : undefined;
    if (Array.isArray(ids) && ids.length > 0) return ids.length;
  } catch {
    // input 不是 JSON：按 1 个算
  }
  return 1;
}

function outcomeOf(item: JournalItem, state: JournalToolState, text: string, exitCode: number | undefined, delegated: number | null, background: boolean): ToolOutcome | undefined {
  // 后台子代理：已经有启动回执、结局还没到（后端等 task_notification 才收）。给一份「在跑」的统计，
  // 回合结束后子任务块照样显示进行中，不按「回合停了还没结果」判成已中断（2026-12-04 实拍）。
  if (state === "running" && delegated != null && text) {
    return { id: `${item.id}:result`, timestamp: journalStamp(item.updatedAt), tool_use_id: item.id, text, is_error: false,
      subagent: { running: delegated, completed: 0, failed: 0 } };
  }
  // 后台命令：启动回执已到、结局还没来（后端标了 background）。回合停了也照样是「在跑」，此前落到下面的
  // 「没有回执」，被 toolRunState 判成已中断（2026-12-05 手机实拍）。subagent 统计同终端会话的启动回执。
  if (state === "running" && background && delegated == null) {
    return { id: `${item.id}:result`, timestamp: journalStamp(item.updatedAt), tool_use_id: item.id, text, is_error: false,
      subagent: { running: 1, completed: 0, failed: 0 }, background: true };
  }
  if (state === "running") return undefined;
  return {
    id: `${item.id}:result`,
    // 回执的时间是条目最后一次更新（完成那一刻）：原先用 createdAt，和调用同一时刻，耗时永远是 0、不显示。
    timestamp: journalStamp(item.updatedAt),
    tool_use_id: item.id,
    text,
    is_error: state === "failed",
    ...(exitCode != null ? { exit_code: exitCode } : {}),
    ...(state === "interrupted" ? { interrupted: true } : {}),
    ...(delegated != null ? { subagent: { running: 0, completed: state === "completed" ? delegated : 0, failed: state === "failed" ? delegated : 0, ...(state === "interrupted" ? { interrupted: true } : {}) } } : {}),
  };
}

/** 一条条目画成的工具卡（工具调用、文件改动、计划）；别的种类返回 null。 */
export function journalToolStep(item: JournalItem): ToolStep | null {
  const body = item.body;
  const base = { id: item.id, timestamp: journalStamp(item.createdAt) };
  if (body.kind === "tool_call") {
    const delegated = body.toolKind === "agent" ? delegatedCount(body.input) : null;
    const call: ToolCall = {
      ...base, name: body.name, kind: body.toolKind ?? "other", summary: body.title,
      ...(body.detail ? { detail: body.detail } : {}),
      ...(delegated != null ? { subagent: { description: body.title, agent_type: null, count: delegated } } : {}),
    };
    return { call, result: outcomeOf(item, body.state, body.output ?? "", body.exitCode, delegated, !!body.background) };
  }
  if (body.kind === "diff") {
    // 只新建文件的是「写入」，其余是「编辑」（与终端会话的 apply_patch 解析一致）。
    const kind: ToolKind = body.files.length > 0 && body.files.every((f) => f.op === "add") ? "write" : "edit";
    const call: ToolCall = {
      ...base, name: "apply_patch", kind, summary: body.files.map((f) => f.path).join(", "),
      ...(body.files.length > 0 ? { detail: { kind: "patch", files: body.files } } : {}),
    };
    return { call, result: outcomeOf(item, body.state, "", undefined, null, false) };
  }
  if (body.kind === "status" && body.presentation === "plan") {
    // 计划：带计划正文的卡（底栏「计划」面板读的是同一份正文）。
    const call: ToolCall = { ...base, name: "update_plan", kind: "other", summary: planTitle(body.text), ...(body.text ? { plan: body.text } : {}) };
    return { call, result: outcomeOf(item, "completed", "", undefined, null, false) };
  }
  return null;
}

/** 过程折叠里的一步：思考或工具。回复、提示行等返回 null。没正文的思考不算一步（时间线也不画它）。 */
export function journalProcessStep(item: JournalItem): ProcessStep | null {
  const body = item.body;
  if (body.kind === "message") {
    if (body.role !== "reasoning" || !body.text.trim()) return null;
    return { kind: "thinking", id: item.id, streaming: body.state === "running" };
  }
  const step = journalToolStep(item);
  return step ? { kind: "tool", id: item.id, ...step } : null;
}

/** 一段条目里的工具调用（改动汇总、检查结论用），按出现顺序。 */
export function journalToolSteps(items: JournalItem[]): ToolStep[] {
  return items.flatMap((item) => {
    const step = journalToolStep(item);
    return step ? [step] : [];
  });
}
