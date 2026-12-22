// 模型 / 模式菜单的编排：CLI 菜单命令（/model 一类）的识别窗口、静默探测模型清单、经 CLI 菜单替用户选中模型
//（超时放弃、搜索后再认）、取消菜单，以及底栏模式胶囊与模型按钮要的数据装配（清单、思考档、可切的引擎、收藏）。
//
// 拆成五个 hook，各自在 ChatWindow 里原来那段代码的位置调用，effect 注册先后不变：
// 1. useModelMenuRefs：识别与静默探测的会话级 ref / 状态（没有 effect）。卡片作答（requestCards）读写它们，经参数注入。
// 2. useModelModeMenus：模型菜单、模型市场、模式菜单的开合与 useMenuPopup（popup 的 layout effect 在此注册）。
// 3. useModelProbe：模型清单（useModelPresets）与静默探测的忙态、兜底计时器、读不到的标记（三个 effect）。
// 4. useModelModeData：识别窗口到点自灭、模式维度、权限维度、可切换的引擎、不可达档与计划前那档（三个 effect）。
// 5. useModelMenuOrchestration：编排动作本身（没有 effect），排在卡片作答之后——自动选中要用卡片的 chooseTerminalOption。
// 本模块不 import 卡片或发送模块：sendText、chooseTerminalOption 等都由装配层以参数传进来。
import { useEffect, useRef, useState, type Dispatch, type MutableRefObject, type SetStateAction } from "react";
import { refreshSessionModel, switchSessionEngine, switchSessionSource, writeManagedTerminal, type AgentDescriptor, type AgentId, type ChatHistory, type ChatUi, type LaunchOption, type ModelPreset } from "../../api";
import { appConfirm } from "../../confirm";
import type { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { remoteUi } from "../../remoteMode";
import type { TerminalAttention, TerminalAttentionOption } from "../../terminalAttention";
import { effortEntry, modelMenuState } from "../../views/chat/availability";
import { logChatEvent } from "../../views/chat/chatDiag";
import { readStarred, type ModelPickerItem } from "../../views/chat/ModelPicker";
import { effortLabel } from "./EffortChoices";
import { currentPresetId } from "../../views/chat/modelLabels";
import type { SendErrorExit } from "../../views/chat/SendErrorExits";
import { useSessionRef, useSessionState, useSessionTimer, type SessionScope } from "../../views/chat/sessionScope";
import { writeInterruptKeys } from "../../views/chat/terminalInput";
import { useModelPresets } from "../../views/chat/useModelPresets";
import type { useSessionSettings } from "../../views/chat/useSessionSettings";
import { useMenuPopup } from "../../views/menu";
import type { ModelSelectProps } from "./ModelSelect";
import type { ModelSwitcher, SourcePick } from "./ModelSources";
import type { ModeSwitcherProps } from "./ModeSwitcher";

type T = ReturnType<typeof useT>;

/** 经 CLI 菜单替用户选的那一项：searched = 已把名字打进菜单搜索框、在等过滤后的菜单。 */
export type PendingModelPick = { id: string; label: string; at: number; searched?: boolean };

/// 1. 识别与静默探测的会话级 ref / 状态。没有 effect；卡片作答读写其中九项（见 RequestCardStateDeps）。
export function useModelMenuRefs(sessionScope: SessionScope) {
  // 这次终端菜单是我们为「选模型」发起的吗——识别到选项时据此学习真实清单（见 modelLabels）。
  const modelPickerOpenPendingRef = useSessionRef(sessionScope, false);
  const terminalMenuOpenRef = useSessionRef(sessionScope, false);
  const terminalMenuSeenRef = useSessionRef(sessionScope, false);
  const [terminalMenuOpen, setTerminalMenuOpen] = useSessionState(sessionScope, false);
  // 静默探测：CLI 菜单只用来「问清单」，识别到就立刻 Esc 收掉，全程不上屏——用户看到的
  // 始终是 GUI 下拉，不是终端里闪一下的 TUI 菜单加一条「正在识别」的等待条。
  const silentProbeRef = useSessionRef(sessionScope, false);
  const modelProbeConfirmedRef = useSessionRef(sessionScope, false);
  const learnModelLabelsRef = useRef<(options: TerminalAttentionOption[]) => void>(() => {});
  /// 从配置目录里点选的模型（菜单型 CLI）：发 /model 后在它弹出的菜单里替用户选中这一项。
  const pendingModelPickRef = useSessionRef<PendingModelPick | null>(sessionScope, null);
  // 静默选模型进行中：CLI 菜单只是执行通道，不出卡片、不出「正在识别」条，忙态只体现在模型钮转圈。
  const [modelPicking, setModelPicking] = useSessionState(sessionScope, false);
  const modelPickTimer = useSessionTimer(sessionScope);
  /// 菜单识别到时尝试自动选中；返回 true = 已替用户选了（不再上屏那张卡）。每次渲染刷新。
  const autoPickModelRef = useRef<(options: TerminalAttentionOption[]) => boolean>(() => false);
  const finishSilentProbeRef = useRef<() => void>(() => {});
  return {
    modelPickerOpenPendingRef, terminalMenuOpenRef, terminalMenuSeenRef, terminalMenuOpen, setTerminalMenuOpen,
    silentProbeRef, modelProbeConfirmedRef, learnModelLabelsRef, pendingModelPickRef, modelPicking, setModelPicking,
    modelPickTimer, autoPickModelRef, finishSilentProbeRef,
  };
}
export type ModelMenuRefs = ReturnType<typeof useModelMenuRefs>;

/// 2. 模型菜单、模型市场、模式菜单的开合（会话级），模式不可达档与计划前那档，两颗按钮的 ref。
export function useModelModeMenus(sessionScope: SessionScope) {
  const [modelPickerOpen, setModelPickerOpen] = useSessionState(sessionScope, false);
  // 模型市场（完整清单：搜索、收藏、切换引擎）。模型按钮先开就地菜单，「更多模型…」才进这里。
  const [modelMarketOpen, setModelMarketOpen] = useSessionState(sessionScope, false);
  /// 刚发出一条会弹菜单的命令：在这个时间点之前让屏幕识别去认光标菜单。
  /// 不常开是刻意的——菜单形态（导航提示 + ❯）虽然特征明确，但常开等于把 agent 平时
  /// 画的任何选择列表都变成弹卡片，噪声大于价值。
  const [menuWatchUntil, setMenuWatchUntil] = useSessionState(sessionScope, 0);
  const [modeMenu, setModeMenu] = useSessionState<string | null>(sessionScope, null);
  // 这个会话里 Shift+Tab 转满一圈都没到的档（`维度:值`）。Claude 能轮换到哪几档取决于账号和启动参数，
  // 事先拿不到清单（插件 mode_controls 注释），只能转过一次才知道：记下来，菜单里这一行置灰、写原因，
  // 别让用户再点一次、再等一圈（2026-12-04 手机实拍：选完只在输入框下面弹一条「无法切换到这个模式」）。
  // 换会话、进程重启（启动参数可能变了）时清空。
  const [unreachableModes, setUnreachableModes] = useState<ReadonlySet<string>>(() => new Set());
  // 进计划模式之前的那档权限：计划开关关掉时切回它（计划和权限不互斥，2026-12-01 用户原话见 claude 插件 work 栏）。
  const beforePlanRef = useRef<Record<string, string>>({});
  // 模型/模式菜单建在 menu.tsx 的 useMenuPopup 上（click-away、Esc+焦点归还、方向键导航）；
  // 定位交给 CSS（.chat-model-menu 绝对定位上弹），互斥写在受控 setOpen 里：开一个即关另一个。
  const modelPickerOpenUi = useMenuPopup({
    cssPositioned: true,
    open: modelPickerOpen,
    setOpen: (v) => { setModelPickerOpen(v); if (v) setModeMenu(null); },
  });
  const modeMenuUi = useMenuPopup({
    cssPositioned: true,
    open: modeMenu !== null,
    setOpen: (v) => { if (!v) setModeMenu(null); },
  });
  // Ctrl+K「切换模型 / 切换权限模式」直接点底栏这两颗按钮（UI 优化 #53）：开菜单的逻辑写在按钮的
  // onClick 里（探测、互斥、恢复态改选），命令面板复用它，不另抄一份。
  const modelButtonRef = useRef<HTMLButtonElement | null>(null);
  const permissionButtonRef = useRef<HTMLButtonElement | null>(null);
  return {
    modelPickerOpen, setModelPickerOpen, modelMarketOpen, setModelMarketOpen, menuWatchUntil, setMenuWatchUntil,
    modeMenu, setModeMenu, unreachableModes, setUnreachableModes, beforePlanRef, modelPickerOpenUi, modeMenuUi,
    modelButtonRef, permissionButtonRef,
  };
}
export type ModelModeMenus = ReturnType<typeof useModelModeMenus>;

export type ModelProbeDeps = {
  scope: SessionScope;
  sessionId: number;
  provider: AgentId | null | undefined;
  chatUi: ChatUi | null;
  /** history?.provider：换了 agent 时复位「读不到」。 */
  historyProvider: string | null | undefined;
  modelPickerOpen: boolean;
  learnModelLabelsRef: MutableRefObject<(options: TerminalAttentionOption[]) => void>;
};

/// 3. 模型清单与静默探测的忙态、兜底计时器、读不到的标记。effect 依次：清单的三个（useModelPresets）、
/// 换会话取消探测计时器、换会话 / 换 agent 复位「读不到」、菜单关了收起切换目标。
export function useModelProbe({ scope: sessionScope, sessionId, provider, chatUi, historyProvider, modelPickerOpen, learnModelLabelsRef }: ModelProbeDeps) {
  // 模型清单三来源(CLI 自举/学到的标签/插件别名)的合流在 useModelPresets.ts;
  // 静默探测与菜单编排(与 sendText、终端 attention 交织)在下面的 useModelMenuOrchestration。
  const { modelPresets, modelCatalog, modelMenuCommand, modelDropdownReady, learnModelLabels, reloadCatalog } =
    // 临时 id 认领前也要有清单：Kimi 2.6 首条消息前不建会话，用户正是在这时先选模型（leader 实拍）。
    useModelPresets(provider ?? null, chatUi, sessionId);
  // attention 处理(组件顶部的 handleAttention)在 render 前定义,经 ref 转接读它。
  learnModelLabelsRef.current = learnModelLabels;
  // 静默探测进行中：按钮显示为忙，不弹任何终端界面。
  const [modelProbing, setModelProbing] = useSessionState(sessionScope, false);
  // 探测兜底计时器（换会话时 sessionScope 同步取消）。
  const modelProbeTimer = useSessionTimer(sessionScope);
  // 换会话/卸载必须清掉探测兜底 timer：它的闭包捕获旧 sessionId，12 秒后照样触发
  // endSilentProbe，往早已离开的会话终端写 Esc（幽灵按键；测试里表现为跨用例的写入泄漏）。
  // eslint-disable-next-line react-hooks/exhaustive-deps -- modelProbeTimer 是 useSessionTimer 的固定对象，依赖同原来只认 sessionId
  useEffect(() => () => modelProbeTimer.cancel(), [sessionId]);
  // 这个会话的模型菜单读不到（该 CLI 的菜单形态未取证/输入通道不通）：不再反复空转，
  // 按钮改为「去终端页切」的直达入口。换会话时复位——换个 agent 可能就能读到。
  const [modelProbeFailed, setModelProbeFailed] = useState(false);
  useEffect(() => setModelProbeFailed(false), [sessionId, historyProvider]);
  // ── 跨 provider 切换（切换引擎）──
  // 展开的目标 agent（模型下拉里二级子项的开合）与惰性取到的目标模型预设。
  const [switchTarget, setSwitchTarget] = useState<AgentId | null>(null);
  const [switchPresets, setSwitchPresets] = useState<Record<string, ModelPreset[]>>({});
  useEffect(() => { if (!modelPickerOpen) setSwitchTarget(null); }, [modelPickerOpen]);
  return {
    modelPresets, modelCatalog, modelMenuCommand, modelDropdownReady, reloadCatalog,
    modelProbing, setModelProbing, modelProbeTimer, modelProbeFailed, setModelProbeFailed,
    switchTarget, switchPresets, setSwitchPresets,
  };
}
export type ModelProbe = ReturnType<typeof useModelProbe>;

export type ModelModeDataDeps = {
  sessionId: number;
  history: ChatHistory | null;
  chatUi: ChatUi | null;
  provider: AgentId | null | undefined;
  agentsForOptions: AgentDescriptor[] | null;
  /** 当前会话 provider 的 descriptor（切换引擎的可见性看它的 supports_chat_export）。 */
  currentAgentDescriptor: AgentDescriptor | null;
  /** 插件声明的权限启动项（有就以它为权限维度）。 */
  permissionOption: LaunchOption | null;
  menuWatchUntil: number;
  setUnreachableModes: Dispatch<SetStateAction<ReadonlySet<string>>>;
  beforePlanRef: MutableRefObject<Record<string, string>>;
};

/// 4. 识别窗口到点自灭、模式维度与权限维度、可切换的引擎、换会话 / 重连清不可达档、记住进计划之前那档。
export function useModelModeData({
  sessionId, history, chatUi, provider, agentsForOptions, currentAgentDescriptor, permissionOption,
  menuWatchUntil, setUnreachableModes, beforePlanRef,
}: ModelModeDataDeps) {
  // 远程桥的白名单没有放行 copy_session_to_provider——远程直接不给这一组，免得用户点了收一句 404。
  // 同样在宿主起进程的分叉（fork_session）是放行的；要不要一并放行属于远程安全面的取舍，
  // 不在对话窗这一层决定（走查输入 B10，另立任务）。
  const switchTargets = !remoteUi() && currentAgentDescriptor?.supports_chat_export
    ? (agentsForOptions ?? []).filter((agent) => agent.installed && agent.id !== provider)
    : [];
  // 识别窗口是个时间点，不是布尔——过期后要真的停下来，故用一个到点自灭的计时器驱动重渲染。
  const [menuWatching, setMenuWatching] = useState(false);
  useEffect(() => {
    const remaining = menuWatchUntil - Date.now();
    if (remaining <= 0) { setMenuWatching(false); return; }
    setMenuWatching(true);
    const timer = window.setTimeout(() => setMenuWatching(false), remaining);
    return () => window.clearTimeout(timer);
  }, [menuWatchUntil]);
  const modeControls = chatUi?.mode_controls ?? [];
  // 底栏「权限模式」按钮对应的维度：插件声明的权限启动项优先，否则按维度名认（UI 优化 #53）。
  const permissionDimension = permissionOption?.id
    ?? [...modeControls.map((control) => control.dimension), ...(history?.agentModes ?? []).map((mode) => mode.dimension)]
      .find((dimension) => dimension === "permission" || dimension === "approval")
    ?? null;
  const connectedNow = history?.connected ?? false;
  useEffect(() => {
    setUnreachableModes((current) => (current.size ? new Set() : current));
  // eslint-disable-next-line react-hooks/exhaustive-deps -- setUnreachableModes 是 useState 的 setter，引用稳定，依赖同原来
  }, [sessionId, connectedNow]);
  useEffect(() => {
    for (const mode of history?.agentModes ?? []) {
      if (mode.value !== "plan") beforePlanRef.current[mode.dimension] = mode.value;
    }
  // eslint-disable-next-line react-hooks/exhaustive-deps -- beforePlanRef 是 useRef 对象，引用稳定，依赖同原来
  }, [history?.agentModes]);
  return { switchTargets, currentAgentDescriptor, menuWatching, modeControls, permissionDimension };
}
export type ModelModeData = ReturnType<typeof useModelModeData>;

type SessionSettings = ReturnType<typeof useSessionSettings>;

export type ModelMenuOrchestrationDeps = {
  t: T;
  sessionId: number;
  history: ChatHistory | null;
  chatUi: ChatUi | null;
  provider: AgentId | null | undefined;
  /** 对话会话页：模型市场选中的模型交给页面自己的设置。 */
  chatPage: boolean;
  tone: string | null;
  toneRef: MutableRefObject<string | null>;
  sending: boolean;
  isCurrentOperation: () => boolean;
  setSendError: (value: SetStateAction<string>, exit?: SendErrorExit | null) => void;
  /** 接管成功后重放的动作（打开菜单被拒时记下这一次）。 */
  retryRef: MutableRefObject<(() => void | Promise<void>) | null>;
  /** 识别跑在 ManagedTerminal 里：开菜单前让屏外终端挂上。 */
  setTerminalMonitorNeeded: Dispatch<SetStateAction<boolean>>;
  /** 写一条命令进终端（发送管线的 sendText）。 */
  sendText: (content: string) => Promise<boolean>;
  terminalAttentionRef: MutableRefObject<TerminalAttention | null>;
  setTerminalAttention: Dispatch<SetStateAction<TerminalAttention | null>>;
  sessionSettings: Pick<SessionSettings, "request">;
  startProviderCopy: (target: AgentDescriptor) => Promise<unknown>;
  /** 正在换账号：输入区按发送中处理，期间不能发消息。 */
  setSourceBusy?: (busy: boolean) => void;
  saveBeforeSwitch?: () => Promise<boolean>;
  refreshSource?: () => void;
  selectModel: (preset: ModelPreset) => Promise<void>;
  selectEffort: (level: string) => Promise<void>;
  /** 卡片作答：按下菜单里的一项（自动选中模型时用）。 */
  chooseTerminalOption: (option: TerminalAttentionOption, responseReady?: boolean) => void;
  refs: ModelMenuRefs;
  menus: ModelModeMenus;
  probe: ModelProbe;
  data: ModelModeData;
};

/// 5. 编排动作：开 CLI 菜单、静默探测、取消菜单、选模型（主路线交给会话设置，兜底走 CLI 菜单并替用户选中、
/// 超时放弃）、思考档，以及模式胶囊 / 模型按钮 / 模型市场要的数据。没有 effect；
/// finishSilentProbeRef、autoPickModelRef、onModelPickRef 每次渲染刷新（只在识别回调与计时器里读）。
export function useModelMenuOrchestration(deps: ModelMenuOrchestrationDeps) {
  const {
    t, sessionId, history, chatUi, provider, chatPage, tone, toneRef, sending, isCurrentOperation, setSendError, retryRef,
    setTerminalMonitorNeeded, sendText, terminalAttentionRef, setTerminalAttention, sessionSettings, startProviderCopy,
    selectModel, selectEffort, chooseTerminalOption, refs, menus, probe, data,
  } = deps;
  const {
    modelPickerOpenPendingRef, terminalMenuOpenRef, terminalMenuSeenRef, setTerminalMenuOpen, silentProbeRef,
    modelProbeConfirmedRef, pendingModelPickRef, setModelPicking, modelPickTimer, autoPickModelRef, finishSilentProbeRef,
  } = refs;
  const { setModelPickerOpen, setModelMarketOpen, setMenuWatchUntil, setModeMenu } = menus;
  const { modelPresets, modelCatalog, modelMenuCommand, modelProbing, setModelProbing, modelProbeTimer, setModelProbeFailed } = probe;
  const { switchTargets, menuWatching } = data;
  // 模型市场的清单：当前 provider 的预设（菜单型 CLI 用配置目录）+ 可切换的其他引擎。
  const modelPickerItems: ModelPickerItem[] = [
    ...modelCatalog.map((entry) => ({ id: entry.id, label: entry.label, provider: provider ?? "unknown" })),
    ...modelPresets.map((preset) => ({
      id: preset.id,
      label: preset.label,
      desc: t.chat.modelDesc[preset.id] ?? undefined,
      provider: provider ?? "unknown",
    })),
    ...switchTargets.map((agent) => ({
      id: `provider:${agent.id}`,
      label: t.chat.switchProviderDefaultModel,
      provider: agent.display_name,
    })),
  ];
  // 错误条「重试」要的是最新闭包（超时兜底的 timer 里拿到的是 12 秒前那次渲染的 onModelPick）。
  const onModelPickRef = useRef<(id: string) => void>(() => {});
  const switchEngineRef = useRef<(agent: AgentDescriptor) => unknown>(() => {});
  /// 旧路线：往终端发 `/model` 再识别弹出的菜单替用户选中。只作兜底——清单为空、或会话够不着
  /// CLI 的服务（Lead 未装的 Codex / OpenCode）时才走（任务 20261114-tui-model-switch）。
  const pickViaTerminalMenu = (id: string) => {
    const configured = modelCatalog.find((entry) => entry.id === id);
    if (configured && modelMenuCommand) {
      pendingModelPickRef.current = { id: configured.id, label: configured.label, at: Date.now() };
      setModelPicking(true);
      void openTerminalMenu(modelMenuCommand, true).then((sent) => {
        // 菜单还没发出去人就切走了：这次选择已随会话归零，别在新会话上计时。
        if (!isCurrentOperation()) return;
        if (!sent) { pendingModelPickRef.current = null; setModelPicking(false); return; }
        armModelPickTimeout();
      });
    }
  };
  // 对话会话页的选模型（模型市场在外壳里，选中后交给页面的设置走宿主）。
  const chatPagePickModelRef = useRef<((id: string) => void) | null>(null);
  const onModelPick = (id: string) => {
    setModelPickerOpen(false);
    setModelMarketOpen(false);
    const configured = modelCatalog.find((entry) => entry.id === id);
    // 模型市场在外壳里，两种会话共用：对话会话选的模型交给它的页面（ChatSessionPage 的设置），切换引擎照旧在这里。
    if (chatPage && !id.startsWith("provider:")) {
      chatPagePickModelRef.current?.(id);
      return;
    }
    // 主路线：清单里的模型交给后端按插件声明的机制切（会话服务 / 带参重启接回 / TUI 对话框 / 未建会话重开），
    // 在跑或有待批审批时排到这一轮之后（useSessionSettings）。
    if (configured && chatUi?.model_switch) {
      sessionSettings.request({ model: { id: configured.id, label: configured.label }, label: configured.label });
      return;
    }
    if (configured && modelMenuCommand) { pickViaTerminalMenu(id); return; }
    if (id.startsWith("provider:")) {
      const agent = switchTargets.find((candidate) => candidate.id === id.slice("provider:".length));
      // 对话会话在原对话里换；终端会话、手机和没有对话界面的 Agent 仍复制到新会话。
      if (agent && chatPage && agent.supports_chat_ui && !remoteUi() && sessionId > 0) void switchEngineRef.current(agent);
      else if (agent) void startProviderCopy(agent);
      return;
    }
    const preset = modelPresets.find((candidate) => candidate.id === id);
    if (preset) void selectModel(preset);
  };
  onModelPickRef.current = onModelPick;
  /// 发一条会弹出交互菜单的命令（如 `/model`），并在随后一小段时间里让屏幕识别去认那个菜单。
  ///
  /// 为什么不直接下发 `/model <id>`：除 claude 外几家的 `/model` 都是交互式菜单，内联参数
  /// 无效（实测 kimi 的命令描述就是 `/model: switch model`）。发命令再把 CLI 弹出的菜单
  /// 转成 GUI 按钮，模型清单由 CLI 现给——宿主不必维护一份会随用户配置过时的清单。
  const openTerminalMenu = async (command: string, forModelMenu = false) => {
    // `sending` 在写完就落回 false，而 TUI 的菜单要过一会儿才画出来。只看它的话，用户
    // 觉得「没反应」再点一次，第二遍命令就直接打进已经打开的菜单搜索框里——实测会变成
    // `Search: /model/model`、`No matches`，三个模型全被过滤掉，反而彻底选不了。
    // 故识别窗口开着期间一律不再重发。
    if (sending || menuWatching || !isCurrentOperation()) return false;
    if (toneRef.current === "running") { setSendError(t.chat.menuBusyOpen); return false; }
    modelPickerOpenPendingRef.current = forModelMenu;
    retryRef.current = () => { void openTerminalMenu(command); };
    // 菜单要靠屏幕识别，而识别跑在 ManagedTerminal 里——它可能还没挂载（用户从没开过终端页）。
    setTerminalMonitorNeeded(true);
    setMenuWatchUntil(Date.now() + 20_000);
    const sent = await sendText(command);
    if (!isCurrentOperation()) return false;
    if (!sent) { setMenuWatchUntil(0); modelPickerOpenPendingRef.current = false; }
    else {
      // 命令已提交但选择器尚未画出时也禁止正文提交，防止下一条消息进入菜单搜索框。
      terminalMenuOpenRef.current = true;
      terminalMenuSeenRef.current = !!terminalAttentionRef.current;
      setTerminalMenuOpen(true);
    }
    return sent;
  };
  /// 静默探测模型清单：让 CLI 弹一次 `/model` 菜单，识别到清单就立刻 Esc 收掉并打开 GUI 下拉。
  /// 整个过程不上屏——终端页不弹卡、compose 上方不出「正在识别」等待条。
  const probeModelMenu = async () => {
    if (!modelMenuCommand || modelProbing || sending || !isCurrentOperation()) return;
    if (toneRef.current === "running") { setSendError(t.chat.menuBusyOpen); return; }
    if (!chatUi?.model_select_command) {
      // 菜单型 CLI 必须保留真实选择器，学到标签也不能变成 /model id 内联操作。
      setModelPickerOpen(false);
      await openTerminalMenu(modelMenuCommand, true);
      return;
    }
    modelProbeConfirmedRef.current = false;
    silentProbeRef.current = true;
    setModelProbing(true);
    setTerminalMonitorNeeded(true); // 识别跑在 ManagedTerminal 里，它可能还没挂载
    setMenuWatchUntil(Date.now() + 12_000); // 驱动识别扫描；提示条已按静默标记隐藏
    const sent = await sendText(modelMenuCommand);
    if (!isCurrentOperation()) return;
    if (!sent) { endSilentProbe(); return; }
    // 超时兜底：识别不到就收掉菜单并**说清楚**——有些 CLI 的菜单形态尚未取证（见
    // docs/research/tui-menu-captures-2026-07.md 的结论表），读不到时不能只是悄悄
    // 转完 12 秒了事，那用户只会以为按钮坏了。给出真正能用的出路：去终端页自己切。
    modelProbeTimer.start(() => {
      endSilentProbe();
      setModelProbeFailed(true);
      // 读不到清单：CLI 自己的菜单还能用，桌面给去终端页，手机就地展开终端画面与按键。
      setSendError(t.chat.modelListUnavailable(modelMenuCommand), { terminal: true });
    }, 12_000);
  };
  /// 结束静默探测：收掉 CLI 菜单、关识别窗口、清忙态。
  const endSilentProbe = () => {
    modelProbeTimer.cancel();
    silentProbeRef.current = false;
    modelPickerOpenPendingRef.current = false;
    setModelProbing(false);
    setMenuWatchUntil(0);
    // 幽灵按键防护。这个 Esc 会**打断 agent 正在跑的回合**,只有「这个会话此刻确实还归
    // 本窗口」才允许发。兜底 timer 那条路早有 [sessionId] cleanup 挡着(见 useModelProbe),
    // 但 probeModelMenu 里 `await sendText(...)` 之后的这条路没有:sendText 内含写后回显
    // 校验(最长 1.5s)与拉终端(最长 45s),期间用户完全可能关窗或切走,晚到的 endSilentProbe
    // 就会往早已离开的会话写 Esc。CI 实拍:该写入跨到了后面的用例里(sessionId 对不上)。
    const confirmed = modelProbeConfirmedRef.current;
    modelProbeConfirmedRef.current = false;
    // 只有亲眼识别到本次选择器才有权收尾；发送失败或超时不证明菜单存在。
    if (!isCurrentOperation() || !confirmed) return;
    void writeManagedTerminal(sessionId, "\x1b").catch(() => {});
  };
  finishSilentProbeRef.current = () => {
    endSilentProbe();
    setModeMenu(null);
    setModelPickerOpen(true); // 清单到手，直接把模型菜单打开：用户点的那一下就是为了看它
  };
  /// 放弃这次菜单交互：给 TUI 一个 Esc 收起菜单，并关掉识别窗口。
  const cancelTerminalMenu = () => {
    // 只在确知终端里开着菜单时才发 Esc（Esc 在回合中是中断）：识别出的卡片，或我们刚发出的
    // 菜单命令（terminalMenuOpenRef）。此前只认前者，「正在识别可选项…」横幅上的收起在没
    // 识别出来时恰好是空操作——手机上看不到终端，菜单就一直开着，后续消息全打进菜单搜索框。
    if (!isCurrentOperation() || (!terminalAttentionRef.current && !terminalMenuOpenRef.current)) return;
    setSendError("");
    terminalMenuOpenRef.current = false;
    terminalMenuSeenRef.current = false;
    setTerminalMenuOpen(false);
    setMenuWatchUntil(0);
    setTerminalAttention(null);
    void writeManagedTerminal(sessionId, "\x1b").catch(() => {});
  };
  /// 桌面错误条上的「已在终端完成选择」：用户在终端页自己选完了，只撤下菜单在开的记账，不写终端。
  const terminalMenuDone = () => {
    terminalMenuOpenRef.current = false;
    terminalMenuSeenRef.current = false;
    setTerminalMenuOpen(false);
    setMenuWatchUntil(0);
    setSendError("");
  };
  // 思考档入口只看能力声明（chat/availability 的 effortEntry）：打命令的两家照旧，经会话服务的
  // （Codex）随当前模型一起下发，回合中同样排到这一轮之后（走查输入 B7）。
  const catalogModel = modelCatalog.find((entry) => entry.id === currentPresetId(modelCatalog, history?.model)) ?? null;
  const effortMenu = effortEntry(chatUi, catalogModel);
  const shownEffort = history?.effort ?? null;
  const pickEffort = (level: string) => {
    if (effortMenu?.via === "service" && effortMenu.model) {
      sessionSettings.request({ model: { ...effortMenu.model, effort: level }, label: effortLabel(level) });
      return;
    }
    void selectEffort(level);
  };
  // 模型菜单此刻的状态：选模型会排队的先说明；只能靠 CLI 菜单选、此刻开不了的置灰；清单读取入口同理。
  const modelMenuAvailability = modelMenuState(t, chatUi, tone, effortMenu !== null);
  // 模型菜单顶上的「已收藏」其他引擎（模型市场里收藏的）。
  const starredTargets = (() => {
    const marks = readStarred();
    return switchTargets
      .filter((agent) => marks.has(`provider:${agent.id}`))
      .map((agent) => ({ id: `provider:${agent.id}`, label: t.chat.switchProvider, detail: agent.display_name }));
  })();
  /// 放弃这次静默选模型：收掉 CLI 菜单、停转圈、只报一句。kimi 菜单的 Esc 有搜索词时先清词，
  /// 第二下才关菜单（model-selector 的 handleInput），搜过就按两下；分两次写——合成一次写入
  /// 会被当成 Alt+Esc。
  const abandonModelPick = (wanted: { searched?: boolean }, message: string, exit: SendErrorExit | null = null) => {
    modelPickTimer.cancel();
    pendingModelPickRef.current = null;
    setModelPicking(false);
    setMenuWatchUntil(0);
    terminalMenuOpenRef.current = false;
    terminalMenuSeenRef.current = false;
    setTerminalMenuOpen(false);
    void writeInterruptKeys((data) => writeManagedTerminal(sessionId, data), "\x1b", wanted.searched ? 2 : 1).catch(() => {});
    logChatEvent(sessionId, { kind: "switch_unconfirmed", reason: "terminal_menu_pick_abandoned", detail: { what: "model", searched: !!wanted.searched } });
    setSendError(message, exit);
  };
  /// 菜单迟迟认不出（或搜索后没再画出来）：到点收尾并说清楚，不留一个永远转圈的按钮。
  const armModelPickTimeout = () => {
    modelPickTimer.start(() => {
      const wanted = pendingModelPickRef.current;
      // 搜过之后再没认出菜单，多半是搜索结果为空（kimi 画 No matches，不成菜单）：照实说没找到。
      // 菜单没认出（超时）可以再试一次；搜过仍没有的是菜单里真没这个名字，重试也一样，只给看终端画面。
      if (wanted) abandonModelPick(wanted, wanted.searched ? t.chat.modelPickNotFound(wanted.label) : t.chat.modelSwitchUnconfirmed,
        wanted.searched ? { terminal: true } : { retry: () => onModelPickRef.current(wanted.id), terminal: true });
    }, 12_000);
  };
  // 配置目录里点选的模型：CLI 菜单画出来后按显示名找到那一项替用户选中（kimi 的 /model 菜单
  // 列的正是 config 里的 display_name）。先比全名，再取「以它开头」里最短的——K3 不能落到
  // K3-256k 上。认不出就作罢，菜单卡照常上屏让用户自己选，不瞎按。
  autoPickModelRef.current = (options) => {
    const wanted = pendingModelPickRef.current;
    pendingModelPickRef.current = null;
    // 与菜单识别窗口同长（20s）：过期的待选不能落到之后用户自己打开的菜单上。
    if (!wanted || Date.now() - wanted.at > 20_000) return false;
    modelPickTimer.cancel();
    setModelPicking(false);
    // 只比第一列：kimi 的菜单行是「名称  provider  ← current」多列对齐（识别时已压成双空格）。
    const norm = (text: string) => text.toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");
    const nameOf = (label: string) => norm(label.split(/\s{2,}/)[0] ?? label);
    const target = norm(wanted.label);
    const option = options.find((candidate) => nameOf(candidate.label) === target)
      ?? options
        .filter((candidate) => nameOf(candidate.label).startsWith(target))
        .sort((a, b) => nameOf(a.label).length - nameOf(b.label).length)[0];
    if (!option?.input && !wanted.searched) {
      armModelPickTimeout();
      // 当前屏没有（kimi 的列表分页显示，All 页里的模型不一定在第一屏；2.4.0 起分 provider
      // 标签页）：菜单自带输入即搜索（SearchableList，按显示名过滤），把名字打进去，等过滤后
      // 的菜单重画再认一次。比按 Tab 逐页翻稳——不用猜分页与标签顺序。
      pendingModelPickRef.current = { ...wanted, searched: true, at: Date.now() };
      setModelPicking(true);
      void writeManagedTerminal(sessionId, wanted.label).catch(() => {});
      return true;
    }
    if (!option?.input) {
      // 搜过仍认不出（菜单改版、名字对不上）：收掉 CLI 菜单，只报一句。用户点的是 GUI
      // 菜单，把 CLI 的整张菜单卡甩到对话页上是另一种界面闯进来（用户实拍反馈）。
      abandonModelPick(wanted, t.chat.modelPickNotFound(wanted.label), { terminal: true });
      return true;
    }
    // 自动选择在 reveal 写卡之前执行，派生请求此刻还是上一帧；当前菜单事件本身就是实时证明，
    // 但会话是否可写仍必须独立成立。
    chooseTerminalOption(option, history?.ptyManaged !== false);
    // 模型平时由 Stop hook 落库，/model 切换不产生 Stop：稍等 CLI 写下新模型再刷一次。
    window.setTimeout(() => void refreshSessionModel(sessionId).catch(() => {}), 900);
    return true;
  };
  // 换账号、换引擎都要停掉并重开对话进程，后端只支持对话会话；手机桥没有放行这两个命令。
  const current = data.currentAgentDescriptor;
  const [changingSession, setChangingSession] = useState<number>();
  const switching = changingSession === sessionId;
  const inPlace = chatPage && !remoteUi() && sessionId > 0 ? current : null;
  const engines = inPlace ? switchTargets.filter((agent) => agent.supports_chat_ui) : [];
  /** 在原对话里切换：对方会收到这段对话的内容，先确认。期间不能发消息，失败时说明原因。 */
  const switchInPlace = async (title: string, message: string, run: () => Promise<void>) => {
    if (!isCurrentOperation() || switching) return;
    const busy = () => sending || toneRef.current === "running" || toneRef.current === "blocked";
    if (busy()) { setSendError(t.chat.modelSourceBusy); return; }
    const confirmed = await appConfirm(message, { title, confirmLabel: title });
    if (!confirmed || !isCurrentOperation()) return;
    if (busy()) { setSendError(t.chat.modelSourceBusy); return; }
    setChangingSession(sessionId);
    deps.setSourceBusy?.(true);
    setSendError("");
    try {
      const saved = await deps.saveBeforeSwitch?.();
      if (!isCurrentOperation()) return;
      if (saved === false) { setSendError(t.chat.saveDraftFailed); return; }
      if (busy()) { setSendError(t.chat.modelSourceBusy); return; }
      await run();
    } catch (error) {
      if (isCurrentOperation()) setSendError(formatBackendError(error, t.locale));
    } finally {
      setChangingSession((id) => id === sessionId ? undefined : id);
      if (isCurrentOperation()) {
        deps.setSourceBusy?.(false);
        probe.reloadCatalog();
        deps.refreshSource?.();
      }
    }
  };
  const switchEngine = (agent: AgentDescriptor, choice?: SourcePick) => inPlace && switchInPlace(
    t.chat.switchEngine,
    t.chat.switchEngineConfirm([agent.display_name, choice?.account, choice?.label].filter(Boolean).join(" · ")),
    () => switchSessionEngine(sessionId, inPlace.id, agent.id, choice?.source, choice?.model),
  );
  switchEngineRef.current = switchEngine;
  const switcher: ModelSwitcher | undefined = inPlace && (inPlace.moves_sessions_across_accounts || engines.length > 0) ? {
    switching,
    provider: inPlace.id, agents: [inPlace, ...engines], sessionId, cwd: history?.cwd, refresh: probe.reloadCatalog,
    pick: async (choice) => {
      if (choice.provider !== inPlace.id) {
        const agent = engines.find((candidate) => candidate.id === choice.provider);
        if (agent) await switchEngine(agent, choice);
        return;
      }
      const { from } = choice;
      if (!from) return;
      await switchInPlace(
        t.chat.modelSourceSwitch,
        t.chat.modelSourceConfirm([choice.account, choice.label].join(" · ")),
        () => switchSessionSource(sessionId, inPlace.id, from, choice.source, choice.model),
      );
    },
  } : undefined;
  // 模型按钮与就地菜单（ModelSelect）里归模型菜单管的那些 props；页面级的（history、tone、sessionSettings 等）由装配层补。
  const modelSelect = {
    modelPresets, modelCatalog, modelMenuCommand, modelDropdownReady: probe.modelDropdownReady, switchTargets,
    effortMenu, shownEffort, pickEffort, modelMenuAvailability,
    modelPickerOpen: menus.modelPickerOpen, setModelPickerOpen, setModeMenu, setModelMarketOpen,
    modelPickerOpenUi: menus.modelPickerOpenUi, modelButtonRef: menus.modelButtonRef,
    menuWatching, modelProbing, modelPicking: refs.modelPicking || switching, modelProbeFailed: probe.modelProbeFailed,
    reloadCatalog: probe.reloadCatalog, endSilentProbe, probeModelMenu, onModelPick, switcher,
  } satisfies Partial<ModelSelectProps>;
  // 模式胶囊（ModeSwitcher）里归模式菜单管的那些 props。
  const modeSwitcher = {
    modeControls: data.modeControls, permissionDimension: data.permissionDimension, beforePlanRef: menus.beforePlanRef,
    unreachableModes: menus.unreachableModes, setUnreachableModes: menus.setUnreachableModes,
    modeMenu: menus.modeMenu, setModeMenu, modeMenuUi: menus.modeMenuUi, permissionButtonRef: menus.permissionButtonRef,
    setModelPickerOpen, openTerminalMenu,
  } satisfies Partial<ModeSwitcherProps>;
  return {
    modelPickerItems, pickViaTerminalMenu, chatPagePickModelRef, onModelPick,
    openTerminalMenu, probeModelMenu, endSilentProbe, cancelTerminalMenu, terminalMenuDone,
    starredTargets, abandonModelPick, armModelPickTimeout, modelSelect, modeSwitcher,
  };
}
