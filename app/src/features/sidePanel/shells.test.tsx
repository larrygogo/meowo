import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(() => Promise.resolve([])) }));
// 页签内容经 lazyDiff 懒加载；这里只看两种外壳把什么目录交给同一个页签。
vi.mock("../../views/chat/lazyDiff", () => ({
  LazyChangesView: () => <div>改动内容</div>,
  LazyFilesView: ({ rootPicker, cwd, sessionCwd, reveal }: { rootPicker?: React.ReactNode; cwd: string; sessionCwd: string | null; reveal?: { rel: string; line?: number | null } }) => (
    <div data-testid="files" data-cwd={cwd} data-session={sessionCwd ?? ""} data-rel={reveal?.rel} data-line={reveal?.line}>{rootPicker}文件内容</div>
  ),
}));
vi.mock("../../views/chat/useMediaQuery", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../views/chat/useMediaQuery")>()),
  useRemotePhone: () => true,
}));

import type { GitDiffSummaryDto, RepoChangesDto } from "../../api";
import type { PanelActions } from "../../views/chat/usePanel";
import { SidePanel } from "../../views/chat/SidePanel";
import { RemotePanel } from "./RemotePanel";
import { testPanelModel } from "./testing";

afterEach(cleanup);

const summary: GitDiffSummaryDto = { gitAvailable: true, isRepo: true, branch: "main", ahead: null, behind: null, files: [] };
const repos: RepoChangesDto[] = [
  { root: "C:/repo", name: "repo", isCwdRepo: true, summary, base: null, baseLabel: null, committed: [] },
  { root: "C:/repo-feat", name: "repo-feat", isCwdRepo: false, summary, base: null, baseLabel: null, committed: [] },
];
const actions = {
  activate: vi.fn(), move: vi.fn(), close: vi.fn(), openDiff: vi.fn(), openFiles: vi.fn(), openLead: vi.fn(), openItem: vi.fn(), openTasks: vi.fn(), showTask: vi.fn(), toggleTasks: vi.fn(), selectTask: vi.fn(), newTerminal: vi.fn(), restartTerminal: vi.fn(), newBrowser: vi.fn(),
  show: vi.fn(), hide: vi.fn(), toggle: vi.fn(), toggleExpanded: vi.fn(), cycle: vi.fn(), toggleFiles: vi.fn(), toggleTerminal: vi.fn(), openUrl: vi.fn(), revealDiff: vi.fn(), revealFile: vi.fn(), consumeReveal: vi.fn(),
} satisfies PanelActions;

describe("桌面侧栏与手机面板共用一个会话模型", () => {
  it("桌面在临时目录定位后清掉请求仍留在该目录，能切回项目", () => {
    const onSelectRoot = vi.fn();
    const model = testPanelModel({ cwd: "C:/repo", onSelectRoot });
    const state = { tabs: [{ key: "f", type: "files" as const }], active: "f", visible: true, expanded: false };
    const reveal = { tab: "files" as const, path: "D:/tmp/run.zip", externalRoot: "D:/tmp", selectOnly: true, nonce: 11 };
    const props = { model, actions, shells: new Map(), panes: new Map(), width: 420 };
    const view = render(<SidePanel {...props} state={{ ...state, reveal }} />);
    expect(screen.getByTestId("files").dataset).toMatchObject({ cwd: "D:/tmp", rel: "run.zip" });
    view.rerender(<SidePanel {...props} state={state} />);
    expect(screen.getByTestId("files").dataset.cwd).toBe("D:/tmp");
    expect(onSelectRoot).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: /选择要浏览的目录/ }));
    fireEvent.click(screen.getByRole("option", { name: "repo" }));
    expect(screen.getByTestId("files").dataset.cwd).toBe("C:/repo");
  });

  it("手机点文件链接先切到正确的目录，再把相对路径与行号交给文件页", () => {
    const onSelectRoot = vi.fn();
    const model = testPanelModel({ cwd: "C:/repo", summary, repos, selectedRoot: "C:/repo", onSelectRoot });
    const props = { width: 420, collapsed: false, maximized: true, onCollapse: vi.fn(), onToggleMaximize: vi.fn(),
      reveal: { tab: "files" as const, nonce: 1, path: "C:/repo-feat/docs/help.md", line: 7 }, onRevealed: vi.fn() };
    const view = render(<RemotePanel {...props} model={model} activeTab="files" />);
    expect(onSelectRoot).toHaveBeenCalledWith("C:/repo-feat");
    expect(screen.getByTestId("files").dataset.rel).toBeUndefined();
    view.rerender(<RemotePanel {...props} model={{ ...model, selectedRoot: "C:/repo-feat" }} activeTab="files" />);
    expect(screen.getByTestId("files").dataset).toMatchObject({ rel: "docs/help.md", line: "7" });
  });

  it("同一个 model：两种外壳的「文件」页都浏览选中的 worktree，并带会话目录给远程授权", () => {
    const onSelectRoot = vi.fn();
    const model = testPanelModel({ cwd: "C:/repo", summary, repos, selectedRoot: "C:/repo-feat", onSelectRoot });
    const desktop = render(
      <SidePanel model={model} state={{ tabs: [{ key: "f", type: "files" }], active: "f", visible: true, expanded: false }}
        actions={actions} shells={new Map()} panes={new Map()} width={420} />,
    );
    const desktopFiles = screen.getByTestId("files");
    expect([desktopFiles.dataset.cwd, desktopFiles.dataset.session]).toEqual(["C:/repo-feat", "C:/repo"]);
    desktop.unmount();

    render(<RemotePanel model={model} width={420} collapsed={false} maximized onCollapse={() => {}} onToggleMaximize={() => {}} activeTab="files" />);
    const phoneFiles = screen.getByTestId("files");
    expect([phoneFiles.dataset.cwd, phoneFiles.dataset.session]).toEqual(["C:/repo-feat", "C:/repo"]);
    // 手机上点顶部的「工作目录」切回会话目录：经 model 通知上层，与「更改」共用选中。
    fireEvent.click(screen.getByRole("button", { name: /选择要浏览的目录/ }));
    fireEvent.click(screen.getByRole("option", { name: "repo" }));
    expect(onSelectRoot).toHaveBeenLastCalledWith("C:/repo");
  });

  it("手机面板：有 Git 改动时右上角可在「更改」「文件」间切，标题跟着变", () => {
    const onTabChange = vi.fn();
    const model = testPanelModel({ cwd: "C:/repo", summary, repos });
    const { rerender } = render(<RemotePanel model={model} width={420} collapsed={false} maximized onCollapse={() => {}} onToggleMaximize={() => {}} activeTab="changes" onTabChange={onTabChange} />);
    expect(screen.getByRole("tab", { name: "更改", selected: true })).toBeTruthy();
    expect(screen.queryByTestId("files")).toBeNull();
    fireEvent.click(screen.getByRole("tab", { name: "文件" }));
    expect(onTabChange).toHaveBeenLastCalledWith("files");
    rerender(<RemotePanel model={model} width={420} collapsed={false} maximized onCollapse={() => {}} onToggleMaximize={() => {}} activeTab="files" onTabChange={onTabChange} />);
    expect(screen.getByTestId("files")).toBeTruthy();
    expect(screen.getByRole("tab", { name: "文件", selected: true })).toBeTruthy();
  });

  it("对话里的链接菜单开着时 Esc 不会顺带关闭面板", () => {
    const onCollapse = vi.fn();
    const model = testPanelModel({ cwd: "C:/repo", summary, repos });
    render(<><RemotePanel model={model} width={420} collapsed={false} maximized onCollapse={onCollapse} onToggleMaximize={() => {}} activeTab="files" />
      <div className="ctx-menu" role="menu" /></>);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onCollapse).not.toHaveBeenCalled();
  });

  it("两种外壳 Esc 都收起面板（共用 usePanelEsc）", () => {
    const onCollapse = vi.fn();
    const model = testPanelModel({ cwd: "C:/repo", summary, repos });
    render(<RemotePanel model={model} width={420} collapsed={false} maximized onCollapse={onCollapse} onToggleMaximize={() => {}} activeTab="files" />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onCollapse).toHaveBeenCalledTimes(1);
    cleanup();
    actions.hide.mockClear();
    render(<SidePanel model={model} state={{ tabs: [{ key: "f", type: "files" }], active: "f", visible: true, expanded: false }}
      actions={actions} shells={new Map()} panes={new Map()} width={420} />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(actions.hide).toHaveBeenCalledTimes(1);
  });
});
