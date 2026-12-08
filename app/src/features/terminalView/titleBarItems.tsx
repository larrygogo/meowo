/// 标题栏贡献：终端位（同一个位置三种形态，互斥），归终端视图这个功能（D10：贡献方自己产出 ToolbarItem[]，
/// 由 ChatWindow 汇总交给标题栏，标题栏不认识贡献者）。JSX 逐字搬自 ChatTitleBar，类名、DOM 结构、条件、文案不变。
/// - 托管终端的会话：对话 / 终端视图切换（原「对话 | 终端」页签收成一颗开关，对照 Kimi）。
///   远程没有终端视图（见 ChatWindow 的 setView 说明），不给死按钮，收起时也不进菜单。
/// - 对话会话：「在终端中继续」（同一条会话原地转成终端）。对话底下没有终端进程，所以没有视图切换。
///   手机上也给：转过去是手机的终端画面（RemoteCliView），原来手机只能终端转对话、不能反过来
///   （2026-12-05 用户：「为什么只能终端转对话，不能对话转终端」）。
/// - CLI 会话：「在对话中继续」。CLI 会话只有终端画面，没有视图切换。手机上也放这里：原来在终端上方
///   单占一行，挤掉一截画面（2026-12-04 用户：「这个很占空间」）。
import { busyProps } from "../../busyButton";
import { useT } from "../../i18n";
import { Icon, type IconSize } from "../../icons/Icon";
import { icChat } from "../../icons/glyphs";
import { icTerminalBox } from "../../icons/glyphs.chat";
import { remoteUi } from "../../remoteMode";
import { tipWithKeys } from "../../views/chat/WindowModals";
import { titleCollapse } from "../titleBar/titleOverflow";
import type { ToolbarItem } from "../toolbarSlot/types";

type T = ReturnType<typeof useT>;

type TerminalViewArgs = {
  terminalOn: boolean;
  /** 对话 / 终端视图切换；对话会话没有终端画面，不给（undefined）。 */
  onToggleTerminal?: () => void;
  /** 对话会话的「在终端中继续」：分叉出一条新的终端会话，原对话不变。这家不能分叉时不给。 */
  continueInTerminal?: { busy: boolean; run: () => void };
  /** CLI 会话的「在对话中继续」：收掉终端，用同一段对话接成对话会话（做法取自 Orca 的 Continue in chat）。
   *  这家没有对话界面时不给。 */
  continueInChat?: { busy: boolean; run: () => void };
};

/** 终端视图对标题栏的贡献（ChatWindow 汇总进 ChatTitleBar 的 items）。 */
export function useTerminalViewTitleItems(args: TerminalViewArgs): ToolbarItem[] {
  const t = useT();
  return [terminalTitleItem({ ...args, t })];
}

const terminalIcon = (size: IconSize) => <Icon glyph={icTerminalBox} size={size} />;

export function terminalTitleItem({ terminalOn, onToggleTerminal, continueInTerminal, continueInChat, t }: TerminalViewArgs & { t: T }): ToolbarItem {
  const toggle = !remoteUi() && onToggleTerminal ? onToggleTerminal : undefined;
  const toTerminal = !onToggleTerminal ? continueInTerminal : undefined;
  const toChat = !onToggleTerminal && !continueInTerminal ? continueInChat : undefined;
  return {
    id: "terminal",
    group: "4_view",
    order: 10,
    when: !!(toggle || toTerminal || toChat),
    collapse: titleCollapse("terminal"),
    // 三种形态各带 key：换形态时照旧换一颗按钮，不就地改属性（与搬家前分属三个条件位一致）。
    render: () => (toggle ? (
      <button
        key="toggle"
        type="button"
        className={"chat-todo-btn chat-terminal-toggle" + (terminalOn ? " is-active" : "")}
        data-tip={tipWithKeys(t.chat.terminal, terminalOn ? "Ctrl+1" : "Ctrl+2")}
        aria-label={t.chat.terminal}
        aria-pressed={terminalOn}
        onClick={toggle}
      >
        {terminalIcon(16)}
      </button>
    ) : toTerminal ? (
      <button
        key="to-terminal"
        type="button"
        className="chat-todo-btn chat-terminal-toggle"
        data-tip={t.chat.continueInTerminalTip}
        aria-label={t.chat.continueInTerminal}
        aria-busy={toTerminal.busy || undefined}
        {...busyProps(toTerminal.busy, toTerminal.run)}
      >
        {terminalIcon(16)}
      </button>
    ) : toChat && (
      <button
        key="to-chat"
        type="button"
        className="chat-todo-btn chat-terminal-toggle"
        data-tip={t.chat.continueInChatTip}
        aria-label={t.chat.continueInChat}
        aria-busy={toChat.busy || undefined}
        {...busyProps(toChat.busy, toChat.run)}
      >
        <Icon glyph={icChat} size={16} />
      </button>
    )),
    menu: () => (toggle ? [{ key: "terminal", label: t.chat.terminal, icon: terminalIcon(14), onClick: toggle, checked: terminalOn }]
      : toTerminal ? [{ key: "terminal", label: t.chat.continueInTerminal, icon: terminalIcon(14), onClick: toTerminal.run }]
      : toChat ? [{ key: "terminal", label: t.chat.continueInChat, icon: <Icon glyph={icChat} size={14} />, onClick: toChat.run }]
      : []),
  };
}
