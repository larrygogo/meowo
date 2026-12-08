// 对话会话输入框右下角的圆钮：手机上回合在跑且有草稿时多出的那颗停止钮，和主圆钮（发送 / 停止双身份）。
// 与终端会话的 SendButtons 是同一个底栏位置（贡献项 id "send"，固定在末尾），但发送、中断走宿主
// （useChatSend），被拦的说明是 sendBlocked 而不是卡片锁，提示与置灰条件也不同，所以各一份。
// JSX 逐字搬自 views/chatsession/ChatComposer，类名、DOM 结构、条件与顺序不变；没有状态，没有 effect。
import type { RefObject } from "react";
import type { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icArrowUp, icStop } from "../../icons/glyphs.chat";
import { remoteUi } from "../../remoteMode";

type T = ReturnType<typeof useT>;

export type ChatSendButtonsProps = {
  /** 输入框整体停用（门卡）。 */
  disabled: boolean;
  sending: boolean;
  /** 回合在跑。 */
  canInterrupt: boolean;
  interrupting: boolean;
  /** 输入框有正文或附件。 */
  hasDraft: boolean;
  /** 主圆钮此刻是停止键（canInterrupt 且没有草稿）。 */
  stopMode: boolean;
  /** 有卡片待处理时发送被拦的说明。 */
  sendBlocked: string | null;
  inputRef: RefObject<HTMLTextAreaElement>;
  onSubmit: () => void;
  onInterrupt: () => void;
  t: T;
};

export function ChatSendButtons({ disabled, sending, canInterrupt, interrupting, hasDraft, stopMode, sendBlocked, inputRef, onSubmit, onInterrupt, t }: ChatSendButtonsProps) {
  return (
    <>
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
    </>
  );
}
