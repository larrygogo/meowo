// 一个回合：片段逐个交给行注册表画；相邻的多个工具/思考收成一段可折叠的过程；回合结束后挂上回合尾部
// （tails.tsx），开了 foldTurns 时把最终回答之前的过程整个收起。回合层不认识具体条目种类。

import { Fragment, memo, type ReactNode } from "react";
import type { JournalItem } from "../../../generated/contracts/JournalItem";
import { ReplyFold, TurnFold } from "../../chat/TurnFold";
import { isImageMessage } from "../../chat/imageTools";
import type { ProcessStep } from "../../chat/toolSteps";
import { TurnLiveContext, type TurnActivity } from "../../chat/toolState";
import { deliveredKind, isAskTool, isNativeAskTool, sortDeliverables, type DeliverableKind } from "../../chat/turnOutputs";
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
  // 每个节点记下回合折叠收起时露不露出来：fold 收起；keep 露出（回答、提问回执和引出它的话、子任务、计划、
  // 提示行）；card 是交付卡，收起时排到回答下面。展开时全部按原顺序画。
  // 过程片段里的交付卡、提问、子任务从过程块里拆出来单独成行（和终端会话一样，它们不是工作过程）：
  // 留在过程块里的话，过程块一收起它们就跟着看不见了。
  type Mode = "fold" | "keep" | "card";
  // ids：这个节点画的条目，收起时用来认「新消息」分隔线该不该画在折叠栏上方（newRows.tsx）。
  type Entry = { node: ReactNode; mode: Mode; segment: number; ids: string[]; ask?: boolean; rank?: DeliverableKind };
  const entries: Entry[] = [];
  let foldStart = -1;
  // 有提问请求记录时，回执由请求那一行画（问了什么、你答了什么），发起这次提问的内置提问工具行不再画，
  // 不然同一个问题上下各出现一次（2026-12-04 用户截图）。按语义（isNativeAskTool）去重，兼容各家提问工具名
  // （AskUserQuestion / ask_question / ask_user_question / question 等），不再只认 Claude 名字。
  // Meowo 自己的方案卡、小表单没有请求记录，照旧画。
  const hasQuestionRequest = turn.segments.some((segment) =>
    segment.kind === "request" && segment.item.body.kind === "request" && segment.item.body.requestKind === "question");
  turn.segments.forEach((segment, index) => {
    if (foldStart < 0 && segment.kind !== "user") foldStart = entries.length;
    if (segment.kind === "process") {
      let run: JournalItem[] = [];
      const flush = () => {
        if (run.length === 0) return;
        entries.push({ node: <ProcessSegment key={`p-${run[0].id}`} items={run} activity={activity} renderRow={renderRow} />, mode: "fold", segment: index, ids: run.map((entry) => entry.id) });
        run = [];
      };
      for (const item of segment.items) {
        const step = journalToolStep(item);
        const rank = step && !step.call.subagent && done ? deliveredKind(step.call, step.result) : null;
        const ask = !!step && !step.call.subagent && isAskTool(step.call);
        if (ask && hasQuestionRequest && isNativeAskTool(step.call)) continue;
        const delegated = !!step?.call.subagent;
        if (!rank && !ask && !delegated && !(step && isImageMessage(step.call))) {
          run.push(item);
          continue;
        }
        flush();
        const node = <Fragment key={`own-${item.id}`}>{renderRow(item)}</Fragment>;
        entries.push(rank ? { node, mode: "card", segment: index, ids: [item.id], rank } : { node, mode: ask || delegated ? "keep" : "fold", segment: index, ids: [item.id], ask });
      }
      flush();
    } else {
      const keep = index === answerAt || segment.kind === "plan" || segment.kind === "notice" || askedHere(segment);
      entries.push({ node: <Fragment key={segment.item.id}>{renderRow(segment.item)}</Fragment>, mode: keep ? "keep" : "fold", segment: index, ids: [segment.item.id], ask: askedHere(segment) });
    }
  });
  // 引出提问的话：提问前面最近的一段正文（中间只隔着过程）。
  for (const asked of entries.filter((entry) => entry.ask)) {
    for (let back = asked.segment - 1; back >= 0; back -= 1) {
      const kind = turn.segments[back].kind;
      if (kind === "text") {
        for (const entry of entries) if (entry.segment === back) entry.mode = "keep";
        break;
      }
      if (kind !== "process") break;
    }
  }
  // 前面几段话里留在外面的：连着说的、被思考切开的回答（规则见 keptTexts）。
  const kept = keptTexts(turn.segments, answerAt);
  for (const entry of entries) if (kept.has(entry.segment) && turn.segments[entry.segment].kind === "text") entry.mode = "keep";
  const tails = done ? turnTails.map(({ key, Component }) => <Component key={key} turn={turn} />) : [];
  let body: ReactNode[];
  const inside = foldStart >= 0 ? entries.slice(foldStart) : [];
  // 回合级折叠：已结束、确实有要收的。只干活没说话的回合也收（原先要有回答或交付卡）：一串命令铺开占半屏，
  // 收成「用时 …」一行（Orca native-chat 的 nativeChatTurnFold 同理，MIT）。用户的话留在外面。
  if (foldTurns && done && inside.some((entry) => entry.mode === "fold")) {
    const head = entries.slice(0, foldStart).map((entry) => entry.node);
    const shown = inside.filter((entry) => entry.mode === "keep");
    const cards = sortDeliverables(inside.filter((entry) => entry.mode === "card"), (entry) => entry.rank!).map((entry) => entry.node);
    // 交付卡排在回答后面；没有回答的回合排在最后，交付卡就是这一回合的结果。
    const answer = shown.findIndex((entry) => entry.segment === answerAt);
    const outside = answer < 0
      ? [...shown.map((entry) => entry.node), ...cards]
      : [...shown.slice(0, answer + 1).map((entry) => entry.node), ...cards, ...shown.slice(answer + 1).map((entry) => entry.node)];
    const markIds = inside.filter((entry) => entry.mode === "fold").flatMap((entry) => entry.ids);
    body = [...head, <ReplyFold key="reply-fold" id={turn.key} durationMs={turnDurationMs(turn)} outside={outside} markIds={markIds}>{inside.map((entry) => entry.node)}</ReplyFold>];
  } else {
    body = entries.map((entry) => entry.node);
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
