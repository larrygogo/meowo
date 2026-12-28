import { createContext, memo, useContext, useMemo } from "react";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icCheck, icCircleCheck, icPlus } from "../../icons/glyphs";
import { useToolRunState } from "../../views/chat/toolState";
import type { ToolCall, ToolOutcome } from "../../views/chat/toolSteps";

export type ItemEventReceipt = {
  action: "add" | "update" | "finish";
  itemId: number;
  title: string;
  workspace?: string;
};

const ITEM_MARKER = "[Item: ";

export function parseItemReceipt(text: string): ItemEventReceipt | null {
  const line = text
    .split("\n")
    .map((entry) => entry.trim())
    .reverse()
    .find((entry) => entry.startsWith(ITEM_MARKER) && entry.endsWith("]"));
  if (!line) return null;
  try {
    const raw = JSON.parse(line.slice(ITEM_MARKER.length, -1)) as Record<string, unknown>;
    if (!raw || typeof raw.title !== "string" || typeof raw.itemId !== "number") return null;
    const action = raw.action === "update" || raw.action === "finish" ? raw.action : "add";
    return {
      action,
      itemId: raw.itemId,
      title: raw.title,
      workspace: typeof raw.workspace === "string" ? raw.workspace : undefined,
    };
  } catch {
    return null;
  }
}

export const OpenItemContext = createContext<((itemId: number) => void) | null>(null);

/**
 * Agent 调用 add_item / update_item / finish_item 后在对话流里留下的简洁确认行。
 * 不铺大卡片打断阅读，只清楚说明记了什么 / 更新了什么 / 完成了什么。
 */
export const ItemEventLine = memo(function ItemEventLine({
  item,
  result,
  onOpenItem,
}: {
  item: ToolCall;
  result?: ToolOutcome;
  onOpenItem?: (itemId: number) => void;
}) {
  const contextOpenItem = useContext(OpenItemContext);
  const openItem = onOpenItem ?? contextOpenItem;
  const t = useT();
  const state = useToolRunState(result);
  const receipt = useMemo(
    () => (result && !result.is_error ? parseItemReceipt(result.text) : null),
    [result],
  );
  if (state === "running" || state === "waiting") return null;
  if (!receipt) {
    return (
      <article className="chat-message chat-item-event is-error" data-enter-id={item.id} data-testid="item-event-line">
        <span className="chat-item-event-text">
          {result?.text.trim() || t.chat.imageErrors.unknown}
        </span>
      </article>
    );
  }
  const text = receipt.action === "finish"
    ? t.items.eventFinished(receipt.title)
    : receipt.action === "update"
      ? t.items.eventUpdated(receipt.title)
      : t.items.eventAdded(receipt.title);
  const glyph = receipt.action === "finish" ? icCircleCheck : receipt.action === "update" ? icCheck : icPlus;
  return (
    <article
      className={"chat-message chat-item-event is-" + receipt.action}
      data-enter-id={item.id}
      data-testid="item-event-line"
    >
      <span className="chat-item-event-icon" aria-hidden="true">
        <Icon glyph={glyph} size={14} />
      </span>
      <span className="chat-item-event-text">{text}</span>
      {receipt.workspace && <span className="chat-item-event-ws">{receipt.workspace}</span>}
      {openItem && (
        <button
          type="button"
          className="chat-item-event-link"
          onClick={() => openItem(receipt.itemId)}
        >
          {t.items.eventOpen}
        </button>
      )}
    </article>
  );
});
