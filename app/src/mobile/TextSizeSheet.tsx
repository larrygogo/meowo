// 文字大小控件：会话页顶栏菜单里的底部面板、手机设置页「这台手机」分组共用同一组控件，改的是同一份值。
import { useT } from "../i18n";
import { BottomSheet } from "../views/chat/BottomSheet";
import { Segmented } from "../views/settings/widgets";
import {
  CHAT_TEXT_DEFAULT,
  CHAT_TEXT_MAX,
  CHAT_TEXT_MIN,
  remoteChatText,
  useChatTextPrefs,
  type ChatLineSpacing,
} from "../chatTextSize";

export function ChatTextSizeControls() {
  const t = useT();
  const { size, spacing } = useChatTextPrefs(remoteChatText);
  const fill = ((size - CHAT_TEXT_MIN) / (CHAT_TEXT_MAX - CHAT_TEXT_MIN)) * 100;
  return (
    <div className="m-text-size">
      <div className="m-text-size-head">
        <span className="m-text-size-label">{t.remote.textSizeSize}</span>
        <span className="m-text-size-value">
          {size === CHAT_TEXT_DEFAULT ? t.remote.textSizeDefault : t.remote.textSizePoints(size)}
        </span>
      </div>
      <div className="m-text-size-slider">
        {/* 两端的小 A、大 A 只是示意，读屏跳过。 */}
        <span className="m-text-size-a is-small" aria-hidden="true">A</span>
        <input
          type="range"
          className="slider"
          min={CHAT_TEXT_MIN}
          max={CHAT_TEXT_MAX}
          step={1}
          value={size}
          // 每一档都立即存：面板不遮对话，拖动时后面的文字跟着变。
          onChange={(e) => remoteChatText.set({ size: Number(e.target.value) })}
          aria-label={t.remote.textSize}
          aria-valuetext={t.remote.textSizePoints(size)}
          style={{ background: `linear-gradient(90deg, var(--cc-accent) ${fill}%, var(--cc-border) ${fill}%)` }}
        />
        <span className="m-text-size-a is-large" aria-hidden="true">A</span>
      </div>
      <div className="m-text-size-head">
        <span className="m-text-size-label">{t.remote.lineSpacing}</span>
      </div>
      <Segmented<ChatLineSpacing>
        value={spacing}
        options={[
          { value: "compact", label: t.remote.lineSpacingCompact },
          { value: "default", label: t.remote.textSizeDefault },
          { value: "relaxed", label: t.remote.lineSpacingRelaxed },
        ]}
        onChange={(v) => remoteChatText.set({ spacing: v })}
        label={t.remote.lineSpacing}
      />
    </div>
  );
}

/** 会话页里的文字大小面板。不压暗背景：拖动时要看得清后面对话的变化。 */
export function ChatTextSizeSheet({ onClose }: { onClose: () => void }) {
  const t = useT();
  return (
    <BottomSheet title={t.remote.textSize} onClose={onClose} dim={false}>
      <ChatTextSizeControls />
    </BottomSheet>
  );
}
