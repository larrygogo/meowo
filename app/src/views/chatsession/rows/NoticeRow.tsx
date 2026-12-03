import { memo } from "react";
import { journalToChatItems } from "../../../chat/journal";
import { Message } from "../../chat/Message";
import { PlanNote } from "../../chat/PlanPanel";
import type { ToolUseItem } from "../../chat/shared";
import type { RowProps } from "./registry";

/** 提示行：重试、出错、中断、压缩、清空等，分隔条与出错卡沿用 Message 里的样式。 */
export const NoticeRow = memo(function NoticeRow({ item }: RowProps) {
  return <>{journalToChatItems([item]).map((entry) => <Message key={entry.id} item={entry} />)}</>;
});

/** Agent 写的计划：计划卡沿用 PlanNote（底栏「计划」面板读的也是它）。 */
export const PlanRow = memo(function PlanRow({ item }: RowProps) {
  const use = journalToChatItems([item]).find((entry): entry is ToolUseItem => entry.type === "tool_use");
  return use ? <PlanNote item={use} /> : null;
});
