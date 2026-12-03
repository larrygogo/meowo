import { memo } from "react";
import { journalToChatItems } from "../../../chat/journal";
import { collectSubagentReceipts } from "../../../chat/reducer";
import { SubagentBlock } from "../../chat/SubagentBlock";
import { ToolActivity } from "../../chat/ToolActivity";
import { isSubagentDelegation, type ToolResultItem, type ToolUseItem } from "../../chat/shared";
import type { RowProps } from "./registry";

/**
 * 工具调用与改动：一条日志条目就是一张卡（调用和结果在同一条里）。卡体沿用现有的 ToolActivity
 * （命令、读写文件、改动带行号的 diff 都在里面）；派子代理的画成子任务块。在跑还是已结束由时间线
 * 按所属回合给（TurnLiveContext）。
 */
export const ToolRow = memo(function ToolRow({ item, sessionId }: RowProps) {
  const chat = journalToChatItems([item]);
  const use = chat.find((entry): entry is ToolUseItem => entry.type === "tool_use");
  if (!use) return null;
  const result = chat.find((entry): entry is ToolResultItem => entry.type === "tool_result");
  const receipts = collectSubagentReceipts(chat);
  if (isSubagentDelegation(use, receipts.outcomes)) {
    return <SubagentBlock sessionId={sessionId} item={use} outcome={receipts.outcomes.get(use.id)}
      settled={receipts.settledAt.has(use.id)} finishedAt={receipts.finishedTs.get(use.id) ?? null} />;
  }
  return <ToolActivity item={use} result={result} />;
});
