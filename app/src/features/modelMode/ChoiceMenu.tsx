import { useId, type ReactNode } from "react";
import { Icon } from "../../icons/Icon";
import { icCheck } from "../../icons/glyphs";
import { SheetOnPhone } from "../../views/chat/BottomSheet";
import type { useMenuPopup } from "../../views/menu";

export type MenuPosition = Pick<ReturnType<typeof useMenuPopup>, "menuRef" | "pos">;

export function ChoiceMenu({ phone, title, onClose, position, quick, label, phoneFooter, children }: {
  phone: boolean;
  title: string;
  onClose: () => void;
  position?: MenuPosition;
  quick?: boolean;
  label?: string;
  phoneFooter?: ReactNode;
  children: ReactNode;
}) {
  // 新建页按可用空间翻转。四边都显式指定，避免对话页的贴底样式把浮层拉高。
  const fixed = phone ? undefined : position;
  return (
    <SheetOnPhone phone={phone} title={title} onClose={onClose} ownsEscape={false} footer={phoneFooter}>
      <div
        ref={fixed?.menuRef}
        role="menu"
        aria-label={label}
        className={(phone ? "chat-sheet-list" : "dd-menu chat-model-menu") + (quick ? " chat-model-quick" : "")}
        style={fixed && {
          position: "fixed", top: fixed.pos.top ?? "auto", bottom: fixed.pos.bottom ?? "auto",
          left: fixed.pos.left ?? "auto", right: fixed.pos.right ?? "auto",
        }}
      >
        {children}
      </div>
    </SheetOnPhone>
  );
}

export function ChoiceRow({ label, active, icon, tag, detail, desc, risk, separator, disabled, blocked, onPick }: {
  label: string;
  active: boolean;
  icon?: ReactNode;
  tag?: string;
  detail?: string;
  desc?: string;
  risk?: boolean;
  separator?: boolean;
  disabled?: boolean;
  blocked?: boolean;
  onPick: () => void;
}) {
  const descId = useId();
  return (
    <>
      {separator && <div className="chat-model-sep" role="separator" />}
      <button
        type="button"
        role="menuitem"
        disabled={disabled}
        // 暂时不可用的档位仍可用方向键选中，让读屏读出原因。
        aria-disabled={blocked || undefined}
        aria-label={desc ? label : undefined}
        aria-describedby={desc ? descId : undefined}
        className={"chat-model-item" + (active ? " is-active" : "") + (risk ? " is-risk" : "")}
        onClick={() => { if (!blocked) onPick(); }}
      >
        {icon && <span className="chat-model-icon" aria-hidden="true">{icon}</span>}
        <span className="chat-model-item-text">
          <span className="chat-model-item-name">{label}{tag && <span className="chat-model-item-tag">{tag}</span>}</span>
          {desc && <span className="chat-model-item-desc" id={descId}>{desc}</span>}
        </span>
        {detail && <span className="chat-model-item-detail">{detail}</span>}
        <span className="chat-model-check-slot" aria-hidden="true">{active && <Icon glyph={icCheck} size={16} className="chat-model-check" />}</span>
      </button>
    </>
  );
}
