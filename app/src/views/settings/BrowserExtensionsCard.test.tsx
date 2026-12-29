import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

const api = vi.hoisted(() => ({
  listBrowserExtensions: vi.fn(),
  setBrowserExtensionsEnabled: vi.fn(),
  toggleBrowserExtension: vi.fn(),
  addCustomBrowserExtension: vi.fn(),
  removeCustomBrowserExtension: vi.fn(),
  openBrowserExtensionPage: vi.fn(),
}));
const dialog = vi.hoisted(() => ({ open: vi.fn() }));
const platform = vi.hoisted(() => ({ isWindows: vi.fn(() => true) }));

vi.mock("../../api", async (orig) => ({ ...(await orig<typeof import("../../api")>()), ...api }));
vi.mock("@tauri-apps/plugin-dialog", () => dialog);
vi.mock("../../platform", () => platform);
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));

import { BrowserExtensionsCard } from "./BrowserExtensionsCard";
import { zh } from "../../i18n/zh";

const SAMPLE_LIST = {
  supported: true,
  enabled: true,
  extensions: [
    {
      key: "edge:Default:dppgmdbiimibapkepcbdbmkaabgiofem",
      source: "edge" as const,
      id: "dppgmdbiimibapkepcbdbmkaabgiofem",
      profile: "Default",
      path: "C:/edge/ext/8.12.51.2_0",
      name: "1Password",
      version: "8.12.51.2",
      enabled: true,
      hasKey: true,
      hasOpenPage: true,
      usesSidePanel: false,
      status: "loaded" as const,
      error: null,
    },
    {
      key: "custom:C:/ext/darkreader",
      source: "custom" as const,
      id: null,
      profile: null,
      path: "C:/ext/darkreader",
      name: "Dark Reader",
      version: "4.9.0",
      enabled: false,
      hasKey: false,
      hasOpenPage: true,
      usesSidePanel: true,
      status: "idle" as const,
      error: null,
    },
  ],
};

beforeEach(() => {
  platform.isWindows.mockReturnValue(true);
  api.listBrowserExtensions.mockResolvedValue(SAMPLE_LIST);
  api.setBrowserExtensionsEnabled.mockResolvedValue({ ...SAMPLE_LIST, enabled: false });
  api.toggleBrowserExtension.mockResolvedValue(SAMPLE_LIST);
  api.addCustomBrowserExtension.mockResolvedValue(SAMPLE_LIST);
  api.removeCustomBrowserExtension.mockResolvedValue(SAMPLE_LIST);
  api.openBrowserExtensionPage.mockResolvedValue(undefined);
  dialog.open.mockResolvedValue("C:/ext/new-ext");
});

afterEach(() => {
  cleanup();
  Object.values(api).forEach((m) => m.mockReset());
  dialog.open.mockReset();
  platform.isWindows.mockReset();
});

describe("BrowserExtensionsCard", () => {
  it("非 Windows 平台不显示开关", () => {
    platform.isWindows.mockReturnValue(false);
    const { container } = render(<BrowserExtensionsCard />);
    expect(container.firstChild).toBeNull();
  });

  it("开启后显示常驻数据隔离提示、扩展列表与操作按钮", async () => {
    render(<BrowserExtensionsCard />);
    const master = await screen.findByRole("switch", { name: zh.settings.browserExt.title });
    expect(master.getAttribute("aria-checked")).toBe("true");
    expect(screen.getByText(zh.settings.browserExt.isolatedNotice)).toBeTruthy();
    expect(screen.getByText("1Password")).toBeTruthy();
    expect(screen.getByText("Dark Reader")).toBeTruthy();
    expect(screen.getByText(zh.settings.browserExt.statusLoaded)).toBeTruthy();
    expect(screen.getByText(zh.settings.browserExt.sidePanelHint)).toBeTruthy();
    expect(screen.getByText(zh.settings.browserExt.noKeyHint)).toBeTruthy();
  });

  it("点击总开关与子开关分别调用后端命令", async () => {
    render(<BrowserExtensionsCard />);
    const extSwitch = await screen.findByRole("switch", { name: "1Password" });
    fireEvent.click(extSwitch);
    await waitFor(() =>
      expect(api.toggleBrowserExtension).toHaveBeenCalledWith("edge:Default:dppgmdbiimibapkepcbdbmkaabgiofem", false),
    );
    const master = screen.getByRole("switch", { name: zh.settings.browserExt.title });
    fireEvent.click(master);
    await waitFor(() => expect(api.setBrowserExtensionsEnabled).toHaveBeenCalledWith(false));
  });

  it("添加目录失败时展示双语映射错误", async () => {
    api.addCustomBrowserExtension.mockRejectedValueOnce("browser_ext/bad_dir");
    render(<BrowserExtensionsCard />);
    const btn = await screen.findByRole("button", { name: zh.settings.browserExt.addFolder });
    fireEvent.click(btn);
    await waitFor(() => expect(api.addCustomBrowserExtension).toHaveBeenCalledWith("C:/ext/new-ext"));
    expect(await screen.findByRole("alert")).toBeTruthy();
    expect(screen.getByRole("alert").textContent).toContain("manifest.json");
  });

  it("已加载且有设置页的扩展可点击打开设置", async () => {
    render(<BrowserExtensionsCard />);
    const openBtn = await screen.findByRole("button", { name: zh.settings.browserExt.openPage });
    fireEvent.click(openBtn);
    await waitFor(() =>
      expect(api.openBrowserExtensionPage).toHaveBeenCalledWith("edge:Default:dppgmdbiimibapkepcbdbmkaabgiofem"),
    );
  });

  it("总开关关闭时隐藏扩展列表和数据隔离提示", async () => {
    api.listBrowserExtensions.mockResolvedValue({ ...SAMPLE_LIST, enabled: false });
    render(<BrowserExtensionsCard />);
    const master = await screen.findByRole("switch", { name: zh.settings.browserExt.title });
    expect(master.getAttribute("aria-checked")).toBe("false");
    expect(screen.queryByText(zh.settings.browserExt.isolatedNotice)).toBeNull();
    expect(screen.queryByText("1Password")).toBeNull();
  });
});
