import { useLayoutEffect, useState, type ReactElement } from "react";
import { useMenuPopup } from "../menu";
import { SheetOnPhone } from "./BottomSheet";
import { useRemotePhone } from "./useMediaQuery";
import { Icon } from "../../icons/Icon";
import { icCheck, icChevronDown } from "../../icons/glyphs";

/// 输入框底部的胶囊选择器 + 上弹菜单，长相与对话页 composer 的权限 / 模型胶囊同一套
/// （.chat-model-button / .chat-model-menu）。新建会话页用它摆 Agent / 模型 / 权限：此前那里是
/// 通用 Dropdown，说明行恒为红字、按钮也不是胶囊，和对话页的权限选择两副面孔（用户实拍）。

export type PillOption<T extends string> = {
  value: T;
  /** 菜单里的名字。 */
  label: string;
  /** 胶囊上的短名（对话页的 modeShortNames）；缺省用 label。 */
  short?: string;
  /** 菜单项下的一行后果说明。 */
  desc?: string;
  /** 行尾小字（模式的 CLI 原名、模型清单「以账号为准」一类）。 */
  detail?: string;
  /** 名字旁的小字标签（新建页 CLI 配置的默认档标「默认」）。 */
  tag?: string;
  /** 分组头（模型按 provider 分段）：与上一项不同时在它前面插一行组名。 */
  group?: string;
  /** 选不到（说明行写原因）。 */
  disabled?: boolean;
  /** 分区：与上一项不同时中间画一条分隔线（权限菜单分三区）。 */
  section?: number;
  /** 高风险档：胶囊与菜单项用危险色（同对话页的 is-risk）。 */
  risk?: boolean;
  icon?: ReactElement;
};

/** 菜单底部的动作项（不是可选值）：点了只做 onSelect，不改当前值。 */
export type PillFooter = {
  label: string;
  icon?: ReactElement;
  onSelect: () => void;
  testId?: string;
};

const Chevron = () => (
  <Icon glyph={icChevronDown} size={12} className="chat-model-chevron" />
);

export function PillSelect<T extends string>({ value, options, onChange, label, icon, variant = "mode", disabled, tip, testId, footer }: {
  value: T;
  options: readonly PillOption<T>[];
  onChange: (value: T) => void;
  /** 读屏名（维度名，如「权限」）。 */
  label: string;
  /** 胶囊前的维度图标（权限 = 盾牌）。 */
  icon?: ReactElement;
  /** mode = 权限一类（chat-mode-button）；model = 模型 / Agent 一类（chat-model-select）。 */
  variant?: "mode" | "model";
  disabled?: boolean;
  tip?: string;
  testId?: string;
  footer?: PillFooter;
}) {
  const [open, setOpen] = useState(false);
  const phone = useRemotePhone();
  // 桌面走 fixed 定位（useMenuPopup 按视口剩余空间翻转或钳 maxHeight 内滚、左右不越出窗口）：
  // 此前 cssPositioned 固定向下弹且只按整窗 100vh 限高，新建页输入框在窗口中部，7+ Agent / 长模型清单
  // 会直接冲出窗口底边且不触发自身滚动（用户实拍反馈）。手机走底部抽屉，不用 fixed 坐标。
  const ui = useMenuPopup({ align: "left", cssPositioned: phone, open, setOpen });
  const { relayout } = ui;
  const hasFooter = footer !== undefined;
  // 菜单打开期间选项异步增减（如模型清单探测完成）时重测高度与位置。
  useLayoutEffect(() => { relayout(); }, [relayout, options.length, hasFooter]);
  const current = options.find((option) => option.value === value);
  return (
    <div className={"chat-model" + (variant === "model" ? " chat-model-select" : "")} ref={ui.ref} onKeyDown={ui.onKeyDown} data-testid={testId}>
      <button
        ref={ui.btnRef}
        type="button"
        className={"chat-model-button" + (variant === "mode" ? " chat-mode-button" : "") + (current?.risk ? " is-risk" : "")}
        disabled={disabled}
        aria-label={label}
        aria-expanded={open}
        data-tip={tip ?? label}
        onClick={() => setOpen(!open)}
      >
        {icon && <span className="chat-mode-icon" aria-hidden="true">{icon}</span>}
        {/* 按钮自带图标（模式类，随选中档变）时不再叠选中项的图标，否则会并排两个同类图标。 */}
        {!icon && current?.icon && <span className="chat-model-icon" aria-hidden="true">{current.icon}</span>}
        <span className="chat-model-label">{current?.short ?? current?.label ?? ""}</span>
        <Chevron />
      </button>
      {/* 分组的长清单（模型按 provider 分段）用模型菜单的限高外框、整块滚动，与对话页的模型菜单一致。 */}
      {open && (() => {
        // 两组以上才分段写组名：只有一组时组名就是当前引擎，不必再写。
        const grouped = new Set(options.map((option) => option.group).filter(Boolean)).size > 1;
        const rows = options.map((option, index) => {
          const active = option.value === value;
          const head = grouped && option.group && option.group !== options[index - 1]?.group
            ? <div className="chat-model-quick-head" key={"head:" + option.group}>{option.group}</div>
            : null;
          const sep = index > 0 && option.section !== undefined && option.section !== options[index - 1].section
            ? <div className="chat-model-sep" role="separator" key={"sep:" + option.value} />
            : null;
          return [head, sep, (
            <button
              type="button"
              role="menuitem"
              key={option.value}
              disabled={option.disabled}
              // 说明行不进名字（同对话页），读屏名字只报档名。
              aria-label={option.desc ? option.label : undefined}
              className={"chat-model-item" + (active ? " is-active" : "") + (option.risk ? " is-risk" : "")}
              onClick={() => {
                setOpen(false);
                if (!phone) ui.btnRef.current?.focus();
                if (!active) onChange(option.value);
              }}
            >
              {option.icon && <span className="chat-model-icon" aria-hidden="true">{option.icon}</span>}
              <span className="chat-model-item-text">
                <span className="chat-model-item-name">
                  {option.label}
                  {option.tag && <span className="chat-model-item-tag">{option.tag}</span>}
                </span>
                {option.desc && <span className="chat-model-item-desc">{option.desc}</span>}
              </span>
              {option.detail && <span className="chat-model-item-detail">{option.detail}</span>}
              {/* 对勾占固定槽位（未选中行也占），右侧 CLI 原名列各行右缘对齐（第三轮 C5）。 */}
              <span className="chat-model-check-slot" aria-hidden="true">{active && <Icon glyph={icCheck} size={16} className="chat-model-check" />}</span>
            </button>
          )];
        });
        return (
          // 手机上包成底部面板（同对话页的模型 / + 菜单）：贴着输入框上弹的菜单在键盘弹起后只剩两三行。
          <SheetOnPhone phone={phone} title={label} onClose={() => setOpen(false)} ownsEscape={false}>
          <div
            ref={phone ? undefined : ui.menuRef}
            className={phone ? "chat-sheet-list" : "dd-menu chat-model-menu" + (grouped ? " chat-model-quick" : "")}
            role="menu"
            // 显式把未用的边置回 auto：.chat-model-menu / .chat-model-select 的 CSS 规则带有 bottom/left/right，
            // 省略时这些规则会与 inline fixed 坐标叠在一起拉坏尺寸。
            style={phone ? undefined : {
              position: "fixed",
              top: ui.pos.top ?? "auto",
              bottom: ui.pos.bottom ?? "auto",
              left: ui.pos.left ?? "auto",
              right: ui.pos.right ?? "auto",
            }}
          >
            {grouped ? <div className="chat-model-quick-section is-list">{rows}</div> : rows}
            {footer && (
              <>
                <div className="chat-model-sep" role="separator" />
                <button
                  type="button"
                  role="menuitem"
                  className="chat-model-item is-footer"
                  data-testid={footer.testId}
                  onClick={() => {
                    setOpen(false);
                    footer.onSelect();
                  }}
                >
                  {footer.icon && <span className="chat-model-icon" aria-hidden="true">{footer.icon}</span>}
                  <span className="chat-model-item-text">
                    <span className="chat-model-item-name">{footer.label}</span>
                  </span>
                  <span className="chat-model-check-slot" aria-hidden="true" />
                </button>
              </>
            )}
          </div>
          </SheetOnPhone>
        );
      })()}
    </div>
  );
}
