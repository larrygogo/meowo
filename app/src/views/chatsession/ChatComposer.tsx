// 对话会话的输入框：斜杠菜单（Meowo 自己执行的几条 + Agent 报的目录）、@ 文件补全、附件、↑ 取回历史、
// Enter 发送、空框 Esc（先归审批卡的两段式拒绝，再是两段式停止）。草稿（文字与附件）由窗口外壳保存：
// 引用、面板「添加到对话」、审查评论这些入口都在外壳，两种会话共用一份。
// 对话会话没有终端：不搬 TUI 草稿、不开 CLI 菜单、不发侧问，这些终端会话的分支不在这里。

import { useEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { hasEscLayers } from "../../escLayers";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { imeComposing } from "../../ime";
import { enterIntent, enterKeyHint, useHistoryRecall } from "../../features/composer/promptKeys";
import { useComposerHeight } from "../../features/composer/useComposerDraft";
import { icCollapse, icExpand } from "../../icons/glyphs.chat";
import { icPencil } from "../../icons/glyphs";
import { ComposeActions } from "../../features/composer/ComposeActions";
import { addMenuComposeItem } from "../../features/composer/composeBarItems";
import { addCommandEntry, addFilesEntry, addMentionEntry } from "../../features/composer/addMenuEntries";
import { chatSendButtonsComposeItem } from "../../features/send/composeBarItems";
import type { ToolbarItem } from "../../features/toolbarSlot/types";
import { AttachmentTiles } from "../chat/AttachmentTiles";
import { ComposerQuotes } from "../../features/composer/ComposerQuotes";
import { chatSlashMatches, type ChatSlashRow } from "../chat/chatSlashCommands";
import { usePromptCompletion } from "../../features/composer/useComposerCompletion";
import { SlashMenu } from "../../features/composer/SlashMenu";
import { AtMenu } from "../../features/composer/AtMenu";
import type { Attachment } from "../chat/drafts";
import { useSessionScope } from "../chat/sessionScope";

export type ComposerDraft = {
  /** 输入框里自己写的话（不含引用小框）。 */
  prompt: string;
  /** 输入框上方的引用小框（QuoteSelection 引进来的段落）。 */
  quotes: readonly string[];
  removeQuote: (index: number) => void;
  /** 整份换掉（↑ 召回）：带 `> ` 引用块的原文，引用回到小框、其余进输入框。 */
  setOutgoing: (text: string) => void;
  setPrompt: (next: string | ((prev: string) => string)) => void;
  attachments: Attachment[];
  inputRef: RefObject<HTMLTextAreaElement>;
  /** 附件超上限被截断之类的提示。 */
  notice: string;
  pasteFiles: (files: File[]) => void;
  chooseFiles: () => void;
  removeAttachment: (button: HTMLElement, path: string) => void;
  annotate: (path: string) => void;
};

type Props = {
  sessionId?: number;
  draft: ComposerDraft;
  slash: ChatSlashRow[] | null;
  cwd: string | null;
  /** 这家认 `@路径`（+ 菜单给「提及文件」）。 */
  mention: boolean;
  /** ↑ 取回的历史（自己发过的消息正文，旧在前）。 */
  history: readonly string[];
  placeholder: string;
  /** 门卡（目录已删、已被接替）：输入框整体停用，草稿原样可见。 */
  disabled: boolean;
  sending: boolean;
  /** 回合在跑且输入框空着：主圆钮是停止键。 */
  canInterrupt: boolean;
  interrupting: boolean;
  /** 有卡片待处理时发送被拦的说明（发送钮置灰并带这句提示）。 */
  sendBlocked: string | null;
  phone: boolean;
  onSubmit: () => void;
  onInterrupt: () => void;
  /** 回合在跑时 Ctrl+Enter（macOS ⌘+Enter）：停掉当前回合，再发这句。 */
  onInterruptSubmit: () => void;
  /** 空输入框里按 Esc：审批卡在等就归它（两段式拒绝），返回 true 表示已处理。 */
  onEscEmpty: () => boolean;
  onTyping: () => void;
  /** 底栏中间几项（模式、上下文、模型）的贡献，由页面给；＋ 与发送钮由输入框自己贡献。 */
  barItems: readonly ToolbarItem[];
  /** 输入框上方（门卡、排着的切换、提示）。 */
  above?: ReactNode;
  /** 输入框下方（错误条）。 */
  below?: ReactNode;
};

export function ChatComposer({ sessionId, draft, slash, cwd, mention, history, placeholder, disabled, sending, canInterrupt, interrupting, sendBlocked, phone, onSubmit, onInterrupt, onInterruptSubmit, onEscEmpty, onTyping, barItems, above, below }: Props) {
  const t = useT();
  const { prompt, setPrompt, attachments, inputRef } = draft;
  const scope = useSessionScope();
  // `/` 命令、`@` 文件补全与终端会话同一套（features/composer）；这里换成对话页的命令表，按名字和说明搜。
  const completion = usePromptCompletion<ChatSlashRow>({
    cwd, prompt, setPrompt, promptInputRef: inputRef, scope, commands: slash ?? undefined,
    match: slash ? (text) => chatSlashMatches(slash, text.charAt(0), text.slice(1)) : undefined,
  });
  const hasDraft = prompt.trim().length > 0 || draft.quotes.length > 0 || attachments.length > 0;
  const stopMode = canInterrupt && !hasDraft;

  // ↑ 取回历史：空框（或已在浏览态）时往前翻，↓ 往回，翻回最新回到空框；手动编辑退出浏览态。
  const { recallKey, leaveRecall } = useHistoryRecall({ history, idle: !hasDraft, apply: draft.setOutgoing, inputRef });
  // 空框 Esc 停止的两段式：第一下只在占位里亮「再按 Esc 中断」，3 秒内第二下才停。
  const [escArmed, setEscArmed] = useState(false);
  useEffect(() => {
    if (!escArmed) return;
    const timer = window.setTimeout(() => setEscArmed(false), 3_000);
    return () => window.clearTimeout(timer);
  }, [escArmed]);
  useEffect(() => { setEscArmed(false); }, [stopMode]);
  // 即使不重挂组件，换会话也要清补全、历史浏览游标和两段式 Esc 武装态，防止串到新会话。
  const prevSessionRef = useRef(sessionId);
  useEffect(() => {
    if (prevSessionRef.current === sessionId) return;
    prevSessionRef.current = sessionId;
    scope.reset();
    leaveRecall();
    setEscArmed(false);
  }, [sessionId, scope, leaveRecall]);

  // 随内容长高；写长了给展开钮，展开后拉到约半屏，清空自动收回（与终端会话输入框同一份）。
  const { composerExpanded: expanded, setComposerExpanded: setExpanded, promptLong } = useComposerHeight({ prompt, view: "chat", promptInputRef: inputRef });

  const insert = (token: string, atStart = false) => {
    const el = inputRef.current;
    const caret = atStart ? 0 : (el?.selectionStart ?? prompt.length);
    const before = prompt.slice(0, caret);
    const piece = !atStart && before && !/\s$/.test(before) ? ` ${token}` : token;
    const next = before + piece + prompt.slice(caret);
    const at = before.length + piece.length;
    setPrompt(next);
    requestAnimationFrame(() => {
      inputRef.current?.focus();
      inputRef.current?.setSelectionRange(at, at);
    });
  };
  return (
    <footer className={"chat-compose" + (expanded ? " is-expanded" : "")}>
      {(promptLong || expanded) && !phone && (
        <button
          type="button"
          className="chat-compose-expand"
          aria-label={expanded ? t.chat.composerCollapse : t.chat.composerExpand}
          data-tip={expanded ? t.chat.composerCollapse : t.chat.composerExpand}
          aria-pressed={expanded}
          onClick={() => { setExpanded((v) => !v); inputRef.current?.focus(); }}
        >
          <Icon glyph={expanded ? icCollapse : icExpand} size={14} />
        </button>
      )}
      {above}
      <SlashMenu completion={completion} compactChrome={phone} prompt={prompt} setPrompt={setPrompt} promptInputRef={inputRef} t={t} />
      <AtMenu completion={completion} />
      <ComposerQuotes quotes={draft.quotes} onRemove={draft.removeQuote} onFocusInput={() => inputRef.current?.focus()} />
      <AttachmentTiles files={attachments} onRemove={(event, file) => draft.removeAttachment(event.currentTarget, file.path)}
        imageExtra={(file) => <button type="button" className="chat-attachment-annotate" aria-label={`${t.chat.annotate} ${file.name}`} data-tip={t.chat.annotate} onClick={() => draft.annotate(file.path)}>
          <Icon glyph={icPencil} size={12} />
        </button>} />
      {draft.notice && <div className="chat-send-error" role="status"><span>{draft.notice}</span></div>}
      <textarea
        ref={inputRef}
        value={prompt}
        rows={1}
        enterKeyHint={enterKeyHint()}
        aria-label={t.chat.inputLabel}
        role="combobox"
        aria-autocomplete="list"
        {...completion.comboboxAria}
        disabled={disabled}
        placeholder={escArmed && stopMode ? t.chat.escInterruptArmed : sendBlocked ?? placeholder}
        onChange={(event) => {
          setPrompt(event.target.value);
          onTyping();
          completion.restartSlash();
          leaveRecall();
          completion.trackAtToken(event.target);
        }}
        onPaste={(event) => {
          const files = Array.from(event.clipboardData?.files ?? []);
          if (files.length === 0) return;
          // 有文件就整次接管：默认行为会把文件名当正文粘进输入框。
          event.preventDefault();
          draft.pasteFiles(files);
        }}
        onKeyDown={(event) => {
          // 补全菜单开着时按键先归菜单：↑↓ 移动，Enter/Tab 写入（不是发送），Esc 收起。
          if (completion.completionKeyDown(event)) return;
          if (recallKey(event)) return;
          if (event.key === "Escape" && !prompt.trim() && draft.quotes.length === 0 && !imeComposing(event)) {
            if (!hasEscLayers() && onEscEmpty()) { event.preventDefault(); return; }
            // 没有待审批时，空框 Esc = 停止当前回合（走查 C-9），两段式；浮层开着时 Esc 归浮层。
            if (stopMode && !interrupting && !hasEscLayers()) {
              event.preventDefault();
              if (!escArmed) { setEscArmed(true); return; }
              setEscArmed(false);
              onInterrupt();
              return;
            }
          }
          const intent = enterIntent(event);
          if (!intent) return;
          event.preventDefault();
          // 占位许诺的「Ctrl+Enter 中断并发送」：此前与裸 Enter 同走 onSubmit，回合在跑时只是排队。
          if (intent === "modSend" && canInterrupt && hasDraft) {
            if (!interrupting) onInterruptSubmit();
            return;
          }
          onSubmit();
        }}
      />
      {/* 底栏是插槽实例（D9/D10，与终端会话同一个 ComposeActions）：＋ 与发送钮由输入框贡献，
          中间的模式、上下文、模型由页面贡献（barItems）。 */}
      <ComposeActions
        items={[
          addMenuComposeItem({
            phone,
            disabled,
            entries: [
              addFilesEntry(t, draft.chooseFiles),
              addCommandEntry(t, { available: (slash?.length ?? 0) > 0, blocked: prompt.trim().length > 0, run: () => insert("/", true) }),
              addMentionEntry(t, { available: !!mention, run: () => insert("@") }),
            ],
          }),
          ...barItems,
          chatSendButtonsComposeItem({ disabled, sending, canInterrupt, interrupting, hasDraft, stopMode, sendBlocked, inputRef, onSubmit, onInterrupt, t }),
        ]}
      />
      {below}
    </footer>
  );
}
