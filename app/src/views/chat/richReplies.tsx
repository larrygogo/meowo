import type { ChatItem } from "../../api";
import type { ToolCall, ToolOutcome } from "./toolSteps";
import { SentImageMessage } from "./ChatImage";
import { ItemEventLine } from "../../features/items/ItemEventLine";
import { isItemTool, isChoicesTool, isCompareTool, isCopyTool, isFileTool, isFormTool, isNotifyTool, isViewTool } from "./imageTools";
import { ViewMessage } from "./ViewCard";
import { CopyMessage } from "./CopyCard";
import { FileMessage, NotifyMessage } from "./FileCard";
import { ChoiceMessage, parseChoicesReceipt } from "./ChoiceCard";
import { FormMessage, parseFormReceipt } from "./FormCard";
import { looksLikeCardReply, parseFormAnswer, type FormCardText } from "./formReply";
import { parseChoiceAnswer, type ChoiceCardText } from "./choiceReply";
import { CompareMessage } from "./CompareCard";

type Conversation = { items: readonly ChatItem[]; sessionId: number; onPending: () => void; onOpenItem?: (itemId: number) => void };

export function renderReply(item: ToolCall, result?: ToolOutcome, conversation?: Conversation) {
  const props = { item, result };
  if (item.kind === "image") return <SentImageMessage {...props} />;
  if (isCompareTool(item)) return <CompareMessage {...props} />;
  if (isFileTool(item)) return <FileMessage {...props} />;
  if (isNotifyTool(item)) return <NotifyMessage {...props} />;
  if (isViewTool(item)) return <ViewMessage {...props} />;
  if (isItemTool(item)) return <ItemEventLine {...props} onOpenItem={conversation?.onOpenItem} />;
  if (isCopyTool(item)) return <CopyMessage {...props} />;
  if (isChoicesTool(item)) return <ChoiceMessage {...props} {...interaction(choiceFollowUps, choiceText)} />;
  if (isFormTool(item)) return <FormMessage {...props} {...interaction(formFollowUps, parseFormReceipt)} />;
  return null;

  function interaction<Card>(
    collect: (items: readonly ChatItem[], index: number, card: Card | null) => { texts: string[]; settled: boolean },
    parse: (text: string) => Card | null,
  ) {
    if (!conversation) return {};
    const { items, sessionId, onPending } = conversation;
    const card = result && !result.is_error ? parse(result.text) : null;
    const { texts, settled } = collect(items, items.findIndex(entry => entry === item), card);
    if (!settled) onPending();
    return { sessionId, followUps: texts };
  }
}

function choiceText(text: string) {
  const parsed = parseChoicesReceipt(text);
  return parsed && { question: parsed.question, labels: parsed.options.map(option => option.label) };
}

export function choiceFollowUps(items: readonly ChatItem[], index: number, card: ChoiceCardText | null = null) {
  return collectReplies(items, index, text => !!card && !!parseChoiceAnswer(text, card));
}

export function formFollowUps(items: readonly ChatItem[], index: number, card: FormCardText | null = null) {
  return collectReplies(items, index, text => !!card && !!parseFormAnswer(text, card));
}

function collectReplies(items: readonly ChatItem[], index: number, matches: (text: string) => boolean) {
  const texts: string[] = [];
  for (let cursor = index + 1; cursor < items.length; cursor += 1) {
    const entry = items[cursor];
    if (entry.type !== "user_text") continue;
    texts.push(entry.text);
    if (matches(entry.text) || !looksLikeCardReply(entry.text)) return { texts, settled: true };
  }
  return { texts, settled: false };
}
