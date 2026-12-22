import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { FilesView } from "./GitDiffView";
import { SourceControl } from "./SourceControl";
import type { RepoChangesDto } from "../../api";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(), convertFileSrc: (path: string) => path }));

const cwd = "C:/project";
const oid = "a".repeat(40);
const file = { path: "src/a.ts", status: "M", additions: 1, deletions: 1 };
const repo: RepoChangesDto = {
  root: cwd, name: "project", isCwdRepo: true, base: null, baseLabel: null, committed: [],
  summary: { gitAvailable: true, isRepo: true, branch: "main", ahead: null, behind: null, files: [] },
};
beforeEach(() => {
  vi.mocked(invoke).mockReset().mockImplementation(async (cmd, args) => {
    if (cmd === "list_dir_entries" && (args as { rel: string }).rel !== "") return [];
    if (cmd === "list_dir_entries") return [{ name: "src", relPath: "src", isDir: true }, { name: "old.txt", relPath: "old.txt", isDir: false }];
    if (cmd === "git_history") return [{ oid, subject: "改善布局", author: "Meowo", date: "2026-01-02T03:04:05Z" }];
    if (cmd === "git_history_files") return [file];
    if (cmd === "git_history_diff") return { path: file.path, status: "M", diff: "@@ -1 +1 @@\n-before\n+historic\n", truncated: false };
    if (cmd === "git_branches") return [
      { name: "main", current: true, remote: false, upstream: "origin/main", occupied: true },
      { name: "topic", current: false, remote: false, upstream: "", occupied: false },
    ];
    if (cmd === "git_blame") return { revision: oid, lines: [{ oid, author: "Meowo", text: "committed line" }] };
    if (cmd === "read_file_text") return { relPath: "new.txt", text: "", binary: false, truncated: false };
    return [];
  });
});
afterEach(cleanup);

describe("文件管理与历史", () => {
  it("外部已改动时保留草稿，快捷键保存会带上原文", async () => {
    const onChanged = vi.fn();
    render(<FilesView cwd={cwd} onChanged={onChanged} />);
    fireEvent.click(await screen.findByText("old.txt"));
    fireEvent.click(await screen.findByRole("button", { name: "编辑文件" }));
    const draft = within(screen.getByRole("dialog")).getByRole("textbox");
    fireEvent.change(draft, { target: { value: "保留草稿" } });
    vi.mocked(invoke).mockRejectedValueOnce("files/changed");
    fireEvent.keyDown(draft, { key: "s", ctrlKey: true });
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("save_workspace_text", { cwd, rel: "old.txt", original: "", text: "保留草稿" }));
    expect((await screen.findByRole("alert")).textContent).toContain("外部");
    expect(screen.getByDisplayValue("保留草稿")).toBeTruthy();
    expect(onChanged).not.toHaveBeenCalled();
    vi.mocked(invoke).mockResolvedValueOnce("保留草稿");
    fireEvent.click(screen.getByRole("button", { name: "保存" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(onChanged).toHaveBeenCalledOnce();
    expect(screen.getByText("保留草稿")).toBeTruthy();
  });

  it("大文件预览不为每行生成节点，并标明复制范围", async () => {
    const original = vi.mocked(invoke).getMockImplementation()!;
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === "read_file_text") return { relPath: "old.txt", text: "abc\n".repeat(512), binary: false, truncated: true };
      return original(cmd, args);
    });
    const { container } = render(<FilesView cwd={cwd} />);
    fireEvent.click(await screen.findByText("old.txt"));
    await screen.findByRole("button", { name: "编辑文件" });
    expect(container.querySelectorAll(".chat-diff-ln").length).toBeLessThan(10);
    expect(screen.getByRole("button", { name: "复制预览内容" })).toBeTruthy();
  });

  it("大文件按段读取，只提交修改过的段并刷新预览", async () => {
    const pages = [0, 1, 2].map((i) => ({ start: i * 1000000, bytes: 1000000, digest: String(i) }));
    let reads = 0;
    const original = vi.mocked(invoke).getMockImplementation()!;
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === "read_file_text") return { relPath: "old.txt", text: ++reads === 1 ? "旧预览" : "新预览", binary: false, truncated: true };
      if (cmd === "open_workspace_text") return { pages, revision: "one", gbk: false, text: "第一段原文" };
      if (cmd === "read_workspace_page") return "最后一段";
      return original(cmd, args);
    });
    const onChanged = vi.fn();
    render(<FilesView cwd={cwd} onChanged={onChanged} />);
    fireEvent.click(await screen.findByText("old.txt"));
    fireEvent.click(await screen.findByRole("button", { name: "编辑文件" }));
    const dialog = within(screen.getByRole("dialog"));
    const first = await dialog.findByDisplayValue("第一段原文");
    expect(invoke).toHaveBeenCalledWith("open_workspace_text", { cwd, rel: "old.txt" });
    fireEvent.change(first, { target: { value: "第一段修改" } });
    fireEvent.click(dialog.getByRole("button", { name: "最后一段" }));
    expect(await dialog.findByDisplayValue("最后一段")).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("read_workspace_page", { cwd, rel: "old.txt", gbk: false, page: pages[2] });
    fireEvent.click(dialog.getByRole("button", { name: "第一段" }));
    expect(await dialog.findByDisplayValue("第一段修改")).toBeTruthy();
    fireEvent.click(dialog.getByRole("button", { name: "保存" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("save_workspace_pages", {
      cwd, rel: "old.txt", revision: "one", gbk: false, changes: [[0, "第一段修改"]],
    }));
    expect(await screen.findByText("新预览")).toBeTruthy();
    expect(onChanged).toHaveBeenCalledOnce();
    expect(vi.mocked(invoke).mock.calls.some(([cmd]) => cmd === "save_workspace_text")).toBe(false);
  });

  it("从文件历史切换到逐行追溯", async () => {
    render(<FilesView cwd={cwd} />);
    fireEvent.contextMenu(await screen.findByText("old.txt"));
    fireEvent.click(screen.getByRole("menuitem", { name: "文件历史" }));
    expect(await screen.findByText("改善布局")).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("git_history", { cwd, path: "old.txt", anchor: null, offset: 0 });
    fireEvent.click(screen.getByRole("button", { name: "逐行追溯" }));
    expect(await screen.findByText("committed line")).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("git_blame", { cwd, path: "old.txt", anchor: null, offset: 0 });
  });

  it("追溯翻页沿用第一次加载的提交", async () => {
    const original = vi.mocked(invoke).getMockImplementation()!;
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === "git_blame") return {
        revision: oid,
        lines: Array.from({ length: 201 }, (_, i) => ({ oid, author: "t", text: String(i) })),
      };
      return original(cmd, args);
    });
    render(<FilesView cwd={cwd} />);
    fireEvent.contextMenu(await screen.findByText("old.txt"));
    fireEvent.click(screen.getByRole("menuitem", { name: "逐行追溯" }));
    fireEvent.click(await screen.findByRole("button", { name: "加载更多" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("git_blame", { cwd, path: "old.txt", offset: 200, anchor: oid }));
  });

  it("切换分支明确确认后才执行", async () => {
    const onChanged = vi.fn();
    render(<SourceControl cwd={cwd} repos={[repo]} selectedRoot={null} onSelectRoot={vi.fn()} onChanged={onChanged}
      comments={[]} touchedPaths={[]} turnTouchedPaths={[]} onAddComment={vi.fn()} onRemoveComment={vi.fn()}
      escOverrideRef={{ current: null }} />);
    fireEvent.click(screen.getByRole("button", { name: "分支管理" }));
    fireEvent.click(await screen.findByRole("button", { name: "切换" }));
    const dialog = within(screen.getByRole("dialog"));
    expect(screen.getByRole("dialog").textContent).toContain("topic");
    expect(vi.mocked(invoke).mock.calls.some(([cmd]) => cmd === "git_branch_action")).toBe(false);
    fireEvent.click(dialog.getByRole("button", { name: "切换" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("git_branch_action", { cwd, action: "switch", branch: "topic", name: "" }));
    expect(onChanged).toHaveBeenCalledOnce();
  });

  it("根目录创建文件后打开并通知更改页签", async () => {
    const onChanged = vi.fn();
    render(<FilesView cwd={cwd} onChanged={onChanged} />);
    fireEvent.click(screen.getByRole("button", { name: "新建文件" }));
    const dialog = within(screen.getByRole("dialog"));
    fireEvent.change(dialog.getByRole("textbox"), { target: { value: "new.txt" } });
    fireEvent.click(dialog.getByRole("button", { name: "创建" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("workspace_entry", { cwd, action: "file", rel: "", name: "new.txt" }));
    expect(onChanged).toHaveBeenCalledOnce();
    expect(invoke).toHaveBeenCalledWith("read_file_text", { cwd, rel: "new.txt" });
  });

  it("可在选中的子目录下建文件夹", async () => {
    render(<FilesView cwd={cwd} />);
    fireEvent.contextMenu(await screen.findByText("src"));
    fireEvent.click(screen.getByRole("menuitem", { name: "新建文件夹" }));
    const dialog = within(screen.getByRole("dialog"));
    fireEvent.change(dialog.getByRole("textbox"), { target: { value: "lib" } });
    fireEvent.click(dialog.getByRole("button", { name: "创建" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("workspace_entry", { cwd, action: "folder", rel: "src", name: "lib" }));
  });

  it("重命名带出原名，移到回收站前必须确认，取消不执行", async () => {
    render(<FilesView cwd={cwd} />);
    fireEvent.contextMenu(await screen.findByText("old.txt"));
    fireEvent.click(screen.getByRole("menuitem", { name: "重命名" }));
    expect(screen.getByDisplayValue("old.txt")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "取消" }));
    fireEvent.contextMenu(screen.getByText("old.txt"));
    fireEvent.click(screen.getByRole("menuitem", { name: "移到回收站" }));
    expect(screen.getByRole("dialog").textContent).toContain("old.txt");
    expect(vi.mocked(invoke).mock.calls.some(([cmd]) => cmd === "workspace_entry")).toBe(false);
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "移到回收站" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("workspace_entry", { cwd, action: "trash", rel: "old.txt", name: "" }));
  });

  it("大提交只渲染一批文件，搜索可以找到未渲染的条目", async () => {
    render(<SourceControl cwd={cwd} repos={[repo]} selectedRoot={null} onSelectRoot={vi.fn()} onChanged={vi.fn()}
      comments={[]} touchedPaths={[]} turnTouchedPaths={[]} onAddComment={vi.fn()} onRemoveComment={vi.fn()}
      escOverrideRef={{ current: null }} />);
    fireEvent.click(screen.getByRole("button", { name: "查看提交历史" }));
    const commit = await screen.findByText("改善布局");
    vi.mocked(invoke).mockResolvedValueOnce(Array.from({ length: 320 }, (_, i) => ({ ...file, path: "src/file-" + i + ".ts" })));
    fireEvent.click(commit);
    expect(await screen.findByText("src/file-0.ts")).toBeTruthy();
    expect(screen.queryByText("src/file-319.ts")).toBeNull();
    fireEvent.change(screen.getByRole("searchbox"), { target: { value: "file-319" } });
    expect(screen.getByText("src/file-319.ts")).toBeTruthy();
    expect(screen.queryByText("src/file-0.ts")).toBeNull();
  });

  it("干净仓库也能查看历史，点文件只请求对应提交的差异", async () => {
    render(<SourceControl cwd={cwd} repos={[repo]} selectedRoot={null} onSelectRoot={vi.fn()} onChanged={vi.fn()}
      comments={[]} touchedPaths={[]} turnTouchedPaths={[]} onAddComment={vi.fn()} onRemoveComment={vi.fn()}
      escOverrideRef={{ current: null }} />);
    fireEvent.click(screen.getByRole("button", { name: "查看提交历史" }));
    fireEvent.click(await screen.findByText("改善布局"));
    fireEvent.click(await screen.findByText("src/a.ts"));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("git_history_diff", { cwd, oid, path: "src/a.ts" }));
    expect(await screen.findByText("historic")).toBeTruthy();
    expect(vi.mocked(invoke).mock.calls.some(([cmd]) => cmd === "git_file_diff")).toBe(false);
  });
});
