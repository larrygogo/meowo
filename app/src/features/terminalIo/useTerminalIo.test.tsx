// 写终端的共同底座（useTerminalIo）：拉起 / 等就绪 / 外部占用给接管 / 启动交互转卡 / 接管后重放 /
// 写终端时收掉建议回复 / 启动类报错带看终端画面的出口。后端与终端写入换成桩。
import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ChatHistory, ChatUi } from "../../api";
import { zh } from "../../i18n/zh";
import type { TerminalAttention } from "../../terminalAttention";
import { useSessionScope } from "../../views/chat/sessionScope";

const api = vi.hoisted(() => ({
  agentChatUi: vi.fn(),
  managedTerminalSnapshot: vi.fn(),
  startManagedTerminal: vi.fn(),
  takeoverManagedTerminal: vi.fn(),
  writeManagedTerminal: vi.fn(),
}));
vi.mock("../../api", async (importActual) => ({ ...(await importActual<typeof import("../../api")>()), ...api }));
const confirm = vi.hoisted(() => ({ appConfirm: vi.fn() }));
vi.mock("../../confirm", () => confirm);
const submit = vi.hoisted(() => ({ submitToTerminal: vi.fn(), waitForTerminalReady: vi.fn() }));
vi.mock("../../views/chat/terminalSubmit", async (importActual) => ({
  ...(await importActual<typeof import("../../views/chat/terminalSubmit")>()),
  ...submit,
}));

const { useTerminalIo } = await import("./useTerminalIo");
type Deps = Parameters<typeof useTerminalIo>[0];

const attention = { id: "trust", kind: "approval", text: "Trust this folder?" } as TerminalAttention;

function setup(overrides: Partial<Omit<Deps, "scope">> = {}) {
  const deps = {
    sessionId: 5,
    t: zh,
    history: { sessionId: 5, provider: "claude", background: false } as ChatHistory,
    chatUi: { startup_attention_markers: [] } as unknown as ChatUi,
    provider: "claude",
    cwd: "C:/repo",
    resumeOptions: undefined,
    attentionGrammar: { provider: "claude", selectorAnchors: [], attentionPatterns: [] },
    externalRunning: false,
    isCurrentOperation: vi.fn(() => true),
    setSendError: vi.fn(),
    setSending: vi.fn(),
    setTerminalAttention: vi.fn(),
    terminalEverShownRef: { current: false },
    dismissSuggestion: vi.fn(),
    nativeDraft: { setNext: vi.fn() },
    ...overrides,
  };
  const hook = renderHook((props: typeof deps) => {
    const scope = useSessionScope();
    return { io: useTerminalIo({ ...props, scope }), scope };
  }, { initialProps: deps });
  return { ...hook, deps };
}

beforeEach(() => {
  for (const fn of [...Object.values(api), ...Object.values(submit), confirm.appConfirm]) fn.mockReset();
  api.managedTerminalSnapshot.mockResolvedValue({ active: false, managed: false, endOffset: 0, data: "" });
  api.startManagedTerminal.mockResolvedValue(undefined);
  api.takeoverManagedTerminal.mockResolvedValue(undefined);
  submit.waitForTerminalReady.mockResolvedValue("ready");
  submit.submitToTerminal.mockResolvedValue(undefined);
});

describe("ensureWritableTerminal", () => {
  it("托管终端已在跑：直接可写，不拉起", async () => {
    api.managedTerminalSnapshot.mockResolvedValue({ active: true, managed: true });
    const { result } = setup();
    await expect(result.current.io.ensureWritableTerminal()).resolves.toBe(true);
    expect(api.startManagedTerminal).not.toHaveBeenCalled();
  });

  it("只有旁路活着（active 但不 managed）不算可写：照样拉起，按当前网格起终端、复位、等就绪", async () => {
    api.managedTerminalSnapshot.mockResolvedValue({ active: true, managed: false });
    const { result } = setup({ resumeOptions: { permission: "plan" } });
    const rearm = vi.fn();
    result.current.io.terminalRearmRef.current = rearm;
    result.current.io.terminalGridRef.current = () => ({ cols: 132, rows: 41 });
    await expect(result.current.io.ensureWritableTerminal()).resolves.toBe(true);
    expect(api.startManagedTerminal).toHaveBeenCalledWith(5, 132, 41, { permission: "plan" });
    expect(rearm).toHaveBeenCalledTimes(1);
    expect(submit.waitForTerminalReady).toHaveBeenCalledTimes(1);
    expect(result.current.io.resumedAtRef.current).toBeGreaterThan(0);
  });

  it("后端拒绝（进程还活在外部终端）：亮接管卡、写原因，不抛", async () => {
    api.startManagedTerminal.mockRejectedValue(new Error("会话仍在外部终端运行，请先在终端页选择接管"));
    const { result, deps } = setup();
    await act(async () => { await expect(result.current.io.ensureWritableTerminal()).resolves.toBe(false); });
    expect(result.current.io.needsTakeover).toBe(true);
    expect(deps.setSendError).toHaveBeenCalledWith(zh.chat.sendNeedsTakeover);
  });

  it("后台会话拉不起：说明原因，不给接管", async () => {
    api.startManagedTerminal.mockRejectedValue(new Error("boom"));
    const { result, deps } = setup({ history: { sessionId: 5, provider: "claude", background: true } as ChatHistory });
    await act(async () => { await expect(result.current.io.ensureWritableTerminal()).resolves.toBe(false); });
    expect(result.current.io.needsTakeover).toBe(false);
    expect(deps.setSendError).toHaveBeenCalledWith(zh.chat.sendBackgroundSession);
  });

  it("拉起途中切走：失败静默收场，不把接管卡挂到别的会话", async () => {
    api.startManagedTerminal.mockRejectedValue(new Error("会话仍在外部终端运行，请先在终端页选择接管"));
    const { result, deps } = setup({ isCurrentOperation: vi.fn(() => false) });
    await act(async () => { await expect(result.current.io.ensureWritableTerminal(true)).resolves.toBe(false); });
    expect(result.current.io.needsTakeover).toBe(false);
    expect(deps.setSendError).not.toHaveBeenCalled();
  });

  it("启动交互拦路：亮出屏幕卡、终端常驻、发送错误条说同一句卡片提示", async () => {
    submit.waitForTerminalReady.mockResolvedValue(attention);
    const { result, deps } = setup();
    await act(async () => { await expect(result.current.io.ensureWritableTerminal()).resolves.toBe(false); });
    expect(deps.setTerminalAttention).toHaveBeenCalledWith(attention);
    expect(deps.terminalEverShownRef.current).toBe(true);
    expect(deps.setSendError).toHaveBeenCalledTimes(1);
  });

  it("等就绪的秒数上屏，等完收回 null；换会话归零", async () => {
    let report: ((seconds: number | null) => void) | undefined;
    let finish: (value: "ready") => void = () => {};
    submit.waitForTerminalReady.mockImplementation((_s, _m, _msg, _g, onProgress) => {
      report = onProgress;
      return new Promise((resolve) => { finish = resolve; });
    });
    const { result } = setup();
    let pending: Promise<boolean> | undefined;
    await act(async () => { pending = result.current.io.ensureWritableTerminal(); await Promise.resolve(); await Promise.resolve(); });
    act(() => report?.(21));
    expect(result.current.io.terminalWaitSeconds).toBe(21);
    await act(async () => { finish("ready"); await pending; });
    expect(result.current.io.terminalWaitSeconds).toBeNull();
    act(() => report?.(3));
    expect(result.current.io.terminalWaitSeconds).toBe(3);
    act(() => result.current.scope.reset());
    expect(result.current.io.terminalWaitSeconds).toBeNull();
  });
});

describe("takeoverAndRetry", () => {
  it("用户取消：什么都不做", async () => {
    confirm.appConfirm.mockResolvedValue(false);
    const retry = vi.fn();
    const { result, deps } = setup();
    await act(async () => { await result.current.io.takeoverAndRetry(retry); });
    expect(api.takeoverManagedTerminal).not.toHaveBeenCalled();
    expect(deps.setSending).not.toHaveBeenCalled();
    expect(retry).not.toHaveBeenCalled();
  });

  it("确认后接管、收起接管卡、等就绪，然后重放被拒的动作；发送态先置后清", async () => {
    confirm.appConfirm.mockResolvedValue(true);
    api.startManagedTerminal.mockRejectedValue(new Error("会话仍在外部终端运行，请先在终端页选择接管"));
    const retry = vi.fn();
    const { result, deps } = setup();
    await act(async () => { await result.current.io.ensureWritableTerminal(); });
    expect(result.current.io.needsTakeover).toBe(true);
    await act(async () => { await result.current.io.takeoverAndRetry(retry); });
    expect(api.takeoverManagedTerminal).toHaveBeenCalledWith(5, 100, 30, undefined);
    expect(result.current.io.needsTakeover).toBe(false);
    expect(retry).toHaveBeenCalledTimes(1);
    expect(vi.mocked(deps.setSending).mock.calls).toEqual([[true], [false]]);
  });

  it("接管后卡在启动交互：亮卡，不重放", async () => {
    confirm.appConfirm.mockResolvedValue(true);
    submit.waitForTerminalReady.mockResolvedValue(attention);
    const retry = vi.fn();
    const { result, deps } = setup();
    await act(async () => { await result.current.io.takeoverAndRetry(retry); });
    expect(deps.setTerminalAttention).toHaveBeenCalledWith(attention);
    expect(retry).not.toHaveBeenCalled();
  });
});

describe("写入与报错", () => {
  it("writeKeys 只直写原始按键：不探活、不拉起、不等就绪、不收建议回复，写失败原样抛给调用方", async () => {
    api.writeManagedTerminal.mockResolvedValue(undefined);
    const { result, deps } = setup();
    await result.current.io.writeKeys(5, "1");
    expect(api.writeManagedTerminal).toHaveBeenCalledWith(5, "1");
    expect(api.managedTerminalSnapshot).not.toHaveBeenCalled();
    expect(api.startManagedTerminal).not.toHaveBeenCalled();
    expect(submit.waitForTerminalReady).not.toHaveBeenCalled();
    expect(deps.dismissSuggestion).not.toHaveBeenCalled();
    api.writeManagedTerminal.mockRejectedValueOnce(new Error("pty gone"));
    await expect(result.current.io.writeKeys(5, "\x1b")).rejects.toThrow("pty gone");
    expect(deps.setSendError).not.toHaveBeenCalled();
  });

  it("submitToTerminal 真写之前收掉建议回复", async () => {
    const { result, deps } = setup();
    await result.current.io.submitToTerminal(5, "hi");
    expect(deps.dismissSuggestion).toHaveBeenCalledTimes(1);
    expect(submit.submitToTerminal).toHaveBeenCalledWith(5, "hi");
  });

  it("启动类报错（产出过的文案）带看终端画面的出口，其余报错不带", () => {
    const { result, deps } = setup();
    const text = result.current.io.terminalReadyMessages.timeout;
    result.current.io.failWithError(new Error(text));
    expect(deps.setSendError).toHaveBeenLastCalledWith(text, { terminal: true });
    result.current.io.failWithError(new Error("别的错"));
    expect(deps.setSendError).toHaveBeenLastCalledWith("别的错", null);
    expect(result.current.io.rememberStartupFailure("回显超时")).toBe("回显超时");
    result.current.io.failWithError(new Error("回显超时"));
    expect(deps.setSendError).toHaveBeenLastCalledWith("回显超时", { terminal: true });
  });
});
