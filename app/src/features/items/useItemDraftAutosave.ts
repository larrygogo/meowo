import { useCallback, useEffect, useRef, useState } from "react";
import { itemUpdate } from "../../api";
import type { Attachment } from "../../views/chat/drafts";
import { isItemContextIntact, itemDraftPatch, type ItemPromptLabels } from "./itemPrompt";

const SAVE_DELAY_MS = 400;

export type DraftSaveState = "idle" | "saving" | "saved" | "emptySkipped" | "error";

type Content = { message: string; attachments: Attachment[] };

/**
 * 编辑左侧栏里的草稿时，把改动自动存回那条草稿。
 * 没改过就不写；内容清空时也不写（不要的草稿走「删除」，免得误清空后离开就找不回来）。
 */
export function useItemDraftAutosave({ itemId, context, message, attachments, untitled, draftTitle, labels, onError }: Content & {
  /** null = 当前不是在编辑草稿，整个 hook 不做事。 */
  itemId: number | null;
  /** 打开草稿时附在正文后面的方案与结论，存回时要认出来。 */
  context: string;
  untitled: string;
  /** 离页保存失败时带给提示层的草稿名，避免污染当前会话的 sendError。 */
  draftTitle?: string;
  /** 可选本地化提示词标签，与构建草稿文本时传的保持一致。 */
  labels?: Partial<ItemPromptLabels>;
  onError: (error: unknown) => void;
}) {
  const latest = useRef<Content>({ message, attachments });
  latest.current = { message, attachments };
  const saved = useRef<Content>(latest.current);
  const paused = useRef(false);
  const queue = useRef<Promise<void>>(Promise.resolve());
  const onErrorRef = useRef(onError);
  onErrorRef.current = onError;
  const draftTitleRef = useRef(draftTitle);
  draftTitleRef.current = draftTitle;
  const [saveState, setSaveState] = useState<DraftSaveState>("idle");

  useEffect(() => {
    setSaveState("idle");
  }, [itemId]);

  /** 立刻存。写入排队执行：并发写时先发的可能后到，旧内容会盖掉新内容。 */
  const flush = useCallback((): Promise<void> => {
    const run = async () => {
      const now = latest.current;
      if (itemId == null || paused.current) return;
      if (now.message === saved.current.message && now.attachments === saved.current.attachments) return;
      if (!now.message.trim() && now.attachments.length === 0) {
        setSaveState("emptySkipped");
        return;
      }
      setSaveState("saving");
      try {
        await itemUpdate(itemId, itemDraftPatch(now.message, now.attachments, context, untitled, labels));
        saved.current = now;
        setSaveState("saved");
      } catch (error) {
        setSaveState("error");
        throw error;
      }
    };
    const next = queue.current.catch(() => {}).then(run);
    queue.current = next;
    return next;
  }, [itemId, context, untitled, labels]);

  useEffect(() => {
    if (itemId == null) return;
    const timer = window.setTimeout(() => { flush().catch((error) => onErrorRef.current(error)); }, SAVE_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [itemId, message, attachments, flush]);

  // 改完马上切走或关窗时，上面的定时器还没到点，这里补存。页面已经不在了，失败派发带 draftTitle 的事件交给独立轻提示。
  const flushRef = useRef(flush);
  flushRef.current = flush;
  useEffect(() => {
    const leave = () => {
      flushRef.current().catch(() => {
        window.dispatchEvent(new CustomEvent("draft-save-error", { detail: { draftTitle: draftTitleRef.current } }));
      });
    };
    window.addEventListener("pagehide", leave);
    return () => { window.removeEventListener("pagehide", leave); leave(); };
  }, []);

  /** 删除草稿前停掉自动保存，并等在途的写入落定；删除失败再恢复。 */
  const pause = useCallback(async () => {
    paused.current = true;
    await queue.current.catch(() => {});
  }, []);
  const resume = useCallback(() => { paused.current = false; }, []);

  const contextModified = itemId != null && context.trim() !== "" && !isItemContextIntact(message, context, labels);

  return { flush, pause, resume, saveState, contextModified };
}
