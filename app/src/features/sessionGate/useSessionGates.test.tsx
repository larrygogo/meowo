// 门卡（useSessionGates / ComposeGate）：各状态什么时候锁输入框、意外退出说明、/clear 换代跟随、
// 门卡按钮（接管 / 恢复 / 用官方 CLI 打开 / 去链尾 / 在原项目里继续 / 新开会话 / 去安装）、
// 在终端中继续、在对话中继续。后端调用换成桩。
import { act, cleanup, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AgentDescriptor, ChatHistory } from "../../api";
import { zh } from "../../i18n/zh";

const remote = vi.hoisted(() => ({ on: false }));
vi.mock("../../remoteMode", async (importActual) => ({
  ...(await importActual<typeof import("../../remoteMode")>()),
  remoteUi: () => remote.on,
}));
const api = vi.hoisted(() => ({
  continueInChat: vi.fn(),
  continueInOrigin: vi.fn(),
  continueInTerminal: vi.fn(),
  managedTerminalSnapshot: vi.fn(),
  openNewSessionWindow: vi.fn(),
}));
vi.mock("../../api", async (importActual) => ({
  ...(await importActual<typeof import("../../api")>()),
  ...api,
}));
const nav = vi.hoisted(() => ({ openAgentSettings: vi.fn() }));
vi.mock("../../settingsNav", async (importActual) => ({
  ...(await importActual<typeof import("../../settingsNav")>()),
  openAgentSettings: nav.openAgentSettings,
}));

const { useSessionGates } = await import("./useSessionGates");
const { ComposeGate, DirGoneGate, SupersededGate } = await import("./ComposeGate");
type Deps = Parameters<typeof useSessionGates>[0];

const history = (fields: Partial<ChatHistory> = {}): ChatHistory => ({
  sessionId: 3,
  provider: "claude",
  cwd: "C:/repo",
  connected: false,
  background: false,
  ptyManaged: true,
  supported: true,
  status: "waiting",
  ...fields,
} as ChatHistory);
const agent = (fields: Partial<AgentDescriptor>): AgentDescriptor => ({ id: "claude", installed: true, supports_chat_ui: true, ...fields } as AgentDescriptor);

function setup(overrides: Partial<Deps> = {}) {
  const deps: Deps = {
    sessionId: 3,
    history: history(),
    t: zh,
    dirGone: false,
    dirGoneOrigin: null,
    retiredManaged: null,
    externalRunning: false,
    composerLocked: false,
    provider: "claude",
    agents: [agent({})],
    sendError: "",
    sendErrorExit: null,
    setSendError: vi.fn(),
    setCopyNotice: vi.fn(),
    activeSessionRef: { current: overrides.sessionId ?? 3 },
    terminalGridRef: { current: () => ({ cols: 120, rows: 40 }) },
    resetTo: vi.fn(),
    refresh: vi.fn(async () => {}),
    withSendGuard: vi.fn(async (body: () => Promise<boolean>) => body()),
    takeoverAndRetry: vi.fn(async () => {}),
    ...overrides,
  };
  const hook = renderHook((props: Deps) => useSessionGates(props), { initialProps: deps });
  return { ...hook, deps };
}

beforeEach(() => {
  remote.on = false;
  for (const fn of Object.values(api)) fn.mockReset();
  api.managedTerminalSnapshot.mockResolvedValue({ exited: false });
  api.openNewSessionWindow.mockResolvedValue(undefined);
  nav.openAgentSettings.mockReset();
});
afterEach(cleanup);

describe("什么时候锁输入框", () => {
  it("能对话的会话不锁；卡片待处理只锁控件（composerDisabled），不出门卡", () => {
    const { result, rerender, deps } = setup();
    expect(result.current.composerGated).toBe(false);
    expect(result.current.composerDisabled).toBe(false);
    rerender({ ...deps, composerLocked: true });
    expect(result.current.composerGated).toBe(false);
    expect(result.current.composerDisabled).toBe(true);
  });

  it("外部占用、已结束、已停用的托管会话、目录已删都锁", () => {
    expect(setup({ history: history({ ptyManaged: false }), externalRunning: true }).result.current.composerGated).toBe(true);
    expect(setup({ history: history({ ptyManaged: false, status: "ended" }) }).result.current.composerGated).toBe(true);
    const retired = { resumable: true } as NonNullable<ChatHistory["retiredManaged"]>;
    const r = setup({ history: history({ ptyManaged: false, supported: false }), retiredManaged: retired }).result.current;
    expect(r.composerGated).toBe(true);
    expect(r.retiredGate).toBe(retired);
    expect(setup({ dirGone: true }).result.current.composerGated).toBe(true);
  });

  it("后台会话、ptyManaged 缺失（不是严格 false）、读不到原生记录的已结束会话都不锁", () => {
    expect(setup({ history: history({ ptyManaged: false, background: true, status: "ended" }) }).result.current.composerGated).toBe(false);
    expect(setup({ history: history({ ptyManaged: undefined, status: "ended" }) }).result.current.composerGated).toBe(false);
    expect(setup({ history: history({ ptyManaged: false, supported: false, status: "ended" }) }).result.current.composerGated).toBe(false);
  });

  it("已被接替：只读，输入框禁用，去链尾切到接替它的会话", () => {
    const { result, deps } = setup({ history: history({ supersededBy: 9 }) });
    expect(result.current.supersededTo).toBe(9);
    expect(result.current.composerDisabled).toBe(true);
    act(() => result.current.goSuperseded());
    expect(deps.resetTo).toHaveBeenCalledWith(9);
  });

  it("同一条错误只显示一处：带出路的留给底部错误条，不带的才进门卡", () => {
    const ended = history({ ptyManaged: false, status: "ended" });
    expect(setup({ history: ended, sendError: "恢复失败" }).result.current.gateShowsError).toBe(true);
    const withExit = setup({ history: ended, sendError: "恢复失败", sendErrorExit: { retry: () => {} } }).result.current;
    expect(withExit.sendErrorHasExits).toBe(true);
    expect(withExit.gateShowsError).toBe(false);
    expect(setup({ history: ended, sendError: zh.chat.sendNeedsTakeover }).result.current.gateShowsError).toBe(false);
    expect(setup({ history: ended, dirGone: true }).result.current.gateShowsError).toBe(false);
  });

  it("agent 不在本机时 providerMissing；名单没到手不下结论", () => {
    expect(setup({ agents: [agent({ installed: false })] }).result.current.providerMissing).toBe(true);
    expect(setup({ agents: [] }).result.current.providerMissing).toBe(true);
    expect(setup({ agents: null }).result.current.providerMissing).toBe(false);
    expect(setup({ agents: [agent({})] }).result.current.providerMissing).toBe(false);
  });
});

describe("CLI 意外退出", () => {
  const ended = history({ ptyManaged: false, status: "ended" });

  it("已结束的会话问一次定格快照：意外退出就带上退出码和最后几行", async () => {
    api.managedTerminalSnapshot.mockResolvedValueOnce({ exited: true, exitUnexpected: true, exitCode: 2, exitTail: "a\nb\n\nc\nd\ne\n" });
    const { result } = setup({ history: ended });
    await waitFor(() => expect(result.current.crashShown).toEqual({ id: 3, code: 2, tail: "b\nc\nd\ne" }));
    expect(api.managedTerminalSnapshot).toHaveBeenCalledWith(3, Number.MAX_SAFE_INTEGER);
  });

  it("正常退出不显示；对话进程自己报了失败（acpFailure）也不显示", async () => {
    api.managedTerminalSnapshot.mockResolvedValueOnce({ exited: true, exitUnexpected: false, exitCode: 0 });
    const normal = setup({ history: ended });
    await waitFor(() => expect(api.managedTerminalSnapshot).toHaveBeenCalled());
    expect(normal.result.current.crashShown).toBeNull();
    cleanup();
    api.managedTerminalSnapshot.mockResolvedValueOnce({ exited: true, exitUnexpected: true, exitCode: 1, exitTail: "" });
    const acp = setup({ history: { ...ended, acpFailure: { message: "boom" } } as unknown as ChatHistory });
    await waitFor(() => expect(api.managedTerminalSnapshot).toHaveBeenCalledTimes(2));
    await act(async () => {});
    expect(acp.result.current.crashShown).toBeNull();
  });

  it("外部占用、目录已删、能对话的会话不去问快照", () => {
    setup({ history: history({ ptyManaged: false }), externalRunning: true });
    setup({ dirGone: true });
    setup();
    expect(api.managedTerminalSnapshot).not.toHaveBeenCalled();
  });
});

describe("/clear 换代跟随", () => {
  it("冷打开就带 supersededBy 不跳；正开着时由空变有才跳到新段", () => {
    const { rerender, deps } = setup({ history: history({ supersededBy: 8 }) });
    expect(deps.resetTo).not.toHaveBeenCalled();
    rerender({ ...deps, history: history({ supersededBy: null }) });
    rerender({ ...deps, history: history({ supersededBy: 11 }) });
    expect(deps.resetTo).toHaveBeenCalledWith(11);
  });

  it("换了会话重新记起点", () => {
    const { rerender, deps } = setup({ history: history() });
    rerender({ ...deps, sessionId: 4, history: history({ sessionId: 4, supersededBy: 12 }) });
    expect(deps.resetTo).not.toHaveBeenCalled();
  });
});

describe("门卡主按钮", () => {
  it("外部占用 → 接管；已停用 → 用官方 CLI 打开（拉起托管终端）；已结束 → 恢复", async () => {
    const external = setup({ history: history({ ptyManaged: false }), externalRunning: true });
    act(() => external.result.current.gateAction());
    expect(external.deps.takeoverAndRetry).toHaveBeenCalledTimes(1);
    expect(external.deps.withSendGuard).not.toHaveBeenCalled();
    const retired = setup({ history: history({ ptyManaged: false }), externalRunning: true, retiredManaged: { resumable: true } as never });
    act(() => retired.result.current.gateAction());
    expect(retired.deps.takeoverAndRetry).not.toHaveBeenCalled();
    expect(retired.deps.withSendGuard).toHaveBeenCalledTimes(1);
    const ended = setup({ history: history({ ptyManaged: false, status: "ended" }) });
    act(() => ended.result.current.gateAction());
    expect(ended.deps.withSendGuard).toHaveBeenCalledTimes(1);
    await expect((ended.deps.withSendGuard as ReturnType<typeof vi.fn>).mock.results[0].value).resolves.toBe(true);
  });
});

describe("目录已删", () => {
  it("在原项目里继续：后端改目录 → 重读 → 终端会话就地恢复", async () => {
    api.continueInOrigin.mockResolvedValueOnce("ok");
    const { result, deps } = setup({ dirGone: true, dirGoneOrigin: "C:/proj/main", history: history({ originContinue: true }) });
    expect(result.current.dirGoneContinue).toBe(true);
    expect(result.current.dirGoneOriginName).toBe("main");
    await act(() => result.current.runContinueInOrigin());
    expect(api.continueInOrigin).toHaveBeenCalledWith(3);
    expect(deps.refresh).toHaveBeenCalled();
    expect(deps.withSendGuard).toHaveBeenCalledTimes(1);
    expect(result.current.continuingInOrigin).toBe(false);
  });

  it("对话会话不用拉终端；人已切走也不拉", async () => {
    api.continueInOrigin.mockResolvedValue("ok");
    const chat = setup({ dirGone: true, dirGoneOrigin: "C:/p", history: history({ acp: true } as Partial<ChatHistory>) });
    await act(() => chat.result.current.runContinueInOrigin());
    expect(chat.deps.withSendGuard).not.toHaveBeenCalled();
    const away = setup({ dirGone: true, dirGoneOrigin: "C:/p" });
    away.deps.activeSessionRef.current = 99;
    await act(() => away.result.current.runContinueInOrigin());
    expect(away.deps.withSendGuard).not.toHaveBeenCalled();
  });

  it("失败把原因写在门卡上；换会话清掉", async () => {
    api.continueInOrigin.mockRejectedValueOnce(new Error("no origin"));
    const { result, rerender, deps } = setup({ dirGone: true, dirGoneOrigin: "C:/p" });
    await act(() => result.current.runContinueInOrigin());
    expect(result.current.originContinueError).not.toBe("");
    rerender({ ...deps, sessionId: 5 });
    expect(result.current.originContinueError).toBe("");
  });

  it("新开会话预填原项目与 agent", () => {
    const { result } = setup({ dirGone: true, dirGoneOrigin: "C:/p" });
    act(() => result.current.openNewInOrigin());
    expect(api.openNewSessionWindow).toHaveBeenCalledWith({ cwd: "C:/p", provider: "claude" });
  });
});

describe("换通道", () => {
  it("在终端中继续：按终端当前行列原地换；失败报错", async () => {
    api.continueInTerminal.mockResolvedValueOnce(undefined);
    const { result, deps } = setup();
    await act(() => result.current.forkToTerminal());
    expect(api.continueInTerminal).toHaveBeenCalledWith(3, 120, 40);
    expect(deps.setSendError).toHaveBeenCalledWith("");
    api.continueInTerminal.mockRejectedValueOnce(new Error("x"));
    await act(() => result.current.forkToTerminal());
    expect(deps.setSendError).toHaveBeenLastCalledWith(expect.stringMatching(/./));
    expect(result.current.forkingToTerminal).toBe(false);
  });

  it("在对话中继续：先给「正在转成对话」，成功收起、失败换成原因", async () => {
    api.continueInChat.mockResolvedValueOnce(undefined);
    const { result, deps } = setup();
    expect(result.current.supportsChat).toBe(true);
    await act(() => result.current.runContinueInChat());
    expect(deps.setCopyNotice).toHaveBeenNthCalledWith(1, { text: zh.chat.continuingInChat, long: true });
    expect(deps.setCopyNotice).toHaveBeenNthCalledWith(2, null);
    api.continueInChat.mockRejectedValueOnce(new Error("x"));
    await act(() => result.current.runContinueInChat());
    expect(deps.setCopyNotice).toHaveBeenLastCalledWith({ text: expect.stringMatching(/./), long: true });
    expect(result.current.continuingInChat).toBe(false);
  });

  it("临时 id 上两个都不动；agent 没有对话界面时不给「在对话中继续」", async () => {
    const temp = setup({ sessionId: -1 });
    await act(() => temp.result.current.forkToTerminal());
    await act(() => temp.result.current.runContinueInChat());
    expect(api.continueInTerminal).not.toHaveBeenCalled();
    expect(api.continueInChat).not.toHaveBeenCalled();
    expect(setup({ agents: [agent({ supports_chat_ui: false })] }).result.current.supportsChat).toBe(false);
  });
});

describe("门卡渲染", () => {
  function renderGate(overrides: Partial<Deps> = {}, props: Partial<Parameters<typeof ComposeGate>[0]> = {}) {
    const { result } = setup(overrides);
    const gates = result.current;
    return render(<ComposeGate
      gates={gates}
      superseded={gates.supersededTo != null ? <SupersededGate onGo={gates.goSuperseded} /> : null}
      dirGone={<DirGoneGate gates={gates} />}
      hasHistory
      sendError={overrides.sendError ?? ""}
      sending={false}
      provider="claude"
      resumePicker={<span data-testid="picker" />}
      {...props}
    />);
  }

  it("能对话的会话什么都不渲染", () => {
    expect(renderGate().container.innerHTML).toBe("");
  });

  it("已结束：说明 + 恢复按钮 + 权限改选；恢复失败的原因就地可见，agent 没装给去安装", () => {
    renderGate({ history: history({ ptyManaged: false, status: "ended" }), sendError: "恢复失败", agents: [] });
    expect(screen.getByText(zh.chat.composerGateEnded)).toBeTruthy();
    expect(screen.getByRole("alert").textContent).toBe("恢复失败");
    expect(screen.getByTestId("picker")).toBeTruthy();
    fireEvent.click(screen.getByTestId("chat-gate-install-agent"));
    expect(nav.openAgentSettings).toHaveBeenCalledWith("claude");
    expect(screen.getByRole("button", { name: zh.chat.resumeSession }).className).toBe("chat-send-takeover");
  });

  it("手机上不给去安装（没有设置窗）", () => {
    remote.on = true;
    renderGate({ history: history({ ptyManaged: false, status: "ended" }), sendError: "恢复失败", agents: [] });
    expect(screen.queryByTestId("chat-gate-install-agent")).toBeNull();
  });

  it("外部占用：说明即「先接管」，按钮是接管", () => {
    const { container } = renderGate({ history: history({ ptyManaged: false }), externalRunning: true });
    expect(container.querySelector(".chat-compose-gate > span")?.textContent).toBe(zh.chat.sendNeedsTakeover);
    expect(screen.getByRole("button", { name: zh.chat.terminalTakeover })).toBeTruthy();
  });

  it("意外退出：退出码 + 最后几行输出", async () => {
    api.managedTerminalSnapshot.mockResolvedValue({ exited: true, exitUnexpected: true, exitCode: 137, exitTail: "Killed" });
    const { result } = setup({ history: history({ ptyManaged: false, status: "ended" }) });
    await waitFor(() => expect(result.current.crashShown).not.toBeNull());
    render(<ComposeGate gates={result.current} superseded={null} dirGone={null} hasHistory sendError="" sending={false} provider="claude" resumePicker={null} />);
    expect(screen.getByText(zh.chat.agentCrashed(137))).toBeTruthy();
    expect(document.querySelector(".chat-compose-gate-tail")?.textContent).toBe("Killed");
  });

  it("已停用：能恢复的给「用官方 CLI 打开」（中性按钮），没绑定过原生 id 的只留说明", () => {
    renderGate({ history: history({ ptyManaged: false }), retiredManaged: { resumable: true } as never });
    expect(screen.getByText(zh.chat.managedRetired)).toBeTruthy();
    expect(screen.getByRole("button", { name: zh.chat.managedRetiredOpenCli }).className).toBe("sbtn");
    cleanup();
    renderGate({ history: history({ ptyManaged: false }), retiredManaged: { resumable: false } as never });
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("恢复进行中主按钮 aria-disabled，点了不重复触发", () => {
    const { result } = setup({ history: history({ ptyManaged: false, status: "ended" }) });
    const gates = { ...result.current, gateAction: vi.fn() };
    render(<ComposeGate gates={gates} superseded={null} dirGone={null} hasHistory sendError="" sending provider="claude" resumePicker={null} />);
    const button = screen.getByRole("button", { name: zh.chat.resumeSession });
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    expect(gates.gateAction).not.toHaveBeenCalled();
  });

  it("已被接替优先于别的门卡；去链尾", () => {
    const { deps } = (() => {
      const s = setup({ history: history({ ptyManaged: false, status: "ended", supersededBy: 21 }) });
      const gates = s.result.current;
      render(<ComposeGate gates={gates} superseded={<SupersededGate onGo={gates.goSuperseded} />} dirGone={null} hasHistory sendError="" sending={false} provider="claude" resumePicker={null} />);
      return s;
    })();
    expect(screen.queryByText(zh.chat.composerGateEnded)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: zh.chat.supersededGo }));
    expect(deps.resetTo).toHaveBeenCalledWith(21);
  });

  it("目录已删：能续时主按钮是「在原项目里继续」，次按钮新开会话；续不上只给新开会话", () => {
    renderGate({ dirGone: true, dirGoneOrigin: "C:/proj/main", history: history({ originContinue: true }) });
    expect(screen.getByText(zh.chat.dirGoneContinueBanner("main"))).toBeTruthy();
    expect(screen.getByTestId("dir-gone-continue").textContent).toBe(zh.chat.dirGoneContinueIn("main"));
    fireEvent.click(screen.getByRole("button", { name: zh.chat.dirGoneNew }));
    expect(api.openNewSessionWindow).toHaveBeenCalledWith({ cwd: "C:/proj/main", provider: "claude" });
    cleanup();
    renderGate({ dirGone: true, dirGoneOrigin: "C:/proj/main" });
    expect(screen.getByText(zh.chat.dirGoneBanner)).toBeTruthy();
    expect(screen.queryByTestId("dir-gone-continue")).toBeNull();
    expect(screen.getByRole("button", { name: zh.chat.dirGoneNewIn("main") })).toBeTruthy();
  });

  it("目录已删但会话还没读到时不渲染那张卡", () => {
    const { result } = setup({ dirGone: true });
    const { container } = render(<ComposeGate gates={result.current} superseded={null} dirGone={<DirGoneGate gates={result.current} />} hasHistory={false} sendError="" sending={false} provider="claude" resumePicker={null} />);
    expect(container.innerHTML).toBe("");
  });
});
