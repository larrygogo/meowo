// 对话会话的模型、思考档、模式：清单来自 Agent 自己报的（history.acpOptions）或这家插件配置目录里的清单，
// 选了交给宿主当场切（acp::apply_selection_change），切不了当场的照实说下次打开生效。存档（启动选项）是用户的
// 选择，底栏按它显示（chatModeStates）。对话会话没有终端：不按键、不探测 CLI 菜单、不搬 TUI 草稿。

import { useEffect, useMemo, useRef, useState, type Dispatch, type SetStateAction } from "react";
import {
  agentDynamicModeChoices, sessionLaunchSelections,
  type AgentDescriptor, type ChatHistory, type ChatUi, type DynamicModeChoice,
} from "../../api";
import { useT } from "../../i18n";
import { chatModeStates } from "../chat/chatModeStates";
import { effortLabel } from "../../features/modelMode/EffortChoices";
import { currentPresetId, modelDisplayLabel } from "../chat/modelLabels";
import { useModelPresets } from "../chat/useModelPresets";
import { useSessionSettings } from "../chat/useSessionSettings";

type Options = {
  sessionId: number;
  history: ChatHistory | null;
  setHistory: Dispatch<SetStateAction<ChatHistory | null>>;
  tone: string | null;
  chatUi: ChatUi | null;
  provider: string | null;
  cwd: string | null;
  agents: AgentDescriptor[] | null;
  setSendError: (message: string) => void;
  /** 切换要换到另一条会话时（未建会话重开）。 */
  moveTo: (sessionId: number) => void;
  /** 正在换账号：换完重读模型清单和各项设置。 */
  switching?: boolean;
};

export function useChatSettings({ sessionId, history, setHistory, tone, chatUi, provider, cwd, agents, setSendError, moveTo, switching }: Options) {
  const t = useT();
  const { modelPresets, modelCatalog, catalogEntries, reloadCatalog } = useModelPresets(provider, chatUi, sessionId);
  const acpOptions = history?.acp ? history.acpOptions : undefined;
  const acpModels = useMemo(() => acpOptions?.models ?? [], [acpOptions?.models]);
  const descriptor = provider ? agents?.find((agent) => agent.id === provider) ?? null : null;
  const modeControls = useMemo(() => chatUi?.mode_controls ?? [], [chatUi?.mode_controls]);

  // 会话存的启动选项：底栏按它显示。换会话重取；切换做完、Agent 报的模式变了也重取。
  const [storedSelections, setStoredSelections] = useState<Record<string, string>>({});
  const reportedModesKey = JSON.stringify(history?.agentModes ?? null);
  const settings = useSessionSettings({
    chatHost: true,
    sessionId,
    tone,
    history,
    setHistory,
    setSendError: (message) => setSendError(message),
    moveTo,
    rescueDraft: async () => "empty",
    restarts: () => false,
    readCurrent: async () => {
      const current: Record<string, string> = {};
      for (const mode of history?.agentModes ?? []) current[mode.dimension] = mode.value;
      const model = currentPresetId(modelCatalog, history?.model, history?.contextWindow);
      if (model) current.model = model;
      return current;
    },
    firstTurnPending: false,
    fallbackModel: () => {},
    fallbackMode: () => false,
    modelLabel: (id) => modelDisplayLabel(id, modelCatalog.find((entry) => entry.id === id)?.label ?? modelPresets.find((entry) => entry.id === id)?.label),
  });
  useEffect(() => {
    setStoredSelections({});
    if (sessionId <= 0) return;
    let cancelled = false;
    void sessionLaunchSelections(sessionId).then((map) => { if (!cancelled) setStoredSelections(map); }).catch(() => {});
    return () => { cancelled = true; };
  }, [sessionId, settings.applying, reportedModesKey, switching]);
  // 换完账号，模型清单是新账号的。
  const wasSwitching = useRef(false);
  useEffect(() => {
    if (wasSwitching.current && !switching) reloadCatalog();
    wasSwitching.current = !!switching;
  }, [switching, reloadCatalog]);

  // 有的栏的档位要问 Agent（Antigravity 的审批模式等，插件声明 switch=dialog）。目录已删时不问。
  const [dynamicModeChoices, setDynamicModeChoices] = useState<DynamicModeChoice[]>([]);
  const wantsDynamicModes = !!descriptor?.launch_options?.some((option) => option.switch === "dialog");
  useEffect(() => {
    setDynamicModeChoices([]);
    if (!provider || !wantsDynamicModes || history?.cwdMissing) return;
    let cancelled = false;
    agentDynamicModeChoices(provider, cwd).then((value) => { if (!cancelled) setDynamicModeChoices(value ?? []); }).catch(() => {});
    return () => { cancelled = true; };
  }, [provider, cwd, wantsDynamicModes, history?.cwdMissing]);

  const permissionOption = descriptor?.launch_options?.find((option) => option.id === "permission" || option.id === "approval") ?? null;
  // 插件声明在会话里能切、且带统一说法的栏。
  const switchable = useMemo(
    () => (descriptor?.launch_options ?? []).filter((option) => option.switch !== "launch_only" && option.choices.some((choice) => choice.traits)),
    [descriptor],
  );
  const states = chatModeStates(
    history?.agentModes ?? [],
    storedSelections,
    [...modeControls.map((control) => control.dimension), ...switchable.map((option) => option.id)],
    modeControls.find((control) => (control.screen_markers ?? []).some((marker) => marker.value === "plan"))?.dimension,
  );
  const dimensions: string[] = modeControls.map((control) => control.dimension);
  for (const option of switchable) if (!dimensions.includes(option.id)) dimensions.push(option.id);
  for (const state of states) if (!dimensions.includes(state.dimension)) dimensions.push(state.dimension);
  // 对话里切不了的栏（ACP 家的计划开关）不显示：点了也只会报错。
  const fixed = new Set(history?.acpFixedModes ?? []);

  // 进程关闭后历史通常只有模型 id。显示名和档位都按同一模型查，不能把菜单的模糊别名匹配当成显示名。
  const current = acpOptions?.model || history?.model || storedSelections.model || null;
  const acpCurrentModel = acpModels.find((model) => model.id === current);
  const catalogModel = modelCatalog.find((entry) => entry.id === current);
  const modelLabel = modelDisplayLabel(current, acpCurrentModel?.label || catalogModel?.label
    || modelPresets.find((entry) => entry.id === current)?.label);
  const currentModelId = acpModels.length > 0
    ? current
    : currentPresetId(modelPresets.length > 0 ? modelPresets : modelCatalog, current, history?.contextWindow)
      ?? (history?.model ? null : current);

  // 思考档：当前模型报的，没有就用会话级的；Agent 没报时用清单里当前模型自带的。
  const acpEffortLevels = acpCurrentModel?.efforts.length ? acpCurrentModel.efforts : acpOptions?.efforts ?? [];
  // 预设只保留了 id 和名称。没有实时清单时按准确 id 找回档位，不能用相似名称借用别的型号的档位。
  const effortModel = catalogModel ?? modelCatalog.find((entry) => entry.id === currentModelId)
    ?? (acpModels.length === 0 ? catalogEntries.find((entry) => entry.id === current) : undefined);
  const effortMenu = acpEffortLevels.length > 0
    ? { levels: acpEffortLevels, model: { id: acpCurrentModel?.id ?? "", label: modelLabel ?? "" } }
    : effortModel && effortModel.efforts.length > 1
      ? { levels: effortModel.efforts, model: { id: effortModel.id, label: modelDisplayLabel(effortModel.id, effortModel.label) } }
      : null;
  const storedEffort = (!storedSelections.model || storedSelections.model === currentModelId || storedSelections.model === current)
    && effortMenu?.levels.includes(storedSelections.effort) ? storedSelections.effort : null;
  const shownEffort = acpOptions?.effort ?? storedEffort
    ?? (acpOptions?.model && acpOptions.model !== history?.model ? null : history?.effort) ?? null;
  const pickEffort = (level: string) => {
    if (effortMenu) settings.request({ model: { ...effortMenu.model, effort: level }, label: effortLabel(level) });
  };
  /** 清单里的模型一律交给宿主（写进存档，对话里切不了的家照实报错）。 */
  const pickModel = (id: string) => {
    const entry = acpModels.find((model) => model.id === id)
      ?? modelPresets.find((model) => model.id === id)
      ?? modelCatalog.find((model) => model.id === id);
    if (entry) {
      const label = modelDisplayLabel(entry.id, entry.label);
      settings.request({ model: { id: entry.id, label }, label });
    }
  };
  // 清单先用 Agent 报的；对话进程还没开（Agent 没报）时退回插件内置的预设（Claude），再退回配置目录里的清单。
  const models = acpModels.length > 0
    ? acpModels.map((model) => ({ id: model.id, label: modelDisplayLabel(model.id, model.label) }))
    : modelPresets.length > 0
      ? modelPresets.map((preset) => ({ id: preset.id, label: modelDisplayLabel(preset.id, preset.label), desc: t.chat.modelDesc[preset.id] ?? undefined }))
      : modelCatalog.map((entry) => ({ id: entry.id, label: modelDisplayLabel(entry.id, entry.label), group: entry.group, desc: entry.uncertain ? t.modes.uncertain : undefined }));

  return {
    settings, storedSelections, dynamicModeChoices, permissionOption, switchable, states, modeControls,
    dimensions: history?.coordinator ? [] : dimensions.filter((dimension) => !fixed.has(dimension)),
    models, currentModelId, modelLabel, pickModel, reloadCatalog,
    effortMenu, shownEffort, pickEffort,
    descriptor,
  };
}

export type ChatSettings = ReturnType<typeof useChatSettings>;
