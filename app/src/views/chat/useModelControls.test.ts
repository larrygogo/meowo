import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { ChatHistory, ModelCatalogEntry } from "../../api";
import { zh } from "../../i18n/zh";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { CLAUDE_EFFORT_REJECT_PATTERN, CLAUDE_MODEL_REJECT_PATTERN, chatUi } from "../../test/agents";
import { useModelControls, type ModelControlsDeps } from "./useModelControls";

// 假 PTY：out 是终端累计输出；快照按 since 切片并 base64，与真实 managed_terminal_snapshot 同形。
const pty = vi.hoisted(() => ({ out: "", onWrite: null as null | ((sessionId: number, data: string) => void) }));
const managedTerminalSnapshot = vi.hoisted(() => vi.fn(async (_sessionId: number, since?: number) => ({
  active: true,
  endOffset: pty.out.length,
  // 按 UTF-8 编码：CLI 回话里有 ⎿、—（btoa 只收 Latin-1）。
  data: since === undefined ? "" : Buffer.from(pty.out.slice(since), "utf8").toString("base64"),
})));
const writeManagedTerminal = vi.hoisted(() => vi.fn(async (sessionId: number, data: string) => { pty.onWrite?.(sessionId, data); }));
const setSessionLaunchSelection = vi.hoisted(() => vi.fn(async () => {}));
const submitToTerminal = vi.hoisted(() => vi.fn(async (sessionId: number, content: string) => { pty.onWrite?.(sessionId, content); }));
vi.mock("../../api", () => ({ managedTerminalSnapshot, writeManagedTerminal, setSessionLaunchSelection }));
vi.mock("./terminalSubmit", () => ({ submitToTerminal }));

// 没等到确认时错误条带两条出路：重试（再走一遍同一个切换）与看终端画面（走查 C-4，不再只说「请到终端检查」）。
const UNCONFIRMED_EXIT = { retry: expect.any(Function), terminal: true };

beforeEach(() => { vi.useFakeTimers(); pty.out = ""; pty.onWrite = null; });
afterEach(() => { cleanup(); vi.useRealTimers(); vi.clearAllMocks(); });

function makeDeps(overrides: Partial<ModelControlsDeps> = {}) {
  let history = { agentModes: [], effort: "low", model: "claude-opus" } as unknown as ChatHistory;
  let selections: Record<string, string> = {};
  const deps: ModelControlsDeps = {
    sessionId: 1,
    chatUi: chatUi("claude"),
    model: "claude-opus",
    modelCatalog: [],
    sending: false,
    toneRef: { current: "idle" },
    retryRef: { current: null },
    withSendGuard: vi.fn(async (body: () => Promise<boolean>) => body()),
    tidyComposer: vi.fn(async () => ({ kind: "clean" })),
    attentionAbort: () => null,
    isCurrentOperation: () => true,
    setSendError: vi.fn(),
    deferTerminal: vi.fn(),
    setHistory: vi.fn((update) => { history = typeof update === "function" ? update(history)! : update!; }),
    setStoredSelections: vi.fn((update) => { selections = typeof update === "function" ? update(selections) : update; }),
    ...overrides,
  };
  return { deps, history: () => history, selections: () => selections };
}

/** 推进假时钟直到动作结束：切换动作内部是 200ms/120ms/250ms 的轮询。 */
async function settle<T>(promise: Promise<T>): Promise<T> {
  let done = false;
  const tracked = promise.finally(() => { done = true; });
  for (let i = 0; i < 100 && !done; i += 1) await act(async () => { await vi.advanceTimersByTimeAsync(100); });
  return tracked;
}

it("切模型：只认 CLI 确认行，确认后写恢复配置并更新已存选择", async () => {
  const { deps, selections } = makeDeps();
  pty.onWrite = (_sid, data) => { if (data === "/model opus") pty.out += "Set model to Opus\r\n"; };
  const { result } = renderHook(() => useModelControls(deps));
  await settle(result.current.selectModel({ id: "opus", label: "Opus" }));
  expect(submitToTerminal).toHaveBeenCalledWith(1, "/model opus", deps.attentionAbort);
  expect(setSessionLaunchSelection).toHaveBeenCalledWith(1, "model", "opus");
  expect(selections()).toEqual({ model: "opus" });
  expect(deps.setSendError).not.toHaveBeenCalled();
});

// Claude Code 2.1.322 起确认行只给显示名、不带别名：「Set model to `Opus 5.5` and saved as your default for new sessions」。
// 改前要求这一行里含预设 id（opus1m），1M 档永远判成未确认、也不记住选择（2026-11-12 leader 报「切模型无法生效」，
// transcript 实证 CLI 其实已经切过去了）。
it("切模型：新版确认行只有显示名（1M 档）也算确认，并记住这次选择", async () => {
  const { deps, selections } = makeDeps();
  pty.onWrite = (_sid, data) => { if (data === "/model opus[1m]") pty.out += "/model opus[1m]\r\n  L  Set model to `Opus 5.5` and saved as your default for new sessions\r\n"; };
  const { result } = renderHook(() => useModelControls(deps));
  await settle(result.current.selectModel({ id: "opus[1m]", label: "Opus 5.5 (1M)" }));
  expect(deps.setSendError).not.toHaveBeenCalled();
  expect(setSessionLaunchSelection).toHaveBeenCalledWith(1, "model", "opus[1m]");
  expect(selections()).toEqual({ model: "opus[1m]" });
});

// 做空审查：CLI 有自动降档路径，降到别的家族时也会打印「Set model to <实际模型>」，不能当成切换成功。
// 2026-11-12 起把这行原话告诉用户（以前只说「未确认」，看不出 CLI 换成了什么）。
it("切模型：确认行报的是别的家族（被降档）不算确认，转述 CLI 原话", async () => {
  const { deps } = makeDeps();
  pty.onWrite = (_sid, data) => { if (data === "/model opus[1m]") pty.out += "Set model to `Sonnet 5`\r\n"; };
  const { result } = renderHook(() => useModelControls(deps));
  await settle(result.current.selectModel({ id: "opus[1m]", label: "Opus 5.5 (1M)" }));
  expect(deps.setSendError).toHaveBeenCalledWith(zh.chat.modelSwitchOther("Set model to `Sonnet 5`"));
  expect(setSessionLaunchSelection).not.toHaveBeenCalled();
});

// Claude Code 2.1.322 包内模板（2026-11-12 取证）：`var ift="Kept model as "`，额度/计费确认框被取消时输出，
// 模型没变。改前没有拒绝规则，只能等满 2.4 秒报「未确认」，用户看不到原因。
it("切模型：CLI 回 Kept model as（确认框被取消）时转述原话，不写恢复配置", async () => {
  const { deps } = makeDeps();
  pty.onWrite = (_sid, data) => { if (data === "/model fable") pty.out += "/model fable\r\n  ⎿  Kept model as Opus 5.5\r\n"; };
  const { result } = renderHook(() => useModelControls(deps));
  await settle(result.current.selectModel({ id: "fable", label: "Fable 5.2" }));
  expect(deps.setSendError).toHaveBeenCalledWith(zh.chat.modelSwitchRejected("Kept model as Opus 5.5"));
  expect(setSessionLaunchSelection).not.toHaveBeenCalled();
});

// 2.1.322 模板 `Model switch to ${uT(e)} was blocked by a PreModelSwitch hook${…}`。
it.each([
  "Model switch to claude-sonnet-5 was blocked by a PreModelSwitch hook: not allowed in this repo",
  "Couldn't switch model: request timed out",
])("切模型失败时保留旧模型并转述原话 %s", async (line) => {
  const { deps } = makeDeps();
  pty.onWrite = (_sid, data) => { if (data === "/model sonnet") pty.out += `  ⎿  ${line}\r\n`; };
  const { result } = renderHook(() => useModelControls(deps));
  await settle(result.current.selectModel({ id: "sonnet", label: "Sonnet 5" }));
  expect(deps.setSendError).toHaveBeenCalledWith(zh.chat.modelSwitchRejected(line));
  expect(setSessionLaunchSelection).not.toHaveBeenCalled();
});

// 拒绝规则锚在行首：正文里引用这句（比如助手在讨论这条规则）不算 CLI 的回话。
it("切模型：正文中间引用 Kept model as 不算拒绝", async () => {
  const { deps } = makeDeps();
  pty.onWrite = (_sid, data) => { if (data === "/model opus") pty.out += "● 它会打印 Kept model as Opus 表示没切\r\n"; };
  const { result } = renderHook(() => useModelControls(deps));
  await settle(result.current.selectModel({ id: "opus", label: "Opus" }));
  expect(deps.setSendError).toHaveBeenCalledWith(zh.chat.modelSwitchUnconfirmed, UNCONFIRMED_EXIT);
});

// 重绘可能把上一次的拒绝行与这次的确认行一起带进来：确认优先。
it("切模型：同一屏里既有旧拒绝行又有本次确认行，按确认算", async () => {
  const { deps, selections } = makeDeps();
  pty.onWrite = (_sid, data) => { if (data === "/model opus") pty.out += "  ⎿  Kept model as Sonnet 5\r\n  ⎿  Set model to `Opus 5.5` and saved as your default for new sessions\r\n"; };
  const { result } = renderHook(() => useModelControls(deps));
  await settle(result.current.selectModel({ id: "opus", label: "Opus" }));
  expect(deps.setSendError).not.toHaveBeenCalled();
  expect(selections()).toEqual({ model: "opus" });
});

it("切模型：只有命令回显、没有确认行，仍报未确认", async () => {
  const { deps } = makeDeps();
  pty.onWrite = (_sid, data) => { pty.out += `${data}\r\n`; };
  const { result } = renderHook(() => useModelControls(deps));
  await settle(result.current.selectModel({ id: "opus[1m]", label: "Opus 5.5 (1M)" }));
  expect(deps.setSendError).toHaveBeenCalledWith(zh.chat.modelSwitchUnconfirmed, UNCONFIRMED_EXIT);
  expect(setSessionLaunchSelection).not.toHaveBeenCalled();
});

it("切模型：菜单里出现模型名不算确认，超时报未确认且不改恢复配置", async () => {
  const { deps } = makeDeps();
  pty.onWrite = () => { pty.out += "  1. opus  2. sonnet\r\n"; };
  const { result } = renderHook(() => useModelControls(deps));
  await settle(result.current.selectModel({ id: "opus", label: "Opus" }));
  expect(deps.setSendError).toHaveBeenCalledWith(zh.chat.modelSwitchUnconfirmed, UNCONFIRMED_EXIT);
  expect(setSessionLaunchSelection).not.toHaveBeenCalled();
});

/// SPEC 终态 2（第四轮补）：运行中选的模型 / 档位 / 模式排到这一轮之后（同一个队列、同一套提示），
/// 不再报「请等待当前任务结束后切换」；只有不知道目标档的盲切（按一次跳下一个）说要等。
it.each(["running", "pending"] as const)("%s 时切模型/档位/模式排到这一轮之后，不往终端写任何东西", async (tone) => {
  const { deps } = makeDeps({ toneRef: { current: tone } });
  const { result } = renderHook(() => useModelControls(deps));
  await settle(result.current.selectModel({ id: "opus", label: "Opus" }));
  await settle(result.current.selectEffort("high"));
  await settle(result.current.changeMode("permission", [{ data: "/permission plan", submit: true }], "plan"));
  expect(deps.deferTerminal).toHaveBeenNthCalledWith(1, { kind: "model", preset: { id: "opus", label: "Opus" } }, "Opus");
  expect(deps.deferTerminal).toHaveBeenNthCalledWith(2, { kind: "effort", level: "high" }, "high");
  expect(deps.deferTerminal).toHaveBeenNthCalledWith(3, { kind: "mode", dimension: "permission", value: "plan", inputs: [{ data: "/permission plan", submit: true }], markers: [] }, "plan");
  expect(deps.setSendError).not.toHaveBeenCalled();
  await settle(result.current.changeMode("permission", [{ data: "\u001b[Z", submit: false }]));
  expect(deps.setSendError).toHaveBeenCalledWith(zh.chat.menuBusyOpen);
  expect(submitToTerminal).not.toHaveBeenCalled();
  expect(writeManagedTerminal).not.toHaveBeenCalled();
});

it("切档位：确认后乐观写进 history，期间 effortBusy 置位、结束复位", async () => {
  const { deps, history } = makeDeps();
  pty.onWrite = (_sid, data) => { if (data === "/effort high") pty.out += "Set effort level to High\r\n"; };
  const { result } = renderHook(() => useModelControls(deps));
  let pending!: Promise<void>;
  act(() => { pending = result.current.selectEffort("high"); });
  expect(result.current.effortBusy).toBe(true);
  await settle(pending);
  expect(result.current.effortBusy).toBe(false);
  expect(history().effort).toBe("high");
  expect(deps.setSendError).not.toHaveBeenCalled();
});

it("切档位：CLI 拒绝时把原话带给用户，history 不动", async () => {
  const { deps, history } = makeDeps();
  pty.onWrite = () => { pty.out += "Effort 'max' isn't supported by this model\r\n"; };
  const { result } = renderHook(() => useModelControls(deps));
  await settle(result.current.selectEffort("max"));
  expect(deps.setSendError).toHaveBeenCalledWith(zh.chat.effortRejected("Effort 'max' isn't supported by this model"));
  expect(history().effort).toBe("low");
  expect(result.current.effortBusy).toBe(false);
});

it("切档位：确认行报的是别的档位不算数，超时报未确认", async () => {
  const { deps, history } = makeDeps();
  pty.onWrite = () => { pty.out += "Set effort level to High\r\n"; };
  const { result } = renderHook(() => useModelControls(deps));
  await settle(result.current.selectEffort("max"));
  expect(deps.setSendError).toHaveBeenCalledWith(zh.chat.effortUnconfirmed, UNCONFIRMED_EXIT);
  expect(history().effort).toBe("low");
});

// Claude Code 2.1.322 `/effort` 的拒绝出口全换了（包内模板逐条取证，2026-11-12）：旧句 `Effort '<x>' isn't …`
// 已不存在，改前这些行一条都认不出，只报「未确认」。
it.each([
  "Invalid argument: maxx. Valid options are: low, medium, high, xhigh, max, auto",
  "Failed to set effort level: EPERM: operation not permitted, open 'settings.json'",
  "Couldn't set effort level: permission denied",
  "Not applied: CLAUDE_CODE_EFFORT_LEVEL=high overrides effort this session, and max is session-only (nothing saved)",
  "CLAUDE_CODE_EFFORT_LEVEL=high overrides this session — clear it and max takes over",
])("切档位失败时保留原档位并转述原话 %s", async (line) => {
  const { deps, history } = makeDeps();
  pty.onWrite = () => { pty.out += `/effort max\r\n  ⎿  ${line}\r\n`; };
  const { result } = renderHook(() => useModelControls(deps));
  await settle(result.current.selectEffort("max"));
  expect(deps.setSendError).toHaveBeenCalledWith(zh.chat.effortRejected(line));
  expect(history().effort).toBe("low");
});

// 2.1.322 模板 `Effort '${e}' exceeds the cap for ${u} set by your settings or organization; set to '${o}' instead…`：
// CLI 没拒绝，而是降到了上限档。改前报「未确认」、显示值也不动，和 CLI 实际状态对不上。
it("切档位：组织/设置封顶时显示值落到实际档位，并告诉用户", async () => {
  const { deps, history } = makeDeps();
  const line = "Effort 'max' exceeds the cap for claude-opus-5-5 set by your settings or organization; set to 'high' instead (this session only): Comprehensive implementation";
  pty.onWrite = () => { pty.out += `  ⎿  ${line}\r\n`; };
  const { result } = renderHook(() => useModelControls(deps));
  await settle(result.current.selectEffort("max"));
  expect(deps.setSendError).toHaveBeenCalledWith(zh.chat.effortCapped(line));
  expect(history().effort).toBe("high");
});

// 前端固件里的 claude 正则是后端插件声明的镜像；这里直接对照 Rust 源码，插件改了固件没跟就失败。
it("固件里的 claude 回话正则与插件源码一致", () => {
  const source = readFileSync(resolve(__dirname, "../../../src-tauri/crates/meowo-agent/src/plugins/claude/mod.rs"), "utf8");
  const declared = [...source.matchAll(/reject_pattern: r"([^"]*)"/g)].map((m) => m[1]);
  expect(declared).toEqual(expect.arrayContaining([CLAUDE_EFFORT_REJECT_PATTERN, CLAUDE_MODEL_REJECT_PATTERN]));
  const ui = chatUi("claude")!;
  expect(ui.effort?.reject_pattern).toBe(CLAUDE_EFFORT_REJECT_PATTERN);
  expect(ui.model_select_reply?.reject_pattern).toBe(CLAUDE_MODEL_REJECT_PATTERN);
});

it("档位清单：插件静态表优先，否则取模型目录里当前模型声明的档位", () => {
  const claude = renderHook(() => useModelControls(makeDeps().deps));
  expect(claude.result.current.effortLevels).toEqual(["low", "medium", "high", "xhigh", "max"]);
  const catalog: ModelCatalogEntry[] = [
    { id: "kimi-a", label: "Kimi A", group: null, efforts: ["low", "high"], default_effort: null, is_default: false, uncertain: false, relay: false },
    { id: "kimi-b", label: "Kimi B", group: null, efforts: ["off"], default_effort: null, is_default: false, uncertain: false, relay: false },
  ];
  const kimi = renderHook(() => useModelControls(makeDeps({ chatUi: chatUi("kimi"), model: "kimi-a", modelCatalog: catalog }).deps));
  expect(kimi.result.current.effortLevels).toEqual(["low", "high"]);
  const none = renderHook(() => useModelControls(makeDeps({ chatUi: chatUi("codex") }).deps));
  expect(none.result.current.effortLevels).toEqual([]);
});

it("切模式：写按键并登记接管重放，随后按屏幕回显更新显示值", async () => {
  const { deps, history } = makeDeps();
  pty.out = "manual mode on\r\n"; // 按键之前的旧指示不能被当成回显
  pty.onWrite = () => { pty.out += "accept edits on\r\n"; };
  const markers = chatUi("claude")!.mode_controls[0].screen_markers;
  const { result } = renderHook(() => useModelControls(deps));
  await settle(result.current.changeMode("permission", [{ data: "\u001b[Z", submit: false }], undefined, markers));
  expect(writeManagedTerminal).toHaveBeenCalledWith(1, "\u001b[Z");
  expect(deps.retryRef.current).toBeTypeOf("function");
  await act(async () => { await vi.advanceTimersByTimeAsync(3_500); });
  expect(history().agentModes).toEqual([{ dimension: "permission", value: "acceptEdits" }]);
});

it("循环到目标模式：逐次按 cycle 键直到落点；绕一圈到不了就停手并说明", async () => {
  const markers = chatUi("claude")!.mode_controls[0].screen_markers;
  const order = ["accept edits on", "plan mode on", "manual mode on"];
  const reach = makeDeps();
  let presses = 0;
  pty.onWrite = () => { pty.out += `${order[presses++ % order.length]}\r\n`; };
  const first = renderHook(() => useModelControls(reach.deps));
  await settle(first.result.current.cycleToMode("permission", "plan", "\u001b[Z", markers));
  expect(presses).toBe(2);
  expect(reach.history().agentModes).toEqual([{ dimension: "permission", value: "plan" }]);
  expect(reach.deps.setSendError).not.toHaveBeenCalled();

  const stuck = makeDeps();
  pty.onWrite = () => { pty.out += "manual mode on\r\n"; };
  const second = renderHook(() => useModelControls(stuck.deps));
  await settle(second.result.current.cycleToMode("permission", "dontAsk", "\u001b[Z", markers));
  expect(writeManagedTerminal).toHaveBeenCalledTimes(2 + markers.length);
  expect(stuck.deps.setSendError).toHaveBeenCalledWith(zh.chat.modeUnreachable);
});

it("换会话作废旧会话还在跑的模式回显，滞后帧不写进新会话", async () => {
  const { deps, history } = makeDeps();
  const markers = chatUi("claude")!.mode_controls[0].screen_markers;
  const { result, rerender } = renderHook((props: ModelControlsDeps) => useModelControls(props), { initialProps: deps });
  await settle(result.current.changeMode("permission", [{ data: "\u001b[Z", submit: false }], undefined, markers));
  // 回显轮询已在后台跑（3s 预算）；此刻切到 2 号会话，旧会话的屏幕随后才画出新模式。
  rerender({ ...deps, sessionId: 2 });
  pty.out += "plan mode on\r\n";
  await act(async () => { await vi.advanceTimersByTimeAsync(3_500); });
  expect(history().agentModes).toEqual([]);
});
