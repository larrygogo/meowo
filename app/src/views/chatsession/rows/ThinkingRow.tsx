import { memo, useContext } from "react";
import { MessageGuard, ReasoningBlock } from "../../chat/Message";
import { TurnLiveContext } from "../../chat/toolState";
import { journalStamp } from "../journalSteps";
import type { RowProps } from "./registry";

/** 思考过程：思考块和终端会话共用（长的收成一行、可展开）。「思考中」只在这条还在写、且所属回合在跑时成立。 */
export const ThinkingRow = memo(function ThinkingRow({ item }: RowProps) {
  const activity = useContext(TurnLiveContext);
  const body = item.body;
  if (body.kind !== "message" || !body.text.trim()) return null;
  const writing = body.state === "running";
  return (
    <MessageGuard id={item.id} resetText={body.text} fallbackText={body.text}>
      <ReasoningBlock id={item.id} text={body.text} timestamp={journalStamp(item.createdAt)} live={writing && activity === "running"} />
    </MessageGuard>
  );
});
