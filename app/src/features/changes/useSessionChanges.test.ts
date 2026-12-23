import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { GitDiffSummaryDto, RepoChangesDto } from "../../api";

const api = vi.hoisted(() => ({
  getGitDiffSummary: vi.fn(),
  getGitChangesOverview: vi.fn(),
}));
vi.mock("../../api", () => api);

import { useSessionChanges } from "./useSessionChanges";

const repoSummary: GitDiffSummaryDto = { gitAvailable: true, isRepo: true, branch: "main", ahead: null, behind: null, files: [] };
const notRepo: GitDiffSummaryDto = { ...repoSummary, isRepo: false, branch: null };
const repo = (root: string, isCwdRepo = false): RepoChangesDto => ({
  root, name: root.split("/").pop() ?? root, isCwdRepo, summary: repoSummary, base: null, baseLabel: null, committed: [],
});

type Args = Parameters<typeof useSessionChanges>[0];
const base: Args = { sessionId: 1, cwd: "C:/w", touchedKey: "", commandsKey: "", panelVisible: false, diffTabShown: false };

beforeEach(() => {
  api.getGitDiffSummary.mockReset();
  api.getGitChangesOverview.mockReset();
});
afterEach(() => vi.useRealTimers());

describe("useSessionChanges", () => {
  it("清单已含当前仓库的完整摘要时，打开面板和写后刷新都不重复跑 git status", async () => {
    api.getGitDiffSummary.mockResolvedValue(repoSummary);
    api.getGitChangesOverview.mockResolvedValue([{ ...repo("C:/w", true), detailed: true }]);
    const { result } = renderHook(() => useSessionChanges({ ...base, panelVisible: true }));
    await waitFor(() => expect(result.current.summary).toEqual(repoSummary));
    act(() => result.current.refresh());
    await waitFor(() => expect(api.getGitChangesOverview).toHaveBeenCalledTimes(2));
    expect(api.getGitDiffSummary).not.toHaveBeenCalled();
  });

  it("工作目录不是仓库时自己拉多仓库清单，effectiveSummary 取第一个仓库、prCwd 指向它", async () => {
    api.getGitDiffSummary.mockResolvedValue(notRepo);
    api.getGitChangesOverview.mockResolvedValue([repo("C:/w/a"), repo("C:/w/b")]);
    const { result } = renderHook(() => useSessionChanges(base));
    await waitFor(() => expect(result.current.repos?.length).toBe(2));
    expect(result.current.summary).toEqual(notRepo);
    expect(result.current.effectiveSummary).toBe(repoSummary);
    expect(result.current.prCwd).toBe("C:/w/a");
    // 选第二个仓库：立刻补拉，选中值作为 detail 交给后端。
    act(() => result.current.selectRoot("C:/w/b"));
    await waitFor(() => expect(api.getGitChangesOverview).toHaveBeenLastCalledWith("C:/w", ["C:/w/a", "C:/w/b"], [], "C:/w/b"));
  });

  it("内容没变就不换数组引用（面板 memo 不白重渲染）", async () => {
    api.getGitDiffSummary.mockResolvedValue(repoSummary);
    api.getGitChangesOverview.mockImplementation(() => Promise.resolve([repo("C:/w", true)]));
    const { result } = renderHook(() => useSessionChanges({ ...base, panelVisible: true }));
    await waitFor(() => expect(result.current.repos).not.toBeNull());
    const first = result.current.repos;
    act(() => result.current.refresh());
    await waitFor(() => expect(api.getGitChangesOverview).toHaveBeenCalledTimes(2));
    await act(async () => { await Promise.resolve(); });
    expect(result.current.repos).toBe(first);
  });

  it("上一轮在途时不并发，回来后用最新参数补拉一次", async () => {
    api.getGitDiffSummary.mockResolvedValue(repoSummary);
    let release: (value: RepoChangesDto[]) => void = () => {};
    api.getGitChangesOverview.mockImplementationOnce(() => new Promise((resolve) => { release = resolve; }));
    api.getGitChangesOverview.mockResolvedValue([repo("C:/w", true)]);
    const { result, rerender } = renderHook((args: Args) => useSessionChanges(args), { initialProps: { ...base, panelVisible: true } });
    await waitFor(() => expect(api.getGitChangesOverview).toHaveBeenCalledTimes(1));
    // 在途时会话又改了文件：只记一笔，不发第二个请求。
    rerender({ ...base, panelVisible: true, touchedKey: "C:/w/x.ts" });
    act(() => result.current.refresh());
    expect(api.getGitChangesOverview).toHaveBeenCalledTimes(1);
    await act(async () => { release([]); });
    await waitFor(() => expect(api.getGitChangesOverview).toHaveBeenCalledTimes(2));
    expect(api.getGitChangesOverview).toHaveBeenLastCalledWith("C:/w", ["C:/w/x.ts"], [], "");
  });

  it("切会话先显示该会话自己上次的清单和选中仓库，不露出别的会话的", async () => {
    api.getGitDiffSummary.mockResolvedValue(notRepo);
    api.getGitChangesOverview.mockImplementation((cwd: string) => Promise.resolve(cwd === "C:/w" ? [repo("C:/w/a"), repo("C:/w/b")] : [repo("C:/v/z")]));
    const { result, rerender } = renderHook((args: Args) => useSessionChanges(args), { initialProps: base });
    await waitFor(() => expect(result.current.repos?.length).toBe(2));
    act(() => result.current.selectRoot("C:/w/b"));
    rerender({ ...base, sessionId: 2, cwd: "C:/v" });
    expect(result.current.selectedRoot).toBeNull();
    await waitFor(() => expect(result.current.repos?.map((r) => r.root)).toEqual(["C:/v/z"]));
    // 切回来：不等后端，先是它自己的那份。
    api.getGitChangesOverview.mockImplementation(() => new Promise(() => {}));
    rerender(base);
    expect(result.current.repos?.map((r) => r.root)).toEqual(["C:/w/a", "C:/w/b"]);
    expect(result.current.selectedRoot).toBe("C:/w/b");
  });

  it("「更改」页签开着时每 5 秒轮询，关掉就停", async () => {
    vi.useFakeTimers();
    api.getGitDiffSummary.mockResolvedValue(repoSummary);
    api.getGitChangesOverview.mockResolvedValue([]);
    const { rerender } = renderHook((args: Args) => useSessionChanges(args), { initialProps: { ...base, diffTabShown: true } });
    const before = api.getGitDiffSummary.mock.calls.length;
    await act(async () => { vi.advanceTimersByTime(5000); });
    expect(api.getGitDiffSummary.mock.calls.length).toBe(before + 1);
    rerender({ ...base, diffTabShown: false });
    await act(async () => { vi.advanceTimersByTime(15000); });
    expect(api.getGitDiffSummary.mock.calls.length).toBe(before + 1);
  });

  it("目录已删（cwd 为 null）时什么都不拉", () => {
    renderHook(() => useSessionChanges({ ...base, cwd: null, panelVisible: true, diffTabShown: true }));
    expect(api.getGitDiffSummary).not.toHaveBeenCalled();
    expect(api.getGitChangesOverview).not.toHaveBeenCalled();
  });

  it("refresh 在途时切去别的会话，旧会话晚到的清单不会覆盖新会话或粘进新会话", async () => {
    api.getGitDiffSummary.mockResolvedValue(repoSummary);
    let releaseRefresh: (value: RepoChangesDto[]) => void = () => {};
    api.getGitChangesOverview
      .mockResolvedValueOnce([repo("C:/other/repo-x")])
      .mockImplementationOnce(() => new Promise((resolve) => { releaseRefresh = resolve; }))
      .mockImplementationOnce(() => new Promise(() => {}));
    const { result, rerender } = renderHook((args: Args) => useSessionChanges(args), {
      initialProps: { ...base, sessionId: 1, cwd: "C:/other", panelVisible: true },
    });
    await waitFor(() => expect(result.current.repos?.map((r) => r.root)).toEqual(["C:/other/repo-x"]));

    // 会话 1 点刷新（在途）→ 切到会话 2（它的请求尚未返回）→ 会话 1 的响应晚到。
    act(() => result.current.refresh());
    rerender({ ...base, sessionId: 2, cwd: "C:/w", panelVisible: true });
    await act(async () => { releaseRefresh([repo("C:/other/repo-x")]); });

    expect(result.current.repos).toBeNull();
    const session2Calls = api.getGitChangesOverview.mock.calls.filter(([cwd]) => cwd === "C:/w");
    expect(session2Calls.length).toBeGreaterThan(0);
    for (const [, touched] of session2Calls) {
      expect(touched).not.toContain("C:/other/repo-x");
    }
  });

  it("同一工作目录的两个会话切换时，旧会话晚到的仓库清单不会粘进新会话", async () => {
    api.getGitDiffSummary.mockResolvedValue(notRepo);
    let releaseFirst: (value: RepoChangesDto[]) => void = () => {};
    api.getGitChangesOverview
      .mockImplementationOnce(() => new Promise((resolve) => { releaseFirst = resolve; }))
      .mockResolvedValue([repo("C:/w/repo-a")]);
    const { result, rerender } = renderHook((args: Args) => useSessionChanges(args), {
      initialProps: { ...base, sessionId: 1, cwd: "C:/w", touchedKey: "C:/other/repo-x/a.ts", panelVisible: true },
    });
    await waitFor(() => expect(api.getGitChangesOverview).toHaveBeenCalledTimes(1));

    // 同 cwd 切到会话 2，随后会话 1 的在途请求回来（带着 repo-x）。
    rerender({ ...base, sessionId: 2, cwd: "C:/w", touchedKey: "", panelVisible: true });
    await act(async () => { releaseFirst([repo("C:/other/repo-x")]); });

    await waitFor(() => expect(result.current.repos?.map((r) => r.root)).toEqual(["C:/w/repo-a"]));
    const secondCall = api.getGitChangesOverview.mock.calls[1];
    expect(secondCall[1]).not.toContain("C:/other/repo-x");
  });
});
