import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { GitBranches } from "./GitBranches";
import { GitHistory } from "./GitHistory";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

const cwd = "C:/work/notes";
const first = "a".repeat(40);
const second = "b".repeat(40);
const writeText = vi.fn().mockResolvedValue(undefined);
beforeEach(() => {
  vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
  vi.mocked(invoke).mockReset().mockImplementation(async (cmd) => {
    if (cmd === "git_branches") return [
      { name: "main", current: true, remote: false, upstream: "origin/main", occupied: false },
      { name: "topic", current: false, remote: false, upstream: "origin/topic", occupied: false },
      { name: "busy", current: false, remote: false, upstream: "", occupied: true },
      { name: "origin/feature", current: false, remote: true, upstream: "", occupied: false },
    ];
    if (cmd === "git_history") return [
      { oid: first, subject: "目录搜索", author: "Alice", date: "2026-12-20T11:22:11+08:00" },
      { oid: second, subject: "窗口布局", author: "Bo", date: "2026-12-19T14:00:00+08:00" },
    ];
    if (cmd === "git_history_files") return [{ path: "src/a.ts", status: "M", additions: 3, deletions: 2 }];
    if (cmd === "git_blame") return { revision: first, lines: [
      { oid: first, author: "Alice", text: "const first = 1;" },
      { oid: first, author: "Alice", text: "const second = 2;" },
      { oid: second, author: "Bo", text: "return first + second;" },
    ] };
    return [];
  });
});
afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

describe("Git 面板", () => {
  it("当前分支有拉取入口，删除收在更多菜单并需确认", async () => {
    render(<GitBranches cwd={cwd} onClose={vi.fn()} onChanged={vi.fn()} />);
    expect(await screen.findByRole("button", { name: "拉取" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "删除分支" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /topic.*更多/ }));
    fireEvent.click(screen.getByRole("menuitem", { name: "删除分支" }));
    const dialog = screen.getByRole("dialog");
    expect(dialog.textContent).toContain("topic");
    fireEvent.click(within(dialog).getByRole("button", { name: "取消" }));
    expect(vi.mocked(invoke).mock.calls.some(([cmd]) => cmd === "git_branch_action")).toBe(false);
  });

  it("分组可折叠，搜索能找到已收起的远程分支，清空后恢复折叠", async () => {
    render(<GitBranches cwd={cwd} onClose={vi.fn()} onChanged={vi.fn()} />);
    const remote = await screen.findByRole("button", { name: /远程分支/ });
    fireEvent.click(remote);
    expect(screen.queryByText("origin/feature")).toBeNull();
    const input = screen.getByRole("searchbox");
    fireEvent.change(input, { target: { value: "FEATURE" } });
    expect(screen.getByText("origin/feature")).toBeTruthy();
    expect(screen.queryByText("topic")).toBeNull();
    fireEvent.change(input, { target: { value: "" } });
    expect(screen.queryByText("origin/feature")).toBeNull();
    expect(screen.getAllByRole("button", { name: "切换" })).toHaveLength(1);
  });

  it("新建分支后显示实际名称，当前分支不变", async () => {
    render(<GitBranches cwd={cwd} onClose={vi.fn()} onChanged={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: "新建分支" }));
    const dialog = within(screen.getByRole("dialog"));
    fireEvent.change(dialog.getByRole("textbox"), { target: { value: "feature/search" } });
    fireEvent.click(dialog.getByRole("button", { name: "新建分支" }));
    expect(await screen.findByText("已新建分支 feature/search")).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("git_branch_action", { cwd, action: "create", branch: "main", name: "feature/search" });
    expect(within(screen.getByRole("group", { name: "main" })).getByText("当前分支")).toBeTruthy();
  });

  it("用方向键浏览，返回时焦点回到刚刚打开的提交", async () => {
    render(<GitHistory cwd={cwd} onClose={vi.fn()} />);
    const firstRow = await screen.findByRole("button", { name: /目录搜索/ });
    const nextRow = screen.getByRole("button", { name: /窗口布局/ });
    firstRow.focus();
    fireEvent.keyDown(firstRow, { key: "ArrowDown" });
    expect(document.activeElement).toBe(nextRow);
    fireEvent.click(nextRow);
    await screen.findByText("src/a.ts");
    const back = screen.getByRole("button", { name: "返回" });
    back.focus();
    fireEvent.click(back);
    expect(document.activeElement).toBe(nextRow);
  });

  it("提交可按作者和编号筛选，详情保留标题并可复制完整编号", async () => {
    render(<GitHistory cwd={cwd} onClose={vi.fn()} />);
    await screen.findByText("目录搜索");
    const search = screen.getByRole("searchbox");
    fireEvent.change(search, { target: { value: "alice" } });
    expect(screen.queryByText("窗口布局")).toBeNull();
    fireEvent.change(search, { target: { value: "bbbbbbb" } });
    fireEvent.click(screen.getByText("窗口布局"));
    expect(await screen.findByText("src/a.ts")).toBeTruthy();
    expect(screen.getByRole("heading", { name: "窗口布局" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "复制提交编号" }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(second));
    fireEvent.click(screen.getByRole("button", { name: "返回" }));
    expect(screen.getByDisplayValue("bbbbbbb")).toBeTruthy();
  });

  it("逐行追溯合并连续同源行，点任一行仍能打开对应提交", async () => {
    render(<GitHistory cwd={cwd} path="a.ts" initialBlame onClose={vi.fn()} />);
    const line = await screen.findByText("const second = 2;");
    expect(screen.getAllByText("Alice")).toHaveLength(1);
    fireEvent.click(line);
    await screen.findByText("src/a.ts");
    expect(invoke).toHaveBeenCalledWith("git_history_files", { cwd, oid: first });
  });
});
