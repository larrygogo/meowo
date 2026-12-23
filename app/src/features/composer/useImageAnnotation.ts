import { useCallback, type Dispatch, type MutableRefObject, type RefObject, type SetStateAction } from "react";
import { savePastedAttachment } from "../../api";
import type { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { attachmentOf, base64OfBuffer, type Attachment, type AnnotationBox } from "../../views/chat/drafts";
import { NO_SESSION_SCOPE, useSessionState, type SessionScope } from "../../views/chat/sessionScope";
import { ATTACHMENT_LIMIT } from "./attachmentUpload";

type AnnotationTarget = {
  path: string;
  replace: string | null;
  label: string;
  initialBoxes?: AnnotationBox[];
};

function annotationTarget(files: Attachment[], path: string, replace: string | null): AnnotationTarget {
  const previous = files.find(file => file.path === replace)?.annotation;
  if (previous) return { path: previous.source, replace, label: previous.label, initialBoxes: previous.boxes };
  // 标签跟图走。附件最多 12 个，删除或调序时，其他图上已画进去的字母仍能和说明对上。
  const used = new Set(files.map(file => file.annotation?.label));
  const label = [..."ABCDEFGHIJKLMNOPQRSTUVWXYZ"].find(letter => !used.has(letter)) ?? "A";
  return { path, replace, label };
}

function replaceNotes(prompt: string, previous: string | undefined, block: string): string {
  if (previous) {
    const parts = prompt.split("\n\n");
    const index = parts.indexOf(previous);
    if (index >= 0) {
      parts.splice(index, 1, ...(block ? [block] : []));
      return parts.join("\n\n");
    }
  }
  if (!block) return prompt;
  return [prompt.trimEnd(), block].filter(Boolean).join("\n\n");
}

/**
 * 图片标注：对话页与新建页的输入框共用。以前只写在对话页的附件 hook 里，新建页的图就标不了。
 * 标注层（ImageAnnotator）由调用方按 annotating 挂载。
 */
export function useImageAnnotation({
  t, setAttachments, attachmentsRef, setPrompt, promptInputRef, isCurrentOperation, onError, scope = NO_SESSION_SCOPE,
}: {
  t: ReturnType<typeof useT>;
  setAttachments: Dispatch<SetStateAction<Attachment[]>>;
  attachmentsRef: MutableRefObject<Attachment[]>;
  setPrompt: Dispatch<SetStateAction<string>>;
  promptInputRef: RefObject<HTMLTextAreaElement>;
  /** 标注图落盘回来时，发起它的输入框是否还在眼前。 */
  isCurrentOperation: () => boolean;
  /** 超上限、落盘失败的原因，由调用方显示。 */
  onError: (message: string) => void;
  scope?: SessionScope;
}) {
  /// path 是要标的附件；replace 非空时标完替换掉这张附件。
  const [annotating, setAnnotating] = useSessionState<AnnotationTarget | null>(scope, null);

  /// 附件卡上的「标注」：标完换成带框的那张。
  const annotate = (path: string) => setAnnotating(annotationTarget(attachmentsRef.current, path, path));
  // 大图里的「圈出来回复」（imageReply.ts）：标好的图作为新附件，不替换已有附件。
  const replyWithImage = useCallback((path: string) => setAnnotating(annotationTarget(attachmentsRef.current, path, null)), [attachmentsRef, setAnnotating]);
  const closeAnnotation = () => setAnnotating(null);
  const finishAnnotation = async ({ png, notes, boxes = [] }: { png: Blob | null; notes: string[]; boxes?: AnnotationBox[] }) => {
    const target = annotating;
    if (!target) return;
    const full = () => !target.replace && attachmentsRef.current.length >= ATTACHMENT_LIMIT
      && (png || !attachmentsRef.current.some(file => file.path === target.path));
    if (full()) {
      onError(t.chat.attachmentLimit(ATTACHMENT_LIMIT));
      return;
    }
    let path = target.path;
    if (png) {
      try {
        path = await savePastedAttachment(`screenshot-${target.label}.png`, base64OfBuffer(await png.arrayBuffer()));
      } catch (error) {
        onError(formatBackendError(error, t.locale));
        return;
      }
    }
    if (!isCurrentOperation()) return;
    if (full()) {
      onError(t.chat.attachmentLimit(ATTACHMENT_LIMIT));
      return;
    }
    const previous = attachmentsRef.current.find(file => file.path === target.replace);
    if (target.replace && !previous) return;
    setAnnotating(null);
    const next = attachmentOf(path);
    const lines = notes.map((note, index) => note ? `${target.label}${index + 1}. ${note}` : "").filter(Boolean);
    const block = lines.length ? [t.chat.annotateNotesIntro(target.label), ...lines].join("\n") : "";
    if (png) next.annotation = { label: target.label, source: target.path, boxes, block };
    setAttachments((current) => {
      if (target.replace) {
        if (path === target.replace) return current;
        if (current.some(file => file.path === path)) return current.filter(file => file.path !== target.replace);
        return current.map(file => file.path === target.replace ? next : file);
      }
      if (current.some(file => file.path === path)) return current;
      return [...current, next].slice(0, ATTACHMENT_LIMIT);
    });
    if (block || previous?.annotation?.block) {
      setPrompt(current => replaceNotes(current, previous?.annotation?.block, block));
    }
    requestAnimationFrame(() => promptInputRef.current?.focus());
  };
  /// 移除附件前调用：把这张图写进正文的说明一起拿掉。
  const dropNotes = (path: string) => {
    const block = attachmentsRef.current.find(file => file.path === path)?.annotation?.block;
    if (block) setPrompt(current => replaceNotes(current, block, ""));
  };

  return { annotating, annotate, replyWithImage, closeAnnotation, finishAnnotation, dropNotes };
}
