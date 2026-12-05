// 展示组件认的工具调用与过程步骤：只有画卡片要的字段，不带 ChatItem 的 type 判别。
// 两边各自拼：终端会话的时间线从 ChatItem 换（toolStepsOfChat / processStepsOfChat，类型上 ChatItem
// 的 tool_use、tool_result 直接就是 ToolCall、ToolOutcome），对话会话的新时间线从日志条目的字段拼
// （views/chatsession/journalSteps.ts）。卡片、折叠摘要、改动汇总只认这里的类型，两条时间线画出来一样。

import type { ChatItem } from "../../api";
import type { DiffHunk } from "../../generated/contracts/DiffHunk";
import type { SubagentOutcome } from "../../generated/contracts/SubagentOutcome";
import type { SubagentRef } from "../../generated/contracts/SubagentRef";
import type { ToolDetail } from "../../generated/contracts/ToolDetail";
import type { ToolKind } from "../../generated/contracts/ToolKind";

/** 一次工具调用：卡片标题、类别、结构化详情。 */
export type ToolCall = {
  id: string;
  timestamp: string | null;
  name: string;
  kind: ToolKind;
  summary: string;
  subagent?: SubagentRef | null;
  detail?: ToolDetail | null;
  plan?: string | null;
};

/** 调用的回执：输出、成败、退出码、是否被打断。 */
export type ToolOutcome = {
  id: string;
  timestamp: string | null;
  tool_use_id: string | null;
  text: string;
  is_error: boolean;
  subagent?: SubagentOutcome | null;
  patch?: Array<DiffHunk> | null;
  exit_code?: number;
  count?: number;
  interrupted?: boolean;
  /** 只是「已在后台启动」的回执，结局还没到（对话会话日志里标了 background 的调用）：会话活着就算在跑。
   *  终端会话的 ChatItem 没有这个字段——那边的启动回执结局要靠后面的通知归并，回执本身不会改写。 */
  background?: boolean;
};

/** 一次调用连同它的回执（还没回来是 undefined）。 */
export type ToolStep = { call: ToolCall; result: ToolOutcome | undefined };

/** 过程折叠里的一步：一段思考，或一次工具调用。 */
export type ProcessStep =
  | { kind: "thinking"; id: string; /** 还在写（逐块流进来的） */ streaming: boolean }
  | ({ kind: "tool"; id: string } & ToolStep);

// 两个方向都断言（redteam-f6-1 问题 3：只有「extends」一个方向时，后端给 ChatItem 加字段照样编译通过）：
// - ChatItem 的 tool_use / tool_result 能直接当 ToolCall / ToolOutcome 用（删字段、改名时报错）；
// - ChatItem 上除 type 外的每个字段 ToolCall / ToolOutcome 都有（加字段时报错，提醒去 journalSteps.ts 补上，
//   不然终端会话用上新字段、日志会话的卡上没有，两边悄悄分叉）。
type Assert<T extends true> = T;
type ChatToolUse = Extract<ChatItem, { type: "tool_use" }>;
type ChatToolResult = Extract<ChatItem, { type: "tool_result" }>;
export type _ChatToolIsToolCall = Assert<ChatToolUse extends ToolCall ? true : false>;
export type _ChatResultIsOutcome = Assert<ChatToolResult extends ToolOutcome ? true : false>;
export type _ToolCallCoversChat = Assert<[Exclude<keyof ChatToolUse, "type" | keyof ToolCall>] extends [never] ? true : false>;
export type _ToolOutcomeCoversChat = Assert<[Exclude<keyof ChatToolResult, "type" | keyof ToolOutcome>] extends [never] ? true : false>;

/** 终端会话：一段 ChatItem 里的工具调用按出现顺序配上回执（回执按 tool_use_id 找，同一段里的）。 */
export function toolStepsOfChat(items: ChatItem[]): ToolStep[] {
  const results = new Map<string, ToolOutcome>();
  for (const item of items) if (item.type === "tool_result" && item.tool_use_id) results.set(item.tool_use_id, item);
  const steps: ToolStep[] = [];
  for (const item of items) if (item.type === "tool_use") steps.push({ call: item, result: results.get(item.id) });
  return steps;
}

/** 终端会话：过程段（思考与工具）换成折叠认的步骤；回执用整份时间线配好的那张表。 */
export function processStepsOfChat(items: ChatItem[], results: Map<string, ToolOutcome>): ProcessStep[] {
  const steps: ProcessStep[] = [];
  for (const item of items) {
    if (item.type === "reasoning" || item.type === "reasoning_delta") steps.push({ kind: "thinking", id: item.id, streaming: item.type === "reasoning_delta" });
    else if (item.type === "tool_use") steps.push({ kind: "tool", id: item.id, call: item, result: results.get(item.id) });
  }
  // 「此刻正在想」只看整段最后一条：最后一条是回执（流式思考之后又回来一个回执）就不算在想，和换算前一致。
  const last = steps[steps.length - 1];
  if (last?.kind === "thinking" && last.streaming && items[items.length - 1]?.type !== "reasoning_delta") steps[steps.length - 1] = { ...last, streaming: false };
  return steps;
}
