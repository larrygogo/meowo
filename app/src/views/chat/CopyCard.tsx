// 可复制文案卡（Meowo 的 MCP 工具 show_copyable）：agent 起草好可直接发给别人的回复、
// 邮件、公告或多版备选文案，卡片按纯文本展示，支持一键复制、卡片内微调后再复制、长文案折叠展开。
//
// 摘要格式：工具回执最后一行 `[Copy: {"title":..., "note":..., "items":[{"label":..., "text":...}]}]`。
// 只认统一工具名（imageTools.ts 的 COPY_TOOL），其他工具打印出同样文本不会画成卡片。
import { memo, useMemo, useState } from "react";
import { useFlash } from "../../hooks/useFlash";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icCheck, icRotateCcw } from "../../icons/glyphs";
import { icCopy } from "../../icons/glyphs.chat";
import { ImageFailure } from "./ChatImage";
import { copyPlainText } from "./clipboard";
import { useToolRunState } from "./toolState";
import type { ToolCall, ToolOutcome } from "./toolSteps";

export type CopyableItem = {
  label: string | null;
  text: string;
};

export type CopyableCardData = {
  title: string | null;
  note: string | null;
  items: CopyableItem[];
};

const COPY_MARKER = "[Copy: ";
/** 单条文案超过这么多行或字符数默认折叠，展开可看全文；复制按钮始终复制完整文本。 */
export const COPY_FOLD_LINES = 8;
export const COPY_FOLD_CHARS = 360;

/** 解析 show_copyable 工具回执里的 `[Copy: {JSON}]` 摘要行。 */
export function parseCopyReceipt(text: string): CopyableCardData | null {
  const line = text
    .split("\n")
    .map((entry) => entry.trim())
    .reverse()
    .find((entry) => entry.startsWith(COPY_MARKER) && entry.endsWith("]"));
  if (!line) return null;
  try {
    const raw = JSON.parse(line.slice(COPY_MARKER.length, -1)) as unknown;
    if (!raw || typeof raw !== "object") return null;
    const obj = raw as Record<string, unknown>;
    const rawItems = Array.isArray(obj.items) ? obj.items : [];
    const items: CopyableItem[] = [];
    for (const entry of rawItems) {
      if (!entry || typeof entry !== "object") continue;
      const item = entry as Record<string, unknown>;
      if (typeof item.text !== "string") continue;
      const body = item.text.trim();
      if (!body) continue;
      const label = typeof item.label === "string" && item.label.trim() ? item.label.trim() : null;
      items.push({ label, text: body });
    }
    if (items.length === 0) return null;
    const title = typeof obj.title === "string" && obj.title.trim() ? obj.title.trim() : null;
    const note = typeof obj.note === "string" && obj.note.trim() ? obj.note.trim() : null;
    return { title, note, items };
  } catch {
    return null;
  }
}

function lineCount(text: string): number {
  return text.split("\n").length;
}

function isLongCopy(text: string): boolean {
  return lineCount(text) > COPY_FOLD_LINES || text.length > COPY_FOLD_CHARS;
}

function Pending({ text }: { text: string }) {
  return (
    <div className="chat-sent-pending chat-copy-pending" role="status">
      <span className="chat-model-spinner" aria-hidden="true" />
      {text}
    </div>
  );
}

/** 单条可复制文案块：默认展示态（长文案自动折叠），可原地微调编辑后复制。 */
function CopyEntry({
  entry,
  multi,
  defaultTitle,
}: {
  entry: CopyableItem;
  multi: boolean;
  defaultTitle: string | null;
}) {
  const t = useT();
  const [draft, setDraft] = useState(entry.text);
  const [editing, setEditing] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const { shown: copied, flash: flashCopied, fx: copiedFx } = useFlash();

  const dirty = draft !== entry.text;
  const foldable = !editing && isLongCopy(draft);
  const folded = foldable && !expanded;
  const lines = lineCount(draft);

  const copy = async () => {
    const ok = await copyPlainText(draft);
    if (ok) flashCopied();
  };

  const reset = () => {
    setDraft(entry.text);
  };

  return (
    <div className={"chat-copy-item" + (multi ? " is-multi" : "")} data-testid="copy-card-item">
      <div className="chat-copy-head">
        <div className="chat-copy-heading">
          {multi ? (
            <span className="chat-copy-label">{entry.label ?? t.chat.copyCardTag}</span>
          ) : (
            <>
              <span className="chat-copy-tag">{t.chat.copyCardTag}</span>
              {(defaultTitle || entry.label) && (
                <span className="chat-copy-title" title={defaultTitle ?? entry.label ?? undefined}>
                  {defaultTitle ?? entry.label}
                </span>
              )}
            </>
          )}
          {dirty && <span className="chat-copy-edited">{t.chat.copyCardEdited}</span>}
        </div>
        <div className="chat-copy-actions">
          {dirty && (
            <button
              type="button"
              className="chat-copy-btn is-icon"
              onClick={reset}
              aria-label={t.chat.copyCardReset}
              data-tip={t.chat.copyCardReset}
            >
              <Icon glyph={icRotateCcw} size={14} />
            </button>
          )}
          <button
            type="button"
            className="chat-copy-btn"
            onClick={() => {
              setEditing((value) => !value);
              setExpanded(true);
            }}
          >
            {editing ? t.chat.copyCardDoneEdit : t.chat.copyCardEdit}
          </button>
          <button
            type="button"
            className={"chat-copy-btn is-lead fb-press" + copiedFx}
            onClick={() => void copy()}
          >
            <Icon glyph={copied ? icCheck : icCopy} size={14} />
            <span>{copied ? t.chat.codeCopied : t.chat.codeCopy}</span>
          </button>
        </div>
      </div>

      {editing ? (
        <div className="chat-copy-editor-wrap">
          <textarea
            className="chat-copy-editor"
            aria-label={entry.label ?? defaultTitle ?? t.chat.copyCardTag}
            value={draft}
            rows={Math.min(16, Math.max(4, lines + 1))}
            onChange={(event) => setDraft(event.target.value)}
          />
        </div>
      ) : (
        <div className={"chat-copy-body" + (folded ? " is-folded" : "")}>
          <div className="chat-copy-text">{draft}</div>
        </div>
      )}

      {foldable && (
        <button
          type="button"
          className="chat-copy-fold"
          aria-expanded={expanded}
          onClick={() => setExpanded((value) => !value)}
        >
          {expanded ? t.chat.copyCardFold : t.chat.copyCardUnfold(lines)}
        </button>
      )}
    </div>
  );
}

export function CopyCard({ card }: { card: CopyableCardData }) {
  const t = useT();
  const multi = card.items.length > 1;
  return (
    <section
      className="chat-copy"
      data-testid="copy-card"
      aria-label={card.title ?? t.chat.copyCardTag}
    >
      {multi && (
        <div className="chat-copy-top">
          <span className="chat-copy-tag">{t.chat.copyCardTag}</span>
          {card.title && (
            <span className="chat-copy-title" title={card.title}>
              {card.title}
            </span>
          )}
          <span className="chat-copy-count">{t.chat.copyCardCount(card.items.length)}</span>
        </div>
      )}
      <div className="chat-copy-list">
        {card.items.map((entry, index) => (
          <CopyEntry
            key={`${index}:${entry.label ?? ""}`}
            entry={entry}
            multi={multi}
            defaultTitle={multi ? null : card.title}
          />
        ))}
      </div>
      {card.note && <div className="chat-copy-note">{card.note}</div>}
    </section>
  );
}

/** 一条 show_copyable 调用：准备时转圈，失败显示原因，成功渲染可复制卡片。 */
export const CopyMessage = memo(function CopyMessage({
  item,
  result,
}: {
  item: ToolCall;
  result?: ToolOutcome;
}) {
  const t = useT();
  const state = useToolRunState(result);
  const card = useMemo(
    () => (result && !result.is_error ? parseCopyReceipt(result.text) : null),
    [result],
  );
  let content;
  if (state === "running" || state === "waiting") content = <Pending text={t.chat.copyCardPreparing} />;
  else if (state === "interrupted") content = <ImageFailure title={t.chat.copyCardFailed} reason={t.chat.interrupted} name={null} />;
  else if (!card) content = <ImageFailure title={t.chat.copyCardFailed} reason={result?.text.trim() || t.chat.imageErrors.unknown} name={null} />;
  else content = <CopyCard card={card} />;
  return (
    <article className="chat-message chat-sent chat-copy-message" data-enter-id={item.id}>
      {content}
    </article>
  );
});
