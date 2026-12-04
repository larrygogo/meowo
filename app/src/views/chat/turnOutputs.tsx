// 回合的产出物与提问回执：回合结束后它们不跟过程一起折叠。
//
// 交付物（发来的图、嵌入的页面、交的文件、改前改后对照）是这一回合交给人的结果，挪到最后的回答下面；
// 原来的位置只留一行记录，展开过程时不会把同一张卡再画一遍。提问（Claude 的 AskUserQuestion、方案卡、
// 小表单）的回执留在回答前面，带上引出问题的那段话：折起来以后读得出「问了什么、你答了什么、最后结论」。
// 回合还在跑时一律原位显示，整理只发生在回合结束之后，只动显示、不动记录（终端会话与对话会话共用）。
import { memo, useContext } from "react";
import { useT } from "../../i18n";
import type { Dict } from "../../i18n/zh";
import { parseAskUserQuestions } from "./askUserQuestion";
import { ChatCwdContext, relativize } from "./ToolActivity";
import { fileNameOf, sentImageArgs, sentImageReceipt } from "./ChatImage";
import { parseCompareReceipt } from "./CompareCard";
import { parseChoicesReceipt } from "./ChoiceCard";
import { parseFileReceipt } from "./FileCard";
import { parseFormReceipt } from "./FormCard";
import { CHOICES_TOOL, COMPARE_TOOL, FILE_TOOL, FORM_TOOL, VIEW_TOOL } from "./imageTools";
import { ToolDisclosure } from "./ToolDisclosure";
import { useToolRunState } from "./toolState";
import type { ToolCall, ToolOutcome } from "./toolSteps";
import { parseViewReceipt } from "./ViewCard";

export const ASK_TOOL = "AskUserQuestion";

/** 交付物的种类，按回答下方的排序：图与页面紧跟回答，再是文件，最后是对照。 */
export type DeliverableKind = "image" | "view" | "file" | "compare";
const DELIVERABLE_ORDER: Record<DeliverableKind, number> = { image: 0, view: 1, file: 2, compare: 3 };

export function deliverableKind(item: { kind: string; name: string }): DeliverableKind | null {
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
  const ok = kind === "image" ? sentImageReceipt(result).images.length > 0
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

/** 提问：Claude 的 AskUserQuestion、Meowo 的方案卡与小表单。 */
export function isAskTool(item: { name: string }): boolean {
  return item.name === ASK_TOOL || item.name === CHOICES_TOOL || item.name === FORM_TOOL;
}

/** 卡片挪走后原位那一行写什么：文件名、页面标题、图的说明。读不出就只留动作词。 */
function stubSummary(item: ToolCall, result: ToolOutcome | undefined, cwd: string | null): string {
  const text = result && !result.is_error ? result.text : "";
  if (item.name === FILE_TOOL) return (text && parseFileReceipt(text)?.name) || "";
  if (item.name === VIEW_TOOL) return (text && parseViewReceipt(text)?.title) || "";
  if (item.name === COMPARE_TOOL) return (text && parseCompareReceipt(text)?.summary?.caption) || "";
  if (item.name === CHOICES_TOOL) return (text && parseChoicesReceipt(text)?.question) || "";
  if (item.name === FORM_TOOL) return (text && parseFormReceipt(text)?.title) || "";
  if (item.name === ASK_TOOL) return askQuestions(item)[0] ?? "";
  const { source, caption } = sentImageArgs(item);
  return caption ?? (source ? fileNameOf(relativize(source, cwd)) : "");
}

function stubVerb(item: ToolCall, t: Dict): string {
  const names = t.chat.liftedVerb;
  if (item.name === FILE_TOOL) return names.file;
  if (item.name === VIEW_TOOL) return names.view;
  if (item.name === COMPARE_TOOL) return names.compare;
  if (item.name === CHOICES_TOOL) return names.choices;
  if (item.name === FORM_TOOL) return names.form;
  if (item.name === ASK_TOOL) return names.ask;
  return names.image;
}

/** 挪到别处显示的卡片在原位留下的一行：和工具行同一个外壳，不能展开，行尾注明「见下方」（挪到了折叠外面）。 */
export const LiftedStub = memo(function LiftedStub({ item, result }: { item: ToolCall; result?: ToolOutcome }) {
  const t = useT();
  const cwd = useContext(ChatCwdContext);
  const summary = stubSummary(item, result, cwd);
  return (
    <ToolDisclosure
      item={item}
      result={result}
      summary={
        <>
          <span className="chat-tool-verb" data-kind={item.kind}>{stubVerb(item, t)}</span>
          {summary && <span className="chat-tool-summary">{summary}</span>}
          <span className="chat-tool-count">{t.chat.liftedBelow}</span>
        </>
      }
      body={null}
    />
  );
});

/** AskUserQuestion 调用里的题目原文。参数被截断、解析不了时为空。 */
export function askQuestions(item: { summary: string }): string[] {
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

/** 终端会话里的 AskUserQuestion：作答卡在输入框上方，时间线里是这张回执。 */
export const AskMessage = memo(function AskMessage({ item, result }: { item: ToolCall; result?: ToolOutcome }) {
  const run = useToolRunState(result);
  const questions = askQuestions(item);
  // 会话在提问途中结束（CC 接续时补写的回执、或这一轮已不在进行）是「已中断」，不是你拒答。
  const state: AskState = result?.interrupted || (!result && run === "interrupted") ? "interrupted"
    : result ? (result.is_error ? "cancelled" : "answered") : "pending";
  const pairs = state === "answered" && result ? parseAskAnswers(result.text, questions) : [];
  return <AskReceipt questions={questions} pairs={pairs} state={state} />;
});
