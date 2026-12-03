import { memo } from "react";
import { journalToChatItems } from "../../../chat/journal";
import { Message } from "../../chat/Message";
import type { RowProps } from "./registry";

/** 用户的话、Agent 的回复：气泡沿用现有的 Message（Markdown、复制、时间都在里面）。 */
export const MessageRow = memo(function MessageRow({ item }: RowProps) {
  return <>{journalToChatItems([item]).map((entry) => <Message key={entry.id} item={entry} />)}</>;
});
