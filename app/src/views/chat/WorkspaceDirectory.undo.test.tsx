import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// UI 调研 shell #15：「从列表中移除」立即生效，误点了没有立即找回的办法（标记完成有撤销）。
const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

import { WorkspaceDirectory } from "./WorkspaceDirectory";
import { registerWorkspaces, wsRow } from "../../test/workspaces";
import { __setWorkspacesForTest } from "../../workspaces";

const OPTIONS = [{ value: "C:/w/meowo", label: "meowo" }, { value: "C:/w/old", label: "old" }];
const removeOld = async () => {
  fireEvent.click(screen.getAllByRole("button", { name: "选项" })[1]);
  fireEvent.click(await screen.findByRole("menuitem", { name: "从列表中移除" }));
};

describe("工作区移除可撤销", () => {
  beforeEach(() => { invoke.mockReset(); invoke.mockResolvedValue(undefined); registerWorkspaces(["C:/w/meowo", "C:/w/old"]); });
  afterEach(() => { cleanup(); vi.useRealTimers(); });

  it("移除后给 5 秒撤销，点撤销放回并通知后端恢复", async () => {
    const onHidden = vi.fn();
    render(<WorkspaceDirectory options={OPTIONS} onFilter={() => {}} onHidden={onHidden} />);
    await removeOld();
    expect(wsRow("C:/w/old")).toBeNull();
    expect(invoke).toHaveBeenCalledWith("hide_workspace", { cwd: "C:/w/old" });
    fireEvent.click(screen.getByRole("button", { name: "撤销" }));
    expect(wsRow("C:/w/old")!).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("hide_workspace", { cwd: "C:/w/old", restore: true });
    expect(screen.queryByRole("button", { name: "撤销" })).toBeNull();
  });

  it("5 秒后撤销条自己消失", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    render(<WorkspaceDirectory options={OPTIONS} onFilter={() => {}} />);
    await removeOld();
    expect(screen.getByRole("button", { name: "撤销" })).toBeTruthy();
    act(() => { vi.advanceTimersByTime(5_000); });
    expect(screen.queryByRole("button", { name: "撤销" })).toBeNull();
    expect(wsRow("C:/w/old")).toBeNull();
  });

  it("移除虚拟工作区时撤销条写工作区名，不写中枢目录路径", async () => {
    const hub = "C:/Users/me/.meowo/workspaces/full-0001";
    registerWorkspaces(["C:/w/meowo"]);
    __setWorkspacesForTest([{ hub: "C:/w/meowo", name: "meowo", dirs: [], createdAt: 2, hidden: false }, { hub, name: "全栈", dirs: [], createdAt: 1, hidden: false }]);
    render(<WorkspaceDirectory options={[OPTIONS[0], { value: hub, label: hub }]} onFilter={() => {}} />);
    await removeOld();
    expect(screen.getByRole("status").textContent).toContain("已移除 全栈");
    expect(screen.getByRole("status").textContent).not.toContain(hub);
    __setWorkspacesForTest([]);
  });
});
