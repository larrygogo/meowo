import { useCallback, useEffect, useRef } from "react";
import { itemUpdate } from "../../api";
import type { Attachment } from "../../views/chat/drafts";
import { itemDraftPatch } from "./itemPrompt";

const SAVE_DELAY_MS = 400;

type Content = { message: string; attachments: Attachment[] };

/**
 * 编辑左侧栏里的草稿时，把改动自动存回那条草稿。
 * 没改过就不写；内容清空时也不写（不要的草稿走「删除」，免得误清空后离开就找不回来）。
 */
export function useItemDraftAutosave({ itemId, context, message, attachments, untitled, onError }: Content & {
  /** null = 当前不是在编辑草稿，整个 hook 不做事。 */
  itemId: number | null;
  /** 打开草稿时附在正文后面的方案与结论，存回时要认出来。 */
  context: string;
  untitled: string;
  onError: (error: unknown) => void;
}) {
  const latest = useRef<Content>({ message, attachments });
  latest.current = { message, attachments };
  const saved = useRef<Content>(latest.current);
  const paused = useRef(false);
  const queue = useRef<Promise<void>>(Promise.resolve());
  const onErrorRef = useRef(onError);
  onErrorRef.current = onError;

  /** 立刻存。写入排队执行：并发写时先发的可能后到，旧内容会盖掉新内容。 */
  const flush = useCallback((): Promise<void> => {
    const run = async () => {
      const now = latest.current;
      if (itemId == null || paused.current) return;
      if (now.message === saved.current.message && now.attachments === saved.current.attachments) return;
      if (!now.message.trim() && now.attachments.length === 0) return;
      await itemUpdate(itemId, itemDraftPatch(now.message, now.attachments, context, untitled));
      saved.current = now;
    };
    const next = queue.current.catch(() => {}).then(run);
    queue.current = next;
    return next;
  }, [itemId, context, untitled]);

  useEffect(() => {
    if (itemId == null) return;
    const timer = window.setTimeout(() => { flush().catch((error) => onErrorRef.current(error)); }, SAVE_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [itemId, message, attachments, flush]);

  // 改完马上切走或关窗时，上面的定时器还没到点，这里补存。页面已经不在了，失败交给对话窗去提示。
  const flushRef = useRef(flush);
  flushRef.current = flush;
  useEffect(() => {
    const leave = () => { flushRef.current().catch(() => window.dispatchEvent(new Event("draft-save-error"))); };
    window.addEventListener("pagehide", leave);
    return () => { window.removeEventListener("pagehide", leave); leave(); };
  }, []);

  /** 删除草稿前停掉自动保存，并等在途的写入落定；删除失败再恢复。 */
  const pause = useCallback(async () => {
    paused.current = true;
    await queue.current.catch(() => {});
  }, []);
  const resume = useCallback(() => { paused.current = false; }, []);

  return { flush, pause, resume };
}
