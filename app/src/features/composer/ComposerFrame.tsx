import type { ComponentProps, Dispatch, RefObject, SetStateAction } from "react";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icClock, icCollapse, icExpand } from "../../icons/glyphs.chat";
import { ReviewBar } from "../../views/chat/ReviewBar";
import { SubagentViewNotice } from "../../views/chat/SubagentViewNotice";
import { ComposeGate } from "../sessionGate/ComposeGate";
import { SendErrorBar, type SendErrorBarProps } from "../send/SendErrorBar";
import { AtMenu } from "./AtMenu";
import { ComposeActions } from "./ComposeActions";
import { ComposerAttachmentStrip } from "./ComposerAttachmentStrip";
import { ComposerInput, type ComposerInputProps } from "./ComposerInput";
import { ComposerQuotes } from "./ComposerQuotes";
import { SlashMenu } from "./SlashMenu";
import type { ComposerAttachments } from "./useComposerAttachments";
import type { ComposerCompletion } from "./useComposerCompletion";
import type { ComposerDraft } from "./useComposerDraft";

type T = ReturnType<typeof useT>;

export type ComposerFrameProps = {
  sessionId: number;
  composeRef: RefObject<HTMLElement>;
  dirGone: boolean;
  locked: boolean;
  expanded: boolean;
  setExpanded: Dispatch<SetStateAction<boolean>>;
  promptLong: boolean;
  compactChrome: boolean;
  showExternalViewerHint: boolean;
  gates: ComponentProps<typeof ComposeGate>;
  composerGated: boolean;
  superseded: boolean;
  composer: ComposerDraft;
  completion: ComposerCompletion;
  composerFiles: ComposerAttachments;
  review: ComponentProps<typeof ReviewBar>;
  settingsNotice: { notice: string | null; deferred: boolean; cancel: () => void };
  suggestion: string | null;
  running: boolean;
  acceptSuggestion: (suggestion: string) => void;
  input: ComposerInputProps;
  actions: ComponentProps<typeof ComposeActions>;
  errorBar: SendErrorBarProps;
  /** name 为 null 时横幅写「未命名」（SubagentViewNotice 兜底），别在上游收成空串。 */
  subagent: { shown: boolean; name: string | null; busy: boolean; onBack: () => void };
  nativeDraftMoved: boolean;
  dismissNativeDraft: () => void;
  undoNotice: boolean;
  dismissUndo: () => void;
  copyNotice: string | null;
  t: T;
};

export function ComposerFrame(props: ComposerFrameProps) {
  const {
    sessionId, composeRef, dirGone, locked, expanded, setExpanded, promptLong, compactChrome,
    showExternalViewerHint, gates, composerGated, superseded, composer, completion, composerFiles, review,
    settingsNotice, suggestion, running, acceptSuggestion, input, actions, errorBar, subagent,
    nativeDraftMoved, dismissNativeDraft, undoNotice, dismissUndo, copyNotice, t,
  } = props;
  return <footer ref={composeRef} className={"chat-compose" + (dirGone ? " is-dir-gone" : "") + (locked ? " is-locked" : "") + (expanded ? " is-expanded" : "")}>
    {(promptLong || expanded) && !compactChrome && (
      <button
        type="button"
        className="chat-compose-expand"
        aria-label={expanded ? t.chat.composerCollapse : t.chat.composerExpand}
        data-tip={expanded ? t.chat.composerCollapse : t.chat.composerExpand}
        aria-pressed={expanded}
        onClick={() => { setExpanded((value) => !value); input.promptInputRef.current?.focus(); }}
      >
        <Icon glyph={expanded ? icCollapse : icExpand} size={14} />
      </button>
    )}
    {showExternalViewerHint && (
      <div className="chat-compose-gate is-external-viewers" role="status">
        <span>{t.chat.externalViewerHint}</span>
      </div>
    )}
    <ComposeGate {...gates} />
    {!dirGone && <>
      <SlashMenu completion={completion} compactChrome={compactChrome} prompt={composer.prompt} setPrompt={composer.setPrompt} promptInputRef={input.promptInputRef} t={t} />
      <AtMenu completion={completion} />
      <ReviewBar key={sessionId} {...review} />
      <ComposerQuotes quotes={composer.quotes} onRemove={composer.removeQuote} onFocusInput={() => input.promptInputRef.current?.focus()} />
      <ComposerAttachmentStrip attachments={composer.attachments} notice={composerFiles.attachmentNotice} onRemove={composerFiles.removeAttachment} onAnnotate={composerFiles.annotate} />
      {settingsNotice.notice && (settingsNotice.deferred ? (
        <div className="chat-deferred" role="status" data-tip={t.chat.settingsDeferredTip}>
          <Icon glyph={icClock} size={12} className="chat-deferred-icon" />
          <span className="chat-deferred-text">{settingsNotice.notice}</span>
          <button type="button" className="chat-deferred-cancel" onClick={settingsNotice.cancel}>{t.chat.settingsDeferredCancel}</button>
        </div>
      ) : <div className="chat-send-error" role="status"><span>{settingsNotice.notice}</span></div>)}
      {suggestion && !running && !composer.prompt.trim() && !composerGated && !superseded && (
        <div className="chat-suggest">
          <button type="button" className="chat-suggest-chip" data-tip={t.chat.suggestTip} onClick={() => acceptSuggestion(suggestion)}>
            <span className="chat-suggest-label">{t.chat.suggestLabel}</span>
            <span className="chat-suggest-text">{suggestion}</span>
            {!compactChrome && <kbd className="chat-suggest-key">Tab</kbd>}
          </button>
        </div>
      )}
      <ComposerInput {...input} />
      <ComposeActions {...actions} />
      <SendErrorBar {...errorBar} />
      {subagent.shown && <SubagentViewNotice name={subagent.name} busy={subagent.busy} onBack={subagent.onBack} />}
      {nativeDraftMoved && <div className="chat-send-error" role="status">
        <span>{t.chat.nativeDraftMoved}</span>
        <button type="button" className="chat-send-takeover" onClick={dismissNativeDraft}>{t.chat.slashMenuDismiss}</button>
      </div>}
      {undoNotice && <div className="chat-send-error" role="status">
        <span>{t.chat.undoDone}</span>
        <button type="button" className="chat-send-takeover" onClick={dismissUndo}>{t.chat.slashMenuDismiss}</button>
      </div>}
      {copyNotice && <div className="chat-send-error" role="status"><span>{copyNotice}</span></div>}
    </>}
  </footer>;
}
