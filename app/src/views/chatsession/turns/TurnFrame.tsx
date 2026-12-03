// 一个回合：片段逐个交给行注册表画；相邻的多个工具/思考收成一段可折叠的过程；回合结束后挂上回合尾部
// （tails.tsx），开了「消息自动折叠」时把最终回答之前的过程整个收起。回合层不认识具体条目种类。

import { Fragment, memo, type ReactNode } from "react";
import type { JournalItem } from "../../../generated/contracts/JournalItem";
import { ReplyFold, TurnFold } from "../../chat/TurnFold";
import { isImageMessage } from "../../chat/imageTools";
import type { ProcessStep } from "../../chat/toolSteps";
import { TurnLiveContext, type TurnActivity } from "../../chat/toolState";
import { journalProcessStep } from "../journalSteps";
import { lastTextIndex, turnDurationMs, type TurnView } from "../projection";
import type { RowRegistry } from "../rows/registry";
import { turnTails } from "./tails";

type Props = {
  sessionId: number;
  turn: TurnView;
  activity: TurnActivity;
  foldTurns: boolean;
  rows: RowRegistry;
  renderRow: (item: JournalItem) => ReactNode;
};

/** 回合内容没变（日志副本只替换改过的条目）就不重画：流式时只重画在跑的那一回合。 */
function sameTurn(a: Props, b: Props): boolean {
  if (a.activity !== b.activity || a.foldTurns !== b.foldTurns || a.rows !== b.rows || a.sessionId !== b.sessionId) return false;
  if (a.renderRow !== b.renderRow || a.turn.running !== b.turn.running || a.turn.turn !== b.turn.turn) return false;
  return a.turn.items.length === b.turn.items.length && a.turn.items.every((item, i) => item === b.turn.items[i]);
}

export const TurnFrame = memo(function TurnFrame({ turn, activity, foldTurns, renderRow }: Props) {
  const nodes: ReactNode[] = [];
  const answerAt = lastTextIndex(turn.segments);
  let foldEnd = -1;
  let foldStart = -1;
  turn.segments.forEach((segment, index) => {
    if (index === answerAt) foldEnd = nodes.length;
    if (foldStart < 0 && segment.kind !== "user") foldStart = nodes.length;
    if (segment.kind === "process") nodes.push(<ProcessSegment key={`p-${segment.items[0].id}`} items={segment.items} activity={activity} renderRow={renderRow} />);
    else nodes.push(<Fragment key={segment.item.id}>{renderRow(segment.item)}</Fragment>);
  });
  const done = !turn.running;
  const tails = done ? turnTails.map(({ key, Component }) => <Component key={key} turn={turn} />) : [];
  // 回合级折叠：已结束、有最终回答、回答之前确实有过程。用户的话留在外面。
  const body = foldTurns && done && foldStart >= 0 && foldEnd > foldStart
    ? [
      ...nodes.slice(0, foldStart),
      <ReplyFold key="reply-fold" id={turn.key} durationMs={turnDurationMs(turn)}>{nodes.slice(foldStart, foldEnd)}</ReplyFold>,
      ...nodes.slice(foldEnd),
    ]
    : nodes;
  return <TurnLiveContext.Provider value={turn.running ? activity : "idle"}>{body}{tails}</TurnLiveContext.Provider>;
}, sameTurn);

/** 相邻的工具与思考：两样以上收成一段（摘要写做了什么、用了多久，在跑时展开），一样就直接画。 */
function ProcessSegment({ items, activity, renderRow }: { items: JournalItem[]; activity: TurnActivity; renderRow: (item: JournalItem) => ReactNode }) {
  const rows = items.map((item) => <Fragment key={item.id}>{renderRow(item)}</Fragment>);
  // 摘要要数工具、配回执：每条条目直接换成折叠认的一步（思考或带回执的工具）。发来的图片按正文算，不进过程。
  const steps = items.flatMap((item): ProcessStep[] => {
    const step = journalProcessStep(item);
    return step && !(step.kind === "tool" && isImageMessage(step.call)) ? [step] : [];
  });
  if (steps.length <= 1) return <>{rows}</>;
  const first = items[0].createdAt;
  const last = items[items.length - 1].updatedAt;
  return (
    <TurnFold id={items[0].id} steps={steps} durationMs={Math.max(0, last - first) || null} activity={activity}>
      {rows}
    </TurnFold>
  );
}
