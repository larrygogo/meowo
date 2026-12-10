import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icClose } from "../../icons/glyphs";
import { remoteUi } from "../../remoteMode";

/**
 * 输入框上方的引用小框（照微信的引用回复）：选中回复点「引用」后出现，灰底小字最多两行，× 删掉这一段。
 * 两种对话页（终端会话的 ComposerFrame、对话会话的 ChatComposer）共用。没有引用时什么都不渲染。
 */
export function ComposerQuotes({ quotes, onRemove, onFocusInput }: {
  quotes: readonly string[];
  onRemove: (index: number) => void;
  /** 删掉最后一个引用后焦点交给输入框：× 跟着小框卸载，焦点不能掉到 body。 */
  onFocusInput: () => void;
}) {
  const t = useT();
  if (quotes.length === 0) return null;
  return (
    <div className="chat-compose-quotes">
      {quotes.map((quote, index) => (
        <div className="chat-compose-quote" key={index}>
          <span className="chat-compose-quote-text">{quote}</span>
          <button
            type="button"
            className="chat-compose-quote-remove"
            aria-label={t.chat.quoteRemove}
            data-tip={t.chat.quoteRemove}
            onClick={(event) => {
              // 焦点交给原位置上的下一个 ×（删完按位置重新找，最后一个删了就落到新的最后一个）；删光了回输入框。
              // 手机远程不回输入框：会弹软键盘顶起半屏（同 ReviewBar 的 ×）。
              const list = event.currentTarget.closest(".chat-compose-quotes");
              onRemove(index);
              if (quotes.length > 1) {
                requestAnimationFrame(() => {
                  const buttons = list?.querySelectorAll<HTMLButtonElement>(".chat-compose-quote-remove");
                  buttons?.[Math.min(index, buttons.length - 1)]?.focus();
                });
              } else if (!remoteUi()) onFocusInput();
            }}
          >
            <Icon glyph={icClose} size={12} />
          </button>
        </div>
      ))}
    </div>
  );
}
