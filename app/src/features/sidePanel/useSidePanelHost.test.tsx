// 面板宿主（useSidePanelHost）：快捷键开关面板 / 切页签、手机不注册快捷键、信息栏开关持久化、
// 页面盖住时收起、Lead 任务只在用得着时取。后端调用换成桩，usePanel / useSessionChanges 等用真的。
import { act, cleanup, fireEvent, render, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { GitDiffSummaryDto } from "../../api";

const remote = vi.hoisted(() => ({ on: false }));
vi.mock("../../remoteMode", async (importActual) => ({
  ...(await importActual<typeof import("../../remoteMode")>()),
  remoteUi: () => remote.on,
}));
const api = vi.hoisted(() => ({
  getGitDiffSummary: vi.fn(),
  getGitChangesOverview: vi.fn(),
  leadTaskSnapshot: vi.fn(),
}));
vi.mock("../../api", async (importActual) => ({
  ...(await importActual<typeof import("../../api")>()),
  getGitDiffSummary: api.getGitDiffSummary,
  getGitChangesOverview: api.getGitChangesOverview,
  leadTaskSnapshot: api.leadTaskSnapshot,
  listShellTerminals: () => Promise.resolve([]),
  listBrowserPanes: () => Promise.resolve([]),
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}) }));
vi.mock("../../views/chat/SidePanel", () => ({ SidePanel: () => <div data-testid="side-panel" /> }));
// 手机面板换成同样 memo 过的计数桩：只看 SidePanelHost 传进去的 props 稳不稳，不渲染真实文件树。
const remotePanelRenders = vi.hoisted(() => ({ count: 0 }));
vi.mock("./RemotePanel", async () => {
  const { memo } = await import("react");
  return {
    RemotePanel: memo(function RemotePanelStub() {
      remotePanelRenders.count += 1;
      return <div data-testid="remote-panel" />;
    }),
  };
});

const { useSidePanelHost } = await import("./useSidePanelHost");
const { SidePanelHost } = await import("./SidePanelHost");
const { useSessionLead } = await import("../lead/useSessionLead");
const { SESSION_INFO_KEY } = await import("./useSessionInfoToggle");
const { EMPTY_PANEL } = await import("../../views/chat/panelTabs");

type Deps = Parameters<typeof useSidePanelHost>[0];
const CWD = "C:\\repo";
const repoSummary: GitDiffSummaryDto = { gitAvailable: true, isRepo: true, branch: "main", ahead: null, behind: null, files: [] };
const notRepo: GitDiffSummaryDto = { ...repoSummary, isRepo: false, branch: null };

const base: Deps = {
  sessionId: 1,
  cwd: CWD,
  liveCwd: CWD,
  sessionEnded: false,
  dirGone: false,
  setSendError: () => {},
  journalSteps: null,
  journalList: null,
  items: [],
  chatShown: false,
  ccSessionId: "cc-1",
  settingsOpen: false,
  pageCovered: false,
  compact: false,
  onMention: () => {},
  onInsertPrompt: () => {},
};

const press = (code: string, mods: { shift?: boolean; ctrl?: boolean } = {}) =>
  act(() => { fireEvent.keyDown(window, { code, ctrlKey: mods.ctrl ?? true, shiftKey: mods.shift ?? false }); });

function stubWide(wide: boolean) {
  window.matchMedia = ((query: string) => ({
    matches: wide, media: query, onchange: null,
    addEventListener: () => {}, removeEventListener: () => {}, addListener: () => {}, removeListener: () => {}, dispatchEvent: () => false,
  })) as unknown as typeof window.matchMedia;
}

beforeEach(() => {
  remote.on = false;
  api.getGitDiffSummary.mockResolvedValue(repoSummary);
  api.getGitChangesOverview.mockResolvedValue([]);
  api.leadTaskSnapshot.mockResolvedValue(null);
});
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  localStorage.clear();
  delete (window as { matchMedia?: unknown }).matchMedia;
});

describe("面板快捷键", () => {
  it("Ctrl+Shift+E 开「文件」、Ctrl+Shift+G 开「更改」、Ctrl+Tab 轮换、Ctrl+W 关当前、Ctrl+Shift+B 开合", async () => {
    const { result } = renderHook((deps: Deps) => useSidePanelHost(deps), { initialProps: base });
    // Ctrl+Shift+G 要等摘要回来认出是仓库才响应（按下那一刻读 isRepoRef）。
    await waitFor(() => expect(result.current.effectiveSummary?.isRepo).toBe(true));
    press("KeyE", { shift: true });
    expect(result.current.panelState.visible).toBe(true);
    expect(result.current.panel.active?.type).toBe("files");
    press("KeyG", { shift: true });
    expect(result.current.panel.active?.type).toBe("diff");
    press("Tab");
    expect(result.current.panel.active?.type).toBe("files");
    press("Tab", { shift: true });
    expect(result.current.panel.active?.type).toBe("diff");
    press("KeyW");
    // 关页签要先问一句面板终端里有没有程序在跑（异步）。
    await waitFor(() => expect(result.current.panelState.tabs.map((tab) => tab.type)).toEqual(["files"]));
    press("KeyB", { shift: true });
    expect(result.current.panelState.visible).toBe(false);
    press("KeyB", { shift: true });
    expect(result.current.panelState.visible).toBe(true);
  });

  it("不是仓库时 Ctrl+Shift+G 不开「更改」；设置页开着时快捷键都不响应", async () => {
    api.getGitDiffSummary.mockResolvedValue(notRepo);
    const { result, rerender } = renderHook((deps: Deps) => useSidePanelHost(deps), { initialProps: base });
    await waitFor(() => expect(api.getGitDiffSummary).toHaveBeenCalled());
    await act(async () => { await Promise.resolve(); });
    press("KeyG", { shift: true });
    expect(result.current.panelState.visible).toBe(false);
    rerender({ ...base, settingsOpen: true });
    press("KeyE", { shift: true });
    expect(result.current.panelState.visible).toBe(false);
  });

  it("命令面板的面板命令与快捷键调同一组动作，不认得的返回 false", () => {
    const { result } = renderHook(() => useSidePanelHost(base));
    let handled = false;
    act(() => { handled = result.current.runPanelCommand("panel-files"); });
    expect(handled).toBe(true);
    expect(result.current.panel.active?.type).toBe("files");
    expect(result.current.runPanelCommand("new-session")).toBe(false);
  });

  it("手机远程不注册面板快捷键，也不给 reveal 与 Lead 页签", () => {
    remote.on = true;
    const { result } = renderHook(() => useSidePanelHost(base));
    press("KeyB", { shift: true });
    press("KeyE", { shift: true });
    expect(result.current.panelState).toEqual(EMPTY_PANEL);
    expect(result.current.revealChange).toBeNull();
    expect(result.current.revealFile).toBeNull();
    expect(result.current.lead.leadTab).toBeNull();
    expect(result.current.panelModel.onMention).toBeNull();
    expect(result.current.panelModel.lead).toBeNull();
    expect(result.current.titleBar.info).toBeNull();
  });
});

describe("页面盖住", () => {
  it("新建页 / 管理页 / 设置页盖住时 shownPanelState 收起，原状态不动，停靠宽度也让出来", () => {
    const { result, rerender } = renderHook((deps: Deps) => useSidePanelHost(deps), { initialProps: base });
    act(() => result.current.panelActions.openFiles());
    expect(result.current.shownPanelState.visible).toBe(true);
    expect(result.current.dockedPanelWidth).toBe(result.current.diffResize.width);
    rerender({ ...base, pageCovered: true });
    expect(result.current.panelState.visible).toBe(true);
    expect(result.current.shownPanelState.visible).toBe(false);
    expect(result.current.dockedPanelWidth).toBeNull();
    expect(result.current.diffMax).toBe(false);
  });
});

describe("会话信息栏", () => {
  it("够宽时开关停靠信息栏并持久化，下一次挂载读回来", () => {
    stubWide(true);
    const first = renderHook(() => useSidePanelHost(base));
    expect(first.result.current.info.open).toBe(true);
    expect(first.result.current.titleBar.info?.open).toBe(true);
    act(() => first.result.current.titleBar.info!.onToggle());
    expect(first.result.current.info.open).toBe(false);
    expect(localStorage.getItem(SESSION_INFO_KEY)).toBe("0");
    first.unmount();
    const second = renderHook(() => useSidePanelHost(base));
    expect(second.result.current.info.open).toBe(false);
  });

  it("窄窗是浮层，开关不写存储；面板开着时标题栏不给信息栏按钮", () => {
    stubWide(false);
    const { result } = renderHook(() => useSidePanelHost(base));
    expect(result.current.info.open).toBe(false);
    act(() => result.current.info.toggleInfo());
    expect(result.current.info.open).toBe(true);
    expect(localStorage.getItem(SESSION_INFO_KEY)).toBeNull();
    act(() => result.current.panelActions.openFiles());
    expect(result.current.titleBar.info).toBeNull();
  });

  it("宿主组件：面板收起时渲染信息栏，页面盖住时不渲染", () => {
    stubWide(true);
    function Harness(deps: Deps) {
      const host = useSidePanelHost(deps);
      return <SidePanelHost host={host} width={host.diffResize.width} sessionPrUrls={[]} />;
    }
    const { container, rerender } = render(<Harness {...base} />);
    expect(container.querySelector(".session-info")).not.toBeNull();
    rerender(<Harness {...base} pageCovered />);
    expect(container.querySelector(".session-info")).toBeNull();
  });
});

describe("手机面板不随输入框重渲染", () => {
  // 手机上每打一个字 ChatWindow 都重渲染；RemotePanel 是 memo 的，props 里只要有一个每次新建的函数，
  // 面板里上千行的文件树就要整棵重新比对。
  it("父组件重渲染、面板状态没变时 RemotePanel 不重渲染", async () => {
    remote.on = true;
    let openFiles: (() => void) | null = null;
    const PRS: string[] = [];
    function Harness({ draft, ...deps }: Deps & { draft: string }) {
      const host = useSidePanelHost(deps);
      openFiles = host.panelActions.openFiles;
      return <><span data-testid="draft">{draft}</span><SidePanelHost host={host} width={host.diffResize.width} sessionPrUrls={PRS} /></>;
    }
    const view = render(<Harness {...base} draft="" />);
    act(() => openFiles!());
    await view.findByTestId("remote-panel");
    // 等摘要等异步结果落定，之后只剩「打字」带来的重渲染。
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 20)); });
    const before = remotePanelRenders.count;
    view.rerender(<Harness {...base} draft="a" />);
    view.rerender(<Harness {...base} draft="ab" />);
    view.rerender(<Harness {...base} draft="abc" />);
    expect(view.getByTestId("draft").textContent).toBe("abc");
    expect(remotePanelRenders.count).toBe(before);
  });
});

describe("useSessionLead", () => {
  const leadBase = {
    sessionId: 1, cwd: CWD, ccSessionId: "cc-1", chatShown: false, panelState: EMPTY_PANEL, panelVisible: false, openLeadTab: () => {},
  };

  it("对话视图不显示、面板里也没开 Lead 页签时不取", async () => {
    renderHook(() => useSessionLead(leadBase));
    await act(async () => { await Promise.resolve(); });
    expect(api.leadTaskSnapshot).not.toHaveBeenCalled();
  });

  it("对话视图显示时取一次；会话 0 不取", async () => {
    const { rerender } = renderHook((props: typeof leadBase) => useSessionLead(props), { initialProps: { ...leadBase, sessionId: 0, chatShown: true } });
    await act(async () => { await Promise.resolve(); });
    expect(api.leadTaskSnapshot).not.toHaveBeenCalled();
    rerender({ ...leadBase, chatShown: true });
    await waitFor(() => expect(api.leadTaskSnapshot).toHaveBeenCalledWith(CWD, "cc-1"));
  });

  it("面板里开着 Lead 页签时即使在终端视图也取，并给出页签状态", async () => {
    const panelState = { ...EMPTY_PANEL, tabs: [{ key: "l", type: "lead" as const }], active: "l", visible: true };
    const { result } = renderHook(() => useSessionLead({ ...leadBase, panelState, panelVisible: true }));
    await waitFor(() => expect(api.leadTaskSnapshot).toHaveBeenCalledWith(CWD, "cc-1"));
    expect(result.current.leadTab).toMatchObject({ open: true, shown: true });
  });
});
