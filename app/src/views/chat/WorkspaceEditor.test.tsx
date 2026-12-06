import { describe, it, expect, vi, afterEach, beforeEach } from "vitest";
import { render, screen, fireEvent, cleanup, waitFor, act } from "@testing-library/react";
import { WorkspaceEditorHost } from "./WorkspaceEditor";
import { WorkspacePicker } from "./WorkspacePicker";
import { WorkspaceHeader } from "./WorkspaceHeader";
import { ProjectChips, WorkspaceSheet } from "./NewSessionPhone";
import { __setWorkspacesForTest, openWorkspaceEditor, closeWorkspaceEditor, type Workspace } from "../../workspaces";
import { zh } from "../../i18n/zh";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
const dialogOpen = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: dialogOpen }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));

const HUB = "C:/Users/me/.meowo/workspaces/shop-0003e8";
const WS: Workspace = {
  hub: HUB,
  name: "shop 后台",
  dirs: [
    { path: "C:/w/shop-front", exists: true, isGit: true },
    { path: "C:/w/shop-api", exists: true, isGit: true },
  ],
  createdAt: 1000,
  hidden: false,
};

beforeEach(() => {
  invoke.mockReset();
  dialogOpen.mockReset();
  __setWorkspacesForTest([WS]);
});
afterEach(() => { act(() => closeWorkspaceEditor()); cleanup(); });

describe("虚拟工作区：新建 / 编辑弹窗", () => {
  it("新建：一次选多个文件夹，名字先用第一个文件夹名，创建后回调拿到新工作区", async () => {
    const created = { ...WS, hub: "C:/m/ws/front-1", name: "shop-front" };
    invoke.mockImplementation(async (cmd: string) => (cmd === "workspace_create" ? created : cmd === "workspace_list" ? [WS, created] : null));
    dialogOpen.mockResolvedValueOnce(["C:/w/shop-front", "C:/w/shop-api", "C:\\w\\shop-front"]);
    const onSaved = vi.fn();
    render(<WorkspaceEditorHost />);
    act(() => openWorkspaceEditor({ hub: null, onSaved }));
    expect(screen.getByRole("dialog", { name: zh.chat.wsEditorNewTitle })).toBeTruthy();
    fireEvent.click(screen.getByTestId("ws-editor-add"));
    await screen.findByText("shop-api");
    expect(dialogOpen).toHaveBeenCalledWith({ directory: true, multiple: true });
    expect((screen.getByTestId("ws-editor-name") as HTMLInputElement).value).toBe("shop-front");
    // 同一文件夹斜杠方向不同只算一个。
    expect(screen.getAllByRole("button", { name: /^移除 / })).toHaveLength(2);
    fireEvent.change(screen.getByTestId("ws-editor-name"), { target: { value: "shop 后台" } });
    fireEvent.click(screen.getByTestId("ws-editor-save"));
    await waitFor(() => expect(onSaved).toHaveBeenCalledWith(created));
    expect(invoke).toHaveBeenCalledWith("workspace_create", { name: "shop 后台", dirs: ["C:/w/shop-front", "C:/w/shop-api"] });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("编辑：带出现有名字和文件夹，移除一个后保存走 workspace_update；后端报错就地显示、弹窗不关", async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "workspace_update") throw "workspace/name_empty";
      return cmd === "workspace_list" ? [WS] : null;
    });
    render(<WorkspaceEditorHost />);
    act(() => openWorkspaceEditor({ hub: HUB }));
    expect((screen.getByTestId("ws-editor-name") as HTMLInputElement).value).toBe("shop 后台");
    expect(screen.getByText(zh.chat.wsEditorRemoveNote)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "移除 shop-api" }));
    fireEvent.click(screen.getByTestId("ws-editor-save"));
    expect(await screen.findByRole("alert")).toHaveProperty("textContent", "请给工作区起个名字");
    expect(invoke).toHaveBeenCalledWith("workspace_update", { hub: HUB, name: "shop 后台", dirs: ["C:/w/shop-front"] });
    expect(screen.getByRole("dialog")).toBeTruthy();
  });

  it("编辑：打开时重拉名册，刚被删掉的文件夹标成不在", async () => {
    const gone = { ...WS, dirs: [WS.dirs[0], { ...WS.dirs[1], exists: false }] };
    invoke.mockImplementation(async (cmd: string) => (cmd === "workspace_list" ? [gone] : null));
    render(<WorkspaceEditorHost />);
    act(() => openWorkspaceEditor({ hub: HUB }));
    expect(invoke).toHaveBeenCalledWith("workspace_list");
    await waitFor(() => expect(screen.getAllByText(zh.chat.wsEditorMissing).length).toBe(1));
  });

  it("手机：「添加文件夹」弹出的目录面板盖在弹窗上面，点得到（2026-12-06 实拍被弹窗遮罩压住）", async () => {
    (globalThis as Record<string, unknown>).__MEOWO_REMOTE__ = true;
    try {
      invoke.mockImplementation(async (cmd: string) =>
        cmd === "list_subdirectories" ? { path: null, parent: null, dirs: [{ name: "C:\\", path: "C:\\" }] } : null);
      render(<WorkspaceEditorHost />);
      act(() => openWorkspaceEditor({ hub: null }));
      fireEvent.click(screen.getByTestId("ws-editor-add"));
      const browse = await screen.findByTestId("ns-dirbrowse");
      expect(dialogOpen).not.toHaveBeenCalled();
      // 层级由 .is-above-modal 抬到弹窗之上（styles.css）；面板也不能落在弹窗遮罩里面，否则同样被盖住。
      const sheet = browse.closest(".chat-sheet")!;
      expect(sheet.classList.contains("is-above-modal")).toBe(true);
      expect(sheet.closest(".chat-modal-overlay")).toBeNull();
      expect(sheet.closest("[inert]")).toBeNull();
    } finally {
      delete (globalThis as Record<string, unknown>).__MEOWO_REMOTE__;
    }
  });

  it("手机全部目录面板：底部按钮条在滚动区外面，列表不会从它下面露出来（2026-12-06 实拍）", () => {
    render(<WorkspaceSheet cwd="" dirs={["C:/w/a", "C:/w/b"]} pinned={[]} onPick={() => {}} onBrowse={() => {}} onCreate={() => {}} onClose={() => {}} />);
    const browse = screen.getByTestId("nsp-m-browse");
    expect(browse.closest(".chat-sheet-foot")).toBeTruthy();
    expect(browse.closest(".chat-sheet-body")).toBeNull();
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
    fireEvent.click(screen.getByRole("button", { name: "shop 后台" }));
    expect(screen.getByText(zh.chat.wsFolderCount(2))).toBeTruthy();
    expect(screen.getByText("C:/w/meowo")).toBeTruthy();
    fireEvent.click(screen.getByTestId("nsp-ws-create"));
    expect(onCreate).toHaveBeenCalled();
  });

  it("侧栏组头：显示工作区名，不给「打开文件夹」", () => {
    render(<WorkspaceHeader cwd={HUB} count={1} folded={false} onToggle={vi.fn()} />);
    expect(screen.getByText("shop 后台")).toBeTruthy();
    expect(screen.queryByRole("button", { name: zh.sticker.openProjectDir })).toBeNull();
  });

  it("手机新建页：芯片显示工作区名；全部目录面板里工作区单列一节、带「N 个文件夹」，即使不在最近目录里", () => {
    const onPick = vi.fn();
    render(<ProjectChips cwd={HUB} dirs={[HUB, "C:/w/other"]} pinned={[]} onPick={onPick} onOpenAll={vi.fn()} />);
    expect(screen.getByTestId("nsp-m-workspace").textContent).toContain("shop 后台");
    cleanup();
    render(<WorkspaceSheet cwd="C:/w/other" dirs={["C:/w/other"]} pinned={[]} onPick={onPick} onBrowse={vi.fn()} onClose={vi.fn()} />);
    const sheet = screen.getByTestId("nsp-m-ws-sheet");
    expect(sheet.textContent).toContain(zh.chat.sidebarWorkspaces);
    expect(sheet.textContent).toContain(zh.chat.wsFolderCount(2));
    fireEvent.click(screen.getByText("shop 后台"));
    expect(onPick).toHaveBeenCalledWith(HUB);
  });

  it("手机快捷项每枚都带图标区分工作区和文件夹；两个文件夹撞名才补上一级目录", () => {
    // 新建工作区默认取第一个文件夹的名字，同名是常态：靠图标分，不补字。
    __setWorkspacesForTest([{ ...WS, name: "shop-front" }]);
    const hints = () => [...document.querySelectorAll(".nsp-m-chip-hint")].map((el) => el.textContent);
    render(<ProjectChips cwd="C:/w/other" dirs={["C:/w/other", HUB, "C:/workspace/shop-front"]} pinned={[]} onPick={vi.fn()} onOpenAll={vi.fn()} />);
    expect(hints()).toEqual([]);
    expect([...document.querySelectorAll(".nsp-m-chip")].every((chip) => chip.querySelector("svg"))).toBe(true);
    cleanup();
    render(<ProjectChips cwd="C:/a/dup" dirs={["C:/a/dup", "C:/b/dup", "C:/w/other"]} pinned={[]} onPick={vi.fn()} onOpenAll={vi.fn()} />);
    expect(hints()).toEqual(["b"]);
    cleanup();
    render(<ProjectChips cwd="C:/w/other" dirs={["C:/w/other", "C:/w/shop-api"]} pinned={[]} onPick={vi.fn()} onOpenAll={vi.fn()} />);
    expect(hints()).toEqual([]);
  });

  it("新建页下拉：工作区用叠起的文件夹图标，合着的按钮悬停提示列出它挂的文件夹而不是中枢目录", () => {
    render(<WorkspacePicker cwd={HUB} dirs={[HUB, "C:/w/other"]} onPick={vi.fn()} onPickFolder={vi.fn()} />);
    const btn = screen.getByTestId("nsp-workspace").querySelector<HTMLElement>(".nsp-ws-btn")!;
    expect(btn.dataset.tip).toBe("C:/w/shop-front\nC:/w/shop-api");
  });

  it("「从列表中移除」过的工作区不出现在新建页下拉和手机面板里", () => {
    __setWorkspacesForTest([{ ...WS, hidden: true }]);
    render(<WorkspacePicker cwd="" dirs={["C:/w/other"]} onPick={vi.fn()} onPickFolder={vi.fn()} />);
    fireEvent.click(screen.getByTestId("nsp-workspace").querySelector("button")!);
    expect(screen.queryByText("shop 后台")).toBeNull();
    cleanup();
    render(<WorkspaceSheet cwd="" dirs={["C:/w/other"]} pinned={[]} onPick={vi.fn()} onBrowse={vi.fn()} onClose={vi.fn()} />);
    expect(screen.getByTestId("nsp-m-ws-sheet").textContent).not.toContain("shop 后台");
  });
});
