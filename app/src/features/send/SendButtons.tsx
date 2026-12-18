// 输入框右下角的圆钮：手机上回合在跑且有草稿时多出的那颗停止钮（中断钮），和主圆钮（发送 / 停止双身份）。
// JSX 逐字搬自 ChatWindow，类名、DOM 结构、条件与顺序不变；手机分支（remoteUi()）在组件内。
// 发送 / 中断动作来自发送管线（useSendPipeline），草稿来自 useComposerDraft；没有状态，没有 effect。
import type { RefObject } from "react";
import { busyProps } from "../../busyButton";
import type { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icArrowUp, icStop } from "../../icons/glyphs.chat";
import { remoteUi } from "../../remoteMode";
import { cardLockHint } from "../../views/chat/composerCardLock";
import type { ComposerDraft } from "../composer/useComposerDraft";
import type { CardChannel } from "../requestCards/useRequestCardState";
import type { SendPipeline } from "./useSendPipeline";

type T = ReturnType<typeof useT>;

export type SendButtonsProps = {
  send: Pick<SendPipeline, "interrupting" | "sendInterrupt" | "sendPrompt">;
  composer: Pick<ComposerDraft, "prompt" | "attachments">;
  sending: boolean;
  /** 回合在跑且这家 CLI 声明了中断按键。 */
  canInterrupt: boolean;
  /** 输入框有正文或附件。 */
  hasDraft: boolean;
  /** 主圆钮此刻是停止键（canInterrupt 且没有草稿）。 */
  stopMode: boolean;
  cardLock: CardChannel["cardLock"];
  composerDisabled: boolean;
  promptInputRef: RefObject<HTMLTextAreaElement>;
  t: T;
};

export function SendButtons({ send, composer, sending, canInterrupt, hasDraft, stopMode, cardLock, composerDisabled, promptInputRef, t }: SendButtonsProps) {
  const { interrupting, sendInterrupt, sendPrompt } = send;
  const { prompt, attachments } = composer;
  return (
    <>
      {/* 触屏没有 Ctrl+Enter:有草稿时主圆钮已是发送,回合还在跑的话停止另给一颗——
          否则手机上必须先清空输入框才能叫停。桌面有快捷键与空框停止,不渲染。 */}
      {remoteUi() && canInterrupt && hasDraft && (
        <button
          type="button"
          className="chat-send-button is-stop chat-stop-secondary"
          aria-label={interrupting ? t.chat.interrupting : t.chat.interruptNow}
          {...busyProps(interrupting, () => sendInterrupt())}
        >
          {interrupting
            ? <span className="chat-model-spinner" aria-hidden="true" />
            : <Icon glyph={icStop} size={16} />}
        </button>
      )}
      {/* 主圆钮双身份:回合运行中且输入框是空的 → 它就是停止键(黑圆方块,一按停当前
          回合)。发出去的消息撤不回,能叫停的只有这个键,它不该藏在草稿或次级按钮后面。
          一旦开始打字,身份让回「发送」——那时用户要的是把话递进去,停回合走左边的
          「打断并发送」。sending 只可能发生在有草稿时,与 stopMode 天然互斥。 */}
      <button
        type="button"
        className={"chat-send-button" + (stopMode ? " is-stop" : "")}
        aria-label={stopMode ? (interrupting ? t.chat.interrupting : t.chat.interruptNow) : sending ? t.chat.sending : t.chat.send}
        // 回合跑着且已有草稿时,圆钮虽是「发送」,Ctrl+Enter 仍是「打断并发送」——
        // 这句提示就挂在这里(此前的挂点随「Enter ↵」文字一起删掉后成了孤儿文案)。
        // 7M-12：触屏上长按会弹这条 tip（G-15 给的长按提示），可它说的是 Ctrl+Enter——
        // 手机上根本没有这组键。远程不给 tip。
        data-tip={!stopMode && cardLock.send ? cardLockHint(cardLock, t)
          : remoteUi() ? undefined : stopMode ? t.chat.interruptNowTip : canInterrupt ? t.chat.interruptAndSendTip : undefined}
        onClick={() => {
          if (stopMode) {
            if (interrupting) return;
            // 停下回合后这颗钮会变回「发送」，输入框空着它就是禁用的，焦点留在上面会被踢到 body。
            // 停下来多半是要接着说话：把焦点交给输入框（走查 C-3 同类：在途动作把焦点踢走）。
            if (!remoteUi()) promptInputRef.current?.focus();
            sendInterrupt();
          } else if (!sending) void sendPrompt();
        }}
        // 在途（中断中 / 发送中）用 aria-disabled：disabled 会把正聚焦的这颗钮的焦点踢到 body。
        // 有卡片待处理时发送键先置灰并带提示（同样用 aria-disabled：卡片可能在这颗钮聚焦时出现）；
        // 点下去不发消息，只把同一句说明摆到提示条上。
        aria-disabled={(stopMode ? interrupting : sending || cardLock.send) || undefined}
        disabled={composerDisabled || (!stopMode && !sending && !prompt.trim() && attachments.length === 0)}
      >
        {/* sending 不再借停止方块——一个「点不动的停止键」读不出是正在发送,转圈才是。
            中断在途同理:方块换转圈,直到回合真的停下来。 */}
        {stopMode
          ? interrupting
            ? <span className="chat-model-spinner" aria-hidden="true" />
            : <Icon glyph={icStop} size={16} />
          : sending
            ? <span className="chat-model-spinner" aria-hidden="true" />
            : <Icon glyph={icArrowUp} size={16} />}
      </button>
    </>
  );
}
