// 对话会话的时间线投影：日志条目 → 回合 → 片段。只读日志，不经 ChatItem / reduceChatEvents。
// 分法取自 Orca 的 native-chat 时间线（按回合归组、回合里过程与正文分开、回合末汇总改动，MIT）：
// 回合由宿主写的 turn 条目界定（turnId），导入的旧会话没有回合行时按用户消息切开。

import type { JournalBody } from "../../generated/contracts/JournalBody";
import type { JournalItem } from "../../generated/contracts/JournalItem";

export type RequestBody = Extract<JournalBody, { kind: "request" }>;
export type TurnBody = Extract<JournalBody, { kind: "turn" }>;

/** 回合里的一段：相邻的工具、改动、思考归成一段过程，正文、计划、提示行、请求各自成段。 */
export type Segment =
  | { kind: "user"; item: JournalItem }
  | { kind: "process"; items: JournalItem[] }
  | { kind: "text"; item: JournalItem }
  | { kind: "plan"; item: JournalItem }
  | { kind: "notice"; item: JournalItem }
  | { kind: "request"; item: JournalItem };

export type TurnView = {
  /** 回合 id（宿主写的 turnId）；导入的旧条目没有回合时用这一组第一条的 id。 */
  key: string;
  turn: TurnBody | null;
  /** 这一回合的全部内容条目（不含回合行本身），按日志顺序。 */
  items: JournalItem[];
  segments: Segment[];
  running: boolean;
};

function segmentKind(item: JournalItem): Segment["kind"] | "skip" {
  const body = item.body;
  switch (body.kind) {
    case "message":
      if (!body.text.trim()) return "skip";
      return body.role === "user" ? "user" : body.role === "assistant" ? "text" : "process";
    case "tool_call":
    case "diff":
      return "process";
    case "status":
      if (body.presentation === "compacting") return "skip";
      return body.presentation === "plan" ? "plan" : "notice";
    case "request":
      return "request";
    case "turn":
      return "skip";
  }
}

export function segmentsOf(items: JournalItem[]): Segment[] {
  const out: Segment[] = [];
  for (const item of items) {
    const kind = segmentKind(item);
    if (kind === "skip") continue;
    if (kind === "process") {
      const last = out[out.length - 1];
      if (last?.kind === "process") last.items.push(item);
      else out.push({ kind: "process", items: [item] });
    } else {
      out.push({ kind, item });
    }
  }
  return out;
}

/**
 * 按回合归组。有 turnId 的按 turnId；没有的（导入的旧会话）接在前一组后面，遇到用户消息另起一组。
 * 回合的先后按它第一条出现的位置。
 */
export function projectTurns(list: JournalItem[]): TurnView[] {
  const turns: TurnView[] = [];
  const byId = new Map<string, TurnView>();
  let loose: TurnView | null = null;
  for (const item of list) {
    if (item.body.kind === "turn") {
      const id = item.body.turnId;
      let view = byId.get(id);
      if (!view) {
        view = { key: id, turn: null, items: [], segments: [], running: false };
        byId.set(id, view);
        turns.push(view);
      }
      view.turn = item.body;
      continue;
    }
    if (item.turnId) {
      let view = byId.get(item.turnId);
      if (!view) {
        view = { key: item.turnId, turn: null, items: [], segments: [], running: false };
        byId.set(item.turnId, view);
        turns.push(view);
      }
      view.items.push(item);
      loose = null;
      continue;
    }
    const startsTurn = item.body.kind === "message" && item.body.role === "user";
    if (!loose || startsTurn) {
      loose = { key: item.id, turn: null, items: [], segments: [], running: false };
      turns.push(loose);
    }
    loose.items.push(item);
  }
  for (const view of turns) {
    view.segments = segmentsOf(view.items);
    view.running = view.turn?.state === "running";
  }
  return turns.filter((view) => view.segments.length > 0 || view.running);
}

/** 整个回合的正文，回合页脚的「复制」用。 */
export function turnCopyText(turn: TurnView): string {
  return turn.items
    .flatMap((item) => (item.body.kind === "message" && item.body.role === "assistant" && item.body.text.trim() ? [item.body.text] : []))
    .join("\n\n");
}

/** 回合用了多久：回合行记的起止；没有就从第一条到最后一条。 */
export function turnDurationMs(turn: TurnView): number | null {
  const start = turn.turn?.startedAt ?? turn.items[0]?.createdAt;
  const end = turn.turn?.completedAt ?? turn.items[turn.items.length - 1]?.updatedAt;
  return start != null && end != null ? Math.max(0, end - start) : null;
}

/** 回合最后一段正文所在的片段下标；没有正文返回 -1。回合级折叠从这里切开：之前是过程，之后是回答。 */
export function lastTextIndex(segments: Segment[]): number {
  for (let i = segments.length - 1; i >= 0; i -= 1) if (segments[i].kind === "text") return i;
  return -1;
}

/** 日志里还在等人作答的请求（时间线上画成可作答的卡）。 */
export function pendingRequests(list: JournalItem[]): JournalItem[] {
  return list.filter((item) => item.body.kind === "request" && item.body.state === "pending");
}

/** 等待作答的卡出不出：日志说这条请求已经答过、撤回（包括在手机上答掉的），卡立刻收，不等活请求那边轮询。
 *  日志里还没有这条（写库失败、推送未到）时照活请求出卡：Agent 在等，卡不能因为日志缺一条就永远不出
 * （redteam-8 N5）。没有日志的会话（终端会话）不受影响。 */
export function journalAdmits(list: JournalItem[] | null, requestId: string | null | undefined): boolean {
  if (!list || !requestId) return true;
  const known = list.find((item) => item.body.kind === "request" && item.body.requestId === requestId);
  return !known || (known.body.kind === "request" && known.body.state === "pending");
}
