import type { Dispatch, KeyboardEvent, RefObject, SetStateAction } from "react";
import type { ChatUi } from "../../api";
import type { useT } from "../../i18n";
import { imeComposing } from "../../ime";
import { slashEntryAvailability } from "../../views/chat/availability";
import { detectAtToken, useAtFileCompletion, useSlashCompletion } from "../../views/chat/composerCompletion";
import { NO_SESSION_SCOPE, type SessionScope } from "../../views/chat/sessionScope";

type T = ReturnType<typeof useT>;

/** 斜杠补全的一条候选（后端下发的命令 / 技能）。 */
export type SlashCommand = { name: string; description: string | null; kind?: "command" | "skill" };

export type ComposerCompletionDeps = {
  cwd: string | null;
  prompt: string;
  setPrompt: Dispatch<SetStateAction<string>>;
  promptInputRef: RefObject<HTMLTextAreaElement>;
  /** 会话级状态的归零登记处：补全的高亮、收起、@ 查询与候选换会话即清。 */
  scope: SessionScope;
  chatUi: ChatUi | null;
  t: T;
  /** 回合状态：回合在跑时要开 CLI 菜单的命令置灰（slashBlocked）。 */
  tone: string | null;
};

export type ComposerCompletion = PromptCompletion<SlashCommand>;
export type PromptCompletion<C extends SlashCommand> = ReturnType<typeof usePromptCompletion<C>>;

/**
 * 终端会话输入框的补全：命令表来自 CLI 上报（chatUi.slash_commands），回合在跑时要开 CLI 菜单的命令置灰。
 * 对话页（ChatComposer）直接用 usePromptCompletion，换成它自己的命令表与按名字 + 说明的搜索。
 */
export function useComposerCompletion({ cwd, prompt, setPrompt, promptInputRef, scope, chatUi, t, tone }: ComposerCompletionDeps) {
  /// 补全里的这一项此刻选不了的原因（回合在跑时要开 CLI 菜单的命令）；选得了回 null。
  const blocked = (name: string): string | null => {
    const entry = slashEntryAvailability(t, chatUi, name, tone);
    return entry.state === "disabled" ? entry.reason : null;
  };
  // 命令表还没上报时给空表：手机上打 `/` 照样弹面板、写「没有匹配的命令」，不让人以为没反应。
  return usePromptCompletion<SlashCommand>({ cwd, prompt, setPrompt, promptInputRef, scope, commands: chatUi?.slash_commands ?? [], blocked });
}

/**
 * 输入框的两套补全（`@` 文件、`/` 斜杠命令），对话页与终端会话共用：状态与取数仍是 views/chat/composerCompletion
 * 的两个 hook（effect 在这里按原来的先后注册：先 @ 再 /），这里补上
 * - slashBlocked：这一项此刻选不了的原因；
 * - completionKeyDown：输入框 onKeyDown 里归补全菜单的按键（菜单开着时先归菜单）；
 * - 输入框 onChange 里的两步（斜杠高亮复位、@ token 跟随光标）；
 * - 输入框作为 ARIA combobox 的三个属性。
 * 菜单本身的渲染在 SlashMenu / AtMenu。
 */
export function usePromptCompletion<C extends SlashCommand>({ cwd, prompt, setPrompt, promptInputRef, scope = NO_SESSION_SCOPE, commands, match, blocked }: {
  cwd: string | null;
  prompt: string;
  setPrompt: Dispatch<SetStateAction<string>>;
  promptInputRef: RefObject<HTMLTextAreaElement>;
  /** 会话级状态的归零登记处：补全的高亮、收起、@ 查询与候选换会话即清。 */
  scope?: SessionScope;
  /** 这家的斜杠命令表；undefined = 还不知道（手机底部面板不弹）。 */
  commands: C[] | undefined;
  /** 换一种匹配（按名字和说明搜）。给了它，完整敲出的命令名回车直接发、不补全（见 completionKeyDown）。 */
  match?: (query: string) => C[];
  /** 这一项此刻选不了的原因；不给 = 都选得了。 */
  blocked?: (name: string) => string | null;
}) {
  const at = useAtFileCompletion({ cwd, prompt, setPrompt, promptInputRef, scope });
  const { atQuery, setAtQuery, atFiles, setAtFiles, atActive, setAtIndex, pickAtFile } = at;
  const slash = useSlashCompletion<C>(prompt, commands, match, scope);
  const { setSlashIndex, setSlashDismissed, slashMatches, slashActive } = slash;
  const slashBlocked = (name: string): string | null => blocked?.(name) ?? null;
  /// 输入框 onKeyDown 里归补全菜单的那几个键；返回 true = 已处理，调用方就此 return。
  /// 补全菜单开着时按键先归菜单：↑↓ 移动高亮，Enter/Tab 把高亮项写进输入框
  /// （不是发送——此前菜单展开时 Enter 直接把半截命令发出去了），Esc 收起。
  const completionKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>): boolean => {
    if (slashMatches.length > 0) {
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        setSlashIndex((index) => (index + (event.key === "ArrowDown" ? 1 : slashMatches.length - 1)) % slashMatches.length);
        return true;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        setSlashDismissed(true);
        return true;
      }
      // 按名字 + 说明搜的命令表（对话页）：输入已是完整命令名时回车直接发（`/plan` 不补成 `/planner`）；
      // 高亮停在默认第一项、而它只是说明里含这个词时也按原文处理。方向键挪过的高亮是用户选的，回车补全它；Tab 总是补全。
      if (match && event.key === "Enter" && !event.shiftKey) {
        const highlighted = slashMatches[slashActive]?.name.toLowerCase() ?? "";
        const typed = prompt.toLowerCase();
        if (highlighted === typed || (slashActive === 0 && !highlighted.startsWith(typed))) return false;
      }
      if (event.key === "Tab" || (event.key === "Enter" && !event.shiftKey && !imeComposing(event))) {
        event.preventDefault();
        const command = slashMatches[slashActive];
        // 高亮的是置灰项：回车、Tab 都不动（也不落到发送，半截命令不该发出去）。
        if (command && slashBlocked(command.name)) return true;
        if (command) setPrompt(command.name + " ");
        setSlashIndex(0);
        return true;
      }
    }
    // `@` 文件补全菜单开着时按键先归它(与斜杠菜单同一套语义)。
    if (atFiles.length > 0 && atQuery !== null) {
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        setAtIndex((index) => (index + (event.key === "ArrowDown" ? 1 : atFiles.length - 1)) % atFiles.length);
        return true;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        setAtQuery(null);
        setAtFiles([]);
        return true;
      }
      if (event.key === "Tab" || (event.key === "Enter" && !event.shiftKey && !imeComposing(event))) {
        event.preventDefault();
        const rel = atFiles[atActive];
        if (rel) pickAtFile(rel);
        return true;
      }
    }
    return false;
  };
  /// 输入框手动编辑：斜杠高亮回到第一项、「本次已收起」作废（继续输入即恢复）。
  const restartSlash = () => {
    setSlashIndex(0);
    setSlashDismissed(false);
  };
  /// @token 检测跟随光标(caret 在 onChange 时已是新值)。
  const trackAtToken = (input: HTMLTextAreaElement) => {
    setAtQuery(detectAtToken(input.value, input.selectionStart ?? input.value.length));
  };
  // ARIA 1.2 combobox 模式:输入框即 combobox,两套补全菜单是同一套
  // listbox/option 语义——菜单开着时 expanded/controls/activedescendant 指过去,
  // 屏幕阅读器才能跟上键盘高亮。
  const comboboxAria = {
    "aria-expanded": slashMatches.length > 0 || (atQuery !== null && atFiles.length > 0),
    "aria-controls": slashMatches.length > 0
      ? "chat-slash-listbox"
      : atQuery !== null && atFiles.length > 0 ? "chat-at-listbox" : undefined,
    "aria-activedescendant": slashMatches.length > 0 && slashActive >= 0
      ? `chat-slash-option-${slashActive}`
      : atQuery !== null && atFiles.length > 0 && atActive >= 0 ? `chat-at-option-${atActive}` : undefined,
  };
  return { at, slash, commands, slashBlocked, completionKeyDown, restartSlash, trackAtToken, comboboxAria };
}
