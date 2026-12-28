// 统一的密钥 / 令牌输入框：默认隐藏明文，右侧眼睛按钮切换显示，避免 6 处手写明文/password 输入框。
import { forwardRef, useState, type InputHTMLAttributes } from "react";
import { Icon, type Glyph } from "../../icons/Icon";
import { useT } from "../../i18n";

// icons/* 不在本次改动所有权内，先在这里定义同规格的 24×24 线性图形；后续可上收到 glyphs.settings.tsx。
const icEye: Glyph = {
  body: (
    <>
      <path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7-10-7-10-7Z" />
      <circle cx="12" cy="12" r="3" />
    </>
  ),
};

const icEyeOff: Glyph = {
  body: (
    <>
      <path d="M10.7 5.1A10.7 10.7 0 0 1 12 5c6.4 0 10 7 10 7a18.2 18.2 0 0 1-3.1 4.1" />
      <path d="M6.6 6.6A18.3 18.3 0 0 0 2 12s3.6 7 10 7a10.4 10.4 0 0 0 5.4-1.6" />
      <path d="M9.9 9.9a3 3 0 0 0 4.2 4.2" />
      <line x1="3" y1="3" x2="21" y2="21" />
    </>
  ),
};

export interface SecretInputProps extends Omit<InputHTMLAttributes<HTMLInputElement>, "type"> {
  wrapperClassName?: string;
}

export const SecretInput = forwardRef<HTMLInputElement, SecretInputProps>(function SecretInput(
  { className, wrapperClassName, disabled, ...rest },
  ref,
) {
  const t = useT();
  const [revealed, setRevealed] = useState(false);
  const label = revealed ? t.settings.hideSecret : t.settings.showSecret;
  return (
    <span className={wrapperClassName ? `secret-input-wrap ${wrapperClassName}` : "secret-input-wrap"}>
      <input
        {...rest}
        ref={ref}
        type={revealed ? "text" : "password"}
        className={className ? `secret-input ${className}` : "secret-input"}
        disabled={disabled}
      />
      <button
        type="button"
        className="secret-input-toggle"
        disabled={disabled}
        aria-label={label}
        aria-pressed={revealed}
        data-tip={label}
        // 阻止 mousedown 失焦，方便输入过程中随时点开核对而不丢光标。
        onMouseDown={(e) => e.preventDefault()}
        onClick={() => setRevealed((v) => !v)}
      >
        <Icon glyph={revealed ? icEyeOff : icEye} size={14} />
      </button>
    </span>
  );
});
