// 新建工作区的入口要看得见（2026-12-06 用户：「我没有看到可以新建工作区的地方，在工作区那一页，
// 还有在新建会话里面都没有看到」）。电脑和手机都要能新建。
import { describe, it, expect, vi, afterEach, beforeEach } from "vitest";
import { render, screen, fireEvent, cleanup, act } from "@testing-library/react";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
const remote = vi.hoisted(() => ({ on: false }));
vi.mock("../../remoteMode", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../remoteMode")>()),
  remoteUi: () => remote.on,
}));

import { WorkspacePicker } from "./WorkspacePicker";
import { WorkspaceSheet } from "./NewSessionPhone";
import { WorkspaceDirectory } from "./WorkspaceDirectory";
import { WorkspaceEditorHost } from "./WorkspaceEditor";
import { ChatSidebar } from "../ChatSidebar";
import { __setWorkspacesForTest, closeWorkspaceEditor, openWorkspaceEditor } from "../../workspaces";
import { zh } from "../../i18n/zh";

beforeEach(() => { invoke.mockReset(); invoke.mockResolvedValue(null); __setWorkspacesForTest([]); remote.on = false; });
afterEach(() => { act(() => closeWorkspaceEditor()); cleanup(); });

describe("新建工作区的入口", () => {
  it("电脑新建页：目录下拉第一项就是「新建工作区…」，不用滚过整串目录", () => {
    const onCreate = vi.fn();
    const many = Array.from({ length: 12 }, (_, i) => `C:/w/repo-${i}`);
    render(<WorkspacePicker cwd="" dirs={many} onPick={vi.fn()} onPickFolder={vi.fn()} onCreateWorkspace={onCreate} />);
    fireEvent.click(screen.getByTestId("nsp-workspace").querySelector("button")!);
    const options = screen.getAllByRole("option");
    expect(options[0].textContent).toContain(zh.chat.wsCreate);
    fireEvent.click(options[0]);
    expect(onCreate).toHaveBeenCalled();
  });

  it("工作区页签：顶上直接是「新建工作区…」，电脑和手机都一样", () => {
    for (const on of [false, true]) {
      remote.on = on;
      render(<><WorkspaceDirectory options={[]} onFilter={vi.fn()} /><WorkspaceEditorHost /></>);
      fireEvent.click(screen.getByRole("button", { name: zh.chat.wsCreate }));
      expect(screen.getByRole("dialog", { name: zh.chat.wsEditorNewTitle })).toBeTruthy();
      act(() => closeWorkspaceEditor());
      cleanup();
    }
  });

  // D10（2026-12-06 用户：「只有我们自己创建的这个才叫工作区，他们之前的那个只能算作会话」）。
  it("工作区页签只列 Meowo 里建的工作区，直接开过会话的文件夹不列", () => {
    __setWorkspacesForTest([{ hub: "C:/m/workspaces/full-1", name: "全栈", dirs: [{ path: "C:/w/api", exists: true }], createdAt: 1, hidden: false } as never]);
    render(<WorkspaceDirectory options={[{ value: "C:/m/workspaces/full-1", label: "全栈" }, { value: "C:/w/loose", label: "loose" }] as never} onFilter={vi.fn()} />);
    expect(screen.getByText("全栈")).toBeTruthy();
    expect(screen.queryByText("loose")).toBeNull();
    expect(screen.queryByRole("button", { name: zh.chat.wsOpenFolder })).toBeNull();
  });

  it("工作区和文件夹撞名时，工作区页签仍只显示工作区名字，不带存放目录前缀（2026-12-06 手机实拍「workspaces/meowo」）", async () => {
    const ws = { hub: "C:/m/.meowo/workspaces/meowo-1", name: "meowo", dirs: [{ path: "C:/w/meowo", exists: true }], createdAt: 1, hidden: false };
    __setWorkspacesForTest([ws as never]);
    invoke.mockImplementation((command: string) =>
      Promise.resolve(command === "recent_cwds" ? ["C:/w/meowo", ws.hub] : command === "workspace_list" ? [ws] : command === "get_session_admin_page" ? { items: [], total: 0 } : []));
    render(<ChatSidebar activeId={0} approvalAwaitingIds={new Set()} onSelect={() => {}} onCollapse={() => {}} />);
    fireEvent.click(await screen.findByRole("tab", { name: zh.chat.sidebarTabWorkspaces }));
    const names = await screen.findAllByText(/meowo/);
    expect(names.map((el) => el.textContent)).toContain("meowo");
    expect(screen.queryByText(/workspaces\/meowo/)).toBeNull();
  });

  it("新建下拉分「工作区」「文件夹」两节，工作区在前", () => {
    __setWorkspacesForTest([{ hub: "C:/m/workspaces/full-1", name: "全栈", dirs: [{ path: "C:/w/api", exists: true }], createdAt: 1, hidden: false } as never]);
    render(<WorkspacePicker cwd="" dirs={["C:/w/loose"]} onPick={vi.fn()} onPickFolder={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: zh.newSession.chooseWorkspace }));
    // 按显示顺序取「节标题 / 目录名」，顶上的新建动作不算。
    const seq = [...screen.getByRole("listbox").querySelectorAll(".nsp-ws-section, .nsp-ws-row .nsp-ws-item-name")].map((el) => el.textContent);
    expect(seq).toEqual([zh.chat.sidebarWorkspaces, "全栈", zh.newSession.folders, "loose"]);
  });

  it("手机选择工作区面板：底部有「新建工作区…」", () => {
    const onCreate = vi.fn();
    const onClose = vi.fn();
    render(<WorkspaceSheet cwd="" dirs={["C:/w/a"]} pinned={[]} onPick={vi.fn()} onBrowse={vi.fn()} onCreate={onCreate} onClose={onClose} />);
    fireEvent.click(screen.getByTestId("nsp-m-ws-create"));
    expect(onClose).toHaveBeenCalled();
    expect(onCreate).toHaveBeenCalled();
  });

  it("手机上新建：「添加文件夹」走逐级浏览，选一个加一个，名字先用第一个文件夹名；保存走手机桥", async () => {
    remote.on = true;
    // 路径里的分隔符按 normalizePath 换成反斜杠，键统一去掉分隔符差异再查。
    const key = (p?: string | null) => (p ?? "").replace(/\\/g, "/");
    const listings: Record<string, unknown> = {
      "": { path: "", parent: null, dirs: [{ name: "w", path: "C:/w" }] },
      "C:/w": { path: "C:/w", parent: "", dirs: [{ name: "api", path: "C:/w/api" }, { name: "web", path: "C:/w/web" }] },
      "C:/w/api": { path: "C:/w/api", parent: "C:/w", dirs: [] },
      "C:/w/web": { path: "C:/w/web", parent: "C:/w", dirs: [] },
    };
    invoke.mockImplementation(async (cmd: string, args?: { path?: string | null }) => {
      if (cmd === "list_subdirectories") return listings[key(args?.path)] ?? listings[""];
      if (cmd === "workspace_create") return { hub: "C:/m/workspaces/api-1", name: "api", dirs: [], createdAt: 1, hidden: false };
      return null;
    });
    render(<WorkspaceEditorHost />);
    act(() => openWorkspaceEditor({ hub: null }));
    // 第一个：从磁盘列表一路点进去。
    fireEvent.click(screen.getByTestId("ws-editor-add"));
    fireEvent.click(await screen.findByText("w"));
    fireEvent.click(await screen.findByText("api"));
    fireEvent.click(await screen.findByRole("button", { name: zh.newSession.pickHere }));
    expect((screen.getByTestId("ws-editor-name") as HTMLInputElement).value).toBe("api");
    // 第二个：起点是上一个文件夹的上一级，同级仓库一点就到。
    fireEvent.click(screen.getByTestId("ws-editor-add"));
    fireEvent.click(await screen.findByText("web"));
    fireEvent.click(await screen.findByRole("button", { name: zh.newSession.pickHere }));
    expect(screen.getAllByRole("button", { name: /^移除 / })).toHaveLength(2);
    fireEvent.click(screen.getByTestId("ws-editor-save"));
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("workspace_create", { name: "api", dirs: ["C:\\w\\api", "C:\\w\\web"] }));
  });
});
