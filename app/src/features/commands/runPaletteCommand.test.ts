// 命令面板的分发（runPaletteCommand）：面板类先交给面板宿主，其余每条映射到窗口已有动作。
import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ openNewSessionWindow: vi.fn(), openLink: vi.fn() }));
vi.mock("../../api", async (importActual) => ({
  ...(await importActual<typeof import("../../api")>()),
  openNewSessionWindow: api.openNewSessionWindow,
  openLink: api.openLink,
}));
const tools = vi.hoisted(() => ({ openFolderWith: vi.fn() }));
vi.mock("../../views/chat/TitleBarTools", async (importActual) => ({
  ...(await importActual<typeof import("../../views/chat/TitleBarTools")>()),
  openFolderWith: tools.openFolderWith,
}));
const viewPref = vi.hoisted(() => ({ remember: vi.fn() }));
vi.mock("../../views/chat/viewPref", async (importActual) => ({
  ...(await importActual<typeof import("../../views/chat/viewPref")>()),
  rememberViewPref: viewPref.remember,
}));

const { runPaletteCommand } = await import("./runPaletteCommand");
const { OPEN_WITH_PREFIX } = await import("../../views/chat/paletteCommands");

type Deps = Parameters<typeof runPaletteCommand>[1];

function deps(overrides: Partial<Deps> = {}): Deps {
  return {
    runPanelCommand: vi.fn(() => false),
    setView: vi.fn(),
    toggleSidebar: vi.fn(),
    focusSidebarSearch: vi.fn(),
    openTranscriptSearch: vi.fn(),
    jumpToLatest: vi.fn(),
    showShortcuts: vi.fn(),
    openSettings: vi.fn(),
    modelButtonRef: { current: null },
    permissionButtonRef: { current: null },
    pullRequest: null,
    cwd: "C:\\repo",
    setSendError: vi.fn(),
    locale: "zh-CN",
    ...overrides,
  };
}

beforeEach(() => {
  api.openNewSessionWindow.mockReset().mockResolvedValue(undefined);
  api.openLink.mockReset().mockResolvedValue(undefined);
  tools.openFolderWith.mockReset();
  viewPref.remember.mockReset();
});

describe("runPaletteCommand", () => {
  it("面板宿主认得的命令交给它，不再往下分发", () => {
    const d = deps({ runPanelCommand: vi.fn(() => true) });
    runPaletteCommand("toggle-sidebar", d);
    expect(d.runPanelCommand).toHaveBeenCalledWith("toggle-sidebar");
    expect(d.toggleSidebar).not.toHaveBeenCalled();
  });

  it("新建会话、切视图（并记住）、收展侧栏、聚焦搜索、区内搜索、跳到最新、速查表、设置", () => {
    const d = deps();
    runPaletteCommand("new-session", d);
    expect(api.openNewSessionWindow).toHaveBeenCalledTimes(1);
    runPaletteCommand("view-chat", d);
    expect(viewPref.remember).toHaveBeenLastCalledWith("chat");
    expect(d.setView).toHaveBeenLastCalledWith("chat");
    runPaletteCommand("view-terminal", d);
    expect(viewPref.remember).toHaveBeenLastCalledWith("terminal");
    expect(d.setView).toHaveBeenLastCalledWith("terminal");
    runPaletteCommand("toggle-sidebar", d);
    expect(d.toggleSidebar).toHaveBeenCalledTimes(1);
    runPaletteCommand("focus-search", d);
    expect(d.focusSidebarSearch).toHaveBeenCalledTimes(1);
    runPaletteCommand("search-transcript", d);
    expect(d.openTranscriptSearch).toHaveBeenCalledTimes(1);
    runPaletteCommand("jump-latest", d);
    expect(d.jumpToLatest).toHaveBeenCalledTimes(1);
    runPaletteCommand("show-shortcuts", d);
    expect(d.showShortcuts).toHaveBeenCalledTimes(1);
    runPaletteCommand("open-settings", d);
    expect(d.openSettings).toHaveBeenCalledTimes(1);
  });

  it("切换模型 / 权限等于点一下底栏按钮；按钮不在时什么都不做", () => {
    const model = document.createElement("button");
    const permission = document.createElement("button");
    const onModel = vi.fn();
    const onPermission = vi.fn();
    model.addEventListener("click", onModel);
    permission.addEventListener("click", onPermission);
    runPaletteCommand("switch-model", deps({ modelButtonRef: { current: model } }));
    runPaletteCommand("switch-permission", deps({ permissionButtonRef: { current: permission } }));
    expect(onModel).toHaveBeenCalledTimes(1);
    expect(onPermission).toHaveBeenCalledTimes(1);
    expect(() => runPaletteCommand("switch-model", deps())).not.toThrow();
  });

  it("打开 PR 只在标题栏查到 PR 时打开链接", () => {
    runPaletteCommand("open-pr", deps());
    expect(api.openLink).not.toHaveBeenCalled();
    runPaletteCommand("open-pr", deps({ pullRequest: { number: 7, url: "https://example.com/pr/7" } as Deps["pullRequest"] }));
    expect(api.openLink).toHaveBeenCalledWith("https://example.com/pr/7");
  });

  it("打开方式：有目录才打开，报错走 setSendError", () => {
    const d = deps();
    runPaletteCommand(`${OPEN_WITH_PREFIX}vscode`, d);
    expect(tools.openFolderWith).toHaveBeenCalledWith("C:\\repo", "vscode", d.setSendError, "zh-CN");
    runPaletteCommand(`${OPEN_WITH_PREFIX}vscode`, deps({ cwd: null }));
    expect(tools.openFolderWith).toHaveBeenCalledTimes(1);
  });

  it("不认识的命令什么都不做", () => {
    const d = deps();
    runPaletteCommand("nope", d);
    for (const fn of [d.setView, d.toggleSidebar, d.focusSidebarSearch, d.openTranscriptSearch, d.jumpToLatest, d.showShortcuts, d.openSettings]) {
      expect(fn).not.toHaveBeenCalled();
    }
    expect(tools.openFolderWith).not.toHaveBeenCalled();
  });
});
