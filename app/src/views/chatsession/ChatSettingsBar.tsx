// 对话会话输入框底栏的模式、上下文、模型按钮。按钮和菜单的长相与终端会话同一套（chat-model-* 样式、
// ModelMenu、SheetOnPhone），区别只在生效路径：一律交给宿主（useChatSettings → useSessionSettings
// chatHost），不按终端快捷键、不探测 CLI 菜单。

import { useState, type MutableRefObject } from "react";
import type { ChatHistory, ChatUi } from "../../api";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icCheck, icChevronDown } from "../../icons/glyphs";
import { icSparkles } from "../../icons/glyphs.chat";
import { useMenuPopup } from "../menu";
import { SheetOnPhone } from "../chat/BottomSheet";
import { ContextMeter } from "../chat/ContextMeter";
import { ModelMenu, effortLabel } from "../chat/ModelMenu";
import { modelMenuState, modeMenuAvailability } from "../chat/availability";
import { launchChoiceName, launchChoiceSub, modeChoiceViews } from "../chat/modeChoices";
import { modeIconGlyph, modeIconName, permissionTierGlyph } from "../chat/modeIcon";
import type { ChatSettings } from "./useChatSettings";

type Props = {
  settings: ChatSettings;
  history: ChatHistory | null;
  chatUi: ChatUi | null;
  tone: string | null;
  /** 引擎名（模型菜单的分组头）。 */
  agentName: string | null;
  disabled: boolean;
  sending: boolean;
  phone: boolean;
  /** 会话已有内容：换模型会让已缓存的提示词作废，菜单里提醒一句。 */
  hasContent: boolean;
  /** Ctrl+K「切换模型 / 切换权限模式」直接点这两颗按钮。 */
  modelButtonRef: MutableRefObject<HTMLButtonElement | null>;
  permissionButtonRef: MutableRefObject<HTMLButtonElement | null>;
  /** 模型菜单里的「已收藏」其他引擎与「更多模型…」（模型市场在窗口外壳里）。 */
  starred?: { id: string; label: string; detail: string }[];
  onMore?: () => void;
  onPickOther?: (id: string) => void;
  /** 发这家声明的压缩命令；不给 = 上下文卡片不出「压缩」按钮。 */
  onCompact?: (() => void) | null;
};

function assignRef<T>(ref: { current: T | null }, node: T | null) {
  ref.current = node;
}

export function ChatSettingsBar({ settings, history, chatUi, tone, agentName, disabled, sending, phone, hasContent, modelButtonRef, permissionButtonRef, starred, onMore, onPickOther, onCompact = null }: Props) {
  const t = useT();
  const [modelOpen, setModelOpen] = useState(false);
  const [modeMenu, setModeMenu] = useState<string | null>(null);
  // 两个菜单互斥：开一个即关另一个（同终端会话底栏，menu.tsx 的 useMenuPopup 管点外面、Esc 与焦点归还）。
  const modelUi = useMenuPopup({ cssPositioned: true, open: modelOpen, setOpen: (v) => { setModelOpen(v); if (v) setModeMenu(null); } });
  const modeUi = useMenuPopup({ cssPositioned: true, open: modeMenu !== null, setOpen: (v) => { if (!v) setModeMenu(null); } });
  const { permissionOption, switchable, states, modeControls, dynamicModeChoices } = settings;
  const permissionDimension = permissionOption?.id
    ?? settings.dimensions.find((dimension) => dimension === "permission" || dimension === "approval") ?? null;

  const modeButtons = settings.dimensions.map((dimension) => {
    const control = modeControls.find((candidate) => candidate.dimension === dimension);
    const state = states.find((mode) => mode.dimension === dimension);
    const launchOption = switchable.find((option) => option.id === dimension);
    const views = launchOption ? modeChoiceViews(t, launchOption, null, dynamicModeChoices) : null;
    const viewOf = (value: string) => views?.find((view) => view.value === value);
    const declaredOf = (value: string) => permissionOption?.id === dimension
      ? permissionOption.choices.find((choice) => choice.id === value) : undefined;
    const declaredChoice = (value: string) => {
      const choice = declaredOf(value);
      return choice && permissionOption ? launchChoiceName(t, permissionOption, choice) : undefined;
    };
    const shortChoice = (value: string) => permissionOption?.id === dimension
      && permissionOption.choices.some((choice) => choice.id === value)
      ? t.chat.modeShortNames[`${dimension}.${value}`] : undefined;
    const modeName = (value: string) => viewOf(value)?.short ?? shortChoice(value) ?? declaredChoice(value) ?? t.chat.modeNames[value] ?? value;
    const modeDesc = (value: string) => viewOf(value) ? viewOf(value)?.desc : permissionOption?.id !== dimension ? undefined
      : declaredOf(value)
        ? launchChoiceSub(t, permissionOption, declaredOf(value)!, false)
        : t.chat.modeDesc[value];
    // 菜单的档：插件声明的统一说法（经会话服务的栏不列没有服务端片段的档），其次插件的直达项。
    // 只有按键轮换的栏（终端快捷键）在对话会话里没有通路：只显示当前值。
    const options = views
      ? views
        .filter((view) => launchOption?.switch !== "server" || launchOption.choices.some((choice) => choice.id === view.value && choice.server))
        .map((view) => ({ value: view.value, label: view.label }))
      : (control?.options ?? []).map((option) => ({ value: String(option.value), label: viewOf(String(option.value))?.label ?? modeName(String(option.value)) }));
    const interactive = options.length > 0;
    const menuAvailability = modeMenuAvailability(t, {
      launchOption, control, options: options.map((option) => ({ ...option, inputs: [] })), tone,
      currentValue: state?.value ?? null, skip: true,
    });
    const label = t.chat.modeDimensions[dimension] ?? dimension;
    const value = state ? modeName(state.value) : label;
    // 高风险档（跳过权限确认一类，插件声明 risk）用危险色：权限给到多大，扫一眼底栏就该知道。
    const riskOf = (id: string | undefined) => !!id && permissionOption?.id === dimension
      && !!permissionOption.choices.find((choice) => choice.id === id)?.risk;
    const iconName = modeIconName(launchOption ?? (permissionOption?.id === dimension ? permissionOption : undefined), dimension, state?.value);
    const open = modeMenu === dimension;
    return <div className="chat-model" key={dimension} ref={open ? modeUi.ref : undefined} onKeyDown={open ? modeUi.onKeyDown : undefined}>
      <button
        ref={(node) => {
          if (open) assignRef(modeUi.btnRef, node);
          if (dimension === permissionDimension) permissionButtonRef.current = node;
        }}
        type="button"
        className={"chat-model-button chat-mode-button" + (riskOf(state?.value) ? " is-risk" : "")}
        disabled={!interactive || disabled}
        aria-disabled={sending || undefined}
        aria-label={interactive ? `${t.chat.switchMode}: ${label} · ${value}` : `${label} · ${value}`}
        aria-expanded={interactive ? open : undefined}
        data-tip={interactive ? `${t.chat.switchMode}: ${value}` : undefined}
        onClick={() => {
          if (sending || !interactive) return;
          setModelOpen(false);
          setModeMenu((current) => current === dimension ? null : dimension);
        }}
      >
        <span className="chat-mode-icon" aria-hidden="true" data-icon={iconName}>
          <Icon glyph={modeIconGlyph(iconName)} size={14} />
        </span>
        <span className="chat-model-label">{value}</span>
        {interactive && <Icon glyph={icChevronDown} size={12} className="chat-model-chevron" />}
      </button>
      {open && interactive && <SheetOnPhone phone={phone} title={label} onClose={() => setModeMenu(null)} ownsEscape={false}><div className={phone ? "chat-sheet-list" : "dd-menu chat-model-menu"} role="menu">
        {menuAvailability.queuedNote && <div className="chat-model-quick-status" role="status">{menuAvailability.queuedNote}</div>}
        {options.map((option, index) => {
          const active = state?.value === option.value;
          const availability = menuAvailability.items[index];
          const blockedReason = !active && availability?.state === "disabled" ? availability.reason : null;
          const desc = blockedReason ?? modeDesc(option.value);
          const view = viewOf(option.value);
          const previousSection = index > 0 ? viewOf(options[index - 1].value)?.section : undefined;
          // 权限档菜单：分区之间画分隔线（2026-12-01 用户要求）。
          const sep = index > 0 && view?.section !== undefined && view.section !== previousSection
            ? <div className="chat-model-sep" role="separator" key={"sep:" + option.value} />
            : null;
          return [sep, <button
            type="button"
            key={option.value}
            role="menuitem"
            aria-disabled={blockedReason !== null || undefined}
            aria-label={desc ? option.label : undefined}
            aria-describedby={desc ? `chat-mode-desc-${dimension}-${option.value}` : undefined}
            className={"chat-model-item" + (active ? " is-active" : "") + (riskOf(option.value) ? " is-risk" : "")}
            onClick={() => {
              if (blockedReason !== null) return;
              // 选完焦点还给触发钮（走查 C-1）；手机是底部面板，不程序化聚焦。
              if (!phone) modeUi.btnRef.current?.focus();
              setModeMenu(null);
              if (active) return;
              settings.settings.request({ modes: { [dimension]: option.value }, label: view?.short ?? option.label });
            }}
          >
            {view?.tier && <span className="chat-model-icon" aria-hidden="true"><Icon glyph={permissionTierGlyph(view.tier)} size={14} /></span>}
            <span className="chat-model-item-text">
              <span className="chat-model-item-name">{option.label}</span>
              {desc && <span className="chat-model-item-desc" id={`chat-mode-desc-${dimension}-${option.value}`}>{desc}</span>}
            </span>
            {view?.detail && <span className="chat-model-item-detail">{view.detail}</span>}
            <span className="chat-model-check-slot" aria-hidden="true">{active && <Icon glyph={icCheck} size={16} className="chat-model-check" />}</span>
          </button>];
        })}
      </div></SheetOnPhone>}
    </div>;
  });

  const { models, effortMenu, shownEffort } = settings;
  const modelName = settings.modelLabel || t.chat.model;
  const hasModelMenu = models.length > 0 || !!effortMenu || (starred?.length ?? 0) > 0 || !!onMore;
  return <>
    {modeButtons}
    {(history?.contextPct != null || settings.descriptor?.supports_context === false) && (
      <ContextMeter
        pct={history?.contextPct ?? null} window={history?.contextWindow ?? null} t={t}
        usage={history?.tokenUsage ?? null}
        usageSupported={settings.descriptor?.supports_token_usage !== false}
        onCompact={onCompact}
        compactBlocked={disabled || sending || tone === "running"}
      />
    )}
    {(hasModelMenu || history?.model) && <div className="chat-model chat-model-select" ref={modelUi.ref} onKeyDown={modelUi.onKeyDown}>
      <button
        ref={(node) => { assignRef(modelUi.btnRef, node); modelButtonRef.current = node; }}
        type="button"
        className="chat-model-button"
        disabled={!hasModelMenu || disabled}
        aria-label={t.chat.switchModel}
        aria-expanded={modelOpen}
        data-tip={history?.model ? `${t.chat.switchModel}: ${history.model}` : t.chat.switchModel}
        onClick={() => { setModeMenu(null); setModelOpen((open) => !open); }}
      >
        <span className="chat-model-narrow-icon" aria-hidden="true"><Icon glyph={icSparkles} size={14} /></span>
        <span className="chat-model-label" data-short={[...modelName].length <= 8 ? "" : undefined}>
          {modelName}
          {effortMenu && shownEffort && <span className="chat-model-pill-effort"> · {effortLabel(shownEffort)}</span>}
        </span>
        {settings.settings.applying
          ? <span className="chat-model-spinner" aria-hidden="true" />
          : models.length > 0 && <Icon glyph={icChevronDown} size={12} className="chat-model-chevron" />}
      </button>
      {modelOpen && (
        <ModelMenu
          title={agentName ?? t.chat.model}
          items={models}
          currentId={settings.currentModelId}
          effort={effortMenu ? { levels: effortMenu.levels, current: shownEffort ?? "", busy: settings.settings.applying, onPick: settings.pickEffort } : undefined}
          {...modelMenuState(t, chatUi, tone, effortMenu !== null)}
          starred={starred}
          probing={false}
          unavailable={null}
          cacheHint={hasContent}
          onSelect={(id) => {
            if (!phone) modelButtonRef.current?.focus();
            setModelOpen(false);
            if (id.startsWith("provider:")) onPickOther?.(id);
            else settings.pickModel(id);
          }}
          onMore={onMore ? () => { setModelOpen(false); onMore(); } : undefined}
          phone={phone}
          onClose={() => { if (!phone) modelButtonRef.current?.focus(); setModelOpen(false); }}
        />
      )}
    </div>}
  </>;
}
