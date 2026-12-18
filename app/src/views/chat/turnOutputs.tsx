// 回合的产出物与提问回执：回合结束后它们不跟过程一起折叠。
//
// 交付物（发来的图、嵌入的页面、交的文件、改前改后对照）是这一回合交给人的结果：回合栏收起时排到最后的回答下面，
// 展开时回到原位。提问（Claude 的 AskUserQuestion、方案卡、
// 小表单）的回执留在回答前面，带上引出问题的那段话：折起来以后读得出「问了什么、你答了什么、最后结论」。
// 回合还在跑时一律原位显示，整理只发生在回合结束之后，只动显示、不动记录（终端会话与对话会话共用）。
import { memo } from "react";
import { useT } from "../../i18n";
import { parseAskUserQuestions } from "./askUserQuestion";
import { sentImageReceipt } from "./ChatImage";
import { parseCompareReceipt } from "./CompareCard";
import { parseCopyReceipt } from "./CopyCard";
import { parseFileReceipt } from "./FileCard";
import { CHOICES_TOOL, COMPARE_TOOL, COPY_TOOL, FILE_TOOL, FORM_TOOL, VIEW_TOOL } from "./imageTools";
import { useToolRunState } from "./toolState";
import type { ToolCall, ToolOutcome } from "./toolSteps";
import { parseViewReceipt } from "./ViewCard";

export const ASK_TOOL = "AskUserQuestion";

/** 交付物的种类，按回答下方的排序：可复制文案与图/页面紧跟回答，再是文件，最后是对照。 */
export type DeliverableKind = "copy" | "image" | "view" | "file" | "compare";
const DELIVERABLE_ORDER: Record<DeliverableKind, number> = { copy: 0, image: 1, view: 2, file: 3, compare: 4 };

export function deliverableKind(item: { kind: string; name: string }): DeliverableKind | null {
  if (item.name === COPY_TOOL) return "copy";
  if (item.kind === "image") return "image";
  if (item.name === VIEW_TOOL) return "view";
  if (item.name === FILE_TOOL) return "file";
  if (item.name === COMPARE_TOOL) return "compare";
  return null;
}

/** 真的交到了的才挪：没发出去的（文件不存在、不是图片、被中断）是过程里的一次失败，留在原位跟过程一起收。
 *  回答常写「上面几张没能发出去」，挪到回答下面就对不上了（只挪已完成的产物，取自 Orca native-chat 的
 *  native-chat-generated-image-answers，MIT）。 */
export function deliveredKind(item: ToolCall, result: ToolOutcome | undefined): DeliverableKind | null {
  const kind = deliverableKind(item);
  if (!kind || !result || result.is_error || result.interrupted) return null;
  const ok = kind === "copy" ? parseCopyReceipt(result.text) !== null
    : kind === "image" ? sentImageReceipt(result).images.length > 0
    : kind === "file" ? parseFileReceipt(result.text) !== null
    : kind === "view" ? parseViewReceipt(result.text) !== null
    : parseCompareReceipt(result.text) !== null;
  return ok ? kind : null;
}

/** 按种类稳定排序（同种按出现先后）。 */
export function sortDeliverables<T>(list: readonly T[], kindOf: (entry: T) => DeliverableKind): T[] {
  return list.map((entry, index) => ({ entry, index }))
    .sort((a, b) => DELIVERABLE_ORDER[kindOf(a.entry)] - DELIVERABLE_ORDER[kindOf(b.entry)] || a.index - b.index)
    .map(({ entry }) => entry);
}

/** 提问：各家内置提问工具（ToolKind::Ask 或历史 AskUserQuestion）、Meowo 的方案卡与小表单。 */
export function isAskTool(item: { kind?: string; name: string }): boolean {
  return isNativeAskTool(item) || item.name === CHOICES_TOOL || item.name === FORM_TOOL;
}

/** 仅内置阻塞提问（非 Meowo 方案卡/小表单）：前端认后端给出的 kind === "ask"，向后兼容历史日志里的 AskUserQuestion。 */
export function isNativeAskTool(item: { kind?: string; name: string }): boolean {
  return item.kind === "ask" || item.name === ASK_TOOL;
}

/** 提问调用里的题目原文：优先读后端结构化的 ToolDetail::Ask，缺省退回旧日志里的 summary JSON。 */
export function askQuestions(item: { summary: string; detail?: ToolCall["detail"] }): string[] {
  if (item.detail?.kind === "ask" && item.detail.questions.length > 0) {
    return item.detail.questions.filter((question) => question.trim());
  }
  return parseAskUserQuestions(item.summary).map((question) => question.question).filter((question) => question.trim());
}

export type AskPair = { question: string; answer: string };

/**
 * 从 AskUserQuestion 的回执里读出每题的答案。Claude 写成
 * `Your questions have been answered: "题目"="答案", "题目"="答案". You can now continue…`
 * （旧版开头是 `User has answered your questions:`，2026-12 本机会话实拍）。题目里常带引号，
 * 不能按引号切：知道题目时按「"题目"="」定位每题的起点，答案到下一题的起点或结尾那句为止；
 * 不知道题目（参数被截断）时退回按 `"…"="…"` 配对。
 */
export function parseAskAnswers(text: string, questions: readonly string[]): AskPair[] {
  const body = text.replace(/\s*You can now continue[\s\S]*$/, "");
  const starts = questions
    .map((question) => ({ question, at: body.indexOf(`"${question}"="`) }))
    .filter((entry) => entry.at >= 0)
    .sort((a, b) => a.at - b.at);
  if (starts.length > 0) {
    return starts.map((entry, index) => {
      const from = entry.at + entry.question.length + 4;
      const to = index + 1 < starts.length ? starts[index + 1].at : body.length;
      const answer = body.slice(from, to).replace(/[,.]?\s*$/, "").replace(/"$/, "");
      return { question: entry.question, answer };
    });
  }
  const out: AskPair[] = [];
  for (const match of body.matchAll(/"([^"]*)"="([^"]*)"/g)) out.push({ question: match[1], answer: match[2] });
  return out;
}

export type AskState = "pending" | "answered" | "cancelled" | "interrupted";

/** 提问回执：左边一道细线，问题在上、答案在下；多题时每个答案上面带它的题目。等人答时只写一行「等你回答」，
 *  完整的作答卡停在输入框上方。 */
export function AskReceipt({ questions, pairs, state }: { questions: readonly string[]; pairs: readonly AskPair[]; state: AskState }) {
  const t = useT();
  const many = Math.max(questions.length, pairs.length) > 1;
  const head = many ? t.chat.askCount(Math.max(questions.length, pairs.length)) : (pairs[0]?.question ?? questions[0] ?? "");
  return (
    <div className={"chat-ask-receipt is-" + state} role="note">
      <div className="chat-ask-receipt-q">
        <span className="chat-ask-receipt-verdict">{t.chat.askVerdict(state)}</span>
        {head && <span className="chat-ask-receipt-title">{head}</span>}
      </div>
      {state === "answered" && pairs.map((pair, index) => (
        <div className="chat-ask-receipt-a" key={index}>
          {many && <span className="chat-ask-receipt-sub">{pair.question}</span>}
          <span className="chat-ask-receipt-answer">{pair.answer || t.chat.askEmptyAnswer}</span>
        </div>
      ))}
    </div>
  );
}

/** 提问工具的回执卡：作答卡在输入框上方，时间线里是这张回执。优先读后端结构化的 ToolDetail::Ask，
 *  缺省（跨行回执或旧日志）再从回执正文解析（兼容 JSON 键值与 Claude 英文回执）。 */
export const AskMessage = memo(function AskMessage({ item, result }: { item: ToolCall; result?: ToolOutcome }) {
  const run = useToolRunState(result);
  const questions = askQuestions(item);
  // 会话在提问途中结束（CC 接续时补写的回执、或这一轮已不在进行）是「已中断」，不是你拒答。
  const state: AskState = result?.interrupted || (!result && run === "interrupted") ? "interrupted"
    : result ? (result.is_error ? "cancelled" : "answered") : "pending";
  const structured = item.detail?.kind === "ask" ? item.detail.answers ?? [] : [];
  const pairs = state === "answered"
    ? (structured.length > 0 ? structured : result ? parseAskAnswersFallback(result.text, questions) : [])
    : [];
  return <AskReceipt questions={questions} pairs={pairs} state={state} />;
});

/** 跨行回执或旧日志的答案解析兜底：支持 JSON 键值（{"0":"A"} / {"answers":{...}}）与 Claude `"题"="答"`。 */
function parseAskAnswersFallback(text: string, questions: readonly string[]): AskPair[] {
  const trimmed = text.trim();
  if (trimmed.startsWith("{")) {
    try {
      const parsed = JSON.parse(trimmed) as Record<string, unknown>;
      const target = (parsed.answers && typeof parsed.answers === "object" && !Array.isArray(parsed.answers)
        ? parsed.answers
        : parsed) as Record<string, unknown>;
      const out: AskPair[] = [];
      for (const [key, value] of Object.entries(target)) {
        const idx = /^\d+$/.test(key) ? Number(key) : -1;
        const question = idx >= 0 && idx < questions.length ? questions[idx] : key;
        const answer = Array.isArray(value) ? value.map(String).join(" · ") : String(value ?? "");
        if (question.trim()) out.push({ question, answer });
      }
      if (out.length > 0) return out;
    } catch { /* 非 JSON 退回 Claude 文本解析 */ }
  }
  return parseAskAnswers(text, questions);
}
