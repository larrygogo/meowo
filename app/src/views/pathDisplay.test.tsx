import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

// UI 调研 shell #10：工作区路径保留了开头、截掉了结尾，同一 monorepo 下的目录看起来一模一样，也没有 tooltip。
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(() => Promise.resolve()) }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

import { tildePath } from "../paths";
import { act } from "@testing-library/react";
import { WorkspaceEditorHost } from "./chat/WorkspaceEditor";
import { __setWorkspacesForTest, closeWorkspaceEditor, openWorkspaceEditor } from "../workspaces";

afterEach(() => { act(() => closeWorkspaceEditor()); cleanup(); __setWorkspacesForTest([]); });

describe("路径显示", () => {
  it("主目录缩写成 ~，斜杠方向照原样", () => {
    expect(tildePath("C:\\Users\\someone\\dev\\app")).toBe("~\\dev\\app");
    expect(tildePath("C:/Users/someone/dev/app")).toBe("~/dev/app");
    expect(tildePath("/Users/me/work")).toBe("~/work");
    expect(tildePath("/home/me")).toBe("~");
    expect(tildePath("D:/src/app")).toBe("D:/src/app");
    expect(tildePath("/opt/users/x")).toBe("/opt/users/x");
  });

  // 工作区页签只列 Meowo 里建的工作区（副标题是「N 个文件夹」），文件夹路径显示在编辑表单的每一行里。
  it("工作区编辑表单的文件夹路径缩写主目录、尾部优先截断、悬停看完整路径", () => {
    const cwd = "C:/Users/someone/dev/enterprise/packages/billing";
    __setWorkspacesForTest([{ hub: "C:/m/ws/b-1", name: "b", dirs: [{ path: cwd, exists: true }], createdAt: 1, hidden: false } as never]);
    render(<WorkspaceEditorHost />);
    act(() => openWorkspaceEditor({ hub: "C:/m/ws/b-1" }));
    const sub = screen.getByText("~/dev/enterprise/packages/billing").closest(".ws-editor-path")!;
    expect(sub.getAttribute("data-tip")).toBe(cwd);
    expect(sub.classList.contains("path-tail")).toBe(true);
  });
});
