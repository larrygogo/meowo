import { useCallback, useEffect, useRef, useState } from "react";
import { actOnDelegation, getDelegation } from "../../api";
import type { Delegation } from "../../generated/contracts/Delegation";
import type { DelegationKind } from "../../generated/contracts/DelegationKind";
import { useTauriEvent } from "../../hooks/useTauriEvent";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { useDelegationEditor } from "./DelegationEditors";

type Change = Pick<Delegation, "parentId" | "childId">;
export type ParentAction = Extract<DelegationKind, "answer" | "revise" | "pause" | "resume" | "stop" | "accept">;

export function useDelegation(sessionId: number) {
  const [task, setTask] = useState<Delegation | null>();
  const [readError, setReadError] = useState("");
  const [{ draft, request }, update] = useDelegationEditor(sessionId);
  const busy = !!request && request.error === undefined;
  const actionError = request?.dispatchId === task?.dispatchId ? request?.error : "";
  const body = task?.parentId === sessionId && draft?.taskId === task.taskId ? draft.body : "";
  const setBody = (value: string) => {
    if (task?.parentId !== sessionId) return;
    update((editor) => ({ ...editor, draft: value ? { taskId: task.taskId, body: value } : undefined }));
  };
  const locked = useRef(false);
  const sequence = useRef(0);
  const { locale } = useT();

  // 历史和暂停中的任务不依赖当前账号的派发能力。只在挂载和宿主通知时读一次，无定时轮询。
  const refresh = useCallback(async () => {
    const order = ++sequence.current;
    try {
      const value = await getDelegation(sessionId);
      if (order !== sequence.current) return;
      setTask(value);
      setReadError("");
    } catch (e) {
      if (order === sequence.current) setReadError(formatBackendError(e, locale));
    }
  }, [sessionId, locale]);
  useTauriEvent<Change>("delegation-changed", ({ payload }) => {
    if (payload.parentId === sessionId || payload.childId === sessionId) void refresh();
  });
  // 切回账号时主会话可能仍在忙。提示按当前账号刷新，不必等下一次任务进度。
  useTauriEvent<string>("active-profile-changed", ({ payload }) => {
    if (payload === task?.provider) void refresh();
  }, !!task);
  useEffect(() => { void refresh(); }, [refresh]);
  // 切回时旧操作若还没结束，操作结果会送给已卸载的页面。结束后再读一次当前版本。
  const inherited = useRef(busy);
  useEffect(() => {
    if (inherited.current && !busy) {
      inherited.current = false;
      void refresh();
    }
  }, [busy, refresh]);

  // 网络或进程中断时，重试同一内容须沿用原编号；变更指派、版本或正文才算另一次操作。
  const submit = async (key: string, send: (id: string) => Promise<Delegation>, sendingDraft = false) => {
    if (locked.current || busy) return false;
    const pending = { key, id: request?.key === key ? request.id : crypto.randomUUID(), dispatchId: task?.dispatchId };
    locked.current = true;
    update((editor) => ({ ...editor, request: pending }));
    const order = ++sequence.current;
    try {
      const result = await send(pending.id);
      // 发送后用户可能已经继续输入，甚至改成了相同文字。只清除提交时的那份草稿。
      update((editor) => ({ draft: sendingDraft && editor.draft === draft ? undefined : editor.draft }));
      // 操作过程中收到事件时，以最新快照为准，不用操作返回的旧状态覆盖它。
      if (order === sequence.current) {
        setTask(result);
        setReadError("");
      } else void refresh();
      return true;
    } catch (e) {
      const error = formatBackendError(e, locale);
      update((editor) => ({ ...editor, request: { ...pending, error } }));
      void refresh();
      return false;
    } finally {
      locked.current = false;
    }
  };

  const act = (d: Delegation, kind: ParentAction) => {
    const sendingDraft = kind === "answer" || kind === "revise";
    const text = sendingDraft ? body.trim() : "";
    return submit(JSON.stringify([d.dispatchId, d.version, kind, text]), (id) =>
      actOnDelegation(sessionId, { id, dispatchId: d.dispatchId, version: d.version, kind, body: text, evidence: null }), sendingDraft);
  };

  return { task, busy, body, setBody, error: readError || actionError, refresh, act };
}
