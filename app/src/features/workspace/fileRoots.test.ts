import { describe, expect, it } from "vitest";
import { workspaceFileRootModel } from "./fileRoots";

describe("Workspace 文件目录", () => {
  it("非 Git 与 Git 挂载目录使用同一套切换，缺失目录不显示", () => {
    const dirs = [
      { path: "C:/w/front", exists: true },
      { path: "C:/w/docs", exists: true },
      { path: "C:/w/gone", exists: false },
    ];
    const extras = [
      { path: "C:/w/front", name: "front", isCwdRepo: false },
      { path: "C:/w/agent-worktree", name: "agent-worktree", isCwdRepo: false },
    ];
    const initial = workspaceFileRootModel("C:/m/workspaces/shop-1", null, dirs, extras);
    expect(initial.root).toBe("C:/w/front");
    expect(initial.roots.map((root) => root.path)).toEqual(["C:/w/front", "C:/w/docs", "C:/w/agent-worktree"]);

    const docs = workspaceFileRootModel("C:/m/workspaces/shop-1", "C:/w/docs", dirs, extras);
    expect(docs.root).toBe("C:/w/docs");
    const worktree = workspaceFileRootModel("C:/m/workspaces/shop-1", "C:/w/agent-worktree", dirs, extras);
    expect(worktree.root).toBe("C:/w/agent-worktree");
  });

  it("普通会话保留工作目录与相关仓库的原有切换语义", () => {
    const extras = [
      { path: "C:/w/repo", name: "repo", isCwdRepo: true },
      { path: "C:/w/repo-feat", name: "repo-feat", isCwdRepo: false },
    ];
    expect(workspaceFileRootModel("C:/w/repo", null, [], extras).root).toBe("C:/w/repo");
    expect(workspaceFileRootModel("C:/w/repo", "C:/w/repo-feat", [], extras).root).toBe("C:/w/repo-feat");
    expect(workspaceFileRootModel("C:/w/repo", null, [], []).roots).toEqual([]);
  });

  it("工作区上次选中的目录不再可用时，文件树回到首个有效挂载目录", () => {
    const hub = "C:/workspaces/shop";
    const dirs = [{ path: "D:/docs", exists: true }];
    const files = workspaceFileRootModel(hub, "D:/gone", dirs, [{ path: hub, name: "shop", isCwdRepo: true }]);
    expect(files.root).toBe("D:/docs");
    expect(files.roots.map((item) => item.path)).toEqual(["D:/docs"]);
  });

  it("只有明确跳转到会话目录时才显示它，并保留切回挂载目录的入口", () => {
    const hub = "C:/workspaces/shop";
    const dirs = [{ path: "D:/docs", exists: true }];
    const files = workspaceFileRootModel(hub, hub, dirs, []);
    expect(files.root).toBe(hub);
    expect(files.roots.map((item) => item.path)).toEqual(["D:/docs", hub]);
  });
});
