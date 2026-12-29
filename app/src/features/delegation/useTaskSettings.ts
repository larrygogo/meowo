import { useEffect, useMemo, useRef, useState } from "react";
import {
  agentChatUi,
  updateDelegationSettings,
  type AgentDescriptor,
  type ChatHistory,
  type ChatUi,
} from "../../api";
import type { Delegation } from "../../generated/contracts/Delegation";
import type { DelegationSettingsUpdate } from "../../generated/contracts/DelegationSettingsUpdate";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { modeChoiceViews, type ModeChoiceView } from "../../views/chat/modeChoices";
import { currentPresetId, modelDisplayLabel } from "../../views/chat/modelLabels";
import { useModelPresets } from "../../views/chat/useModelPresets";
import type { ModelMenuItem } from "../../views/chat/ModelMenu";

const WORKER_PERMISSION_MODES = new Set([
  "readOnly", "ask", "approveForMe", "yolo",
  "default", "acceptEdits", "auto", "bypassPermissions",
]);

export type TaskSettings = ReturnType<typeof useTaskSettings>;

/**
 * 执行者右侧输入框的模型、思考档与权限档。
 * 复用主对话的插件声明与模型目录，但只经桌面端 `delegation_update_settings` 更新绑定记录，
 * 不含计划模式，也不混入终端快捷键或普通会话的 `apply_session_settings`。
 */
export function useTaskSettings({
  task,
  agents,
  childHistory,
  refresh,
}: {
  task: Delegation;
  agents: AgentDescriptor[] | null;
  childHistory: ChatHistory | null;
  refresh: () => Promise<void>;
}) {
  const t = useT();
  const [chatUi, setChatUi] = useState<ChatUi | null>(null);
  const [applying, setApplying] = useState(false);
  const [error, setError] = useState("");
  const busyRef = useRef(false);

  useEffect(() => {
    setChatUi(null);
    let cancelled = false;
    agentChatUi(task.provider, task.cwd, task.childId ?? undefined)
      .then((value) => { if (!cancelled) setChatUi(value); })
      .catch(() => { if (!cancelled) setChatUi(null); });
    return () => { cancelled = true; };
  }, [task.provider, task.cwd, task.childId]);

  useEffect(() => { setError(""); }, [task.dispatchId]);

  const { modelPresets, catalogEntries, reloadCatalog } = useModelPresets(
    task.provider,
    chatUi,
    task.childId ?? undefined,
  );
  const descriptor = agents?.find((agent) => agent.id === task.provider) ?? null;
  const agentTitle = descriptor?.display_name ?? task.provider;
  const permissionOption = descriptor?.launch_options?.find(
    (option) => option.id === "permission" || option.id === "approval",
  ) ?? null;

  const hasDeclaredReadOnly = permissionOption?.choices.some((choice) => choice.id === "readOnly") ?? false;

  const permissionChoices = useMemo<ModeChoiceView[]>(() => {
    if (!permissionOption) return [];
    const concrete = new Set(
      permissionOption.choices
        .filter((choice) => choice.traits !== null && !choice.traits.plan_only && WORKER_PERMISSION_MODES.has(choice.id))
        .map((choice) => choice.id),
    );
    const views = modeChoiceViews(t, permissionOption, null, []).filter((view) => concrete.has(view.value));
    if (views.length === 0 || hasDeclaredReadOnly) return views;
    const readOnly: ModeChoiceView = {
      value: "dontAsk",
      label: t.delegation.readOnlyMode,
      short: t.delegation.readOnlyMode,
      desc: t.delegation.readOnlyDesc,
      detail: "dontAsk",
      risk: false,
      tier: "readOnly",
      section: 1,
    };
    return [readOnly, ...views];
  }, [permissionOption, hasDeclaredReadOnly, t]);

  const fallbackReadOnly = hasDeclaredReadOnly ? "readOnly" : "dontAsk";
  const fallbackWrite = permissionOption?.choices.some((choice) => choice.id === "ask") ? "ask" : "default";
  const currentPermission = task.permissionMode ?? (task.workspaceWrite ? fallbackWrite : fallbackReadOnly);
  const currentPermissionView = permissionChoices.find((view) => view.value === currentPermission) ?? null;

  const acpOptions = childHistory?.acp ? childHistory.acpOptions : undefined;
  const acpModels = useMemo(() => acpOptions?.models ?? [], [acpOptions?.models]);
  const models = useMemo<ModelMenuItem[]>(() => {
    if (acpModels.length > 0) {
      return acpModels.map((entry) => ({
        id: entry.id,
        label: modelDisplayLabel(entry.id, entry.label) || entry.id,
        modelId: entry.id,
      }));
    }
    if (modelPresets.length > 0) return modelPresets;
    return catalogEntries.map((entry) => ({
      id: entry.id,
      label: modelDisplayLabel(entry.id, entry.label) || entry.id,
      modelId: entry.id,
    }));
  }, [acpModels, modelPresets, catalogEntries]);

  const rawModel = task.model && task.model !== "default"
    ? task.model
    : acpOptions?.model || childHistory?.model || null;
  const acpCurrent = acpModels.find((entry) => entry.id === rawModel);
  const catalogCurrent = catalogEntries.find((entry) => entry.id === rawModel);
  const presetCurrent = modelPresets.find((entry) => entry.id === rawModel);
  const currentModelId = acpModels.length > 0
    ? rawModel
    : currentPresetId(modelPresets.length > 0 ? modelPresets : catalogEntries, rawModel, childHistory?.contextWindow)
      ?? rawModel;
  const modelLabel = modelDisplayLabel(rawModel, acpCurrent?.label || catalogCurrent?.label || presetCurrent?.label)
    || t.delegation.unknownModel;

  const acpEfforts = acpCurrent?.efforts.length ? acpCurrent.efforts : acpOptions?.efforts ?? [];
  const effortModel = catalogCurrent ?? catalogEntries.find((entry) => entry.id === currentModelId);
  const effortLevels = acpEfforts.length > 0
    ? acpEfforts
    : (effortModel && effortModel.efforts.length > 1 ? effortModel.efforts : []);
  const shownEffort = task.effort ?? (effortLevels.length > 0 ? (acpOptions?.effort ?? childHistory?.effort ?? "") : "");

  const submit = async (patch: Omit<DelegationSettingsUpdate, "dispatchId">) => {
    if (busyRef.current) return;
    busyRef.current = true;
    setApplying(true);
    setError("");
    try {
      await updateDelegationSettings(task.parentId, { dispatchId: task.dispatchId, ...patch });
      await refresh();
    } catch (e) {
      setError(formatBackendError(e, t.locale));
      void refresh();
    } finally {
      busyRef.current = false;
      setApplying(false);
    }
  };

  return {
    agentTitle,
    applying,
    error,
    permissionOption,
    permissionChoices,
    currentPermission,
    currentPermissionView,
    models,
    currentModelId,
    modelLabel,
    effortLevels,
    shownEffort,
    reloadCatalog,
    pickPermission: (mode: string) => void submit({ permissionMode: mode }),
    pickModel: (model: string) => void submit({ model }),
    pickEffort: (level: string) => void submit({ effort: level }),
  };
}
