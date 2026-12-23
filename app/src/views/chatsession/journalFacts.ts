// 对话会话页面级功能要的数据，直接从日志条目读：未读计数、「有没有输出」、最后一条用户消息的时刻、
// ↑ 取回的历史、用户消息导航、运行条上在跑的工具、停靠栏（任务清单、计划、子代理）、外壳用的 PR 链接、
// 改过的文件、命令文本、本机地址。终端会话那边照旧从 ChatItem 算（各自的原函数），这里不经 ChatItem。
//
// 和终端会话那份的差别都来自日志本身：每条调用已经带着最终状态（宿主收场时写定），不用再拿回执去配；
// 子代理有真实的开始、结束时刻（createdAt / updatedAt），不像换成 ChatItem 后调用与回执同一时刻。
// journalFacts.test.ts 在同一份内容上逐项对比两边，不一致的地方在那里写明为什么日志侧对。

import type { JournalItem } from "../../generated/contracts/JournalItem";
import type { Dict } from "../../i18n/zh";
import { isHandover } from "../../chat/journal";
import { buildStepTodos, type TaskUpdateCache } from "../../chat/transcriptTodos";
import type { ConversationLine } from "../chat/exportMarkdown";
import type { UnseenKind } from "../chat/unseen";
import type { DockFacts } from "../chat/DockWork";
import { isPlanNote } from "../chat/imageTools";
import { promptRecallText } from "../chat/promptRecall";
import { liveCallActivity } from "../chat/RunningBar";
import type { BackgroundTask } from "../chat/TasksPanel";
import type { SessionLive } from "../chat/toolState";
import type { ToolStep } from "../chat/toolSteps";
import { userNavEntry, type UserNavEntry } from "../chat/UserMessageNav";
import { journalStamp, journalToolStep } from "./journalSteps";

type UserMessage = { id: string; text: string; createdAt: number };

/** 有正文的用户消息（时间线画成气泡的那些），按出现顺序。 */
export function journalUserMessages(list: readonly JournalItem[]): UserMessage[] {
  const out: UserMessage[] = [];
  for (const item of list) {
    const body = item.body;
    if (body.kind === "message" && body.role === "user" && body.text.trim()) out.push({ id: item.id, text: body.text, createdAt: item.createdAt });
  }
  return out;
}

/** ↑ 取回的历史：每条用户消息召回成要再编辑的正文（规则与终端会话共用 promptRecallText）。 */
export function journalPromptHistory(list: readonly JournalItem[]): string[] {
  return journalUserMessages(list).flatMap((message) => {
    const text = promptRecallText(message.text);
    return text ? [text] : [];
  });
}

/** 未读计数的口径：用户的话、Agent 的回复、出错卡（同 unseenKind；连着的 Agent 正文合算一条，见 chat/unseen.ts）。 */
export function journalUnseenKind(item: JournalItem): UnseenKind | null {
  const body = item.body;
  if (body.kind === "message") {
    if (body.role === "reasoning" || !body.text.trim()) return null;
    return body.role === "user" ? "user" : "agent";
  }
  return body.kind === "status" && body.presentation === "error" ? "error" : null;
}

/** 有几条人能认出来的消息（判断「有没有内容」用）。 */
export function journalContentCount(list: readonly JournalItem[]): number {
  let n = 0;
  for (const item of list) if (journalUnseenKind(item) !== null) n += 1;
  return n;
}

/** 时间线上这一条画成什么：用户的话、提示行（不算输出）、算输出的内容，或者什么都不画。 */
function shownAs(item: JournalItem): "user" | "meta" | "output" | null {
  const body = item.body;
  switch (body.kind) {
    case "message":
      if (!body.text.trim()) return null;
      return body.role === "user" ? "user" : "output";
    case "tool_call":
    case "diff":
      return "output";
    case "status":
      if (body.presentation === "error" || body.presentation === "plan") return "output";
      if (isHandover(body.presentation) || ["compaction", "interrupted", "retry", "clear", "engine-switched"].includes(body.presentation)) return "meta";
      return body.text || body.label ? "meta" : null;
    case "request":
      return body.state === "pending" ? null : "meta";
    case "turn":
      return null;
  }
}

/** 最后一条用户消息之后有没有出过内容（提示行不算）。运行条据此在「等模型」和「在干活」之间换说法。 */
export function journalHasOutput(list: readonly JournalItem[]): boolean {
  for (let index = list.length - 1; index >= 0; index -= 1) {
    const shown = shownAs(list[index]);
    if (shown === "user") return false;
    if (shown === "output") return true;
  }
  return false;
}

/** 最后一条用户消息的时刻（毫秒）；没有为 null。 */
export function journalLastUserAt(list: readonly JournalItem[]): number | null {
  const users = journalUserMessages(list);
  return users.length > 0 ? users[users.length - 1].createdAt : null;
}

/**
 * 当前运行中回合的开始时刻（毫秒）；没有在跑的回合行时退回最后一条用户消息的时刻。
 * 长回合超过首屏 200 条分页时，用户消息已被裁出首屏，而后端会在 `JournalBatch.turns` 里
 * 补回被裁掉的回合行（含 `startedAt`），优先用它能避免每次进入会话计时都从 0 开始（2026-12-17）。
 */
export function journalTurnStartedAt(list: readonly JournalItem[]): number | null {
  for (let index = list.length - 1; index >= 0; index -= 1) {
    const item = list[index];
    if (item.body.kind !== "turn") continue;
    if (item.body.state === "running") return item.body.startedAt ?? item.createdAt;
    break;
  }
  return journalLastUserAt(list);
}

/** 用户消息导航。新时间线每条用户消息各有锚点（不像终端会话把连续纯图消息并成一组），所以逐条列。 */
export function journalNavEntries(list: readonly JournalItem[]): UserNavEntry[] {
  return journalUserMessages(list).flatMap((message) => {
    const entry = userNavEntry(message.id, message.text);
    return entry ? [entry] : [];
  });
}

/** 压缩被打断时可能只收到回合结束。只看最后一回合，长回合的首行可能还在上一页。 */
export function journalCompacting(list: readonly JournalItem[]): boolean {
  let pending: JournalItem | undefined;
  for (let index = list.length - 1; index >= 0; index -= 1) {
    const item = list[index];
    const body = item.body;
    if (body.kind === "turn") return body.state === "running" && pending?.turnId === body.turnId;
    if (pending || body.kind !== "status") continue;
    if (body.presentation === "compacting") pending = item;
    // 旧版 Codex 的 thread/compacted 单独写一条完成记录。
    if (isHandover(body.presentation) || body.presentation === "compaction" || body.presentation === "interrupted" || body.presentation === "error") return false;
  }
  return pending !== undefined;
}

/** 正在跑的回合里，最后一条还没收场的工具调用怎么写在运行条上；没有在跑的回合或没有在跑的调用为 null。 */
export function journalLiveTool(list: readonly JournalItem[], t: Dict): { text: string; tip: string | undefined } | null {
  let turnId: string | null = null;
  for (let index = list.length - 1; index >= 0; index -= 1) {
    const body = list[index].body;
    if (body.kind !== "turn") continue;
    if (body.state === "running") turnId = body.turnId;
    break;
  }
  if (!turnId) return null;
  for (let index = list.length - 1; index >= 0; index -= 1) {
    const item = list[index];
    if (item.turnId !== turnId) continue;
    const step = journalToolStep(item);
    if (step && !step.result) return liveCallActivity(step.call, t);
  }
  return null;
}

/** 这条会话里的工具调用，带着各自在时间线里的位置。 */
function stepsWithPosition(list: readonly JournalItem[]): { item: JournalItem; at: number; call: ToolStep["call"]; result: ToolStep["result"] }[] {
  const out: { item: JournalItem; at: number; call: ToolStep["call"]; result: ToolStep["result"] }[] = [];
  list.forEach((item, at) => {
    const step = journalToolStep(item);
    if (step) out.push({ item, at, ...step });
  });
  return out;
}

/** 在跑的回合（日志里回合行的状态）。 */
function runningTurns(list: readonly JournalItem[]): Set<string> {
  const out = new Set<string>();
  for (const item of list) {
    const body = item.body;
    if (body.kind === "turn" && body.state === "running") out.add(body.turnId);
  }
  return out;
}

/**
 * 停靠栏的数据。
 * - 任务清单：Claude 的 TaskCreate / TaskUpdate，规则同终端会话（buildStepTodos）。
 * - 计划：最近一份计划正文；日志里的计划都是 Agent 自己更新的（update_plan），没有审批这回事。
 * - 子代理：派子代理的调用（toolKind agent）。还没收场的，所在回合在跑且会话不是空闲才算在跑，否则是已中断；
 *   收场的按状态算完成 / 失败 / 已中断，时长用条目自己的开始、结束时刻。
 * - 后台命令：转到后台、结局还没到的调用（后端标了 background，回执是启动回执）。会话进程还活着就是在跑，
 *   没了就是已中断；结局通知回来、条目定稿后它就是一条普通命令，不再列（2026-12-05 手机实拍：停靠栏没有它）。
 */
export function journalDockFacts(list: readonly JournalItem[], live: SessionLive, cache: TaskUpdateCache): DockFacts {
  const steps = stepsWithPosition(list);
  let lastUserAt = -1;
  list.forEach((item, index) => { if (shownAs(item) === "user") lastUserAt = index; });
  const todos = buildStepTodos(steps, lastUserAt, cache);

  let plan: string | null = null;
  let planReviewed = true;
  for (let index = steps.length - 1; index >= 0; index -= 1) {
    const call = steps[index].call;
    if (!call.plan?.trim()) continue;
    plan = call.plan;
    planReviewed = !isPlanNote(call);
    break;
  }

  const running = runningTurns(list);
  const subagents: BackgroundTask[] = [];
  const bash: BackgroundTask[] = [];
  for (const { item, call, result } of steps) {
    if (result?.background && !call.subagent) {
      const command = call.detail?.kind === "command" ? call.detail.command : call.summary;
      const description = call.detail?.kind === "command" ? call.detail.description?.trim() : null;
      bash.push({
        id: call.id,
        name: description || `$ ${command}`,
        meta: description ? `$ ${command}` : null,
        state: live.alive ? "run" : "stop",
        startedAt: item.createdAt,
        durationMs: null,
        sortKey: journalStamp(item.createdAt),
      });
      continue;
    }
    if (!call.subagent) continue;
    const outcome = result?.subagent;
    const state: BackgroundTask["state"] = !result
      ? (live.activity !== "idle" && !!item.turnId && running.has(item.turnId) ? "run" : "stop")
      // 后台子代理：启动回执已到、结局还没来（outcomeOf 记成 running）。回合可能早结束了，只要会话进程
      // 还活着就算在跑；此前一律落到 done，面板显示「已完成 0 秒」（2026-12-04 用户手机截图）。
      : (outcome?.running ?? 0) > 0 ? (live.alive ? "run" : "stop")
      : outcome?.interrupted ? "stop"
      : (outcome?.failed ?? 0) > 0 ? "fail" : "done";
    const finished = state !== "run" && !!result;
    subagents.push({
      id: call.id,
      name: call.subagent.description?.trim() || call.summary.trim(),
      meta: null,
      state,
      startedAt: item.createdAt,
      probeId: call.id,
      backgroundRunning: false,
      durationMs: finished && item.updatedAt >= item.createdAt ? item.updatedAt - item.createdAt : null,
      sortKey: journalStamp(finished ? item.updatedAt : item.createdAt),
    });
  }
  return { todos, backgroundTasks: { bash, subagents }, plan, planReviewed };
}

/** 外壳用的工具调用（PR 链接、改过的文件、命令文本），按出现顺序。 */
export function journalCalls(list: readonly JournalItem[]): ToolStep[] {
  return stepsWithPosition(list).map(({ call, result }) => ({ call, result }));
}

/** 浏览器起始页建议地址要扫的文本：最近 200 条里用户的话、回复和工具输出（同终端会话的口径）。 */
export function journalRecentTexts(list: readonly JournalItem[]): string[] {
  const texts: string[] = [];
  for (const item of list.slice(-200)) {
    const body = item.body;
    if (body.kind === "message" && body.role !== "reasoning" && body.text.trim()) texts.push(body.text);
    else if (body.kind === "tool_call" && body.state !== "running") texts.push(body.output ?? "");
  }
  return texts;
}

/** 时间线上至少画出一条东西（搜索、导航有内容可用）。 */
export function journalShowsAnything(list: readonly JournalItem[]): boolean {
  return list.some((item) => shownAs(item) !== null);
}

/** 「本轮」的工具调用：最后一条用户消息之后的（同终端会话「本轮改动」的分界）。 */
export function journalTurnCalls(list: readonly JournalItem[]): ToolStep[] {
  let start = list.length;
  while (start > 0 && shownAs(list[start - 1]) !== "user") start -= 1;
  return journalCalls(list.slice(start));
}

/** 会话菜单导出用的话：用户的话和 Agent 的回复，按出现顺序（同终端会话的口径，取舍规则在 exportMarkdown）。 */
export function journalConversationLines(list: readonly JournalItem[]): ConversationLine[] {
  const out: ConversationLine[] = [];
  for (const item of list) {
    const body = item.body;
    if (body.kind !== "message" || body.role === "reasoning" || !body.text.trim()) continue;
    out.push({ role: body.role === "user" ? "user" : "agent", text: body.text });
  }
  return out;
}
