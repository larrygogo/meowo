import type { RefObject, SetStateAction } from "react";
import { hasEscLayers } from "../../escLayers";
import { useT } from "../../i18n";
import { enterSends, imeComposing } from "../../ime";
import { remoteUi } from "../../remoteMode";
import { cardLockHint, type CardLock } from "../../views/chat/composerCardLock";
import { runningPlaceholder, runningSendMode } from "../../views/chat/sendCopy";
import type { SessionGates } from "../sessionGate/useSessionGates";
import type { ComposerCompletion } from "./useComposerCompletion";
import type { ComposerDraft } from "./useComposerDraft";

type T = ReturnType<typeof useT>;

export type ComposerInputProps = {
  composer: ComposerDraft;
  completion: ComposerCompletion;
  promptInputRef: RefObject<HTMLTextAreaElement>;
  setSendError: (value: SetStateAction<string>) => void;
  pasteAttachments: (files: File[]) => Promise<void>;
  disabled: boolean;
  retiredGate: SessionGates["retiredGate"];
  cardLock: CardLock;
  needsTakeover: boolean;
  background: boolean;
  running: boolean;
  sendMode: ReturnType<typeof runningSendMode>;
  canInterrupt: boolean;
  hasDraft: boolean;
  sendPrompt: () => Promise<void>;
  interruptAndSend: () => Promise<void>;
  suggestion: string | null;
  acceptSuggestion: (suggestion: string) => void;
  chatShown: boolean;
  approval: {
    folded: boolean;
    canDeny: boolean;
    confirmDeny: (run: () => void) => void;
    deny: () => void;
  };
  stop: {
    mode: boolean;
    interrupting: boolean;
    approvalPresent: boolean;
    terminalAttentionPresent: boolean;
    armed: boolean;
    setArmed: (armed: boolean) => void;
    interrupt: () => void;
  };
  t: T;
};

export function composerPlaceholder({ escInterruptArmed, stopMode, retiredGate, cardLock, needsTakeover, background, running, sendMode, canInterrupt, t }: {
  escInterruptArmed: boolean;
  stopMode: boolean;
  retiredGate: SessionGates["retiredGate"];
  cardLock: CardLock;
  needsTakeover: boolean;
  background: boolean;
  running: boolean;
  sendMode: ReturnType<typeof runningSendMode>;
  canInterrupt: boolean;
  t: T;
}): string {
  if (escInterruptArmed && stopMode) return t.chat.escInterruptArmed;
  if (retiredGate) return retiredGate.resumable ? t.chat.managedRetiredInputResumable : t.chat.managedRetiredInputUnbound;
  if (cardLock.send) return cardLockHint(cardLock, t);
  if (needsTakeover && !background) return t.chat.inputUnavailable;
  if (running) return runningPlaceholder(t, sendMode, { canInterrupt, remote: remoteUi() });
  return remoteUi() ? t.chat.inputPlaceholderRemote : t.chat.inputPlaceholder;
}

export function ComposerInput(props: ComposerInputProps) {
  const {
    composer, completion, promptInputRef, setSendError, pasteAttachments, disabled, retiredGate, cardLock,
    needsTakeover, background, running, sendMode, canInterrupt, hasDraft, sendPrompt, interruptAndSend,
    suggestion, acceptSuggestion, chatShown, approval, stop, t,
  } = props;
  const prompt = composer.prompt;
  return <textarea
    enterKeyHint={enterSends() ? "send" : "enter"}
    ref={promptInputRef}
    value={prompt}
    rows={1}
    aria-label={t.chat.inputLabel}
    role="combobox"
    aria-autocomplete="list"
    {...completion.comboboxAria}
    disabled={disabled}
    placeholder={composerPlaceholder({
      escInterruptArmed: stop.armed, stopMode: stop.mode, retiredGate, cardLock,
      needsTakeover, background, running, sendMode, canInterrupt, t,
    })}
    onChange={(event) => {
      composer.setPrompt(event.target.value);
      setSendError("");
      completion.restartSlash();
      composer.leaveRecall();
      completion.trackAtToken(event.target);
    }}
    onPaste={(event) => {
      const files = Array.from(event.clipboardData?.files ?? []);
      if (files.length === 0) return;
      event.preventDefault();
      void pasteAttachments(files);
    }}
    onKeyDown={(event) => {
      if (event.key === "Tab" && !event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey && !imeComposing(event)
        && suggestion && !running && !prompt.trim()) {
        event.preventDefault();
        acceptSuggestion(suggestion);
        return;
      }
      if (completion.completionKeyDown(event)) return;
      if (composer.recallKey(event)) return;
      if (event.key === "Escape" && !prompt.trim() && composer.quotes.length === 0 && !imeComposing(event) && chatShown) {
        if (approval.folded) return;
        if (approval.canDeny) {
          event.preventDefault();
          approval.confirmDeny(approval.deny);
          return;
        }
        if (stop.mode && !stop.interrupting && !stop.approvalPresent && !stop.terminalAttentionPresent && !hasEscLayers()) {
          event.preventDefault();
          if (!stop.armed) { stop.setArmed(true); return; }
          stop.setArmed(false);
          stop.interrupt();
          return;
        }
      }
      if (event.key === "Enter" && (event.ctrlKey || event.metaKey) && !imeComposing(event)) {
        event.preventDefault();
        if (canInterrupt && hasDraft) void interruptAndSend();
        else void sendPrompt();
        return;
      }
      // 手机触屏上回车留给换行，发送走发送钮。
      if (event.key === "Enter" && !event.shiftKey && !imeComposing(event) && enterSends()) {
        event.preventDefault();
        void sendPrompt();
      }
    }}
  />;
}
