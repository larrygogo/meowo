// 一个回合：片段逐个交给行注册表画；相邻的多个工具/思考收成一段可折叠的过程；回合结束后挂上回合尾部
// （tails.tsx），开了「消息自动折叠」时把最终回答之前的过程整个收起。回合层不认识具体条目种类。

import { Fragment, memo, type ReactNode } from "react";
import type { JournalItem } from "../../../generated/contracts/JournalItem";
import { ReplyFold, TurnFold } from "../../chat/TurnFold";
import { isImageMessage } from "../../chat/imageTools";
import type { ProcessStep } from "../../chat/toolSteps";
import { TurnLiveContext, type TurnActivity } from "../../chat/toolState";
import { deliveredKind, isAskTool, LiftedStub, sortDeliverables, type DeliverableKind } from "../../chat/turnOutputs";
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
  const done = !turn.running;
  const answerAt = answerIndex(turn);
  // 回合结束后挪到别处显示的卡片（见 turnOutputs.tsx）：交付卡挪到回答下面，提问回执留在折叠外面；
  // 原位换成一行记录。还在跑时一律原位显示。
  const lifted = new Map<string, { kind: "deliver"; rank: DeliverableKind } | { kind: "ask" }>();
  if (done) {
    for (const segment of turn.segments) {
      if (segment.kind !== "process") continue;
      for (const item of segment.items) {
        const step = journalToolStep(item);
        if (!step || step.call.subagent) continue;
        const rank = deliveredKind(step.call, step.result);
        if (rank) lifted.set(item.id, { kind: "deliver", rank });
        else if (isAskTool(step.call)) lifted.set(item.id, { kind: "ask" });
      }
    }
  }
  const rowFor = (item: JournalItem): ReactNode => {
    if (!lifted.has(item.id)) return renderRow(item);
    const step = journalToolStep(item);
    return step ? <LiftedStub item={step.call} result={step.result} /> : null;
  };
  // 每个节点记下能不能收进回合折叠：提问（答过的提问请求、方案卡、表单）和紧挨在它前面引出它的那段话不收。
  type Entry = { node: ReactNode; keep: boolean; segment: number };
  const entries: Entry[] = [];
  const delivered: { node: ReactNode; rank: DeliverableKind }[] = [];
  let foldEnd = -1;
  let foldStart = -1;
  turn.segments.forEach((segment, index) => {
    if (index === answerAt) foldEnd = entries.length;
    if (foldStart < 0 && segment.kind !== "user") foldStart = entries.length;
    if (segment.kind === "process") {
      entries.push({ node: <ProcessSegment key={`p-${segment.items[0].id}`} items={segment.items} activity={activity} renderRow={rowFor} />, keep: false, segment: index });
      for (const item of segment.items) {
        const lift = lifted.get(item.id);
        if (lift?.kind === "deliver") delivered.push({ node: <Fragment key={`lift-${item.id}`}>{renderRow(item)}</Fragment>, rank: lift.rank });
        else if (lift?.kind === "ask") entries.push({ node: <Fragment key={`lift-${item.id}`}>{renderRow(item)}</Fragment>, keep: true, segment: index });
      }
    } else {
      entries.push({ node: <Fragment key={segment.item.id}>{renderRow(segment.item)}</Fragment>, keep: askedHere(segment), segment: index });
    }
  });
  // 引出提问的话：提问前面最近的一段正文（中间只隔着过程）。
  for (const asked of entries.filter((entry) => entry.keep)) {
    for (let back = asked.segment - 1; back >= 0; back -= 1) {
      const kind = turn.segments[back].kind;
      if (kind === "text") {
        for (const entry of entries) if (entry.segment === back) entry.keep = true;
        break;
      }
      if (kind !== "process") break;
    }
  }
  // 前面几段话里留在外面的：连着说的、被思考切开的回答（规则见 keptTexts）。放在提问之后标：它们不是提问，
  // 不往前找引子。
  const kept = keptTexts(turn.segments, answerAt);
  for (const entry of entries) if (kept.has(entry.segment)) entry.keep = true;
  const tails = done ? turnTails.map(({ key, Component }) => <Component key={key} turn={turn} />) : [];
  const cards = sortDeliverables(delivered, (entry) => entry.rank).map((entry) => entry.node);
  // 交付卡排在回答后面；没有回答的回合排在最后，交付卡就是这一回合的结果。
  const answerEntry = foldEnd >= 0 ? foldEnd : -1;
  const placeCards = (list: ReactNode[], afterIndex: number): ReactNode[] =>
    afterIndex < 0 ? [...list, ...cards] : [...list.slice(0, afterIndex + 1), ...cards, ...list.slice(afterIndex + 1)];
  // 回合级折叠：已结束、回答之前确实有过程。没有回答但交了东西的回合整段收起，只留交付卡。用户的话留在外面。
  const cut = foldEnd >= 0 ? foldEnd : cards.length > 0 ? entries.length : -1;
  let body: ReactNode[];
  if (foldTurns && done && foldStart >= 0 && cut > foldStart) {
    const inside = entries.slice(foldStart, cut);
    const kept = inside.filter((entry) => entry.keep).map((entry) => entry.node);
    const folded = inside.filter((entry) => !entry.keep).map((entry) => entry.node);
    const head = entries.slice(0, foldStart).map((entry) => entry.node);
    const rest = entries.slice(cut).map((entry) => entry.node);
    const fold = folded.length > 0
      ? [<ReplyFold key="reply-fold" id={turn.key} durationMs={turnDurationMs(turn)}>{folded}</ReplyFold>]
      : [];
    const before = [...head, ...fold, ...kept];
    body = placeCards([...before, ...rest], foldEnd >= 0 ? before.length : -1);
  } else {
    body = placeCards(entries.map((entry) => entry.node), answerEntry >= 0 ? answerEntry : -1);
  }
  return <TurnLiveContext.Provider value={turn.running ? activity : "idle"}>{body}{tails}</TurnLiveContext.Provider>;
}, sameTurn);

/**
 * 回答之前的哪几段话不收进回合折叠（规则同 Orca native-chat 的 nativeChatTurnAnswerRows，MIT）：
 * 后面紧跟着干活（过程里有工具）的那段是旁白，收起；紧接着又说了一段（中间没干活）的留着；
 * 被思考切开的，后半段留着前半段才留着。从后往前推，回答本身算留着。原先除最后一段外一律收起，
 * 回答被思考切成两半时前半截折了进去（2026-12-04 用户：「怎么还会把正文折叠」）。
 */
export function keptTexts(segments: TurnView["segments"], answerAt: number): Set<number> {
  const kept = new Set<number>();
  if (answerAt < 0) return kept;
  for (let i = answerAt - 1; i >= 0; i -= 1) {
    if (segments[i].kind !== "text") continue;
    let thought = false;
    let target = -1;
    for (let j = i + 1; j < segments.length; j += 1) {
      const segment = segments[j];
      if (segment.kind === "process" && segment.items.every(isThought)) { thought = true; continue; }
      if (segment.kind === "text") target = j;
      break;
    }
    if (target >= 0 && (!thought || target === answerAt || kept.has(target))) kept.add(i);
  }
  return kept;
}

function isThought(item: JournalItem): boolean {
  return item.body.kind === "message" && item.body.role === "reasoning";
}

/** 答过的提问请求：回执不跟过程一起折叠。审批记录照旧收进去（一行记录，读过程时再看）。 */
function askedHere(segment: TurnView["segments"][number]): boolean {
  return segment.kind === "request" && segment.item.body.kind === "request"
    && segment.item.body.requestKind === "question" && segment.item.body.state !== "pending";
}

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
