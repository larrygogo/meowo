import { memo } from "react";
import type { ChatItem } from "../../api";
import type { Dict } from "../../i18n/zh";
import { parseChoicesReceipt } from "./ChoiceCard";
import { parseFormReceipt } from "./FormCard";
import { looksLikeCardReply } from "./formReply";
import { choiceFollowUps, formFollowUps, renderReply } from "./richReplies";
import { isChoicesTool, isFormTool, isImageMessage, isCompareTool, isCopyTool, isFileTool, isNotifyTool, isViewTool } from "./imageTools";
import { parseCopyReceipt } from "./CopyCard";
import { parseFileReceipt, parseNotifyReceipt } from "./FileCard";
import { parseViewReceipt } from "./ViewCard";
import { parseCompareReceipt } from "./CompareCard";
import { sentImageArgs, sentImageReceipt } from "./ChatImage";
import type { ToolCall, ToolOutcome } from "./toolSteps";
import "./terminalReplies.css";

function outputText(item: ToolCall, result: ToolOutcome, t: Dict) {
  if (isFileTool(item)) {
    const file = parseFileReceipt(result.text);
    return [file?.name, file?.caption, file?.path];
  }
  if (isViewTool(item)) return [parseViewReceipt(result.text)?.title];
  if (isCopyTool(item)) {
    const card = parseCopyReceipt(result.text);
    return [card?.title ?? card?.items[0]?.label ?? t.chat.copyCardTag, card?.note];
  }
  if (isNotifyTool(item)) return [parseNotifyReceipt(result.text)?.message];
  if (isCompareTool(item)) {
    const comparison = parseCompareReceipt(result.text);
    const summary = comparison?.summary;
    const change = summary && (summary.changed ? t.chat.compareChanged(summary.changed) : t.chat.compareNone);
    return [change, comparison?.before, comparison?.after];
  }
  const { caption, source } = sentImageArgs(item);
  return [caption, source || sentImageReceipt(result).images[0]];
}

export const TerminalReplies = memo(function TerminalReplies({ items, t }: { items: readonly ChatItem[]; t: Dict }) {
  const results = new Map<string, ToolOutcome>();
  const replies = [];
  for (let index = items.length - 1; index >= 0; index--) {
    const item = items[index];
    if (item.type === "meta" && (item.kind === "context-cleared" || item.kind.startsWith("handoff:"))) break;
    if (item.type === "user_text" && !looksLikeCardReply(item.text)) break;
    if (item.type === "tool_result" && item.tool_use_id) results.set(item.tool_use_id, item);
    if (item.type !== "tool_use" || !isImageMessage(item)) continue;
    const result = results.get(item.id);
    if (!result || result.is_error) continue;
    const lines: string[] = [];
    if (isChoicesTool(item)) {
      const card = parseChoicesReceipt(result.text);
      if (!card) continue;
      const labels = card.options.map(option => option.label);
      if (choiceFollowUps(items, index, { question: card.question, labels }).settled) continue;
      lines.push(card.question);
      card.options.forEach((option, position) => {
        lines.push(`${position + 1}. ${[option.label, option.description].filter(Boolean).join(" — ")}`);
      });
    } else if (isFormTool(item)) {
      const card = parseFormReceipt(result.text);
      if (!card || formFollowUps(items, index, card).settled) continue;
      lines.push(card.title);
      if (card.intro) lines.push(card.intro);
      card.fields.forEach((field, position) => {
        const options = field.type === "yes_no" ? [t.chat.formYes, t.chat.formNo] : [...field.options];
        if (field.allowOther) options.push(t.chat.formOther);
        const parts = [field.label, field.optional && t.chat.formOptional, field.type === "multi_choice" && t.chat.terminalMulti,
          options.join(t.chat.formListSep), field.help || field.placeholder];
        lines.push(`${position + 1}. ${parts.filter(Boolean).join(" · ")}`);
      });
    }
    const interactive = lines.length > 0;
    const [title, ...metadata] = interactive ? [] : outputText(item, result, t).filter(Boolean);
    replies.push(<details key={item.id} open={interactive}>
      <summary>{interactive ? t.chat.terminalReply : title || t.chat.terminalOutputs}</summary>
      <div>{interactive ? lines.join("\n") : metadata.join("\n")}</div>
      {!interactive && renderReply(item, result)}
    </details>);
  }
  return replies.length ? <div className="terminal-replies">{replies.reverse()}</div> : null;
});
