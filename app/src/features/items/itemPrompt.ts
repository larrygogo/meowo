import type { ItemAttachmentDto, ItemDto, ItemLedgerEntryDto } from "../../api";
import type { Attachment } from "../../views/chat/drafts";

/** 侧栏标题的字数上限。 */
const TITLE_MAX = 120;

/**
 * 从新建页自由输入的一段话（可带多行）切出草稿事项的 title 与 note：
 * - 第一行作为侧栏显示的标题，其余行保留在 note 里；
 * - 第一行超过 120 字时标题只截前 120 字，note 存全文，避免后半截丢失；
 * - 只有图片/附件没有文字时，用首张附件文件名兜底作标题。
 */
export function splitDraftTitleAndNote(
  rawText: string,
  attachments: readonly Attachment[],
  fallbackTitle: string,
): { title: string; note: string } {
  const normalized = rawText.replace(/\r\n/g, "\n").trim();
  if (!normalized) {
    const firstFile = attachments[0]?.name?.trim();
    return { title: firstFile || fallbackTitle, note: "" };
  }
  const [firstLine, ...rest] = normalized.split("\n");
  const chars = Array.from(firstLine.trim());
  if (chars.length > TITLE_MAX) {
    return { title: chars.slice(0, TITLE_MAX).join("").trim(), note: normalized };
  }
  return { title: firstLine.trim(), note: rest.join("\n").trim() };
}

/** 事项已有的方案与结论：打开草稿时附在正文后面，让第一句话带上背景。 */
export function itemContextBlock(item: ItemDto): string {
  return [
    item.plan.trim() && `当前方案：${item.plan.trim()}`,
    item.conclusion.trim() && `已有结论：${item.conclusion.trim()}`,
  ].filter(Boolean).join("\n\n");
}

/**
 * 编辑后的草稿存回事项。附带的方案与结论原样还在，就从正文里去掉；被改过，就以改后的全文为准、
 * 清掉原字段。否则每次重新打开都会多出一份重复的方案。
 */
export function itemDraftPatch(text: string, attachments: readonly Attachment[], context: string, fallbackTitle: string) {
  const full = text.replace(/\r\n/g, "\n").trim();
  const tail = context.replace(/\r\n/g, "\n").trim();
  const intact = tail !== "" && full.endsWith(tail);
  return {
    ...splitDraftTitleAndNote(intact ? full.slice(0, -tail.length) : full, attachments, fallbackTitle),
    ...(tail !== "" && !intact ? { plan: "", conclusion: "" } : {}),
    attachments: draftAttachmentsToItem(attachments),
  };
}

/** 把新建页的 Attachment 列表映射为可持久化的 ItemAttachmentDto 列表。 */
export function draftAttachmentsToItem(attachments: readonly Attachment[]): ItemAttachmentDto[] {
  return attachments
    .filter((file) => file.path.trim().length > 0)
    .map((file) => ({
      kind: file.image ? "image" : "file",
      path: file.path,
      name: file.name,
    }));
}

/**
 * 事项启动会话 / 派子会话 / 接着做时的预填提示词构造器（纯函数，无副作用）。
 * 目的：把用户之前记下的文字、附图、已有方案与上一段结论带进新会话的第一句话，
 * 避免用户重复复述背景。
 */
export function buildStartItemPrompt(item: ItemDto): { prompt: string; attachments: Attachment[] } {
  const title = item.title.trim();
  const note = item.note.trim();
  // 标题是从超长首行截出来的：note 里已有全文，不再重复标题。
  const noteHasTitle = note !== "" && Array.from(note.split("\n")[0]).length > TITLE_MAX
    && splitDraftTitleAndNote(note, [], "").title === title;
  return {
    prompt: [noteHasTitle ? "" : title, note, itemContextBlock(item)].filter(Boolean).join("\n\n"),
    attachments: itemAttachmentsToDraft(item),
  };
}

/**
 * 为已在进行中的事项派生子会话或接着做：带上主线标题、当前方案、已有结论，
 * 以及可选聚焦的某条台账条目，让新开的 Agent 能直接接着推进。
 */
export function buildChildSessionPrompt(
  item: ItemDto,
  focusEntry?: ItemLedgerEntryDto | null,
): { prompt: string; attachments: Attachment[] } {
  const lines: string[] = [`主线事项：${item.title.trim()}`];
  if (focusEntry) {
    lines.push(`本次聚焦推进：${focusEntry.text.trim()}`);
    if (focusEntry.note.trim()) {
      lines.push(`补充说明：${focusEntry.note.trim()}`);
    }
  }
  if (item.plan.trim()) {
    lines.push("", `当前方案：\n${item.plan.trim()}`);
  }
  if (item.conclusion.trim()) {
    lines.push("", `前序结论：\n${item.conclusion.trim()}`);
  }
  if (!item.plan.trim() && !item.conclusion.trim() && item.note.trim()) {
    lines.push("", `背景说明：\n${item.note.trim()}`);
  }
  const activeOrOpen = item.ledger.filter((e) => e.status === "active" || e.status === "open");
  if (!focusEntry && activeOrOpen.length > 0) {
    lines.push(
      "",
      "未完成进展：",
      ...activeOrOpen.map((e) => `- [${e.status === "active" ? "推进中" : "未开始"}] ${e.text}`),
    );
  }
  return {
    prompt: lines.join("\n").trim(),
    attachments: itemAttachmentsToDraft(item),
  };
}

/** 把事项持久化附件映射为新建页 / 输入框的 Attachment 结构。 */
export function itemAttachmentsToDraft(item: ItemDto): Attachment[] {
  return item.attachments
    .filter((a) => a.path.trim().length > 0)
    .map((a) => ({
      path: a.path,
      name: a.name || a.path.split(/[\\/]/).pop() || "image.png",
      image: a.kind === "image" || /\.(png|jpe?g|gif|webp|bmp|svg)$/i.test(a.path),
    }));
}

/** 判断一条事项是否已沉淀结构化内容（方案/结论/台账/多会话）：简单问答不主动打扰。 */
export function itemHasRichProgress(item: ItemDto): boolean {
  return (
    item.plan.trim().length > 0
    || item.conclusion.trim().length > 0
    || item.ledger.length > 0
    || item.sessions.length > 1
  );
}
