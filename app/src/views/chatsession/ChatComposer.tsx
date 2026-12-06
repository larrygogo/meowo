// 对话会话的输入框：斜杠菜单（Meowo 自己执行的几条 + Agent 报的目录）、@ 文件补全、附件、↑ 取回历史、
// Enter 发送、空框 Esc（先归审批卡的两段式拒绝，再是两段式停止）。草稿（文字与附件）由窗口外壳保存：
// 引用、面板「添加到对话」、审查评论这些入口都在外壳，两种会话共用一份。
// 对话会话没有终端：不搬 TUI 草稿、不开 CLI 菜单、不发侧问，这些终端会话的分支不在这里。

import { useEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { hasEscLayers } from "../../escLayers";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { imeComposing } from "../../ime";
import { icArrowUp, icCollapse, icExpand, icFile, icStop } from "../../icons/glyphs.chat";
import { icPencil } from "../../icons/glyphs";
import { remoteUi } from "../../remoteMode";
import { AddMenu } from "../chat/AddMenu";
import { BottomSheet } from "../chat/BottomSheet";
import { ImageRef } from "../chat/Message";
import { chatSlashMatches, type ChatSlashRow } from "../chat/chatSlashCommands";
import { detectAtToken, useAtFileCompletion, useSlashCompletion } from "../chat/composerCompletion";
import { formatBytes, type Attachment } from "../chat/drafts";

export type ComposerDraft = {
  prompt: string;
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
  /** 底栏（模式、上下文、模型）。 */
  footer: ReactNode;
  /** 输入框上方（门卡、排着的切换、提示）。 */
  above?: ReactNode;
  /** 输入框下方（错误条）。 */
  below?: ReactNode;
};

export function ChatComposer({ draft, slash, cwd, mention, history, placeholder, disabled, sending, canInterrupt, interrupting, sendBlocked, phone, onSubmit, onInterrupt, onInterruptSubmit, onEscEmpty, onTyping, footer, above, below }: Props) {
  const t = useT();
  const { prompt, setPrompt, attachments, inputRef } = draft;
  const { atQuery, setAtQuery, atFiles, setAtFiles, atActive, setAtIndex, pickAtFile } =
    useAtFileCompletion({ cwd, prompt, setPrompt, promptInputRef: inputRef });
  const { setSlashIndex, slashDismissed, setSlashDismissed, slashMenuRef, slashMatches, slashActive, slashArgHint } =
    useSlashCompletion<ChatSlashRow>(prompt, slash ?? undefined, slash ? (text) => chatSlashMatches(slash, text.charAt(0), text.slice(1)) : undefined);
  const hasDraft = prompt.trim().length > 0 || attachments.length > 0;
  const stopMode = canInterrupt && !hasDraft;

  // ↑ 取回历史：空框（或已在浏览态）时往前翻，↓ 往回，翻回最新回到空框；手动编辑退出浏览态。
  const historyNavRef = useRef<{ index: number } | null>(null);
  // 空框 Esc 停止的两段式：第一下只在占位里亮「再按 Esc 中断」，3 秒内第二下才停。
  const [escArmed, setEscArmed] = useState(false);
  useEffect(() => {
    if (!escArmed) return;
    const timer = window.setTimeout(() => setEscArmed(false), 3_000);
    return () => window.clearTimeout(timer);
  }, [escArmed]);
  useEffect(() => { setEscArmed(false); }, [stopMode]);

  // 随内容长高（上限与 CSS max-height:150px 对齐）；写长了给展开钮，展开后拉到约半屏，清空自动收回。
  const [expanded, setExpanded] = useState(false);
  const promptLong = prompt.split("\n").length >= 4 || prompt.length > 300;
  useEffect(() => { if (!prompt) setExpanded(false); }, [prompt]);
  useEffect(() => {
    const el = inputRef.current;
    if (!el) return;
    el.style.height = "auto";
    const cap = expanded ? Math.min(Math.round(window.innerHeight * 0.55), 560) : 150;
    el.style.height = `${expanded ? cap : Math.min(el.scrollHeight, cap)}px`;
  }, [prompt, expanded, inputRef]);

  const fill = (next: string) => {
    setPrompt(next);
    setSlashIndex(0);
    requestAnimationFrame(() => {
      const el = inputRef.current;
      el?.focus();
      el?.setSelectionRange(next.length, next.length);
    });
  };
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
  const recall = (text: string) => {
    setPrompt(text);
    requestAnimationFrame(() => {
      const el = inputRef.current;
      el?.setSelectionRange(el.value.length, el.value.length);
    });
  };

  const slashItem = (command: ChatSlashRow, index: number, phoneSheet: boolean) => (
    <button type="button" key={command.name} role="option" id={phoneSheet ? undefined : `chat-slash-option-${index}`} aria-selected={index === slashActive} className="chat-slash-item"
      style={!phoneSheet && index === slashActive ? { background: "var(--fill-selected)" } : undefined}
      onMouseEnter={phoneSheet ? undefined : () => setSlashIndex(index)}
      // 点选后焦点留在输入框（走查 C-2）：mousedown 不让按钮抢焦点。
      onMouseDown={phoneSheet ? undefined : (event) => event.preventDefault()}
      onClick={() => fill(command.name + " ")}>
      <code>{command.name}</code>
      <span>{command.description ?? t.chat.slashDesc[command.name] ?? ""}</span>
    </button>
  );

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
      {/* 手机上斜杠命令走底部面板：面板盖住输入框，自带搜索框，绑在同一份草稿上。 */}
      {phone && slash && /^[/$]\S*$/.test(prompt) && !slashDismissed
        && (prompt.startsWith("/") || slash.some((command) => command.name.startsWith("$"))) && (
        <BottomSheet title={t.chat.slashSheetTitle} onClose={() => setSlashDismissed(true)}>
          <input
            className="chat-sheet-search"
            autoFocus
            value={prompt}
            placeholder={t.chat.slashSheetSearch}
            aria-label={t.chat.slashSheetSearch}
            aria-controls="chat-slash-sheet-list"
            onChange={(event) => { setPrompt(event.target.value); setSlashIndex(0); }}
            onKeyDown={(event) => {
              if (event.key === "ArrowDown" || event.key === "ArrowUp") {
                event.preventDefault();
                const step = event.key === "ArrowDown" ? 1 : -1;
                setSlashIndex((slashActive + step + slashMatches.length) % Math.max(1, slashMatches.length));
              } else if (event.key === "Enter" && slashActive >= 0 && !imeComposing(event)) {
                event.preventDefault();
                fill(slashMatches[slashActive].name + " ");
              }
            }}
          />
          <div className="chat-sheet-list" role="listbox" id="chat-slash-sheet-list">
            {slashMatches.length === 0
              ? <div className="chat-sheet-empty">{t.chat.slashSheetEmpty}</div>
              : slashMatches.map((command, index) => slashItem(command, index, true))}
          </div>
        </BottomSheet>
      )}
      {!phone && slashMatches.length > 0 && <div className="dd-menu chat-slash-menu" role="listbox" id="chat-slash-listbox" ref={slashMenuRef}>
        {slashMatches.map((command, index) => [
          // 「命令」「技能」两组，组头只在两组都有时出现。
          command.kind && command.kind !== slashMatches[index - 1]?.kind && slashMatches.some((other) => other.kind !== command.kind)
            ? <div key={`group:${command.kind}`} className="chat-slash-group" role="presentation">
              {command.kind === "skill" ? t.chat.chatSlashSkills : t.chat.chatSlashCommands}
            </div>
            : null,
          slashItem(command, index, false),
        ])}
      </div>}
      {slashArgHint && <div className="dd-menu chat-slash-menu chat-slash-arg-hint" role="note">
        <div className="chat-slash-item">
          <code>{slashArgHint.name}</code>
          <span>{slashArgHint.description ?? t.chat.slashDesc[slashArgHint.name] ?? ""}</span>
        </div>
      </div>}
      {atFiles.length > 0 && atQuery !== null && <div className="dd-menu chat-slash-menu" role="listbox" id="chat-at-listbox">
        {atFiles.map((rel, index) => (
          <button type="button" key={rel} role="option" id={`chat-at-option-${index}`} aria-selected={index === atActive} className="chat-slash-item"
            style={index === atActive ? { background: "var(--fill-selected)" } : undefined}
            onMouseEnter={() => setAtIndex(index)}
            onClick={() => pickAtFile(rel)}>
            <code>@{rel}</code>
          </button>
        ))}
      </div>}
      {attachments.length > 0 && <div className="chat-attachments">
        {attachments.map((file) => file.image ? (
          <div className="chat-attachment is-image" key={file.path} data-tip={file.path}>
            <ImageRef path={file.path} />
            <button type="button" data-attachment-remove="" aria-label={`${t.chat.removeAttachment} ${file.name}`} onClick={(event) => draft.removeAttachment(event.currentTarget, file.path)}>×</button>
            <button type="button" className="chat-attachment-annotate" aria-label={`${t.chat.annotate} ${file.name}`} data-tip={t.chat.annotate} onClick={() => draft.annotate(file.path)}>
              <Icon glyph={icPencil} size={12} />
            </button>
          </div>
        ) : (
          <div className="chat-attachment" key={file.path} data-tip={file.path}>
            <span className="chat-file-icon" role="img" aria-label={t.chat.attachmentFile}><Icon glyph={icFile} size={16} /></span>
            <span className="chat-file-info">
              <span className="chat-file-name">{file.name}</span>
              <span className="chat-file-meta">
                {[file.name.includes(".") ? file.name.split(".").pop()!.toUpperCase() : t.chat.attachmentFile, file.size != null ? formatBytes(file.size) : null].filter(Boolean).join(" · ")}
              </span>
            </span>
            <button type="button" data-attachment-remove="" aria-label={`${t.chat.removeAttachment} ${file.name}`} onClick={(event) => draft.removeAttachment(event.currentTarget, file.path)}>×</button>
          </div>
        ))}
      </div>}
      {draft.notice && <div className="chat-send-error" role="status"><span>{draft.notice}</span></div>}
      <textarea
        ref={inputRef}
        value={prompt}
        rows={1}
        aria-label={t.chat.inputLabel}
        role="combobox"
        aria-autocomplete="list"
        aria-expanded={slashMatches.length > 0 || (atQuery !== null && atFiles.length > 0)}
        aria-controls={slashMatches.length > 0 ? "chat-slash-listbox" : atQuery !== null && atFiles.length > 0 ? "chat-at-listbox" : undefined}
        aria-activedescendant={slashMatches.length > 0 && slashActive >= 0
          ? `chat-slash-option-${slashActive}`
          : atQuery !== null && atFiles.length > 0 && atActive >= 0 ? `chat-at-option-${atActive}` : undefined}
        disabled={disabled}
        placeholder={escArmed && stopMode ? t.chat.escInterruptArmed : sendBlocked ?? placeholder}
        onChange={(event) => {
          setPrompt(event.target.value);
          onTyping();
          setSlashIndex(0);
          setSlashDismissed(false);
          historyNavRef.current = null;
          setAtQuery(detectAtToken(event.target.value, event.target.selectionStart ?? event.target.value.length));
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
          if (slashMatches.length > 0) {
            if (event.key === "ArrowDown" || event.key === "ArrowUp") {
              event.preventDefault();
              setSlashIndex((index) => (index + (event.key === "ArrowDown" ? 1 : slashMatches.length - 1)) % slashMatches.length);
              return;
            }
            if (event.key === "Escape") {
              event.preventDefault();
              setSlashDismissed(true);
              return;
            }
            // 输入已经是完整命令名时回车直接发（`/plan` 不补成 `/planner`）；高亮停在默认第一项、而它只是
            // 说明里含这个词时也按原文处理。方向键挪过的高亮是用户选的，回车补全它；Tab 总是补全。
            const highlighted = slashMatches[slashActive]?.name.toLowerCase() ?? "";
            const typed = prompt.toLowerCase();
            const exact = event.key === "Enter" && !event.shiftKey
              && (highlighted === typed || (slashActive === 0 && !highlighted.startsWith(typed)));
            if (!exact && (event.key === "Tab" || (event.key === "Enter" && !event.shiftKey && !imeComposing(event)))) {
              event.preventDefault();
              const command = slashMatches[slashActive];
              if (command) setPrompt(command.name + " ");
              setSlashIndex(0);
              return;
            }
          }
          if (atFiles.length > 0 && atQuery !== null) {
            if (event.key === "ArrowDown" || event.key === "ArrowUp") {
              event.preventDefault();
              setAtIndex((index) => (index + (event.key === "ArrowDown" ? 1 : atFiles.length - 1)) % atFiles.length);
              return;
            }
            if (event.key === "Escape") {
              event.preventDefault();
              setAtQuery(null);
              setAtFiles([]);
              return;
            }
            if (event.key === "Tab" || (event.key === "Enter" && !event.shiftKey && !imeComposing(event))) {
              event.preventDefault();
              const rel = atFiles[atActive];
              if (rel) pickAtFile(rel);
              return;
            }
          }
          // ↑/↓ 只在光标位于首行/末行时翻（shell 与 Claude Code CLI 惯例），多行提示词中间照常移动光标。
          const box = event.currentTarget;
          const onFirstLine = !box.value.slice(0, box.selectionStart).includes("\n");
          const onLastLine = !box.value.slice(box.selectionEnd).includes("\n");
          if (event.key === "ArrowUp" && !imeComposing(event) && history.length > 0
            && (historyNavRef.current !== null || !prompt.trim()) && onFirstLine) {
            const at = historyNavRef.current?.index ?? history.length;
            if (at > 0) {
              event.preventDefault();
              historyNavRef.current = { index: at - 1 };
              recall(history[at - 1]);
            }
            return;
          }
          if (event.key === "ArrowDown" && historyNavRef.current !== null && !imeComposing(event) && onLastLine) {
            event.preventDefault();
            const next = historyNavRef.current.index + 1;
            if (next >= history.length) {
              historyNavRef.current = null;
              setPrompt("");
            } else {
              historyNavRef.current = { index: next };
              recall(history[next]);
            }
            return;
          }
          if (event.key === "Escape" && !prompt.trim() && !imeComposing(event)) {
            if (onEscEmpty()) { event.preventDefault(); return; }
            // 没有待审批时，空框 Esc = 停止当前回合（走查 C-9），两段式；浮层开着时 Esc 归浮层。
            if (stopMode && !interrupting && !hasEscLayers()) {
              event.preventDefault();
              if (!escArmed) { setEscArmed(true); return; }
              setEscArmed(false);
              onInterrupt();
              return;
            }
          }
          if (event.key === "Enter" && !event.shiftKey && !imeComposing(event)) {
            event.preventDefault();
            // 占位许诺的「Ctrl+Enter 中断并发送」：此前与裸 Enter 同走 onSubmit，回合在跑时只是排队。
            if ((event.ctrlKey || event.metaKey) && canInterrupt && hasDraft) {
              if (!interrupting) onInterruptSubmit();
              return;
            }
            onSubmit();
          }
        }}
      />
      <div className="chat-compose-actions">
        <AddMenu
          phone={phone}
          disabled={disabled}
          onFiles={draft.chooseFiles}
          onCommand={(slash?.length ?? 0) > 0 ? () => insert("/", true) : undefined}
          commandBlocked={prompt.trim().length > 0}
          onMention={mention ? () => insert("@") : undefined}
        />
        {footer}
        {/* 触屏有草稿时主圆钮是发送，回合还在跑的话停止另给一颗（否则得先清空输入框才能叫停）。 */}
        {remoteUi() && canInterrupt && hasDraft && (
          <button
            type="button"
            className="chat-send-button is-stop chat-stop-secondary"
            aria-label={interrupting ? t.chat.interrupting : t.chat.interruptNow}
            aria-disabled={interrupting || undefined}
            onClick={() => { if (!interrupting) onInterrupt(); }}
          >
            {interrupting ? <span className="chat-model-spinner" aria-hidden="true" /> : <Icon glyph={icStop} size={16} />}
          </button>
        )}
        <button
          type="button"
          className={"chat-send-button" + (stopMode ? " is-stop" : "")}
          aria-label={stopMode ? (interrupting ? t.chat.interrupting : t.chat.interruptNow) : sending ? t.chat.sending : t.chat.send}
          data-tip={!stopMode && sendBlocked ? sendBlocked : remoteUi() ? undefined : stopMode ? t.chat.interruptNowTip : undefined}
          onClick={() => {
            if (stopMode) {
              if (interrupting) return;
              if (!remoteUi()) inputRef.current?.focus();
              onInterrupt();
            } else if (!sending) onSubmit();
          }}
          aria-disabled={(stopMode ? interrupting : sending || !!sendBlocked) || undefined}
          disabled={disabled || (!stopMode && !sending && !hasDraft)}
        >
          {stopMode
            ? interrupting ? <span className="chat-model-spinner" aria-hidden="true" /> : <Icon glyph={icStop} size={16} />
            : sending ? <span className="chat-model-spinner" aria-hidden="true" /> : <Icon glyph={icArrowUp} size={16} />}
        </button>
      </div>
      {below}
    </footer>
  );
}
