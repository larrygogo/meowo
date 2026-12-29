import { useEffect, useRef } from "react";
import { actOnDelegation } from "../../api";
import type { Delegation } from "../../generated/contracts/Delegation";
import type { DelegationKind } from "../../generated/contracts/DelegationKind";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import type { Attachment } from "../../views/chat/drafts";
import { useTaskEditor } from "./DelegationEditors";

export type ParentAction = Extract<DelegationKind, "answer" | "pause" | "resume" | "stop">;

const EMPTY_ATTACHMENTS: Attachment[] = [];

function toDraft(body: string, attachments: Attachment[]) {
  if (!body && attachments.length === 0) return undefined;
  return attachments.length > 0 ? { body, attachments } : { body };
}

/** 用户对一件任务的操作。草稿、附件、在途请求和报错都只属于这一件。 */
export function useTaskActions(task: Delegation, refresh: () => Promise<void>) {
  const { locale } = useT();
  const [editor, update] = useTaskEditor(task.taskId);
  const { draft, request } = editor;
  const body = draft?.body ?? "";
  const attachments = draft?.attachments ?? EMPTY_ATTACHMENTS;
  const busy = !!request && request.error === undefined;
  const error = request?.dispatchId === task.dispatchId ? request.error ?? "" : "";
  const locked = useRef(false);
  const setBody = (value: string) =>
    update((prev) => ({ ...prev, draft: toDraft(value, prev.draft?.attachments ?? []) }));
  const setAttachments = (next: Attachment[] | ((current: Attachment[]) => Attachment[])) =>
    update((prev) => {
      const current = prev.draft?.attachments ?? [];
      const resolved = typeof next === "function" ? next(current) : next;
      return { ...prev, draft: toDraft(prev.draft?.body ?? "", resolved) };
    });

  // 操作发出后换到别处再回来，结果会送给已卸载的那一份。结束后再读一次当前版本。
  const inherited = useRef(busy);
  useEffect(() => {
    if (inherited.current && !busy) {
      inherited.current = false;
      void refresh();
    }
  }, [busy, refresh]);

  const act = async (kind: ParentAction) => {
    if (locked.current || busy) return;
    const sendingDraft = kind === "answer";
    const text = sendingDraft ? body.trim() : "";
    const files = sendingDraft ? attachments.map((file) => file.path) : [];
    const { dispatchId, version, parentId } = task;
    // 网络或进程中断时，重试同一内容须沿用原编号。变更指派、版本、正文或附件才算另一次操作。
    const key = JSON.stringify([dispatchId, version, kind, text, files]);
    const pending = { key, id: request?.key === key ? request.id : crypto.randomUUID(), dispatchId };
    locked.current = true;
    update((prev) => ({ ...prev, request: pending }));
    try {
      await actOnDelegation(parentId, {
        id: pending.id,
        dispatchId,
        version,
        kind,
        body: text,
        evidence: null,
        ...(files.length > 0 ? { attachments: files } : {}),
      });
      // 发送后用户可能已经继续输入。只清除提交时的那份草稿。
      update((prev) => ({ ...prev, draft: sendingDraft && prev.draft === draft ? undefined : prev.draft }));
      await refresh();
      update((prev) => ({ draft: prev.draft }));
    } catch (e) {
      const message = formatBackendError(e, locale);
      update((prev) => ({ ...prev, request: { ...pending, error: message } }));
      void refresh();
    } finally {
      locked.current = false;
    }
  };

  return { busy, body, setBody, attachments, setAttachments, error, act };
}

export type TaskActions = ReturnType<typeof useTaskActions>;
