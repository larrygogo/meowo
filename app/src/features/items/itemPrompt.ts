import type { ItemAttachmentDto, ItemDto, ItemLedgerEntryDto } from "../../api";
import { providerDisplayName } from "../../providers";
import type { Attachment } from "../../views/chat/drafts";

/** 侧栏标题的字数上限。 */
const TITLE_MAX = 120;

export function formatItemProvider(provider: string, agents?: readonly { id: string; name: string }[] | null): string {
  return providerDisplayName(provider, agents);
}

/** 提示词与草稿上下文块的本地化标签，未传时回落中文默认以免旧调用方立即报错。 */
export type ItemPromptLabels = {
  currentPlan: string;
  existingConclusion: string;
  mainItem: string;
  focusEntry: string;
  extraNote: string;
  previousConclusion: string;
  backgroundNote: string;
  openProgress: string;
  statusActive: string;
  statusOpen: string;
  contextStart: string;
  contextEnd: string;
};

export const DEFAULT_ITEM_PROMPT_LABELS: ItemPromptLabels = {
  currentPlan: "当前方案：",
  existingConclusion: "已有结论：",
  mainItem: "主线事项：",
  focusEntry: "本次聚焦推进：",
  extraNote: "补充说明：",
  previousConclusion: "前序结论：",
  backgroundNote: "背景说明：",
  openProgress: "未完成进展：",
  statusActive: "推进中",
  statusOpen: "未开始",
  contextStart: "=== 事项背景 ===",
  contextEnd: "=== 事项背景结束 ===",
};

function resolveLabels(labels?: Partial<ItemPromptLabels>): ItemPromptLabels {
  return labels ? { ...DEFAULT_ITEM_PROMPT_LABELS, ...labels } : DEFAULT_ITEM_PROMPT_LABELS;
}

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

/** 事项已有的方案与结论：用显式分隔标记包住附在正文后面，避免正文末尾追加文字时误判改动。 */
export function itemContextBlock(item: ItemDto, labels?: Partial<ItemPromptLabels>): string {
  const l = resolveLabels(labels);
  const inner = [
    item.plan.trim() && `${l.currentPlan}${item.plan.trim()}`,
    item.conclusion.trim() && `${l.existingConclusion}${item.conclusion.trim()}`,
  ].filter(Boolean).join("\n\n");
  if (!inner) return "";
  return [l.contextStart, inner, l.contextEnd].join("\n");
}

function locateContextBlock(full: string, ctx: string, l: ItemPromptLabels):
  | { kind: "none" }
  | { kind: "intact"; before: string; after: string }
  | { kind: "edited" }
  | { kind: "broken" } {
  if (!ctx) return { kind: "none" };
  const startIdx = full.indexOf(l.contextStart);
  const endIdx = startIdx >= 0 ? full.indexOf(l.contextEnd, startIdx + l.contextStart.length) : -1;
  if (startIdx >= 0 && endIdx > startIdx) {
    const endPos = endIdx + l.contextEnd.length;
    const block = full.slice(startIdx, endPos);
    if (block.trim() === ctx.trim()) {
      return { kind: "intact", before: full.slice(0, startIdx), after: full.slice(endPos) };
    }
    return { kind: "edited" };
  }
  // 兼容不含分隔标记的旧上下文串：完整命中时剔除并保留原字段；仅删改了标记则不静默清空原字段。
  const legacyIdx = full.indexOf(ctx);
  if (legacyIdx >= 0) {
    return { kind: "intact", before: full.slice(0, legacyIdx), after: full.slice(legacyIdx + ctx.length) };
  }
  return { kind: "broken" };
}

/** 检测用户是否改动或删坏了草稿中的事项背景分隔块，供 UI 提示与兜底。 */
export function isItemContextIntact(text: string, context: string, labels?: Partial<ItemPromptLabels>): boolean {
  const l = resolveLabels(labels);
  const loc = locateContextBlock(text.replace(/\r\n/g, "\n"), context.replace(/\r\n/g, "\n").trim(), l);
  return loc.kind === "none" || loc.kind === "intact";
}

/**
 * 编辑后的草稿存回事项：
 * - 分隔块完整且内容未改时，仅保存块外正文并保留原 plan/conclusion（在文末追加说明不会误清）；
 * - 分隔块完整但用户改了块内文字时，以改后全文为准并清掉原 plan/conclusion，避免重开重复；
 * - 分隔标记被删坏时，保守保留原 plan/conclusion，避免一次误删直接丢数据。
 */
export function itemDraftPatch(
  text: string,
  attachments: readonly Attachment[],
  context: string,
  fallbackTitle: string,
  labels?: Partial<ItemPromptLabels>,
) {
  const l = resolveLabels(labels);
  const full = text.replace(/\r\n/g, "\n").trim();
  const ctx = context.replace(/\r\n/g, "\n").trim();
  const loc = locateContextBlock(full, ctx, l);
  const body = loc.kind === "intact"
    ? [loc.before.trim(), loc.after.trim()].filter(Boolean).join("\n\n")
    : full;
  return {
    ...splitDraftTitleAndNote(body, attachments, fallbackTitle),
    ...(loc.kind === "edited" ? { plan: "", conclusion: "" } : {}),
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
export function buildStartItemPrompt(
  item: ItemDto,
  labels?: Partial<ItemPromptLabels>,
): { prompt: string; attachments: Attachment[] } {
  const title = item.title.trim();
  const note = item.note.trim();
  // 标题是从超长首行截出来的：note 里已有全文，不再重复标题。
  const noteHasTitle = note !== "" && Array.from(note.split("\n")[0]).length > TITLE_MAX
    && splitDraftTitleAndNote(note, [], "").title === title;
  return {
    prompt: [noteHasTitle ? "" : title, note, itemContextBlock(item, labels)].filter(Boolean).join("\n\n"),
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
  labels?: Partial<ItemPromptLabels>,
): { prompt: string; attachments: Attachment[] } {
  const l = resolveLabels(labels);
  const lines: string[] = [`${l.mainItem}${item.title.trim()}`];
  if (focusEntry) {
    lines.push(`${l.focusEntry}${focusEntry.text.trim()}`);
    if (focusEntry.note.trim()) {
      lines.push(`${l.extraNote}${focusEntry.note.trim()}`);
    }
  }
  if (item.plan.trim()) {
    lines.push("", `${l.currentPlan}\n${item.plan.trim()}`);
  }
  if (item.conclusion.trim()) {
    lines.push("", `${l.previousConclusion}\n${item.conclusion.trim()}`);
  }
  if (!item.plan.trim() && !item.conclusion.trim() && item.note.trim()) {
    lines.push("", `${l.backgroundNote}\n${item.note.trim()}`);
  }
  const activeOrOpen = item.ledger.filter((e) => e.status === "active" || e.status === "open");
  if (!focusEntry && activeOrOpen.length > 0) {
    lines.push(
      "",
      l.openProgress,
      ...activeOrOpen.map((e) => `- [${e.status === "active" ? l.statusActive : l.statusOpen}] ${e.text}`),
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
