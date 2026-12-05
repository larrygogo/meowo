import { describe, it, expect, vi, afterEach, beforeEach } from "vitest";
import { render, screen, fireEvent, cleanup, waitFor, act } from "@testing-library/react";
import { WorkspaceEditorHost } from "./WorkspaceEditor";
import { WorkspacePicker } from "./WorkspacePicker";
import { WorkspaceHeader } from "./WorkspaceHeader";
import { __setWorkspacesForTest, openWorkspaceEditor, closeWorkspaceEditor, type Workspace } from "../../workspaces";
import { zh } from "../../i18n/zh";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
const dialogOpen = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: dialogOpen }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));

const HUB = "C:/Users/me/.meowo/workspaces/xbot-0003e8";
const WS: Workspace = {
  hub: HUB,
  name: "xbot 后台",
  dirs: [
    { path: "C:/w/xbot-front", exists: true, isGit: true },
    { path: "C:/w/xbot-api", exists: true, isGit: true },
  ],
  createdAt: 1000,
};

beforeEach(() => {
  invoke.mockReset();
  dialogOpen.mockReset();
  __setWorkspacesForTest([WS]);
});
afterEach(() => { act(() => closeWorkspaceEditor()); cleanup(); });

describe("虚拟工作区：新建 / 编辑弹窗", () => {
  it("新建：一次选多个文件夹，名字先用第一个文件夹名，创建后回调拿到新工作区", async () => {
    const created = { ...WS, hub: "C:/m/ws/front-1", name: "xbot-front" };
    invoke.mockImplementation(async (cmd: string) => (cmd === "workspace_create" ? created : cmd === "workspace_list" ? [WS, created] : null));
    dialogOpen.mockResolvedValueOnce(["C:/w/xbot-front", "C:/w/xbot-api", "C:\\w\\xbot-front"]);
    const onSaved = vi.fn();
    render(<WorkspaceEditorHost />);
    act(() => openWorkspaceEditor({ hub: null, onSaved }));
    expect(screen.getByRole("dialog", { name: zh.chat.wsEditorNewTitle })).toBeTruthy();
    fireEvent.click(screen.getByTestId("ws-editor-add"));
    await screen.findByText("xbot-api");
    expect(dialogOpen).toHaveBeenCalledWith({ directory: true, multiple: true });
    expect((screen.getByTestId("ws-editor-name") as HTMLInputElement).value).toBe("xbot-front");
    // 同一文件夹斜杠方向不同只算一个。
    expect(screen.getAllByRole("button", { name: /^移除 / })).toHaveLength(2);
    fireEvent.change(screen.getByTestId("ws-editor-name"), { target: { value: "xbot 后台" } });
    fireEvent.click(screen.getByTestId("ws-editor-save"));
    await waitFor(() => expect(onSaved).toHaveBeenCalledWith(created));
    expect(invoke).toHaveBeenCalledWith("workspace_create", { name: "xbot 后台", dirs: ["C:/w/xbot-front", "C:/w/xbot-api"] });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("编辑：带出现有名字和文件夹，移除一个后保存走 workspace_update；后端报错就地显示、弹窗不关", async () => {
    invoke.mockRejectedValueOnce("workspace/name_empty");
    render(<WorkspaceEditorHost />);
    act(() => openWorkspaceEditor({ hub: HUB }));
    expect((screen.getByTestId("ws-editor-name") as HTMLInputElement).value).toBe("xbot 后台");
    expect(screen.getByText(zh.chat.wsEditorRemoveNote)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "移除 xbot-api" }));
    fireEvent.click(screen.getByTestId("ws-editor-save"));
    expect(await screen.findByRole("alert")).toHaveProperty("textContent", "请给工作区起个名字");
    expect(invoke).toHaveBeenCalledWith("workspace_update", { hub: HUB, name: "xbot 后台", dirs: ["C:/w/xbot-front"] });
    expect(screen.getByRole("dialog")).toBeTruthy();
  });

  it("没有文件夹时不能创建", () => {
    render(<WorkspaceEditorHost />);
    act(() => openWorkspaceEditor({ hub: null }));
    fireEvent.change(screen.getByTestId("ws-editor-name"), { target: { value: "x" } });
    fireEvent.click(screen.getByTestId("ws-editor-save"));
    expect(invoke).not.toHaveBeenCalledWith("workspace_create", expect.anything());
  });
});

describe("虚拟工作区：显示名字而不是中枢目录", () => {
  it("新建页下拉：显示工作区名和「N 个文件夹」，菜单底部有「新建工作区…」", () => {
    const onCreate = vi.fn();
    render(<WorkspacePicker cwd={HUB} dirs={[HUB, "C:/w/meowo"]} onPick={vi.fn()} onPickFolder={vi.fn()} onCreateWorkspace={onCreate} />);
    fireEvent.click(screen.getByRole("button", { name: "xbot 后台" }));
    expect(screen.getByText(zh.chat.wsFolderCount(2))).toBeTruthy();
    expect(screen.getByText("C:/w/meowo")).toBeTruthy();
    fireEvent.click(screen.getByTestId("nsp-ws-create"));
    expect(onCreate).toHaveBeenCalled();
  });

  it("侧栏组头：显示工作区名，不给「打开文件夹」", () => {
    render(<WorkspaceHeader cwd={HUB} count={1} folded={false} onToggle={vi.fn()} />);
    expect(screen.getByText("xbot 后台")).toBeTruthy();
    expect(screen.queryByRole("button", { name: zh.sticker.openProjectDir })).toBeNull();
  });
});
