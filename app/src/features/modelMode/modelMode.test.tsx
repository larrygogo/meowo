// 模式胶囊（ModeSwitcher）与模型按钮（ModelSelect）：渲染、开菜单与互斥、各种切换路线的回调、
// 休眠态的恢复改选、计划开关、发送在途 / 输入框锁住时的处理、静默探测入口。状态用真的 useState，
// 菜单用真的 useMenuPopup，切换动作是桩。
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useRef, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AgentDescriptor, ChatHistory, LaunchOption, ModelPreset } from "../../api";
import type { ModeControl } from "../../generated/contracts/ModeControl";
import { zh } from "../../i18n/zh";
import { useMenuPopup } from "../../views/menu";

const remote = vi.hoisted(() => ({ on: false }));
vi.mock("../../remoteMode", async (importActual) => ({
  ...(await importActual<typeof import("../../remoteMode")>()),
  remoteUi: () => remote.on,
}));
const api = vi.hoisted(() => ({ managedTerminalScreen: vi.fn() }));
vi.mock("../../api", async (importActual) => ({
  ...(await importActual<typeof import("../../api")>()),
  managedTerminalScreen: api.managedTerminalScreen,
}));

const { ModeSwitcher } = await import("./ModeSwitcher");
const { ModelSelect } = await import("./ModelSelect");
type ModeProps = Parameters<typeof ModeSwitcher>[0];
type ModelProps = Parameters<typeof ModelSelect>[0];

const history = (fields: Partial<ChatHistory> = {}): ChatHistory => ({
  sessionId: 1, provider: "claude", connected: true, background: false, agentModes: [], model: "Sonnet 4.6", ...fields,
} as ChatHistory);
const control = (fields: Partial<ModeControl>): ModeControl => ({
  dimension: "permission", menu_command: null, cycle_input: null, options: [], screen_markers: [], ...fields,
});

beforeEach(() => {
  remote.on = false;
  api.managedTerminalScreen.mockReset().mockResolvedValue(null);
});
afterEach(cleanup);

/** 模式胶囊：modeMenu / unreachableModes 用真状态，其余可覆盖。 */
function renderModes(overrides: Partial<ModeProps> = {}) {
  const calls = {
    setModelPickerOpen: vi.fn(),
    setResumePermission: vi.fn(),
    setHistory: vi.fn(),
    request: vi.fn(),
    syncLive: vi.fn(async () => {}),
    openTerminalMenu: vi.fn(async () => true),
    changeMode: vi.fn(async () => {}),
    cycleToMode: vi.fn(async () => {}),
  };
  const permissionButtonRef = { current: null as HTMLButtonElement | null };
  function Harness() {
    const [modeMenu, setModeMenu] = useState<string | null>(null);
    const [unreachableModes, setUnreachableModes] = useState<ReadonlySet<string>>(() => new Set());
    const beforePlanRef = useRef<Record<string, string>>({ permission: "acceptEdits" });
    const modeMenuUi = useMenuPopup({ cssPositioned: true, open: modeMenu !== null, setOpen: (v) => { if (!v) setModeMenu(null); } });
    return <div className="chat-compose-actions"><ModeSwitcher
      sessionId={1}
      history={history()}
      setHistory={calls.setHistory}
      provider="claude"
      agentsForOptions={[]}
      modeControls={[]}
      dynamicModeChoices={[]}
      permissionOption={null}
      permissionDimension={null}
      permissionChoiceOptions={[]}
      resumePermission=""
      setResumePermission={calls.setResumePermission}
      storedPermission={null}
      beforePlanRef={beforePlanRef}
      tone="waiting"
      dirGone={false}
      unreachableModes={unreachableModes}
      setUnreachableModes={setUnreachableModes}
      modeMenu={modeMenu}
      setModeMenu={setModeMenu}
      modeMenuUi={modeMenuUi}
      permissionButtonRef={permissionButtonRef}
      setModelPickerOpen={calls.setModelPickerOpen}
      composerDisabled={false}
      sending={false}
      compactChrome={false}
      sessionSettings={{ request: calls.request, syncLive: calls.syncLive } as never}
      openTerminalMenu={calls.openTerminalMenu}
      changeMode={calls.changeMode}
      cycleToMode={calls.cycleToMode}
      {...overrides}
    /></div>;
  }
  const view = render(<Harness />);
  return { ...view, calls, permissionButtonRef };
}

const kimiControl = control({
  dimension: "permission",
  options: [
    { value: "manual", inputs: [{ data: "/yolo off", submit: true }] },
    { value: "yolo", inputs: [{ data: "/yolo on", submit: true }] },
  ],
});

describe("模式胶囊", () => {
  it("没有任何模式栏时什么都不渲染", () => {
    const { container } = renderModes();
    expect(container.querySelector(".chat-model")).toBeNull();
  });

  it("有直达项的栏：按钮显示当前档，点开菜单（关掉模型菜单），选另一档走直达输入", async () => {
    const { calls, permissionButtonRef } = renderModes({
      modeControls: [kimiControl],
      permissionDimension: "permission",
      history: history({ agentModes: [{ dimension: "permission", value: "manual" }] }),
    });
    const button = screen.getByRole("button", { name: `${zh.chat.switchMode}: ${zh.chat.modeDimensions.permission} · ${zh.chat.modeNames.manual}` });
    expect(permissionButtonRef.current).toBe(button);
    expect(button.getAttribute("data-tip")).toBe(`${zh.chat.switchMode}: ${zh.chat.modeNames.manual}`);
    fireEvent.click(button);
    expect(calls.setModelPickerOpen).toHaveBeenCalledWith(false);
    expect(calls.syncLive).toHaveBeenCalled();
    expect(button.getAttribute("aria-expanded")).toBe("true");
    const items = screen.getAllByRole("menuitem");
    expect(items).toHaveLength(2);
    expect(items[0].className).toContain("is-active");
    fireEvent.click(items[1]);
    expect(calls.changeMode).toHaveBeenCalledWith("permission", [{ data: "/yolo on", submit: true }], "yolo", []);
    expect(screen.queryAllByRole("menuitem")).toHaveLength(0);
    expect(document.activeElement).toBe(button);
  });

  it("点已是当前的那档不动；回合在跑时要打字的直达项排到这一轮之后", () => {
    const { calls } = renderModes({
      modeControls: [kimiControl],
      tone: "running",
      history: history({ agentModes: [{ dimension: "permission", value: "manual" }] }),
    });
    fireEvent.click(screen.getByRole("button", { name: /权限模式/ }));
    const items = screen.getAllByRole("menuitem");
    fireEvent.click(items[0]);
    expect(calls.changeMode).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: /权限模式/ }));
    fireEvent.click(screen.getAllByRole("menuitem")[1]);
    expect(calls.changeMode).not.toHaveBeenCalled();
    expect(calls.request).toHaveBeenCalledWith(expect.objectContaining({
      modes: { permission: "yolo" },
      terminal: [expect.objectContaining({ kind: "mode", dimension: "permission", value: "yolo" })],
    }));
  });

  it("打开菜单时按屏幕标记读一次当前值（Antigravity 底栏原文），读到就写回 history", async () => {
    api.managedTerminalScreen.mockResolvedValueOnce(["auto · Gemini · high"]);
    const { calls } = renderModes({
      modeControls: [control({ ...kimiControl, screen_markers: [{ marker: "auto ·", value: "yolo" }] })],
    });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: /权限模式/ })); });
    expect(api.managedTerminalScreen).toHaveBeenCalledWith(1);
    expect(calls.setHistory).toHaveBeenCalledTimes(1);
    const update = calls.setHistory.mock.calls[0][0] as (prev: ChatHistory) => ChatHistory;
    expect(update(history({ agentModes: [{ dimension: "permission", value: "manual" }] })).agentModes).toEqual([{ dimension: "permission", value: "yolo" }]);
  });

  it("只有轮换键、没有回显标记：点一下按一次轮换键；只有菜单命令：开 CLI 菜单", () => {
    const { calls } = renderModes({
      modeControls: [
        control({ dimension: "collaboration", cycle_input: "\x1b[Z" }),
        control({ dimension: "agent", menu_command: "/agent" }),
      ],
    });
    fireEvent.click(screen.getByRole("button", { name: `${zh.chat.switchMode}: ${zh.chat.modeDimensions.collaboration} · ${zh.chat.modeDimensions.collaboration}` }));
    expect(calls.changeMode).toHaveBeenCalledWith("collaboration", [{ data: "\x1b[Z", submit: false }], undefined, []);
    fireEvent.click(screen.getByRole("button", { name: /Agent · Agent/ }));
    expect(calls.openTerminalMenu).toHaveBeenCalledWith("/agent");
  });

  it("发送在途：aria-disabled，点了不动；输入框锁住：disabled", () => {
    const sending = renderModes({ modeControls: [kimiControl], sending: true });
    const button = screen.getByRole("button", { name: /权限模式/ });
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    expect(screen.queryAllByRole("menuitem")).toHaveLength(0);
    expect(sending.calls.setModelPickerOpen).not.toHaveBeenCalled();
    cleanup();
    renderModes({ modeControls: [kimiControl], composerDisabled: true });
    expect((screen.getByRole("button", { name: /权限模式/ }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("Claude 的权限轮换：回显标记派生下拉，计划拿出来单独一颗开关；转满一圈没到的档记下并置灰", async () => {
    const claude = control({
      dimension: "permission",
      cycle_input: "\x1b[Z",
      screen_markers: [
        { marker: "accept edits on", value: "acceptEdits" },
        { marker: "plan mode on", value: "plan" },
        { marker: "bypass permissions on", value: "bypassPermissions" },
      ],
    });
    const { calls } = renderModes({
      modeControls: [claude],
      permissionDimension: "permission",
      history: history({ agentModes: [{ dimension: "permission", value: "plan" }] }),
    });
    // 计划开着：权限胶囊显示进计划之前那档。
    const pill = screen.getByRole("button", { name: `${zh.chat.switchMode}: ${zh.chat.modeDimensions.permission} · ${zh.chat.modeNames.acceptEdits}` });
    const plan = screen.getByRole("button", { name: zh.modes.plan(true) });
    expect(plan.getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(pill);
    expect(screen.getAllByRole("menuitem").map((item) => item.textContent)).not.toContain(zh.chat.modeNames.plan);
    fireEvent.click(screen.getByRole("menuitem", { name: new RegExp(zh.chat.modeNames.bypassPermissions) }));
    expect(calls.cycleToMode).toHaveBeenCalledWith("permission", "bypassPermissions", "\x1b[Z", claude.screen_markers, expect.any(Function));
    // 转满一圈没到：置灰并重开菜单。
    const onUnreachable = (calls.cycleToMode.mock.calls[0] as unknown[])[4] as () => void;
    act(() => onUnreachable());
    const blocked = screen.getByRole("menuitem", { name: new RegExp(zh.chat.modeNames.bypassPermissions) });
    expect(blocked.getAttribute("aria-disabled")).toBe("true");
    expect(blocked.textContent).toContain(zh.chat.modeUnreachableHere);
    // 计划开关：关掉时切回进计划之前那档。
    fireEvent.click(plan);
    expect(calls.cycleToMode).toHaveBeenLastCalledWith("permission", "acceptEdits", "\x1b[Z", claude.screen_markers, expect.any(Function));
  });

  it("休眠态的权限栏卖「下一次恢复用什么权限」：只落状态不碰终端，选回存的那档 = 沿用", () => {
    const option = {
      id: "permission",
      choices: [
        { id: "default", risk: false, traits: null, desc: null, server: null },
        { id: "bypassPermissions", risk: true, traits: null, desc: null, server: null },
      ],
      default: "default", switch: "launch_only", resume_upgrade_only: false, in_session_only: false,
    } as unknown as LaunchOption;
    const { calls, container } = renderModes({
      history: history({ connected: false, agentModes: [{ dimension: "permission", value: "default" }] }),
      permissionOption: option,
      permissionDimension: "permission",
      storedPermission: option.choices[0],
      permissionChoiceOptions: [{ value: "default", label: "请求批准" }, { value: "bypassPermissions", label: "完全访问" }],
    });
    const button = container.querySelector<HTMLButtonElement>(".chat-mode-button")!;
    expect(button.getAttribute("data-tip")).toBe(zh.chat.resumePermissionTip);
    fireEvent.click(button);
    fireEvent.click(screen.getByRole("menuitem", { name: /完全访问/ }));
    expect(calls.setResumePermission).toHaveBeenCalledWith("bypassPermissions");
    expect(calls.changeMode).not.toHaveBeenCalled();
    fireEvent.click(button);
    fireEvent.click(screen.getByRole("menuitem", { name: /请求批准/ }));
    expect(calls.setResumePermission).toHaveBeenLastCalledWith("");
  });
});

/** 模型按钮：modelPickerOpen 用真状态。 */
function renderModel(overrides: Partial<ModelProps> = {}) {
  const calls = {
    setModeMenu: vi.fn(),
    setModelMarketOpen: vi.fn(),
    reloadCatalog: vi.fn(),
    endSilentProbe: vi.fn(),
    probeModelMenu: vi.fn(async () => {}),
    onModelPick: vi.fn(),
    goTerminal: vi.fn(),
    syncLive: vi.fn(async () => {}),
    pickEffort: vi.fn(),
    opened: [] as boolean[],
  };
  const modelButtonRef = { current: null as HTMLButtonElement | null };
  function Harness() {
    const [open, setOpen] = useState(false);
    const ui = useMenuPopup({ cssPositioned: true, open, setOpen: (v) => setOpen(v) });
    return <ModelSelect
      history={history()}
      chatUi={null}
      tone="waiting"
      agentDisplayName="Claude Code"
      modelPresets={[{ id: "sonnet", label: "Sonnet 4.6" } as ModelPreset, { id: "opus", label: "Opus 4.7" } as ModelPreset]}
      modelCatalog={[]}
      modelMenuCommand={null}
      modelDropdownReady
      switchTargets={[]}
      effortMenu={null}
      shownEffort={null}
      effortBusy={false}
      pickEffort={calls.pickEffort}
      modelMenuAvailability={{ queuedNote: null, blocked: null, loadBlocked: null }}
      cacheHint={false}
      composerDisabled={false}
      modelPickerOpen={open}
      setModelPickerOpen={(v) => { calls.opened.push(v); setOpen(v); }}
      setModeMenu={calls.setModeMenu}
      setModelMarketOpen={calls.setModelMarketOpen}
      modelPickerOpenUi={ui}
      modelButtonRef={modelButtonRef}
      menuWatching={false}
      modelProbing={false}
      modelPicking={false}
      modelProbeFailed={false}
      sessionSettings={{ syncLive: calls.syncLive, applying: false } as never}
      reloadCatalog={calls.reloadCatalog}
      endSilentProbe={calls.endSilentProbe}
      probeModelMenu={calls.probeModelMenu}
      onModelPick={calls.onModelPick}
      goTerminal={calls.goTerminal}
      compactChrome={false}
      {...overrides}
    />;
  }
  const view = render(<Harness />);
  return { ...view, calls, modelButtonRef };
}

describe("模型按钮", () => {
  it("没有清单、没有菜单命令、不知道模型、也没有可切的引擎时不渲染", () => {
    const { container } = renderModel({ modelPresets: [], history: history({ model: null } as Partial<ChatHistory>) });
    expect(container.innerHTML).toBe("");
  });

  it("按钮显示模型名（短名不收缩）、提示里带当前模型；点开关掉模式菜单、重读清单与会话设置", () => {
    const { calls, modelButtonRef, container } = renderModel();
    const button = screen.getByRole("button", { name: zh.chat.switchModel });
    expect(modelButtonRef.current).toBe(button);
    expect(button.getAttribute("data-tip")).toBe(`${zh.chat.switchModel}: Sonnet 4.6`);
    expect(container.querySelector(".chat-model-label")?.hasAttribute("data-short")).toBe(false);
    fireEvent.click(button);
    expect(calls.setModeMenu).toHaveBeenCalledWith(null);
    expect(calls.opened).toEqual([true]);
    expect(calls.reloadCatalog).toHaveBeenCalledTimes(1);
    expect(calls.syncLive).toHaveBeenCalledTimes(1);
    expect(button.getAttribute("aria-expanded")).toBe("true");
  });

  it("历史只保存模型 ID 时，按钮使用统一的展示名", () => {
    renderModel({
      history: history({ model: "gemini-helium-high" }),
      modelPresets: [],
      modelMenuCommand: "/model",
    });
    expect(screen.getByRole("button", { name: zh.chat.switchModel }).textContent).toContain("Gemini Helium (High)");
  });

  it("选一项：焦点回模型钮，交给 onModelPick", () => {
    const { calls } = renderModel();
    const button = screen.getByRole("button", { name: zh.chat.switchModel });
    fireEvent.click(button);
    fireEvent.click(screen.getByRole("menuitem", { name: /Opus 4\.7/ }));
    expect(calls.onModelPick).toHaveBeenCalledWith("opus");
    expect(document.activeElement).toBe(button);
  });

  it("中转站没给列表时，退回的官方型号在菜单里标「是否可用取决于你的账号」", () => {
    renderModel({ modelCatalog: [{ id: "opus", label: "Opus", group: null, efforts: [], default_effort: null, is_default: false, uncertain: true, relay: false }] });
    fireEvent.click(screen.getByRole("button", { name: zh.chat.switchModel }));
    expect(screen.getByRole("menuitem", { name: /Opus 4\.7/ }).getAttribute("data-tip")).toBe(zh.modes.uncertain);
  });

  it("档位跟在模型名后面", () => {
    const { container } = renderModel({ effortMenu: { levels: ["low", "high"], via: "command" } as never, shownEffort: "high" });
    expect(container.querySelector(".chat-model-pill-effort")?.textContent).toContain("·");
  });

  it("清单没学到时开菜单顺带发起静默探测；有可切的引擎时不自动探测", () => {
    const base = { modelPresets: [], modelMenuCommand: "/model", modelDropdownReady: false, chatUi: { model_menu_command: "/model" } as never };
    const probe = renderModel(base);
    fireEvent.click(screen.getByRole("button", { name: zh.chat.switchModel }));
    expect(probe.calls.probeModelMenu).toHaveBeenCalledTimes(1);
    cleanup();
    const withTargets = renderModel({ ...base, switchTargets: [{ id: "codex", display_name: "Codex" } as AgentDescriptor] });
    fireEvent.click(screen.getByRole("button", { name: zh.chat.switchModel }));
    expect(withTargets.calls.probeModelMenu).not.toHaveBeenCalled();
  });

  it("探测在途时关菜单 = 取消探测，按钮转圈", () => {
    const { calls, container } = renderModel({ modelProbing: true });
    expect(container.querySelector(".chat-model-spinner")).not.toBeNull();
    const button = screen.getByRole("button", { name: zh.chat.switchModel });
    fireEvent.click(button);
    fireEvent.click(button);
    expect(calls.endSilentProbe).toHaveBeenCalledTimes(1);
  });

  it("「更多模型」进模型市场；「去终端页切」只在桌面给", () => {
    const presets = Array.from({ length: 9 }, (_, i) => ({ id: `m${i}`, label: `模型${i}` } as ModelPreset));
    const { calls } = renderModel({ modelPresets: presets, modelProbeFailed: true, modelMenuCommand: "/model" });
    fireEvent.click(screen.getByRole("button", { name: zh.chat.switchModel }));
    const more = screen.getAllByRole("menuitem").find((item) => item.textContent?.includes(zh.chat.modelMore));
    expect(more).toBeTruthy();
    fireEvent.click(more!);
    expect(calls.setModelMarketOpen).toHaveBeenCalledWith(true);
    expect(calls.opened).toEqual([true, false]);
  });

  it("输入框锁住时按钮 disabled", () => {
    renderModel({ composerDisabled: true });
    expect((screen.getByRole("button", { name: zh.chat.switchModel }) as HTMLButtonElement).disabled).toBe(true);
  });
});
