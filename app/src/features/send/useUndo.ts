// 撤回（对照 Kimi 用户消息上的「撤回」）：哪些消息能撤、撤回的界面流程（收掉本地消息、原文放回输入框、
// 按结局报错）。终端协议在 chat/undoTerminal。代码原样搬自 ChatWindow，行为不变；没有 effect。
import { useMemo, useRef, type Dispatch, type MutableRefObject, type RefObject, type SetStateAction } from "react";
import type { ChatItem, ChatUi } from "../../api";
import { appConfirm } from "../../confirm";
import type { useT } from "../../i18n";
import { logChatEvent } from "../../views/chat/chatDiag";
import { rejectedUndoTarget } from "../../views/chat/rejectedRecovery";
import { performUndo, undoConfirmMessage } from "../../views/chat/undoTerminal";
import type { SetSendError } from "../terminalIo/useTerminalIo";

type T = ReturnType<typeof useT>;

export type UndoDeps = {
  sessionId: number;
  t: T;
  chatUi: ChatUi | null;
  tone: string;
  toneRef: MutableRefObject<string>;
  /** 旧对话页在屏上（撤回入口只挂在那里）。 */
  chatShown: boolean;
  items: ChatItem[];
  itemsRef: MutableRefObject<ChatItem[]>;
  setItemsFor: (sessionId: number, update: (current: ChatItem[]) => ChatItem[]) => void;
  /** 立刻重读一次（撤回以 transcript 为准）。 */
  refreshRef: MutableRefObject<(() => Promise<void>) | null>;
  /** 撤回等待期间为 true：时间线据此采信「撤掉唯一一轮」的空重灌。 */
  undoPendingRef: MutableRefObject<boolean>;
  setPrompt: Dispatch<SetStateAction<string>>;
  promptInputRef: RefObject<HTMLTextAreaElement | null>;
  isCurrentOperation: () => boolean;
  setSendError: SetSendError;
  setUndoNotice: Dispatch<SetStateAction<boolean>>;
  /** 发送管线注入：发送守卫、写前切回主会话、回车前复核。 */
  withSendGuard: (body: () => Promise<boolean>) => Promise<boolean>;
  leaveSubagentViewBeforeWrite: (strict?: boolean) => Promise<boolean>;
  attentionAbort: () => string | null;
};

export function useUndo({
  sessionId, t, chatUi, tone, toneRef, chatShown, items, itemsRef, setItemsFor, refreshRef, undoPendingRef,
  setPrompt, promptInputRef, isCurrentOperation, setSendError, setUndoNotice, withSendGuard, leaveSubagentViewBeforeWrite, attentionAbort,
}: UndoDeps) {
  /// 撤回某条用户消息及之后的内容（对照 Kimi 用户消息上的「撤回」）：发插件声明的撤回命令，
  /// 带参的（kimi `/undo N`）N = 这条起往后的非插话用户消息数（CLI 不把插话算一轮）；不带参的
  /// （opencode）一次一轮，只有最后一条可撤；菜单式的（claude `/rewind`）在菜单里上移 N 格。
  /// 生效以 transcript 为准——这条消息从对话里消失才算成，再把原文放回输入框；屏幕上的拒绝行
  /// 原样报给用户。菜单式撤回不写 transcript，以屏幕为准，成功后本地收掉被撤的消息（下一条
  /// 消息落盘时读取层按分叉收回，与本地一致）。
  const undoFrom = async (id: string, text: string, confirmed = false) => {
    const control = chatUi?.undo;
    if (!control) return;
    if (toneRef.current === "running") { setSendError(t.chat.undoBusy); return; }
    const list = itemsRef.current;
    const index = list.findIndex((item) => item.id === id);
    if (index < 0) return;
    const turns = list.slice(index).filter((item) => item.type === "user_text" && !item.interjected && !item.to_agent).length;
    if (turns === 0) return;
    if (!control.count_arg && !control.menu && turns !== 1) return;
    const yes = confirmed || await appConfirm(undoConfirmMessage(t, control), { title: t.chat.undoTitle, danger: true, confirmLabel: t.chat.undoConfirmLabel });
    if (!yes || !isCurrentOperation()) return;
    // 终端协议在 chat/undoTerminal；这里只管界面：收掉本地消息、原文放回输入框、按结局报错。
    await withSendGuard(async () => {
      // `/rewind` 写进子代理视图会进子代理的 composer：先切回，切不回不撤（横幅说明）。
      if (!await leaveSubagentViewBeforeWrite(true)) return false;
      const outcome = await performUndo({
        sessionId,
        control,
        turns,
        text,
        composer: chatUi?.composer,
        attentionAbort,
        isCurrent: isCurrentOperation,
        stillHas: async () => {
          await refreshRef.current?.();
          return itemsRef.current.some((item) => item.id === id);
        },
        // 终端输入框里原有的草稿：接在对话页输入框已有内容后面，撤回成功与否都不丢。
        onDraftMoved: (draft) => setPrompt((current) => current.trim() ? `${current}\n\n${draft}` : draft),
        onUndone: () => {
          // 菜单式撤回不写 transcript：本地先收掉被撤的消息（下一条落盘时读取层按分叉收回）。
          if (control.menu) {
            setItemsFor(sessionId, (current) => {
              const at = current.findIndex((item) => item.id === id);
              return at < 0 ? current : current.slice(0, at);
            });
          }
          // 输入框里已有草稿就接在原文后面，不覆盖用户正在写的东西。
          setPrompt((current) => current.trim() ? `${text}\n\n${current}` : text);
        },
        onPending: (pending) => { undoPendingRef.current = pending; },
      });
      // 撤回没成或没确认：原因用结局的代码，CLI 拒绝时的那行原文不落日志。
      if (outcome.kind !== "done" && outcome.kind !== "stale") logChatEvent(sessionId, { kind: "undo_failed", reason: outcome.kind });
      else if (outcome.kind === "done" && !outcome.clean) logChatEvent(sessionId, { kind: "undo_failed", reason: outcome.retryClear ? "input_residue" : "input_unreadable" });
      switch (outcome.kind) {
        case "done":
          if (outcome.clean) setUndoNotice(true);
          // 撤回成功，但 CLI 放回它自己输入框的原文没清掉：不清就会拼进下一条消息。Meowo 能再按一次
          // CLI 的清空键（retryClear），不叫用户去终端清（用户 2026-11-10：「不要让用户去终端去清除」）。
          else if (!outcome.retryClear) setSendError(t.chat.undoInputUnreadable, { terminal: true });
          else {
            const { retryClear } = outcome;
            setSendError(t.chat.undoInputResidue, {
            retryLabel: t.chat.undoClearInput,
            retry: () => void withSendGuard(async () => {
              if (await retryClear()) { setUndoNotice(true); return true; }
              setSendError(t.chat.undoInputUnreadable, { terminal: true });
              return false;
            }),
            terminal: true,
            });
          }
          promptInputRef.current?.focus();
          return true;
        // 终端输入框里有草稿、没能自动清空：什么都还没撤，原样再来一次是安全的（不再弹确认，
        // 用户刚确认过）。
        case "composer_busy": setSendError(t.chat.undoComposerBusy, { retry: () => void undoFromRef.current(id, text, true), terminal: true }); return false;
        case "mismatch": setSendError(t.chat.undoMenuMismatch); return false;
        case "rejected": setSendError(t.chat.undoRejected(outcome.line)); return false;
        // 没等到撤回生效：命令已经发出，可能只是 CLI 慢，重试有撤两轮的风险，只给看终端画面。
        case "unconfirmed": setSendError(t.chat.undoUnconfirmed, { terminal: true }); return false;
        case "stale": return false;
      }
    });
  };
  const undoFromRef = useRef(undoFrom);
  undoFromRef.current = undoFrom;
  // 能撤回的用户消息：当前段（接续的前序段不在这个 CLI 进程的上下文里）、非插话、不是发给子代理的（不算主会话的一轮），且空闲时
  // （kimi 的 /undo 只在空闲可用）。运行中整个置空——流式期间 items 每轮都变，不必跟着重算。
  // 撤回命令不带轮数、也不是菜单式的（opencode）只能撤最近一轮，只挂最后一条。
  const undoAvailable = !!chatUi?.undo && tone !== "running" && chatShown;
  const undoStepwise = chatUi?.undo ? !chatUi.undo.count_arg && !chatUi.undo.menu : false;
  const undoableIds = useMemo(() => {
    if (!undoAvailable) return undefined;
    const ids = items.filter((item) => item.type === "user_text" && !item.interjected && !item.to_agent).map((item) => item.id);
    return new Set(undoStepwise ? ids.slice(-1) : ids);
  }, [undoAvailable, undoStepwise, items]);
  const rejectedUndo = useMemo(() => rejectedUndoTarget(items, undoableIds), [items, undoableIds]);
  return { undoFrom, undoFromRef, undoableIds, rejectedUndo };
}
