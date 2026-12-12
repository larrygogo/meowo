import type { Dispatch, RefObject, SetStateAction } from "react";
import type { useT } from "../../i18n";
import { imeComposing } from "../../ime";
import { BottomSheet } from "../../views/chat/BottomSheet";
import type { ComposerCompletion } from "./useComposerCompletion";

type T = ReturnType<typeof useT>;

export type SlashMenuProps = {
  completion: Pick<ComposerCompletion, "slash" | "slashBlocked" | "commands">;
  /** 手机紧凑态：斜杠命令走底部面板；否则是输入框上方的下拉菜单。 */
  compactChrome: boolean;
  prompt: string;
  setPrompt: Dispatch<SetStateAction<string>>;
  promptInputRef: RefObject<HTMLTextAreaElement>;
  t: T;
};

/**
 * 斜杠命令补全菜单（含参数提示行）。形态按 compactChrome 选：
 * - 手机：底部面板（BottomSheet），自带搜索框与 ↑↓ / Enter；
 * - 桌面：输入框上方的 dd-menu 下拉，键盘交互在输入框的 onKeyDown（useComposerCompletion.completionKeyDown）。
 * 两种形态共用同一份候选、高亮与 slashBlocked。
 */
export function SlashMenu({ completion, compactChrome, prompt, setPrompt, promptInputRef, t }: SlashMenuProps) {
  const { setSlashIndex, slashDismissed, setSlashDismissed, slashMenuRef, slashMatches, slashActive, slashArgHint } = completion.slash;
  const { slashBlocked, commands } = completion;
  // 选中一条：写进输入框、高亮复位，焦点回输入框、光标停在命令后。置灰的项不动（原因就写在那一行上）。
  const pick = (name: string) => {
    if (slashBlocked(name)) return;
    const next = name + " ";
    setPrompt(next);
    setSlashIndex(0);
    requestAnimationFrame(() => {
      const el = promptInputRef.current;
      el?.focus();
      el?.setSelectionRange(next.length, next.length);
    });
  };
  return <>
    {/* 手机上斜杠命令走底部面板（对照 Kimi 的 slashSheet）：面板盖住输入框，所以自带一个搜索框，
        它直接绑在同一份 prompt 上——两边不用同步，选中命令即写回输入框、面板随之收起。
        还在敲 `/查询`、哪怕一条都没命中也不收，否则边打边消失的搜索框没法用。 */}
    {/* `$` 开头的只在这家真有 `$` 命令（Codex 技能）时才弹，否则 `$5` 这种正文会被当成命令。 */}
    {compactChrome && commands && /^[/$]\S*$/.test(prompt) && !slashDismissed
      && (prompt.startsWith("/") || commands.some((command) => command.name.startsWith("$"))) && (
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
              pick(slashMatches[slashActive].name);
            }
          }}
        />
        <div className="chat-sheet-list" role="listbox" id="chat-slash-sheet-list">
          {slashMatches.length === 0
            ? <div className="chat-sheet-empty">{t.chat.slashSheetEmpty}</div>
            : slashMatches.map((command, index) => (
              <button type="button" key={command.name} role="option" aria-selected={index === slashActive} className="chat-slash-item"
                aria-disabled={slashBlocked(command.name) ? true : undefined}
                onClick={() => pick(command.name)}>
                <code>{command.name}</code>
                <span>{slashBlocked(command.name) ?? command.description ?? t.chat.slashDesc[command.name] ?? ""}</span>
              </button>
            ))}
        </div>
      </BottomSheet>
    )}
    {!compactChrome && slashMatches.length > 0 && <div className="dd-menu chat-slash-menu" role="listbox" id="chat-slash-listbox" ref={slashMenuRef}>
      {slashMatches.map((command, index) => [
        // 「命令」「技能」两组，组头只在两组都有时出现。
        command.kind && command.kind !== slashMatches[index - 1]?.kind && slashMatches.some((other) => other.kind !== command.kind)
          ? <div key={`group:${command.kind}`} className="chat-slash-group" role="presentation">
            {command.kind === "skill" ? t.chat.chatSlashSkills : t.chat.chatSlashCommands}
          </div>
          : null,
        <button type="button" key={command.name} role="option" id={`chat-slash-option-${index}`} aria-selected={index === slashActive} className="chat-slash-item"
          // styles.css 不在本次改动范围：键盘高亮复用 hover 的同一条表面色变量。
          style={index === slashActive ? { background: "var(--fill-selected)" } : undefined}
          onMouseEnter={() => setSlashIndex(index)}
          // 点选后焦点留在输入框、光标停在命令后（走查 C-2：此前点完焦点在 BODY，接着按 Enter
          // 没反应）。mousedown 阻止默认：不让按钮先抢走焦点，输入框的选区与 IME 状态都不动；
          // 再在下一帧补一次聚焦兜住键盘激活（Enter/空格落在按钮上）的路径。同 @ 补全 pickAtFile。
          onMouseDown={(event) => event.preventDefault()}
          aria-disabled={slashBlocked(command.name) ? true : undefined}
          onClick={() => pick(command.name)}>
          <code>{command.name}</code>
          {/* 自定义命令的描述从命令文件头里读出（后端下发）；内置命令的描述是翻译资产，走 i18n。 */}
          <span>{slashBlocked(command.name) ?? command.description ?? t.chat.slashDesc[command.name] ?? ""}</span>
        </button>,
      ])}
    </div>}
    {/* 参数提示行:命令已精确命中、正在输入参数时展示该命令的说明——
        此前菜单一带参数就整块消失,用户对着空命令行猜参数。 */}
    {slashArgHint && <div className="dd-menu chat-slash-menu chat-slash-arg-hint" role="note">
      <div className="chat-slash-item">
        <code>{slashArgHint.name}</code>
        <span>{slashArgHint.description ?? t.chat.slashDesc[slashArgHint.name] ?? ""}</span>
      </div>
    </div>}
  </>;
}
