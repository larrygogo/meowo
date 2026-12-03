import { memo, useContext } from "react";
import { journalToChatItems } from "../../../chat/journal";
import { Message } from "../../chat/Message";
import { TurnLiveContext } from "../../chat/toolState";
import type { RowProps } from "./registry";

/** 思考过程：块沿用现有的 Message（长的收成预览、可展开）。「思考中」只在这条还在写、且所属回合在跑时成立。 */
export const ThinkingRow = memo(function ThinkingRow({ item }: RowProps) {
  const activity = useContext(TurnLiveContext);
  const writing = item.body.kind === "message" && item.body.state === "running";
  return <>{journalToChatItems([item]).map((entry) => <Message key={entry.id} item={entry} live={writing && activity === "running"} />)}</>;
});
