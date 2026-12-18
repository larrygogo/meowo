// 应用内设置页集成测试：
// - 所有入口（侧栏底栏按钮、Ctrl/Cmd+,、命令面板、openSettingsAt、后端 chat-open-settings 事件、?settings 启动参数）
//   均在主对话窗内直接切入设置页，不再弹独立设置窗；
// - 返回应用钮、顶栏关闭钮、Esc、Ctrl+, 均可退出回到主界面；
// - 进出设置页期间主界面不卸载，选中会话、输入框草稿、消息滚动位置完整保留；
// - 设置页打开时 Ctrl+F 归设置搜索、Esc 先清搜索再退设置页，不误触发对话页快捷键或审批拒绝。
import { describe, expect, it, vi } from "vitest";
// 这里测的是 CLI 会话的旧对话页（桌面上已取消，只剩手机页在用，见 legacyTerminalPage.ts）。
vi.mock("./legacyTerminalPage", () => ({ legacyTerminalChatPage: () => true }));
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { adapter, chatUiReady, eventListeners, invoke } from "./chatWindow.harness";
import { ChatWindow } from "./ChatWindow";
import { zh } from "../i18n/zh";
import { openSettingsAt } from "../settingsNav";
import * as platform from "../platform";

vi.mock("@tauri-apps/api/app", () => ({ getVersion: vi.fn(() => Promise.resolve("0.8.8")) }));
vi.mock("../useUpdate", () => ({ useUpdate: () => ({ status: "idle", version: null }) }));

function setupWithSettings(sessionId: number) {
  const base = adapter.setup(sessionId);
  invoke.mockImplementation((command: string, args?: Record<string, unknown>) => {
    if (command === "get_settings") return Promise.resolve({ theme: "dark", language: "zh" });
    if (command === "set_settings") return Promise.resolve(undefined);
    if (command === "get_autostart") return Promise.resolve(false);
    if (command === "lead_workflow_installed") return Promise.resolve(false);
    if (command === "lead_provider_installations") return Promise.resolve([]);
    if (command === "team_workflow_state") return Promise.resolve({ installed: false, leadInstalled: false, conflict: null, personalDir: null, personalConfigError: null, blockedFiles: [] });
    if (command === "available_terminals") return Promise.resolve([]);
    if (command === "get_effective_proxy") return Promise.resolve(null);
    if (command === "git_tool_status") return Promise.resolve({ found: true, path: "git", version: "2.47", userName: "u", userEmail: "u@e", error: null });
    if (command === "forge_accounts") return Promise.resolve({ accounts: [], credentialSupported: true, pending: null });
    if (command === "remote_access_info") return Promise.resolve({ enabled: false, port: 18620, boundPort: null, token: "", lastError: null, ips: [] });
    if (command === "get_accounts") return Promise.resolve([]);
    if (command === "list_profiles") return Promise.resolve([]);
    if (command === "list_agent_extensions") return Promise.resolve([]);
    return base(command, args);
  });
}

describe("ChatWindow 应用内设置页", () => {
  it("macOS 把用量放到侧栏设置按钮上方，收起侧栏或进入设置后仍有唯一的用量入口", async () => {
    const mac = vi.spyOn(platform, "isMac").mockReturnValue(true);
    try {
      setupWithSettings(801);
      render(<ChatWindow />);
      await chatUiReady();
      const status = () => screen.getByTestId("chat-statusbar");
      const sidebar = () => status().closest(".chat-sidebar-footer");
      expect(sidebar()).toBeTruthy();
      fireEvent.click(screen.getByRole("button", { name: zh.sticker.openSettings }));
      const back = await screen.findByRole("button", { name: zh.settings.backToApp });
      expect(status().closest(".chat-window > .chat-statusbar-wrap")).toBeTruthy();
      fireEvent.click(back);
      await waitFor(() => expect(sidebar()).toBeTruthy());
      fireEvent.click(screen.getByRole("button", { name: zh.chat.sidebarCollapse }));
      await waitFor(() => expect(status().closest(".chat-window > .chat-statusbar-wrap")).toBeTruthy());
    } finally {
      mac.mockRestore();
    }
  });

  it("点侧栏设置钮原地切入设置页，返回应用后草稿与滚动位置完整保留", async () => {
    setupWithSettings(801);
    render(<ChatWindow />);
    await screen.findByText("适配-801");
    await chatUiReady();

    // 在主界面写入草稿并设定消息区滚动位置。
    const composer = adapter.box();
    fireEvent.change(composer, { target: { value: "切设置前未发送的草稿" } });
    const scroller = document.querySelector<HTMLElement>(".chat-scroll")!;
    scroller.scrollTop = 240;

    // 点击侧栏底部的「打开设置」按钮：原地进入应用内设置页，不再调用独立窗 open_settings。
    const statusWrapBefore = document.querySelector<HTMLElement>(".chat-statusbar-wrap");
    expect(statusWrapBefore?.hidden).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: zh.sticker.openSettings }));
    const backBtn = await screen.findByRole("button", { name: zh.settings.backToApp });
    expect(backBtn).toBeTruthy();
    // 底部额度状态条全局统一：设置页里也在。
    expect(document.querySelector<HTMLElement>(".chat-statusbar-wrap")?.hidden).toBe(false);
    expect(invoke.mock.calls.filter(([cmd]) => cmd === "open_settings")).toHaveLength(0);
    // 顶部面包屑显示「设置 / 通用」。
    const breadcrumb = screen.getByRole("navigation", { name: zh.settings.breadcrumbLabel });
    expect(breadcrumb.textContent).toContain(zh.settings.title);
    expect(breadcrumb.textContent).toContain(zh.settings.nav.general);

    // 切换分组到「外观」，面包屑同步更新。
    fireEvent.click(screen.getByText(zh.settings.nav.appearance, { selector: ".side-nav *" }));
    expect(breadcrumb.textContent).toContain(zh.settings.nav.appearance);

    // 点击「返回应用」回到主界面：草稿、会话、底部用量状态条和滚动位置都还在。
    fireEvent.click(backBtn);
    await waitFor(() => expect(screen.queryByRole("button", { name: zh.settings.backToApp })).toBeNull());
    expect(document.querySelector<HTMLElement>(".chat-statusbar-wrap")?.hidden).toBe(false);
    expect(adapter.box().value).toBe("切设置前未发送的草稿");
    expect(document.querySelector<HTMLElement>(".chat-scroll")!.scrollTop).toBe(240);
  });

  it("Ctrl+, 打开与关闭设置页，设置页内 Ctrl+F 聚焦设置搜索、Esc 先清词再退出", async () => {
    setupWithSettings(802);
    render(<ChatWindow />);
    await screen.findByText("适配-802");

    // Ctrl+, 打开设置页。
    fireEvent.keyDown(window, { key: ",", code: "Comma", ctrlKey: true });
    const searchInput = await screen.findByPlaceholderText(zh.settings.searchPlaceholder) as HTMLInputElement;

    // Ctrl+F 聚焦设置搜索框，而不触发底层对话搜索。
    fireEvent.keyDown(window, { key: "f", code: "KeyF", ctrlKey: true });
    expect(document.activeElement).toBe(searchInput);
    expect(document.querySelector(".chat-search")).toBeNull();

    // 输入搜索词后第一次按 Esc 只清空搜索，留在设置页。
    fireEvent.change(searchInput, { target: { value: "代理" } });
    fireEvent.keyDown(searchInput, { key: "Escape" });
    expect(searchInput.value).toBe("");
    expect(screen.getByRole("button", { name: zh.settings.backToApp })).toBeTruthy();

    // 搜索框为空时再按 Esc 直接退出设置页回到主界面。
    fireEvent.keyDown(searchInput, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("button", { name: zh.settings.backToApp })).toBeNull());

    // Cmd+, 同样可打开、再按一次关闭。
    fireEvent.keyDown(window, { key: ",", code: "Comma", metaKey: true });
    await screen.findByRole("button", { name: zh.settings.backToApp });
    fireEvent.keyDown(window, { key: ",", code: "Comma", metaKey: true });
    await waitFor(() => expect(screen.queryByRole("button", { name: zh.settings.backToApp })).toBeNull());
  });

  it("openSettingsAt 与后端 chat-open-settings 事件都能直达指定分区", async () => {
    setupWithSettings(803);
    render(<ChatWindow />);
    await screen.findByText("适配-803");

    // 窗内组件调用 openSettingsAt("github")：直接原地切到「代码托管」分区，不调后端 open_settings。
    act(() => openSettingsAt("github"));
    const breadcrumb = await screen.findByRole("navigation", { name: zh.settings.breadcrumbLabel });
    await waitFor(() => expect(breadcrumb.textContent).toContain(zh.settings.nav.github));
    expect(invoke.mock.calls.filter(([cmd]) => cmd === "open_settings")).toHaveLength(0);

    // 窗外入口（托盘/灵动岛/引导页）经后端发 chat-open-settings 事件切到「通知」分区。
    act(() => { eventListeners.get("chat-open-settings")?.({ payload: "notify" }); });
    await waitFor(() => expect(breadcrumb.textContent).toContain(zh.settings.nav.notify));

    // 点设置顶栏右侧关闭钮退出（区别于窗口标题栏的关闭窗按钮）。
    const settingsClose = document.querySelector<HTMLButtonElement>(".settings .main-bar .winclose");
    expect(settingsClose).toBeTruthy();
    fireEvent.click(settingsClose!);
    await waitFor(() => expect(screen.queryByRole("button", { name: zh.settings.backToApp })).toBeNull());
  });

  it("启动参数 ?settings=shortcuts&sessionId=804 首屏直达快捷键分区，返回后落在原会话", async () => {
    setupWithSettings(804);
    window.history.replaceState({}, "", "/?settings=shortcuts&sessionId=804");
    render(<ChatWindow />);
    const breadcrumb = await screen.findByRole("navigation", { name: zh.settings.breadcrumbLabel });
    expect(breadcrumb.textContent).toContain(zh.settings.nav.shortcuts);

    fireEvent.click(screen.getByRole("button", { name: zh.settings.backToApp }));
    await waitFor(() => expect(screen.queryByRole("button", { name: zh.settings.backToApp })).toBeNull());
    expect(await screen.findByText("适配-804")).toBeTruthy();
  });
});
