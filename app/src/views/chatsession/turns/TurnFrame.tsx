// 一个回合：片段逐个交给行注册表画；相邻的多个工具/思考收成一段可折叠的过程；回合结束后挂上回合尾部
// （tails.tsx），开了「消息自动折叠」时把最终回答之前的过程整个收起。回合层不认识具体条目种类。

import { Fragment, memo, type ReactNode } from "react";
import type { JournalItem } from "../../../generated/contracts/JournalItem";
import { ReplyFold, TurnFold } from "../../chat/TurnFold";
import { isImageMessage } from "../../chat/imageTools";
import type { ProcessStep } from "../../chat/toolSteps";
import { TurnLiveContext, type TurnActivity } from "../../chat/toolState";
import { journalProcessStep, journalToolStep } from "../journalSteps";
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
  const answerAt = answerIndex(turn);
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
  const rows = flatRows(items, renderRow);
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

/** 回合的「答案」：最后一段回答；没有回答、以报错收尾的回合，答案就是那条报错——过程照样收进回合栏，
 *  报错留在外面（失败回合停在错误上，做法取自 Orca native-chat 的 native-chat-turn-fold，MIT）。 */
function answerIndex(turn: TurnView): number {
  const text = lastTextIndex(turn.segments);
  if (text >= 0) return text;
  for (let i = turn.segments.length - 1; i >= 0; i -= 1) {
    const segment = turn.segments[i];
    if (segment.kind === "notice" && segment.item.body.kind === "status" && segment.item.body.presentation === "error") return i;
  }
  return -1;
}

/** 相邻的工具行装进同一个平铺容器（.chat-flat-steps），和终端会话一样一行到底；思考、子任务块不进。
 *  单独一条工具原先直接画在时间线上，落到通用的 .chat-tool 样式：会换行、比正文多缩进一截，
 *  长命令折成「运行」「命令」「箭头」三行（2026-12-03 reverse-bot-gui 实拍）。 */
function flatRows(items: JournalItem[], renderRow: (item: JournalItem) => ReactNode): ReactNode[] {
  const out: ReactNode[] = [];
  let run: JournalItem[] = [];
  const flush = () => {
    if (run.length === 0) return;
    out.push(<div className="chat-flat-steps" key={`flat-${run[0].id}`}>{run.map((item) => <Fragment key={item.id}>{renderRow(item)}</Fragment>)}</div>);
    run = [];
  };
  for (const item of items) {
    const step = journalToolStep(item);
    if (step && !step.call.subagent) {
      run.push(item);
      continue;
    }
    flush();
    out.push(<Fragment key={item.id}>{renderRow(item)}</Fragment>);
  }
  flush();
  return out;
}
