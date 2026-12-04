import { memo } from "react";
import { requestRecord } from "../../../chat/journal";
import { parseAskUserQuestions } from "../../chat/askUserQuestion";
import { AskReceipt, type AskPair } from "../../chat/turnOutputs";
import { RequestRecordRow } from "../RequestRecord";
import type { RowProps } from "./registry";

/** 审批与提问：答过、撤回的画成一行记录；等待作答的卡停在输入框上方（窗口按 request_id 对上活请求画），
 *  时间线里不重复画。提问画成和终端会话一样的提问回执（问了什么、答了什么），回合折叠时也留在外面。 */
export const RequestRow = memo(function RequestRow({ item }: RowProps) {
  const body = item.body;
  if (body.kind !== "request" || body.state === "pending") return null;
  if (body.requestKind === "question") {
    const questions = parseAskUserQuestions(body.input).map((question) => question.question).filter((question) => question.trim());
    const pairs = body.state === "cancelled" ? [] : questionAnswers(body.answer);
    if (questions.length > 0 || pairs.length > 0) {
      return <AskReceipt questions={questions} pairs={pairs} state={body.state === "cancelled" ? "cancelled" : "answered"} />;
    }
  }
  return <RequestRecordRow record={requestRecord(body)} />;
});

/** 答案是「题目 → 答案」的 JSON（AskUserQuestion 的 answers 参数同形）；多选的数组用「 · 」连起来。 */
function questionAnswers(answer: string | null | undefined): AskPair[] {
  try {
    const parsed = JSON.parse(answer ?? "{}") as unknown;
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return [];
    return Object.entries(parsed as Record<string, unknown>).map(([question, value]) => ({
      question,
      answer: Array.isArray(value) ? value.map(String).join(" · ") : String(value ?? ""),
    }));
  } catch {
    return [];
  }
}
