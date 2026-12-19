// 标题栏会话操作（useSessionTitleActions）：窗口标题、结束会话、归档的并发保护与回滚、置顶、重命名、
// 复制到其他引擎、恢复命令、分叉、给标题栏 / 标题菜单的入口条件。后端调用换成桩。
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AgentDescriptor, ChatHistory, ChatUi, SessionTone } from "../../api";
import { zh } from "../../i18n/zh";

const remote = vi.hoisted(() => ({ on: false }));
vi.mock("../../remoteMode", async (importActual) => ({
  ...(await importActual<typeof import("../../remoteMode")>()),
  remoteUi: () => remote.on,
}));
const api = vi.hoisted(() => ({
  confirmStopSession: vi.fn(),
  copySessionToProvider: vi.fn(),
  forkChatSession: vi.fn(),
  forkSession: vi.fn(),
  getLiveSessionsPage: vi.fn(),
  renameSession: vi.fn(),
  setArchived: vi.fn(),
  tone: "waiting" as SessionTone,
}));
vi.mock("../../api", async (importActual) => ({
  ...(await importActual<typeof import("../../api")>()),
  confirmStopSession: api.confirmStopSession,
  copySessionToProvider: api.copySessionToProvider,
  forkChatSession: api.forkChatSession,
  forkSession: api.forkSession,
  getLiveSessionsPage: api.getLiveSessionsPage,
  renameSession: api.renameSession,
  setArchived: api.setArchived,
  // 「标记完成要不要先确认」按 historyTone 判，这里直接给。
  historyTone: () => api.tone,
}));
const confirm = vi.hoisted(() => ({ appConfirm: vi.fn() }));
vi.mock("../../confirm", async (importActual) => ({
  ...(await importActual<typeof import("../../confirm")>()),
  appConfirm: confirm.appConfirm,
}));
const win = vi.hoisted(() => ({ setTitle: vi.fn() }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ setTitle: win.setTitle }) }));
const clipboard = vi.hoisted(() => ({ copyPlainText: vi.fn() }));
vi.mock("../../views/chat/clipboard", async (importActual) => ({
  ...(await importActual<typeof import("../../views/chat/clipboard")>()),
  copyPlainText: clipboard.copyPlainText,
}));

const { useSessionTitleActions } = await import("./useSessionTitleActions");
type Deps = Parameters<typeof useSessionTitleActions>[0];

const history = (fields: Partial<ChatHistory> = {}): ChatHistory => ({
  sessionId: 1,
  title: "修登录",
  cwd: "C:\\repo",
  ccSessionId: "cc-1",
  provider: "claude",
  archived: false,
  endable: true,
  connected: false,
  ...fields,
} as ChatHistory);

function setup(overrides: Partial<Deps> = {}) {
  let current: ChatHistory | null = overrides.history ?? history();
  const deps: Deps = {
    sessionId: 1,
    history: current,
    setHistory: vi.fn((next) => {
      current = typeof next === "function" ? next(current) : next;
    }),
    t: zh,
    sessionWideTone: "waiting",
    tone: "waiting",
    chatUi: null,
    chatPage: false,
    canFork: true,
    dirGone: false,
    sending: false,
    setSending: vi.fn(),
    setSendError: vi.fn(),
    setCopyNotice: vi.fn(),
    resetTo: vi.fn(),
    activeSessionRef: { current: 1 },
    sidebarOrderRef: { current: [] },
    handoffRef: { current: null },
    abandonFirstPrompt: vi.fn(),
    closeModelMenus: vi.fn(),
    terminalGridRef: { current: () => ({ cols: 120, rows: 40 }) },
    timelineItems: [],
    journalList: null,
    provider: "claude",
    agents: null,
    ...overrides,
  };
  const hook = renderHook((props: Deps) => useSessionTitleActions(props), { initialProps: deps });
  return { deps, hook, history: () => current };
}

beforeEach(() => {
  remote.on = false;
  api.tone = "waiting";
  for (const fn of [api.confirmStopSession, api.copySessionToProvider, api.forkChatSession, api.forkSession, api.getLiveSessionsPage, api.renameSession, api.setArchived]) fn.mockReset();
  api.setArchived.mockResolvedValue(undefined);
  api.renameSession.mockResolvedValue(undefined);
  api.getLiveSessionsPage.mockResolvedValue({ items: [] });
  confirm.appConfirm.mockReset().mockResolvedValue(true);
  win.setTitle.mockReset().mockResolvedValue(undefined);
  clipboard.copyPlainText.mockReset().mockResolvedValue(true);
});
afterEach(cleanup);

describe("窗口标题", () => {
  it("在跑加 ▶、等待加 ●、离线不加；没标题用通用名", () => {
    const { hook, deps } = setup({ sessionWideTone: "running" });
    expect(win.setTitle).toHaveBeenLastCalledWith("▶ 修登录 · Meowo");
    hook.rerender({ ...deps, sessionWideTone: "offline", tone: "pending" });
    expect(win.setTitle).toHaveBeenLastCalledWith("● 修登录 · Meowo");
    hook.rerender({ ...deps, sessionWideTone: "offline", tone: "offline", history: null });
    expect(win.setTitle).toHaveBeenLastCalledWith(`${zh.chat.title} · Meowo`);
  });
});

describe("结束会话", () => {
  it("确认后 busy，结束完复位；进行中标题栏按钮带 busy", async () => {
    let finish: () => void = () => {};
    api.confirmStopSession.mockImplementation((_id: number, _text: unknown, onConfirmed: () => void) => {
      onConfirmed();
      return new Promise<boolean>((resolve) => { finish = () => resolve(true); });
    });
    const { hook } = setup();
    let done: Promise<void> = Promise.resolve();
    act(() => { done = hook.result.current.endSession(); });
    expect(api.confirmStopSession).toHaveBeenCalledWith(1, { title: zh.chat.endSession, message: zh.chat.endSessionConfirm }, expect.any(Function));
    expect(hook.result.current.endingSession).toBe(true);
    expect(hook.result.current.titleBar.end?.busy).toBe(true);
    await act(async () => { finish(); await done; });
    expect(hook.result.current.endingSession).toBe(false);
  });

  it("失败报错并复位", async () => {
    api.confirmStopSession.mockRejectedValue("boom");
    const { hook, deps } = setup();
    await act(async () => { await hook.result.current.endSession(); });
    expect(deps.setSendError).toHaveBeenCalledWith(expect.stringContaining("boom"));
    expect(hook.result.current.endingSession).toBe(false);
  });

  it("后端不给 endable 时标题栏不给结束按钮", () => {
    const { hook } = setup({ history: history({ endable: false }) });
    expect(hook.result.current.titleBar.end).toBeNull();
  });
});

describe("归档（标记完成）", () => {
  it("乐观翻转、按侧栏顺序跳下一条、归档中重复点击不重复调用", async () => {
    let release: () => void = () => {};
    api.setArchived.mockImplementation(() => new Promise<void>((resolve) => { release = resolve; }));
    const { hook, deps, history: read } = setup({ sidebarOrderRef: { current: [1, 2] } });
    let first: Promise<void> = Promise.resolve();
    await act(async () => { first = hook.result.current.toggleArchived(); });
    expect(read()?.archived).toBe(true);
    expect(deps.resetTo).toHaveBeenCalledWith(2);
    expect(hook.result.current.archiving).toBe(true);
    expect(hook.result.current.titleBar.archive?.busy).toBe(true);
    await act(async () => { await hook.result.current.toggleArchived(); });
    expect(api.setArchived).toHaveBeenCalledTimes(1);
    await act(async () => { release(); await first; });
    expect(hook.result.current.archiving).toBe(false);
  });

  it("归档失败：还在这条会话上就回滚并报错", async () => {
    api.setArchived.mockRejectedValue("nope");
    const { hook, deps, history: read } = setup();
    await act(async () => { await hook.result.current.toggleArchived(); });
    expect(read()?.archived).toBe(false);
    expect(deps.setSendError).toHaveBeenCalledWith(expect.stringContaining("nope"));
    expect(hook.result.current.archiving).toBe(false);
  });

  it("归档失败但人已切走：不回滚别的会话", async () => {
    api.setArchived.mockRejectedValue("nope");
    const activeSessionRef = { current: 1 };
    const { hook, history: read } = setup({ activeSessionRef, resetTo: vi.fn(() => { activeSessionRef.current = 2; }), sidebarOrderRef: { current: [1, 2] } });
    await act(async () => { await hook.result.current.toggleArchived(); });
    expect(read()?.archived).toBe(true);
  });

  it("恢复进行中：写 false；失败回滚并报错", async () => {
    api.setArchived.mockRejectedValue("nope");
    const { hook, deps, history: read } = setup({ history: history({ archived: true }) });
    await act(async () => { await hook.result.current.toggleArchived(); });
    expect(api.setArchived).toHaveBeenCalledWith(1, false);
    expect(read()?.archived).toBe(true);
    expect(deps.setSendError).toHaveBeenCalledWith(expect.stringContaining("nope"));
  });

  it("Agent 在干活时先确认，取消就什么都不做", async () => {
    api.tone = "running";
    confirm.appConfirm.mockResolvedValue(false);
    const { hook, deps } = setup();
    await act(async () => { await hook.result.current.toggleArchived(); });
    expect(confirm.appConfirm).toHaveBeenCalledTimes(1);
    expect(api.setArchived).not.toHaveBeenCalled();
    expect(deps.setHistory).not.toHaveBeenCalled();
  });

  it("已归档、会话 0 时标题栏不给归档按钮；目录已删的已归档会话不能放回", () => {
    expect(setup({ history: history({ archived: true }) }).hook.result.current.titleBar.archive).toBeNull();
    cleanup();
    expect(setup({ sessionId: 0 }).hook.result.current.titleBar.archive).toBeNull();
    cleanup();
    const gone = setup({ history: history({ archived: true }), dirGone: true });
    expect(gone.hook.result.current.titleMenu.archiveDisabledReason).toBe(zh.chat.dirGoneNoReopen);
  });
});

describe("重命名与置顶", () => {
  it("重命名：开关弹层，提交按 cc_session_id 调后端", async () => {
    const { hook } = setup();
    expect(hook.result.current.renaming).toBe(false);
    act(() => hook.result.current.titleMenu.onRename());
    expect(hook.result.current.renaming).toBe(true);
    await act(async () => { await hook.result.current.renameSession("新标题"); });
    expect(api.renameSession).toHaveBeenCalledWith("C:\\repo", "cc-1", "新标题", "claude");
    act(() => hook.result.current.closeRename());
    expect(hook.result.current.renaming).toBe(false);
  });

  it("置顶按 cc_session_id 翻转", () => {
    localStorage.clear();
    const { hook } = setup();
    expect(hook.result.current.titleMenu.starred).toBe(false);
    act(() => hook.result.current.titleMenu.onToggleStar());
    expect(hook.result.current.titleMenu.starred).toBe(true);
    act(() => hook.result.current.titleMenu.onToggleStar());
    expect(hook.result.current.titleMenu.starred).toBe(false);
  });
});

describe("复制到其他引擎与分叉", () => {
  const codex = { id: "codex" } as AgentDescriptor;

  it("复制到其他引擎：收菜单、记交接、切到临时会话；发送态前后复位", async () => {
    api.copySessionToProvider.mockResolvedValue({ handoffPath: "C:\\h.md", tempId: -5 });
    const { hook, deps } = setup();
    await act(async () => { await hook.result.current.startProviderCopy(codex, "gpt"); });
    expect(deps.closeModelMenus).toHaveBeenCalled();
    expect(api.copySessionToProvider).toHaveBeenCalledWith(1, "codex", { model: "gpt" });
    expect(deps.abandonFirstPrompt).toHaveBeenCalled();
    expect(deps.handoffRef.current).toMatchObject({ prompt: zh.chat.handoffPrompt("C:\\h.md"), failMessage: zh.chat.handoffInjectFailed, expectProvider: "codex", tempId: -5, realId: null });
    expect(deps.resetTo).toHaveBeenCalledWith(-5);
    expect(deps.setSending).toHaveBeenNthCalledWith(1, true);
    expect(deps.setSending).toHaveBeenLastCalledWith(false);
  });

  it.each(["copy", "fork"])("%s 返回前已经切到别的会话，不抢走新窗口或交接草稿", async (action) => {
    api.copySessionToProvider.mockResolvedValue({ handoffPath: "demo.md", tempId: -5 });
    api.forkChatSession.mockResolvedValue(-8);
    const { hook, deps } = setup({ chatPage: true });
    await act(async () => {
      const pending = action === "fork" ? hook.result.current.forkCurrent() : hook.result.current.startProviderCopy(codex);
      deps.activeSessionRef.current = 2;
      await pending;
    });
    expect(deps.resetTo).not.toHaveBeenCalled();
    expect(deps.abandonFirstPrompt).not.toHaveBeenCalled();
    expect(deps.handoffRef.current).toBeNull();
    expect(deps.setSending).not.toHaveBeenCalledWith(false);
  });

  it("复制失败报错，不切会话", async () => {
    api.copySessionToProvider.mockRejectedValue("bad");
    const { hook, deps } = setup();
    await act(async () => { await hook.result.current.startProviderCopy(codex); });
    expect(deps.setSendError).toHaveBeenLastCalledWith(expect.stringContaining("bad"));
    expect(deps.resetTo).not.toHaveBeenCalled();
    expect(deps.setSending).toHaveBeenLastCalledWith(false);
  });

  it("分叉：终端会话按当前网格起，对话会话走对话分叉；失败报错", async () => {
    api.forkSession.mockResolvedValue(-7);
    const terminal = setup();
    await act(async () => { await terminal.hook.result.current.forkCurrent(); });
    expect(api.forkSession).toHaveBeenCalledWith(1, 120, 40);
    expect(terminal.deps.resetTo).toHaveBeenCalledWith(-7);
    cleanup();

    api.forkChatSession.mockResolvedValue(-8);
    const chat = setup({ chatPage: true });
    await act(async () => { await chat.hook.result.current.forkCurrent(); });
    expect(chat.deps.resetTo).toHaveBeenCalledWith(-8);
    cleanup();

    api.forkSession.mockRejectedValue("fork-bad");
    const failed = setup();
    await act(async () => { await failed.hook.result.current.forkCurrent(); });
    expect(failed.deps.setSendError).toHaveBeenLastCalledWith(expect.stringContaining("fork-bad"));
  });

  it("分叉入口：不支持、会话 0、目录已删时不给；在跑或发送中置灰", () => {
    expect(setup({ canFork: false }).hook.result.current.titleMenu.onFork).toBeUndefined();
    cleanup();
    expect(setup({ dirGone: true }).hook.result.current.titleMenu.onFork).toBeUndefined();
    cleanup();
    expect(setup({ sessionId: 0 }).hook.result.current.titleMenu.onFork).toBeUndefined();
    cleanup();
    const running = setup({ tone: "running" });
    expect(running.hook.result.current.titleMenu.onFork).toBeTypeOf("function");
    expect(running.hook.result.current.titleMenu.forkDisabled).toBe(true);
    cleanup();
    expect(setup({ sending: true }).hook.result.current.titleMenu.forkDisabled).toBe(true);
  });
});

describe("复制恢复命令", () => {
  const chatUi = { resume_command: ["claude", "--resume"] } as unknown as ChatUi;

  it("带 cd 拼命令；会话还连着时换成提醒", async () => {
    const { hook, deps } = setup({ chatUi });
    expect(hook.result.current.resumeCommand).toBe('cd "C:\\repo"; claude --resume cc-1');
    await act(async () => { hook.result.current.titleMenu.onCopyResume?.(); });
    await waitFor(() => expect(deps.setCopyNotice).toHaveBeenCalledWith({ text: zh.chat.resumeCommandCopied }));
    cleanup();

    const live = setup({ chatUi, history: history({ connected: true }) });
    await act(async () => { live.hook.result.current.titleMenu.onCopyResume?.(); });
    await waitFor(() => expect(live.deps.setCopyNotice).toHaveBeenCalledWith({ text: zh.chat.resumeCommandCopiedLive, long: true }));
  });

  it("复制失败提示；手机、目录已删、没有恢复命令时不给入口", async () => {
    clipboard.copyPlainText.mockResolvedValue(false);
    const { hook, deps } = setup({ chatUi });
    await act(async () => { hook.result.current.titleMenu.onCopyResume?.(); });
    await waitFor(() => expect(deps.setCopyNotice).toHaveBeenCalledWith({ text: zh.chat.copyFailed }));
    cleanup();
    expect(setup({ chatUi, dirGone: true }).hook.result.current.titleMenu.onCopyResume).toBeUndefined();
    cleanup();
    expect(setup().hook.result.current.titleMenu.onCopyResume).toBeUndefined();
    cleanup();
    remote.on = true;
    expect(setup({ chatUi }).hook.result.current.titleMenu.onCopyResume).toBeUndefined();
  });
});

describe("导出", () => {
  it("没有内容时不给复制 / 导出入口", () => {
    const { hook } = setup();
    expect(hook.result.current.titleMenu.onCopyConversation).toBeUndefined();
    expect(hook.result.current.titleMenu.onExportConversation).toBeUndefined();
    expect(hook.result.current.titleMenu.onCopyFinalAnswer).toBeUndefined();
  });
});

describe("标题栏 PR", () => {
  it("标题栏回报的 PR 存下给命令面板用", () => {
    const { hook } = setup();
    expect(hook.result.current.titlePullRequest).toBeNull();
    const pr = { number: 3, url: "https://example.com/pr/3" } as NonNullable<ReturnType<typeof useSessionTitleActions>["titlePullRequest"]>;
    act(() => hook.result.current.titleBar.onPullRequest(pr));
    expect(hook.result.current.titlePullRequest).toBe(pr);
  });
});
