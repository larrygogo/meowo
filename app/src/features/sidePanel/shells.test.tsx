import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(() => Promise.resolve([])) }));
// 页签内容经 lazyDiff 懒加载；这里只看两种外壳把什么目录交给同一个页签。
vi.mock("../../views/chat/lazyDiff", () => ({
  LazyChangesView: () => <div>改动内容</div>,
  LazyFilesView: ({ rootPicker, cwd, sessionCwd }: { rootPicker?: React.ReactNode; cwd: string; sessionCwd: string | null }) => (
    <div data-testid="files" data-cwd={cwd} data-session={sessionCwd ?? ""}>{rootPicker}文件内容</div>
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
  activate: vi.fn(), move: vi.fn(), close: vi.fn(), openDiff: vi.fn(), openFiles: vi.fn(), openLead: vi.fn(), newTerminal: vi.fn(), restartTerminal: vi.fn(), newBrowser: vi.fn(),
  show: vi.fn(), hide: vi.fn(), toggle: vi.fn(), toggleExpanded: vi.fn(), cycle: vi.fn(), toggleFiles: vi.fn(), toggleTerminal: vi.fn(), openUrl: vi.fn(), revealDiff: vi.fn(), revealFile: vi.fn(), consumeReveal: vi.fn(),
} satisfies PanelActions;

describe("桌面侧栏与手机面板共用一个会话模型", () => {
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
    expect(document.querySelector(".chat-diff-title")?.textContent).toBe("更改");
    expect(screen.queryByTestId("files")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "文件" }));
    expect(onTabChange).toHaveBeenLastCalledWith("files");
    rerender(<RemotePanel model={model} width={420} collapsed={false} maximized onCollapse={() => {}} onToggleMaximize={() => {}} activeTab="files" onTabChange={onTabChange} />);
    expect(screen.getByTestId("files")).toBeTruthy();
    expect(document.querySelector(".chat-diff-title")?.textContent).toBe("文件");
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
