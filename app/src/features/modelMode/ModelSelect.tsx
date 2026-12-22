import type { Dispatch, MutableRefObject, SetStateAction } from "react";
import type { ChatHistory, ChatUi, ModelCatalogEntry, ModelPreset, AgentDescriptor, SessionTone } from "../../api";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icSparkles } from "../../icons/glyphs.chat";
import { icChevronDown } from "../../icons/glyphs";
import { remoteUi } from "../../remoteMode";
import { controlAvailability, effortEntry, modelListMechanism, modelMenuState, savesDefaultHint } from "../../views/chat/availability";
import { readStarred } from "../../views/chat/ModelPicker";
import { currentPresetId, modelDisplayLabel } from "../../views/chat/modelLabels";
import { ModelMenu, ModelLabel } from "../../views/chat/ModelMenu";
import type { useSessionSettings } from "../../views/chat/useSessionSettings";
import type { useMenuPopup } from "../../views/menu";
import { assignRef } from "./assignRef";
import type { ModelSwitcher } from "./ModelSources";

export type ModelSelectProps = {
  switcher?: ModelSwitcher;
  history: ChatHistory | null;
  chatUi: ChatUi | null;
  tone: SessionTone;
  /** 菜单标题（agent 的显示名）。 */
  agentDisplayName: string | null;
  modelPresets: ModelPreset[];
  /** 菜单型 CLI 的配置目录清单。 */
  modelCatalog: ModelCatalogEntry[];
  /** 打开 CLI 模型菜单的命令（`/model`）；没有就不能靠菜单选。 */
  modelMenuCommand: string | null | undefined;
  modelDropdownReady: boolean;
  /** 「切换引擎」的目标 agent。 */
  switchTargets: AgentDescriptor[];
  effortMenu: ReturnType<typeof effortEntry>;
  shownEffort: string | null;
  effortBusy: boolean;
  pickEffort: (level: string) => void;
  modelMenuAvailability: ReturnType<typeof modelMenuState>;
  /** 会话里已有内容（菜单提示「清单可能是缓存的」）。 */
  cacheHint: boolean;
  composerDisabled: boolean;
  modelPickerOpen: boolean;
  setModelPickerOpen: (open: boolean) => void;
  setModeMenu: Dispatch<SetStateAction<string | null>>;
  setModelMarketOpen: (open: boolean) => void;
  modelPickerOpenUi: ReturnType<typeof useMenuPopup>;
  modelButtonRef: MutableRefObject<HTMLButtonElement | null>;
  /** 刚发出会弹菜单的命令、识别窗口开着。 */
  menuWatching: boolean;
  /** 静默探测（问模型清单）进行中。 */
  modelProbing: boolean;
  /** 静默选模型进行中。 */
  modelPicking: boolean;
  /** 这个会话的模型菜单读不到。 */
  modelProbeFailed: boolean;
  sessionSettings: Pick<ReturnType<typeof useSessionSettings>, "syncLive" | "applying">;
  reloadCatalog: () => void;
  endSilentProbe: () => void;
  probeModelMenu: () => Promise<void>;
  onModelPick: (id: string) => void;
  /** 「去终端页切」。 */
  goTerminal: () => void;
  compactChrome: boolean;
};

/**
 * 输入框底栏的模型按钮与就地模型菜单（模型、思考档、已收藏的其他引擎、读清单 / 更多 / 去终端入口）。
 * 纯组件：静默探测、选中后的编排在 useModelMenuOrchestration，经回调传入。原样搬自 ChatWindow（DOM、className、文案、焦点不变）。
 */
export function ModelSelect(props: ModelSelectProps) {
  const t = useT();
  const {
    history, chatUi, tone, agentDisplayName, modelPresets, modelCatalog, modelMenuCommand, modelDropdownReady,
    switchTargets, effortMenu, shownEffort, effortBusy, pickEffort, modelMenuAvailability, cacheHint,
    composerDisabled, modelPickerOpen, setModelPickerOpen, setModeMenu, setModelMarketOpen, modelPickerOpenUi,
    modelButtonRef, menuWatching, modelProbing, modelPicking, modelProbeFailed, sessionSettings,
    reloadCatalog, endSilentProbe, probeModelMenu, onModelPick, goTerminal, compactChrome,
  } = props;
  if (!(modelPresets.length > 0 || modelMenuCommand || history?.model || switchTargets.length > 0)) return null;
  const modelName = modelDisplayLabel(history?.model,
    modelCatalog.find((entry) => entry.id === history?.model)?.label
      ?? modelPresets.find((preset) => preset.id === history?.model)?.label) || t.chat.model;
  return (
    <div className="chat-model chat-model-select" ref={modelPickerOpenUi.ref} onKeyDown={modelPickerOpenUi.onKeyDown}>
      <button
        ref={(node) => { assignRef(modelPickerOpenUi.btnRef, node); modelButtonRef.current = node; }}
        type="button"
        className="chat-model-button"
        // 输入框被锁时一并锁（backlog 仍存在第 3 条）：切模型要往终端写命令，终端在等选择时
        // 会打进选择器，外部占用 / 已结束 / 已被接替时则会替一个发不出消息的会话改模型。
        disabled={(modelPresets.length === 0 && !modelMenuCommand && switchTargets.length === 0 && !effortMenu) || composerDisabled}
        aria-label={t.chat.switchModel}
        aria-expanded={modelPickerOpen}
        // 同权限按钮：提示里带上当前模型，窄主列只留图标时靠它看。
        data-tip={menuWatching && !modelProbing ? t.chat.modelMenuOpen : modelPresets.length > 0 || modelMenuCommand || switchTargets.length > 0 ? (history?.model ? `${t.chat.switchModel}: ${modelName}` : t.chat.switchModel) : undefined}
        // 单一点击语义：恒为开/关菜单。探测中（转圈+取消）、读不到清单（去终端页）
        // 都改在菜单条目里表达——此前同一颗按钮隐形承担「开菜单/取消探测/跳终端/
        // 发起探测」四种动作，用户无从预判点下去会发生什么。
        // 清单未学到时开菜单顺带发起静默探测：CLI 自己弹一次菜单，屏幕识别转成 GUI
        // 选项并把真实标签学下来——清单始终是 CLI 现给的，宿主不维护会过时的那份。
        onClick={() => {
          // 与模式菜单互斥：同时只开一个。
          setModeMenu(null);
          const opening = !modelPickerOpen;
          setModelPickerOpen(opening);
          // 打开时重读 CLI 配置里的清单与会话此刻的模型（用户在终端里改了，打开就跟上）。
          if (opening) { reloadCatalog(); void sessionSettings.syncLive(); }
          // 关菜单时若探测在途,一并取消(给 TUI 发 Esc 收掉菜单)——识别窗口开着时
          // 绝不能重发命令,否则会打进菜单搜索框把候选全过滤掉。
          if (!opening && modelProbing) { endSilentProbe(); return; }
          // 开菜单顺带发起静默探测学清单;有「切换引擎」分组时不自动探测(跨 provider
          // 切换不该被探测门槛拖住),菜单里保留显式的探测入口。
          // 配置目录已列出模型（kimi）就不探测：清单现成，弹 CLI 菜单只会把就地菜单换掉。
          if (opening && !modelDropdownReady && !modelProbing && !modelProbeFailed
            && modelMenuCommand && switchTargets.length === 0 && modelCatalog.length === 0
            && controlAvailability(t, { mechanism: modelListMechanism(chatUi), tone }).state === "available") {
            void probeModelMenu();
          }
        }}
      >
        {/* 模型 pill（对齐 Kimi 现版的 model-pill）：模型名 · 档位 + 箭头，不再带图标——
            Kimi 2026-10 版已去掉，名字本身就说明了这颗钮是什么（用户对照实拍）。
            标签套 span 才能省略号收尾：text-overflow 只作用于块容器，裸文本在
            inline-flex 里挤压时会按 min-content（CJK=单字）竖排溢出（实拍）。 */}
        {/* 只在窄主列（data-narrow）显示，顶替被收掉的模型名。 */}
        <span className="chat-model-narrow-icon" aria-hidden="true"><Icon glyph={icSparkles} size={14} /></span>
        {/* data-short：名字不超过 8 个字符，手机上不收缩、按钮贴合内容（mobile.css）；更长的才省略号截断。 */}
        <ModelLabel name={modelName} effort={effortMenu ? shownEffort : null} />
        {/* 静默探测时把箭头换成转圈：这一下点击确实在做事，但做的事不在屏幕上。 */}
        {modelProbing || modelPicking || sessionSettings.applying
          ? <span className="chat-model-spinner" aria-hidden="true" />
          : (modelPresets.length > 0 || modelMenuCommand) && <Icon glyph={icChevronDown} size={12} className="chat-model-chevron" />}
      </button>
      {modelPickerOpen && (
        <ModelMenu
          switcher={props.switcher}
          title={agentDisplayName ?? t.chat.model}
          items={modelPresets.length > 0
            ? modelPresets.map((preset) => ({ id: preset.id, label: preset.label,
              // 中转站没给列表时退回的官方型号：先标出能不能用说不准。
              desc: modelCatalog.some((entry) => entry.id === preset.id && entry.uncertain) ? t.modes.uncertain : t.chat.modelDesc[preset.id] ?? undefined }))
            : modelCatalog.map((entry) => ({ id: entry.id, label: entry.label, group: entry.group, desc: entry.uncertain ? t.modes.uncertain : undefined }))}
          currentId={currentPresetId(modelPresets.length > 0 ? modelPresets : modelCatalog, history?.model, history?.contextWindow)}
          effort={effortMenu ? {
            levels: effortMenu.levels,
            current: shownEffort ?? "",
            busy: effortBusy || (effortMenu.via === "service" && sessionSettings.applying),
            onPick: pickEffort,
          } : undefined}
          {...modelMenuAvailability}
          savesDefault={savesDefaultHint(t, chatUi, { model: modelPresets.length > 0, effort: effortMenu?.via === "command" })}
          // 模型市场里收藏过的其他引擎（对照 Kimi 菜单顶部的「已收藏」）：常用的跨引擎切换不必每次进市场找。
          starred={(() => {
            const marks = readStarred();
            return switchTargets
              .filter((agent) => marks.has(`provider:${agent.id}`))
              .map((agent) => ({ id: `provider:${agent.id}`, label: t.chat.switchProvider, detail: agent.display_name }));
          })()}
          probing={modelProbing}
          unavailable={modelProbeFailed ? (remoteUi() ? t.chat.modelListUnavailable(modelMenuCommand ?? "/model") : t.chat.modelListUnavailableShort) : null}
          cacheHint={cacheHint}
          // 选完把焦点还给模型钮（走查 C-1：p3-model-kbd-pick 选完 activeElement=BODY）。
          // 手机是底部面板，程序化聚焦只会在 WebKit 上画焦点环，不做。
          onSelect={(id) => { if (!compactChrome) modelButtonRef.current?.focus(); onModelPick(id); }}
          // 有切换目标时不自动探测（会往终端写 /model、弹 TUI 菜单），清单没学到就给显式入口：
          // 点一次学会，按 CLI 版本缓存，之后打开即是现成清单（Kimi 同款体验）。
          onLoad={modelMenuCommand && modelCatalog.length === 0 && !modelDropdownReady && !modelProbeFailed ? () => void probeModelMenu() : undefined}
          // 其他引擎、或清单长到需要搜索时，才值得进模型市场；否则「更多」和眼前这份一模一样。
          onMore={switchTargets.length > 0 || modelPresets.length > 8
            ? () => { setModelPickerOpen(false); setModelMarketOpen(true); }
            : undefined}
          // 远程没有终端画面可去，不给死按钮。
          onGoTerminal={remoteUi() ? undefined : () => { setModelPickerOpen(false); goTerminal(); }}
          phone={compactChrome}
          onClose={() => { if (!compactChrome) modelButtonRef.current?.focus(); setModelPickerOpen(false); }}
        />
      )}
    </div>
  );
}
