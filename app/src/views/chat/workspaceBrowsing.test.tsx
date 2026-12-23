import { createRef, useState } from "react";
import { act, cleanup, fireEvent, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { FilesView } from "./GitDiffView";
import { useAtFileCompletion } from "./composerCompletion";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
  convertFileSrc: (path: string) => path,
}));

afterEach(() => {
  cleanup();
  vi.mocked(invoke).mockReset();
});

describe("工作区文件", () => {
  it("定位安装包保留文件树，显示文件名和所在目录，明确点击运行后才交给系统", async () => {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd !== "list_dir_entries") return [];
      return (args as { rel: string }).rel === ""
        ? [{ name: "dist", relPath: "dist", isDir: true }]
        : [{ name: "setup.exe", relPath: "dist/setup.exe", isDir: false }];
    });
    const view = render(<FilesView cwd="C:/w" reveal={{ rel: "dist/setup.exe", nonce: 23, selectOnly: true }} />);
    const row = await screen.findByRole("button", { name: "setup.exe" });
    expect(row.getAttribute("aria-current")).toBe("true");
    expect(view.container.querySelector(".chat-files.has-selection")).toBeNull();
    view.rerender(<FilesView cwd="C:/w" />);
    const preview = within(view.container.querySelector<HTMLElement>(".chat-files-preview")!);
    expect(preview.queryByText("选择文件预览")).toBeNull();
    expect(preview.getByText("setup.exe")).toBeTruthy();
    expect(preview.getByText("C:\\w\\dist")).toBeTruthy();
    expect(invoke).not.toHaveBeenCalledWith("read_file_text", expect.anything());
    expect(invoke).not.toHaveBeenCalledWith("open_path_with", expect.anything());
    const run = preview.getByRole("button", { name: "运行程序" });
    const reveal = preview.getByRole("button", { name: "在文件夹中显示" });
    run.focus();
    fireEvent.click(run);
    expect(invoke).toHaveBeenCalledWith("open_path_with", { cwd: "C:/w", rel: "dist/setup.exe", opener: "default" });
    expect(run.getAttribute("aria-disabled")).toBe("true");
    expect(reveal.getAttribute("aria-disabled")).toBe("true");
    expect(document.activeElement).toBe(run);
    fireEvent.click(run);
    fireEvent.click(reveal);
    expect(vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === "open_path_with")).toHaveLength(1);
    expect(invoke).not.toHaveBeenCalledWith("reveal_path_in_file_manager", expect.anything());
    await waitFor(() => expect(reveal.hasAttribute("aria-disabled")).toBe(false));
    fireEvent.click(reveal);
    expect(invoke).toHaveBeenCalledWith("reveal_path_in_file_manager", { cwd: "C:/w", rel: "dist/setup.exe" });
  });

  it("打开失败可见，换到另一份文件时清除旧提示和操作", async () => {
    vi.mocked(invoke).mockImplementation(async (cmd) => {
      if (cmd === "open_path_with") throw "路径不存在";
      if (cmd === "list_dir_entries") return ["data.bin", "notes.md"].map(name => ({ name, relPath: name, isDir: false }));
      if (cmd === "read_file_text") return { relPath: "notes.md", text: "文件正文", binary: false, truncated: false };
      return [];
    });
    render(<FilesView cwd="D:/output" reveal={{ rel: "data.bin", nonce: 1, selectOnly: true }} />);
    fireEvent.click(await screen.findByRole("button", { name: "打开" }));
    expect(invoke).toHaveBeenCalledWith("open_path_with", { cwd: "D:/output", rel: "data.bin", opener: "default" });
    expect((await screen.findByRole("alert")).textContent).toContain("路径不存在");
    fireEvent.click(screen.getByRole("button", { name: "notes.md" }));
    await screen.findByText("文件正文");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByRole("button", { name: "在文件夹中显示" })).toBeNull();
  });

  it("直接点文件树的程序也显示同一份运行操作，不依赖系统推荐的编辑器", async () => {
    vi.mocked(invoke).mockImplementation(async (cmd) => {
      if (cmd === "list_dir_entries") return [{ name: "Setup.EXE", relPath: "Setup.EXE", isDir: false }];
      if (cmd === "read_file_text") return { relPath: "Setup.EXE", text: "", binary: true, truncated: false };
      if (cmd === "list_file_openers") return [{ id: "editor", name: "Editor" }];
      return [];
    });
    render(<FilesView cwd="D:/out" />);
    fireEvent.click(await screen.findByRole("button", { name: "Setup.EXE" }));
    const run = await screen.findByRole("button", { name: "运行程序" });
    expect(invoke).not.toHaveBeenCalledWith("open_path_with", expect.anything());
    fireEvent.click(run);
    expect(invoke).toHaveBeenCalledWith("open_path_with", { cwd: "D:/out", rel: "Setup.EXE", opener: "default" });
  });

  it("桌面 @ 补全只搜名字，收起后迟到的结果不能重开菜单", async () => {
    let release: (value: string[]) => void = () => {};
    const response = new Promise<string[]>((resolve) => { release = resolve; });
    vi.mocked(invoke).mockImplementation(() => response);
    const { result } = renderHook(() => {
      const [prompt, setPrompt] = useState("@main");
      return useAtFileCompletion({ cwd: "C:/w", prompt, setPrompt, promptInputRef: createRef<HTMLTextAreaElement>() });
    });
    act(() => result.current.setAtQuery("main"));
    await waitFor(() => expect(invoke).toHaveBeenCalled());
    expect(invoke).toHaveBeenCalledWith("file_mention_candidates", { cwd: "C:/w", query: "main" });
    act(() => result.current.setAtQuery(null));
    await act(async () => { release(["main.rs"]); });
    expect(result.current.atFiles).toEqual([]);
  });

  it.each(["notes.md", "logo.svg", "data.json"])("点 %s 的内容命中会定位到源码原行", async (rel) => {
    vi.mocked(invoke).mockImplementation(async (cmd) => {
      if (cmd === "search_project_files") return {
        files: [{ relPath: rel, isDir: false, nameMatch: false, lines: [{ line: 1, preview: "needle" }], totalLineMatches: 1 }],
        truncated: false,
      };
      if (cmd === "read_file_text") return { relPath: rel, text: '{"key":"needle"}', truncated: false, binary: false };
      return [];
    });
    const { container } = render(<FilesView cwd="C:/w" />);
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "needle" } });
    fireEvent.click(await screen.findByText("needle"));
    await waitFor(() => expect(container.querySelector(".is-target .chat-diff-code")?.textContent).toBe('{"key":"needle"}'));
  });

  it("键盘能从搜索框进入结果、展开收起和移动到命中行，刷新重查", async () => {
    let version = 0;
    vi.mocked(invoke).mockImplementation(async (cmd) => {
      if (cmd !== "search_project_files") return [];
      version += 1;
      return {
        files: [{ relPath: "v" + version + ".rs", isDir: false, nameMatch: false, lines: [{ line: 2, preview: "needle" }], totalLineMatches: 1 }],
        truncated: false,
      };
    });
    render(<FilesView cwd="C:/w" />);
    const input = screen.getByRole("textbox");
    fireEvent.change(input, { target: { value: "needle" } });
    const group = (await screen.findByText("v1.rs")).closest("button")!;
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(document.activeElement).toBe(group);
    fireEvent.keyDown(group, { key: "ArrowLeft" });
    expect(group.getAttribute("aria-expanded")).toBe("false");
    fireEvent.keyDown(group, { key: "ArrowRight" });
    fireEvent.keyDown(group, { key: "ArrowDown" });
    expect(document.activeElement).toBe(screen.getByText("needle").closest("button"));
    fireEvent.click(screen.getByRole("button", { name: "刷新文件树" }));
    expect(await screen.findByText("v2.rs")).toBeTruthy();
  });

  it("慢搜索在途时只保留最后一个查询，清空后不再发出", async () => {
    vi.useFakeTimers();
    try {
      let release: () => void = () => {};
      const slow = new Promise<void>((resolve) => { release = resolve; });
      const queries: unknown[] = [];
      vi.mocked(invoke).mockImplementation(async (cmd, args) => {
        if (cmd !== "search_project_files") return [];
        queries.push((args as { query: string }).query);
        if (queries.length === 1) await slow;
        return { files: [], truncated: false };
      });
      render(<FilesView cwd="C:/w" />);
      const input = screen.getByRole("textbox");
      for (const value of ["one", "two", "three"]) {
        fireEvent.change(input, { target: { value } });
        await act(async () => { await vi.advanceTimersByTimeAsync(260); });
      }
      expect(queries).toEqual(["one"]);
      await act(async () => { release(); });
      expect(queries).toEqual(["one", "three"]);
      fireEvent.change(input, { target: { value: "four" } });
      fireEvent.change(input, { target: { value: "" } });
      await act(async () => { await vi.advanceTimersByTimeAsync(260); });
      expect(queries).toEqual(["one", "three"]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("目录并发刷新时不显示过期结果", async () => {
    let release: (value: unknown) => void = () => {};
    const slow = new Promise((resolve) => { release = resolve; });
    const file = (name: string) => [{ name, relPath: name, isDir: false }];
    vi.mocked(invoke).mockResolvedValueOnce(file("initial")).mockImplementationOnce(() => slow).mockResolvedValue(file("latest"));
    render(<FilesView cwd="C:/w" />);
    await screen.findByText("initial");
    const refresh = screen.getByRole("button", { name: "刷新文件树" });
    fireEvent.click(refresh);
    fireEvent.click(refresh);
    await screen.findByText("latest");
    await act(async () => { release(file("old")); });
    expect(screen.queryByText("old")).toBeNull();
    expect(screen.getByText("latest")).toBeTruthy();
  });
});
