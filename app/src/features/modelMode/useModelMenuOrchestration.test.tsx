// 模型菜单编排（features/modelMode/useModelMenuOrchestration）：五个 hook 按装配层的顺序接起来，
// 发送管线的 sendText 与卡片作答的 chooseTerminalOption 是桩。覆盖：经 CLI 菜单选模型的超时放弃与重试、
// 识别到菜单后替用户选中（当前屏没有就打名字搜索、搜过仍没有就放弃）、静默探测的结果写回（学到清单、
// 收掉 CLI 菜单、打开 GUI 下拉）与探测超时、取消菜单、换会话归零。
import { act, cleanup, renderHook } from "@testing-library/react";
import { useRef, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("../../confirm", () => ({ appConfirm: vi.fn() }));

import type { AgentDescriptor, ChatHistory, ChatUi } from "../../api";
import { appConfirm } from "../../confirm";
import { zh } from "../../i18n/zh";
import { descriptors } from "../../test/agents";
import type { TerminalAttention, TerminalAttentionOption } from "../../terminalAttention";
import { useSessionScope } from "../../views/chat/sessionScope";
import { saveAllAgentsTier } from "../../views/permissionDefault";
import { saveStoredOpts } from "../../views/useNewSessionForm";
import {
  useModelMenuOrchestration, useModelMenuRefs, useModelModeData, useModelModeMenus, useModelProbe,
} from "./useModelMenuOrchestration";

const SESSION = 5;
/** 菜单型 CLI（kimi）：/model 不接参数，清单读配置目录，选中要靠 CLI 菜单。 */
const MENU_UI = { model_menu_command: "/model", model_select_command: null, model_switch: null, model_presets: [], version: "1" } as unknown as ChatUi;
/** 能内联选的（claude）：清单来自插件别名，标签靠静默探测学。 */
const INLINE_UI = {
  model_menu_command: "/model", model_select_command: "/model", model_switch: null, version: "2.0",
  model_presets: [{ id: "opus", label: "Opus" }, { id: "sonnet", label: "Sonnet" }],
} as unknown as ChatUi;
const CATALOG = [
  { id: "k3", label: "K3", group: null, efforts: [] },
  { id: "k3-256k", label: "K3-256k", group: null, efforts: [] },
];

const writes = () => invoke.mock.calls.filter((call) => call[0] === "write_managed_terminal").map((call) => (call[1] as { data: string }).data);
const option = (label: string, input: string): TerminalAttentionOption => ({ label, input } as TerminalAttentionOption);
/** 跑掉排着的微任务（sendText、清单读取的 then）。 */
const flush = () => act(async () => { await Promise.resolve(); await Promise.resolve(); });

function setup(chatUi: ChatUi, agents: AgentDescriptor[] = [], chatPage = false, saveBeforeSwitch?: () => Promise<boolean>) {
  const calls = {
    sendText: vi.fn(async (_content: string) => true),
    setSendError: vi.fn(),
    chooseTerminalOption: vi.fn(),
    request: vi.fn(),
    selectModel: vi.fn(async () => {}),
    selectEffort: vi.fn(async () => {}),
    startProviderCopy: vi.fn(async () => {}),
  };
  const history = { sessionId: SESSION, provider: "kimi", connected: true, ptyManaged: true, agentModes: [], model: null } as unknown as ChatHistory;
  const hook = renderHook(() => {
    const scope = useSessionScope();
    const refs = useModelMenuRefs(scope);
    const menus = useModelModeMenus(scope);
    const probe = useModelProbe({
      scope, sessionId: SESSION, provider: "kimi", chatUi, historyProvider: "kimi", modelPickerOpen: menus.modelPickerOpen,
      learnModelLabelsRef: refs.learnModelLabelsRef,
    });
    const data = useModelModeData({
      sessionId: SESSION, chatPage, history, chatUi, provider: "kimi", agentsForOptions: agents, currentAgentDescriptor: agents.find((a) => a.id === "kimi") ?? null,
      permissionOption: null, menuWatchUntil: menus.menuWatchUntil, setUnreachableModes: menus.setUnreachableModes, beforePlanRef: menus.beforePlanRef,
    });
    const [monitorNeeded, setTerminalMonitorNeeded] = useState(false);
    const [attention, setTerminalAttention] = useState<TerminalAttention | null>(null);
    const terminalAttentionRef = useRef<TerminalAttention | null>(null);
    terminalAttentionRef.current = attention;
    const toneRef = useRef<string | null>("idle");
    const retryRef = useRef<(() => void | Promise<void>) | null>(null);
    const menu = useModelMenuOrchestration({
      t: zh, sessionId: SESSION, history, chatUi, provider: "kimi", chatPage, tone: "idle", toneRef, sending: false,
      saveBeforeSwitch, isCurrentOperation: () => true, setSendError: calls.setSendError, retryRef, setTerminalMonitorNeeded,
      sendText: calls.sendText, terminalAttentionRef, setTerminalAttention, sessionSettings: { request: calls.request },
      startProviderCopy: calls.startProviderCopy, selectModel: calls.selectModel, selectEffort: calls.selectEffort,
      chooseTerminalOption: calls.chooseTerminalOption, refs, menus, probe, data,
    });
    return { scope, refs, menus, probe, data, menu, monitorNeeded, retryRef, toneRef };
  });
  return { ...hook, calls };
}

beforeEach(() => {
  localStorage.clear();
  vi.useFakeTimers();
  invoke.mockReset().mockImplementation((command: string) => {
    if (command === "agent_model_catalog") return Promise.resolve(CATALOG);
    if (command === "agent_models") return Promise.resolve([]);
    return Promise.resolve(null);
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("对话里换账号", () => {
  const from = { id: null, relay: false };
  const source = { id: "work", relay: true };
  const choice = { provider: "kimi", account: "API · 团队", from, source, model: "k3", label: "K3", models: [] };
  const requests = () => invoke.mock.calls.filter(([cmd]) => cmd === "switch_session_source");

  it.each([false, true])("远程=%s：确认后才切，忙碌和取消都不切，失败说明原因，全程不另开会话", async (remote) => {
    vi.stubGlobal("__MEOWO_REMOTE__", remote);
    const { result, calls } = setup(MENU_UI, descriptors(["kimi"]), true);
    await flush();
    const pick = result.current.menu.modelSelect.switcher!.pick;
    vi.mocked(appConfirm).mockReset().mockResolvedValueOnce(false).mockResolvedValue(true);
    await act(async () => { await pick(choice); });
    expect(appConfirm).toHaveBeenCalledWith(expect.stringContaining("团队"), expect.anything());
    expect(requests()).toHaveLength(0);
    result.current.toneRef.current = "running";
    await act(async () => { await pick(choice); });
    expect(requests()).toHaveLength(0);
    expect(calls.setSendError).toHaveBeenLastCalledWith(zh.chat.modelSourceBusy);
    result.current.toneRef.current = "idle";
    await act(async () => { await pick(choice); });
    expect(requests()).toEqual([["switch_session_source", { sessionId: SESSION, provider: "kimi", from, source, model: "k3" }]]);
    invoke.mockRejectedValueOnce("settings/source_restored");
    await act(async () => { await pick(choice); });
    expect(calls.setSendError).toHaveBeenLastCalledWith(expect.stringContaining("已恢复原账号"));
    expect(calls.startProviderCopy).not.toHaveBeenCalled();
    expect(calls.request).not.toHaveBeenCalled();
  });

  it("草稿没有保存好时留在原账号", async () => {
    const { result, calls } = setup(MENU_UI, descriptors(["kimi"]), true, async () => false);
    await flush();
    vi.mocked(appConfirm).mockReset().mockResolvedValue(true);
    await act(async () => { await result.current.menu.modelSelect.switcher!.pick(choice); });
    expect(requests()).toHaveLength(0);
    expect(calls.setSendError).toHaveBeenLastCalledWith(zh.chat.saveDraftFailed);
  });

  it("终端会话不给换账号的入口", async () => {
    const { result } = setup(MENU_UI, descriptors(["kimi"]), false);
    await flush();
    expect(result.current.menu.modelSelect.switcher).toBeUndefined();
  });

  it.each([false, true])("远程=%s：选别的 Agent 是在原对话里换，不复制到新会话", async (remote) => {
    vi.stubGlobal("__MEOWO_REMOTE__", remote);
    const agents = descriptors(["kimi", "codex"]);
    const { result, calls } = setup(MENU_UI, agents, true);
    await flush();
    vi.mocked(appConfirm).mockReset().mockResolvedValue(true);
    const engine = () => invoke.mock.calls.filter(([cmd]) => cmd === "switch_session_engine").map(([, args]) => args);
    await act(async () => { await result.current.menu.modelSelect.switcher!.pick({ ...choice, provider: "codex", from: undefined, model: "gpt" }); });
    expect(engine()).toEqual([{ sessionId: SESSION, from: "kimi", provider: "codex", source, model: "gpt", permission: "yolo" }]);
    // 收藏和模型市场里只有「默认模型」：交给后端用那家当前的账号。
    await act(async () => { result.current.menu.onModelPick("provider:codex"); });
    expect(engine()[1]).toEqual({ sessionId: SESSION, from: "kimi", provider: "codex", source: null, model: null, permission: "yolo" });
    expect(calls.startProviderCopy).not.toHaveBeenCalled();
  });

  it("跨引擎切换时按「设置 › Agent」配置的权限传给后端，不退化成只读", async () => {
    const codexPerm = {
      id: "approval",
      label: "Approval",
      default: "default",
      switch: "server" as const,
      resume_upgrade_only: false,
      in_session_only: false,
      choices: [
        { id: "ask", label: "Ask", args: [], risk: false, traits: null, desc: "codex.approval.ask", server: null },
        { id: "yolo", label: "Full Access", args: [], risk: true, traits: null, desc: "codex.approval.yolo", server: null },
        { id: "readOnly", label: "Read Only", args: [], risk: false, traits: null, desc: "codex.approval.readOnly", server: null },
        { id: "default", label: "Default", args: [], risk: false, traits: null, desc: "codex.approval.default", server: null },
      ],
    };
    const agents = descriptors(["kimi", "codex"]).map((agent) =>
      agent.id === "codex" ? { ...agent, launch_options: [codexPerm] } : agent);
    const { result } = setup(MENU_UI, agents, true);
    await flush();
    vi.mocked(appConfirm).mockReset().mockResolvedValue(true);
    const lastPermission = () => {
      const calls = invoke.mock.calls.filter(([cmd]) => cmd === "switch_session_engine");
      return (calls.at(-1)?.[1] as { permission?: string | null } | undefined)?.permission;
    };

    try {
      saveAllAgentsTier("fullAccess");
      saveStoredOpts("codex", {});
      await act(async () => { await result.current.menu.modelSelect.switcher!.pick({ ...choice, provider: "codex", from: undefined, model: "gpt" }); });
      expect(lastPermission()).toBe("yolo");

      saveStoredOpts("codex", { approval: "ask" });
      await act(async () => { await result.current.menu.modelSelect.switcher!.pick({ ...choice, provider: "codex", from: undefined, model: "gpt" }); });
      expect(lastPermission()).toBe("ask");

      saveAllAgentsTier("own");
      saveStoredOpts("codex", {});
      await act(async () => { await result.current.menu.modelSelect.switcher!.pick({ ...choice, provider: "codex", from: undefined, model: "gpt" }); });
      expect(lastPermission()).toBe("default");
    } finally {
      localStorage.clear();
    }
  });

  it("终端会话换 Agent 仍复制到新会话", async () => {
    const agents = descriptors(["kimi", "codex"]);
    const { result, calls } = setup(MENU_UI, agents, false);
    await flush();
    await act(async () => { result.current.menu.onModelPick("provider:codex"); });
    expect(calls.startProviderCopy).toHaveBeenCalledTimes(1);
  });

  it.each([true, false])("手机不给只能复制的目标，不能通过默认模型绕过（对话=%s）", async (chat) => {
    vi.stubGlobal("__MEOWO_REMOTE__", true);
    const agents = descriptors(["kimi", "codex", "claude"]).map((agent) =>
      agent.id === "claude" ? { ...agent, supports_chat_ui: false } : agent);
    const { result, calls } = setup(MENU_UI, agents, chat);
    await flush();
    expect(result.current.menu.modelSelect.switchTargets.map((a) => a.id)).toEqual(chat ? ["codex"] : []);
    await act(async () => { result.current.menu.onModelPick("provider:claude"); });
    expect(calls.startProviderCopy).not.toHaveBeenCalled();
    expect(invoke.mock.calls.some(([cmd]) => cmd === "switch_session_engine")).toBe(false);
  });
});

describe("经 CLI 菜单选模型（菜单型 CLI）", () => {
  async function pick(id: string) {
    const view = setup(MENU_UI);
    await flush();
    expect(view.result.current.probe.modelCatalog.map((entry) => entry.id)).toEqual(["k3", "k3-256k"]);
    act(() => view.result.current.menu.onModelPick(id));
    await flush();
    return view;
  }

  it("发出 /model、挂屏外终端、开识别窗口；12 秒认不出菜单就放弃：Esc 收菜单、停转圈、报错带重试", async () => {
    const { result, calls } = await pick("k3");
    expect(calls.sendText).toHaveBeenCalledWith("/model");
    expect(result.current.monitorNeeded).toBe(true);
    expect(result.current.refs.modelPicking).toBe(true);
    expect(result.current.refs.terminalMenuOpen).toBe(true);
    expect(result.current.data.menuWatching).toBe(true);
    expect(result.current.refs.pendingModelPickRef.current).toMatchObject({ id: "k3", label: "K3" });

    act(() => vi.advanceTimersByTime(11_999));
    expect(writes()).toEqual([]);
    expect(result.current.refs.modelPicking).toBe(true);
    await act(async () => { vi.advanceTimersByTime(1); });
    expect(writes()).toEqual(["\x1b"]);
    expect(result.current.refs.modelPicking).toBe(false);
    expect(result.current.refs.terminalMenuOpen).toBe(false);
    expect(result.current.refs.pendingModelPickRef.current).toBeNull();
    expect(result.current.data.menuWatching).toBe(false);
    const [message, exit] = calls.setSendError.mock.calls.at(-1)!;
    expect(message).toBe(zh.chat.modelSwitchUnconfirmed);
    expect(exit).toMatchObject({ terminal: true });

    // 「重试」走最新的 onModelPick：再发一次 /model。
    calls.sendText.mockClear();
    act(() => exit.retry());
    await flush();
    expect(calls.sendText).toHaveBeenCalledWith("/model");
    expect(result.current.refs.modelPicking).toBe(true);
  });

  it("识别到菜单：按显示名选中（全名优先，不落到 K3-256k），选完刷新会话模型", async () => {
    const { result, calls } = await pick("k3");
    let picked = false;
    act(() => { picked = result.current.refs.autoPickModelRef.current([option("K3-256k", "2"), option("K3  managed  ← current", "1")]); });
    expect(picked).toBe(true);
    expect(calls.chooseTerminalOption).toHaveBeenCalledWith(expect.objectContaining({ input: "1" }), true);
    expect(result.current.refs.modelPicking).toBe(false);
    // 选中后不再有超时放弃。
    act(() => vi.advanceTimersByTime(12_000));
    expect(writes()).toEqual([]);
    await act(async () => { vi.advanceTimersByTime(900); });
    expect(invoke).toHaveBeenCalledWith("refresh_session_model", { sessionId: SESSION });
  });

  it("当前屏没有：把名字打进菜单搜索、重新计时；搜过仍没有就放弃，Esc 按两下、说没找到", async () => {
    const { result, calls } = await pick("k3");
    act(() => { result.current.refs.autoPickModelRef.current([option("Kimi Latest", "1")]); });
    expect(writes()).toEqual(["K3"]);
    expect(result.current.refs.pendingModelPickRef.current).toMatchObject({ id: "k3", searched: true });
    expect(result.current.refs.modelPicking).toBe(true);
    act(() => { result.current.refs.autoPickModelRef.current([option("No matches", "")]); });
    // 两下 Esc 分两次写、隔 150ms（合成一次会被当成 Alt+Esc）。
    expect(writes()).toEqual(["K3", "\x1b"]);
    await flush();
    await act(async () => { vi.advanceTimersByTime(150); });
    expect(writes()).toEqual(["K3", "\x1b", "\x1b"]);
    expect(calls.chooseTerminalOption).not.toHaveBeenCalled();
    expect(calls.setSendError).toHaveBeenLastCalledWith(zh.chat.modelPickNotFound("K3"), { terminal: true });
    expect(result.current.refs.modelPicking).toBe(false);
  });

  it("过期（超过 20 秒）的待选不替用户选，卡片照常上屏", async () => {
    const { result, calls } = await pick("k3");
    act(() => vi.advanceTimersByTime(5_000));
    result.current.refs.pendingModelPickRef.current!.at -= 20_001;
    let picked = true;
    act(() => { picked = result.current.refs.autoPickModelRef.current([option("K3", "1")]); });
    expect(picked).toBe(false);
    expect(calls.chooseTerminalOption).not.toHaveBeenCalled();
  });

  it("换会话（sessionScope.reset）：待选、转圈、菜单记账归零，到点的放弃不再落下", async () => {
    const { result, calls } = await pick("k3");
    act(() => result.current.scope.reset());
    expect(result.current.refs.modelPicking).toBe(false);
    expect(result.current.refs.terminalMenuOpen).toBe(false);
    expect(result.current.refs.pendingModelPickRef.current).toBeNull();
    calls.setSendError.mockClear();
    await act(async () => { vi.advanceTimersByTime(12_000); });
    expect(writes()).toEqual([]);
    expect(calls.setSendError).not.toHaveBeenCalled();
  });
});

describe("静默探测模型清单（能内联选的 CLI）", () => {
  it("探测中按钮转圈、不出识别条；识别到清单后写回：学到标签、收掉 CLI 菜单、打开 GUI 下拉", async () => {
    const { result, calls } = setup(INLINE_UI);
    await flush();
    expect(result.current.probe.modelDropdownReady).toBe(false);
    await act(async () => { await result.current.menu.probeModelMenu(); });
    expect(calls.sendText).toHaveBeenCalledWith("/model");
    expect(result.current.probe.modelProbing).toBe(true);
    expect(result.current.refs.silentProbeRef.current).toBe(true);
    expect(result.current.monitorNeeded).toBe(true);
    expect(result.current.data.menuWatching).toBe(true);

    // 卡片识别层的做法：学清单、记下「亲眼认到了」、请编排收尾。
    act(() => {
      result.current.refs.learnModelLabelsRef.current([option("Opus 5.5", "1"), option("Sonnet 5", "2")]);
      result.current.refs.modelProbeConfirmedRef.current = true;
      result.current.refs.finishSilentProbeRef.current();
    });
    expect(result.current.probe.modelDropdownReady).toBe(true);
    expect(result.current.probe.modelProbing).toBe(false);
    expect(result.current.refs.silentProbeRef.current).toBe(false);
    expect(result.current.data.menuWatching).toBe(false);
    expect(result.current.menus.modelPickerOpen).toBe(true);
    expect(writes()).toEqual(["\x1b"]);
    // 收尾后兜底计时器作废：12 秒后不再报「读不到」。
    await act(async () => { vi.advanceTimersByTime(12_000); });
    expect(result.current.probe.modelProbeFailed).toBe(false);
    expect(calls.setSendError).not.toHaveBeenCalled();
  });

  it("12 秒认不出：标记读不到、报错给终端出口；没亲眼认到菜单就不发 Esc", async () => {
    const { result, calls } = setup(INLINE_UI);
    await flush();
    await act(async () => { await result.current.menu.probeModelMenu(); });
    await act(async () => { vi.advanceTimersByTime(12_000); });
    expect(result.current.probe.modelProbeFailed).toBe(true);
    expect(result.current.probe.modelProbing).toBe(false);
    expect(calls.setSendError).toHaveBeenCalledWith(zh.chat.modelListUnavailable("/model"), { terminal: true });
    expect(writes()).toEqual([]);
  });

  it("命令没发出去：立刻收尾，不计时", async () => {
    const { result, calls } = setup(INLINE_UI);
    calls.sendText.mockResolvedValueOnce(false);
    await flush();
    await act(async () => { await result.current.menu.probeModelMenu(); });
    expect(result.current.probe.modelProbing).toBe(false);
    await act(async () => { vi.advanceTimersByTime(12_000); });
    expect(result.current.probe.modelProbeFailed).toBe(false);
  });

  it("回合在跑时不探测，说明原因", async () => {
    const { result, calls } = setup(INLINE_UI);
    await flush();
    result.current.toneRef.current = "running";
    await act(async () => { await result.current.menu.probeModelMenu(); });
    expect(calls.sendText).not.toHaveBeenCalled();
    expect(result.current.probe.modelProbing).toBe(false);
    expect(calls.setSendError).toHaveBeenCalledWith(zh.chat.menuBusyOpen);
  });
});

describe("取消菜单", () => {
  it("我们发出的菜单命令还开着：收起时发 Esc、撤识别窗口；没开着就什么都不写", async () => {
    const { result, calls } = setup(MENU_UI);
    await flush();
    act(() => result.current.menu.cancelTerminalMenu());
    expect(writes()).toEqual([]);
    await act(async () => { await result.current.menu.openTerminalMenu("/config"); });
    expect(calls.sendText).toHaveBeenCalledWith("/config");
    expect(result.current.refs.terminalMenuOpen).toBe(true);
    act(() => result.current.menu.cancelTerminalMenu());
    expect(writes()).toEqual(["\x1b"]);
    expect(result.current.refs.terminalMenuOpen).toBe(false);
    expect(result.current.data.menuWatching).toBe(false);
    expect(calls.setSendError).toHaveBeenLastCalledWith("");
  });

  it("「已在终端完成选择」只撤记账，不写终端", async () => {
    const { result } = setup(MENU_UI);
    await flush();
    await act(async () => { await result.current.menu.openTerminalMenu("/config"); });
    act(() => result.current.menu.terminalMenuDone());
    expect(result.current.refs.terminalMenuOpen).toBe(false);
    expect(result.current.refs.terminalMenuOpenRef.current).toBe(false);
    expect(writes()).toEqual([]);
  });

  it("识别窗口开着时不重发菜单命令（第二遍会打进菜单搜索框）", async () => {
    const { result, calls } = setup(MENU_UI);
    await flush();
    await act(async () => { await result.current.menu.openTerminalMenu("/config"); });
    let sent: boolean | undefined;
    await act(async () => { sent = await result.current.menu.openTerminalMenu("/config"); });
    expect(sent).toBe(false);
    expect(calls.sendText).toHaveBeenCalledTimes(1);
  });
});
