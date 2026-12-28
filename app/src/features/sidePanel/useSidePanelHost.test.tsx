// 面板宿主（useSidePanelHost）：快捷键开关面板 / 切页签、手机不注册快捷键、信息栏开关持久化、
// 页面盖住时收起、Lead 任务按当前会话取。后端调用换成桩，usePanel / useSessionChanges 等用真的。
import { act, cleanup, fireEvent, render, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { GitDiffSummaryDto } from "../../api";
import { __setWorkspacesForTest } from "../../workspaces";
import { ChatMarkdown } from "../../views/ChatMarkdown";
import { resetPathLinks } from "../../views/pathLinks";
import * as clipboard from "../../views/chat/clipboard";
import { ChatCwdContext } from "../../views/chat/chatCwd";
import { RevealFileContext } from "../../views/chat/panelReveal";

const remote = vi.hoisted(() => ({ on: false }));
vi.mock("../../remoteMode", async (importActual) => ({
  ...(await importActual<typeof import("../../remoteMode")>()),
  remoteUi: () => remote.on,
}));
const api = vi.hoisted(() => ({
  getGitDiffSummary: vi.fn(),
  getGitChangesOverview: vi.fn(),
  leadTaskSnapshot: vi.fn(),
  revealTerminalPath: vi.fn(),
  openChatFile: vi.fn(),
  canPreviewFile: vi.fn(),
  readImagePreview: vi.fn(),
  terminalPathsExist: vi.fn((_cwd: string, paths: string[]) => Promise.resolve(paths.map(() => true))),
}));
vi.mock("../../api", async (importActual) => ({
  ...(await importActual<typeof import("../../api")>()),
  getGitDiffSummary: api.getGitDiffSummary,
  getGitChangesOverview: api.getGitChangesOverview,
  leadTaskSnapshot: api.leadTaskSnapshot,
  revealTerminalPath: api.revealTerminalPath,
  openChatFile: api.openChatFile,
  canPreviewFile: api.canPreviewFile,
  terminalPathsExist: api.terminalPathsExist,
  readImagePreview: api.readImagePreview,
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
  tasks: null,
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
  api.revealTerminalPath.mockResolvedValue(undefined);
  api.openChatFile.mockImplementation(async (cwd: string, path: string) =>
    /^[A-Za-z]:/.test(path) ? path : cwd + "/" + path);
  api.canPreviewFile.mockResolvedValue(true);
});
afterEach(() => {
  cleanup();
  __setWorkspacesForTest([]);
  resetPathLinks();
  vi.restoreAllMocks();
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

  it("手机远程只给会话内文件预览，不给面板快捷键、改动跳转与 Lead 页签", () => {
    remote.on = true;
    const { result } = renderHook(() => useSidePanelHost({ ...base, compact: true }));
    press("KeyB", { shift: true });
    press("KeyE", { shift: true });
    expect(result.current.panelState).toEqual(EMPTY_PANEL);
    expect(result.current.revealChange).toBeNull();
    expect(result.current.revealFile?.inPanel("src/a.ts")).toBe(true);
    expect(result.current.revealFile?.inPanel("../other/x.png")).toBe(false);
    expect(result.current.lead.leadTab).toBeNull();
    expect(result.current.panelModel.onMention).toBeNull();
    expect(result.current.panelModel.lead).toBeNull();
    expect(result.current.titleBar.info).toBeNull();
  });
});

describe("对话里的文件链接", () => {
  const hub = "C:\\home\\.meowo\\workspaces\\demo";
  const workspace = { hub, name: "demo", dirs: [{ path: CWD, exists: true, isGit: false }], createdAt: 1, hidden: false };

  function Chat({ text, cwd = CWD, sessionId = 1 }: { text: string; cwd?: string; sessionId?: number }) {
    const host = useSidePanelHost({ ...base, cwd, liveCwd: cwd, sessionId, compact: remote.on });
    return (
      <ChatCwdContext.Provider value={cwd}>
        <RevealFileContext.Provider value={host.revealFile}><ChatMarkdown text={text} /></RevealFileContext.Provider>
        <SidePanelHost host={host} width={420} sessionPrUrls={[]} />
      </ChatCwdContext.Provider>
    );
  }

  it("手机点图片链接直接看大图，按会话授权读取挂载目录，不查电脑上的路径，不打开文件树", async () => {
    remote.on = true;
    __setWorkspacesForTest([workspace]);
    const src = "data:image/png;base64,AA==";
    api.readImagePreview.mockResolvedValue({ dataUrl: src, tooLarge: false });
    const view = render(<Chat cwd={hub} text="[查看页面效果](file:///C:/repo/target/card%20bin.PNG) [外部](D:/private.png)" />);
    expect(api.readImagePreview).not.toHaveBeenCalled();
    expect(view.getAllByRole("link")).toHaveLength(1);
    fireEvent.click(view.getByText("查看页面效果"));
    expect(await view.findByRole("dialog", { name: "card bin.PNG" })).toBeTruthy();
    await waitFor(() => expect(view.getByRole("img").getAttribute("src")).toBe(src));
    expect(api.readImagePreview).toHaveBeenCalledWith(CWD, "target/card bin.PNG", hub);
    expect(api.terminalPathsExist).not.toHaveBeenCalled();
    expect(api.openChatFile).not.toHaveBeenCalled();
    expect(api.canPreviewFile).not.toHaveBeenCalled();
    expect(api.revealTerminalPath).not.toHaveBeenCalled();
    expect(view.queryByTestId("remote-panel")).toBeNull();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(view.queryByRole("dialog")).toBeNull();
  });

  it("手机行内图片等待时能退出，迟到的响应不会盖住新会话，超限有提示", async () => {
    remote.on = true;
    let resolve!: (value: unknown) => void;
    api.readImagePreview.mockReturnValueOnce(new Promise((done) => { resolve = done; }))
      .mockResolvedValueOnce({ dataUrl: null, tooLarge: true });
    const text = "`target/card.png`";
    const view = render(<Chat text={text} />);
    fireEvent.click(view.getByRole("link"));
    expect(view.getByRole("status", { name: "图片加载中" })).toBeTruthy();
    view.rerender(<Chat text={text} sessionId={2} />);
    await act(async () => resolve({ dataUrl: "data:image/png;base64,AA==", tooLarge: false }));
    expect(view.queryByRole("dialog")).toBeNull();
    fireEvent.click(view.getByRole("link"));
    expect((await view.findByRole("alert")).textContent).toContain("图片太大");
  });

  it("手机点文本链接打开文件并保留行号，SVG 带行号查看源码，越界路径不发请求", async () => {
    remote.on = true;
    const { result } = renderHook(() => useSidePanelHost(base));
    await act(async () => result.current.revealFile!.open("../private.png", null));
    expect(result.current.panelState).toEqual(EMPTY_PANEL);
    for (const path of ["docs/help.md", "src/test.ts", "icon.svg"]) {
      await act(async () => result.current.revealFile!.open(path, 8));
      expect(result.current.panelState.reveal).toMatchObject({ tab: "files", path: "C:/repo/" + path, line: 8 });
    }
    expect(api.readImagePreview).not.toHaveBeenCalled();
    expect(api.revealTerminalPath).not.toHaveBeenCalled();
  });

  it("点项目外的截图直接打开，右键可以独立指定 Meowo 或系统文件管理器", async () => {
    const path = "D:/tmp/截图 1.png";
    const view = render(<Chat text="[新建页下拉框](file:///D:/tmp/截图%201.png)" />);
    const link = await view.findByRole("link");
    expect(api.openChatFile).not.toHaveBeenCalled();
    api.openChatFile.mockResolvedValueOnce(null);
    fireEvent.click(link);
    await waitFor(() => expect(api.openChatFile).toHaveBeenCalledWith(CWD, path, true));
    expect(api.revealTerminalPath).not.toHaveBeenCalled();
    expect(view.queryByTestId("side-panel")).toBeNull();
    fireEvent.contextMenu(link);
    fireEvent.click(view.getByRole("menuitem", { name: "在 Meowo 中显示" }));
    expect(await view.findByTestId("side-panel")).toBeTruthy();
    expect(api.openChatFile).toHaveBeenLastCalledWith(CWD, path, false);
    expect(api.revealTerminalPath).not.toHaveBeenCalled();
    fireEvent.contextMenu(link);
    fireEvent.click(view.getByRole("menuitem", { name: "在系统文件管理器中显示" }));
    expect(api.revealTerminalPath).toHaveBeenCalledWith(CWD, path);
  });

  it("本地文件右键可以复制实际路径、在文件管理器中显示或按行预览，不能预览的文件不提供预览项", async () => {
    const copy = vi.spyOn(clipboard, "copyPlainText").mockResolvedValue(true);
    const view = render(<Chat text="[文档](docs/a.md#L4) [文件包](out.zip)" />);
    const doc = await view.findByText("文档", { selector: '[role="link"]' });
    fireEvent.contextMenu(doc);
    fireEvent.click(view.getByRole("menuitem", { name: "复制路径" }));
    expect(copy).toHaveBeenCalledWith("C:/repo/docs/a.md");
    fireEvent.contextMenu(doc);
    fireEvent.click(view.getByRole("menuitem", { name: "在系统文件管理器中显示" }));
    expect(api.revealTerminalPath).toHaveBeenCalledWith(CWD, "docs/a.md");
    fireEvent.contextMenu(doc);
    fireEvent.click(await view.findByRole("menuitem", { name: "预览文件" }));
    expect(await view.findByTestId("side-panel")).toBeTruthy();
    expect(api.openChatFile).not.toHaveBeenCalledWith(CWD, "docs/a.md", true);
    api.canPreviewFile.mockResolvedValue(false);
    fireEvent.contextMenu(view.getByText("文件包"));
    await waitFor(() => expect(api.canPreviewFile).toHaveBeenCalledWith(CWD, "out.zip"));
    expect(view.queryByRole("menuitem", { name: "预览文件" })).toBeNull();
    expect(view.getByRole("menuitem", { name: "在系统文件管理器中显示" })).toBeTruthy();
  });

  it("工作区的安装包在 Meowo 目录树里选中，不用系统文件管理器", async () => {
    __setWorkspacesForTest([workspace]);
    api.canPreviewFile.mockResolvedValueOnce(false);
    const path = "C:/home/.meowo/workspaces/demo/deliverables/Meowo-setup.exe";
    const { result } = renderHook(() => useSidePanelHost({ ...base, cwd: hub, liveCwd: hub }));
    const view = render(
      <ChatCwdContext.Provider value={hub}>
        <RevealFileContext.Provider value={result.current.revealFile}>
          <ChatMarkdown text={"[安装版 EXE](" + path + ")"} />
        </RevealFileContext.Provider>
      </ChatCwdContext.Provider>,
    );
    const link = await view.findByRole("link");
    fireEvent.click(link);
    await waitFor(() => expect(result.current.panelState.reveal).toMatchObject({ tab: "files", path, selectOnly: true }));
    expect(api.canPreviewFile).toHaveBeenCalledWith(hub, "deliverables/Meowo-setup.exe");
    expect(result.current.panelModel.selectedRoot).toBe(hub);
    expect(api.revealTerminalPath).not.toHaveBeenCalled();
  });

  it("中枢里的可读交付物可直接预览，仍能跳回非 Git 挂载目录并带上行号", async () => {
    __setWorkspacesForTest([workspace]);
    const { result } = renderHook(() => useSidePanelHost({ ...base, cwd: hub, liveCwd: hub }));
    const reveal = result.current.revealFile!;
    expect(reveal.inPanel("deliverables/report.md")).toBe(true);
    await act(async () => reveal.open("deliverables/report.md", null));
    expect(api.revealTerminalPath).not.toHaveBeenCalled();
    expect(result.current.panelModel.selectedRoot).toBe(hub);
    expect(result.current.panelState.reveal).toMatchObject({ tab: "files", path: "C:/home/.meowo/workspaces/demo/deliverables/report.md" });
    expect(reveal.inPanel("C:/repo/docs/a.md")).toBe(true);
    await act(async () => reveal.open("C:/repo/docs/a.md", 7));
    expect(api.canPreviewFile).toHaveBeenCalledWith(CWD, "docs/a.md");
    expect(result.current.panelState.reveal).toMatchObject({ tab: "files", path: "C:/repo/docs/a.md", line: 7 });
  });

  it("手机也能打开会话工作目录自身的交付图，不能读相邻会话", async () => {
    remote.on = true;
    __setWorkspacesForTest([workspace]);
    api.readImagePreview.mockResolvedValue({ dataUrl: "data:image/png;base64,AA==", tooLarge: false });
    const view = render(<Chat cwd={hub} text="[查看](deliverables/test.png) [外部](../other/secret.png)" />);
    fireEvent.click(view.getByRole("link"));
    await waitFor(() => expect(api.readImagePreview).toHaveBeenCalledWith(hub, "deliverables/test.png", hub));
    expect(view.queryByTestId("remote-panel")).toBeNull();
  });

  it.each(["release/setup.EXE", "dist/test.zip", "report.pdf", "预算.xlsx", "clips/demo.mp4", "cache", "binary.txt", "assets/raw.unknown"])("未能直接打开且不可预览的 %s 在 Meowo 中定位", async (path) => {
    const { result } = renderHook(() => useSidePanelHost(base));
    await act(async () => result.current.revealFile!.open("src/main.ts", 42));
    const before = result.current.panelState;
    expect(before.reveal).toMatchObject({ path: "C:/repo/src/main.ts", line: 42 });
    api.canPreviewFile.mockResolvedValueOnce(false);
    await act(async () => result.current.revealFile!.open(path, null));
    expect(api.canPreviewFile).toHaveBeenLastCalledWith(CWD, path);
    expect(api.revealTerminalPath).not.toHaveBeenCalled();
    expect(result.current.panelState.reveal).toMatchObject({ tab: "files", path: "C:/repo/" + path, selectOnly: true });
  });

  it.each(["README", "notes.xyz", "logo.png"])("可预览的 %s 仍交给文件页，悬停提示不触发读盘", async (path) => {
    const { result } = renderHook(() => useSidePanelHost(base));
    const reveal = result.current.revealFile!;
    expect(reveal.inPanel(path)).toBe(true);
    expect(api.canPreviewFile).not.toHaveBeenCalled();
    await act(async () => reveal.open(path, null));
    expect(api.canPreviewFile).toHaveBeenCalledWith(CWD, path);
    expect(result.current.panelState.reveal?.path).toBe("C:/repo/" + path);
    expect(api.revealTerminalPath).not.toHaveBeenCalled();
  });

  it("同名文件被替换后重新判断，检查失败仍能在文件夹里定位", async () => {
    const { result } = renderHook(() => useSidePanelHost(base));
    api.canPreviewFile.mockRejectedValueOnce("读取失败");
    await act(async () => result.current.revealFile!.open("out", null));
    expect(result.current.panelState.reveal).toMatchObject({ path: "C:/repo/out", selectOnly: true });
    await act(async () => result.current.revealFile!.open("out", null));
    expect(result.current.panelState.reveal?.path).toBe("C:/repo/out");
    expect(result.current.panelState.reveal?.selectOnly).toBeFalsy();
  });

  it("连续点击或切换会话后，较早的检查结果不会打开旧文件", async () => {
    const { result, rerender } = renderHook((deps: Deps) => useSidePanelHost(deps), { initialProps: base });
    let finish!: (preview: boolean) => void;
    api.canPreviewFile.mockImplementationOnce(() => new Promise<boolean>((resolve) => { finish = resolve; }));
    act(() => { void result.current.revealFile!.open("first", null); });
    await waitFor(() => expect(api.canPreviewFile).toHaveBeenCalledWith(CWD, "first"));
    await act(async () => result.current.revealFile!.open("second", null));
    await act(async () => finish(false));
    expect(result.current.panelState.reveal?.path).toBe("C:/repo/second");
    expect(api.revealTerminalPath).not.toHaveBeenCalled();
    api.canPreviewFile.mockImplementationOnce(() => new Promise<boolean>((resolve) => { finish = resolve; }));
    act(() => { void result.current.revealFile!.open("third", null); });
    await waitFor(() => expect(api.canPreviewFile).toHaveBeenCalledWith(CWD, "third"));
    rerender({ ...base, sessionId: 2 });
    await act(async () => finish(true));
    expect(result.current.panelState).toEqual(EMPTY_PANEL);
  });

  it.each(["../deliverables/notes.md", "~/Downloads/notes.md"])("项目外的 %s 按实际目录预览并保留行号，原仓库不变", async (path) => {
    const { result } = renderHook(() => useSidePanelHost(base));
    api.openChatFile.mockResolvedValueOnce("D:\\output\\notes.md");
    await act(async () => result.current.revealFile!.open(path, 7));
    expect(api.openChatFile).toHaveBeenCalledWith(CWD, path, false);
    expect(api.canPreviewFile).toHaveBeenCalledWith("D:/output", "notes.md");
    expect(result.current.panelState.reveal).toMatchObject({ path: "D:/output/notes.md", externalRoot: "D:/output", line: 7 });
    expect(result.current.panelModel.selectedRoot).toBeNull();
    expect(api.revealTerminalPath).not.toHaveBeenCalled();
  });

  it("系统文件管理器定位失败时给出原因", async () => {
    const setSendError = vi.fn();
    api.revealTerminalPath.mockRejectedValueOnce("路径不存在");
    const { result } = renderHook(() => useSidePanelHost({ ...base, setSendError }));
    await act(async () => result.current.revealFile!.showInFolder!("D:/external/report.md"));
    expect(setSendError).toHaveBeenCalledWith(expect.stringContaining("路径不存在"));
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

  it("终端视图也取 Lead 任务，避免入口依赖先打开 Lead 页签", async () => {
    renderHook(() => useSessionLead(leadBase));
    await waitFor(() => expect(api.leadTaskSnapshot).toHaveBeenCalledWith(CWD, "cc-1"));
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
