import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

// 手机远程页的新建会话（2026-12-04 打样 A）：和桌面同一张新建页，换成手机排法——最近项目芯片、
// Agent 名字点开底部面板、「浏览…」底部面板逐级选目录；登录 / 安装要在电脑上做，说明原因而不是给死按钮（m10）。
const api = vi.hoisted(() => ({
  newSession: vi.fn(), recentCwds: vi.fn(), checkProviderHooks: vi.fn(), getSettings: vi.fn(),
  listAgents: vi.fn(), getAccounts: vi.fn(), repairProviderHooks: vi.fn(), listSubdirectories: vi.fn(),
  getSessionAdminPage: vi.fn(), leadProviderInstallations: vi.fn(),
}));
vi.mock("../../api", async (orig) => ({ ...(await orig<typeof import("../../api")>()), ...api }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}), emit: vi.fn(() => Promise.resolve()) }));

import { NewSessionPage } from "./NewSessionPage";
import { descriptors } from "../../test/agents";
import { zh } from "../../i18n/zh";

beforeEach(() => {
  (globalThis as Record<string, unknown>).__MEOWO_REMOTE__ = true;
  Object.values(api).forEach((m) => m.mockReset());
  api.recentCwds.mockResolvedValue(["C:/work/web-app", "C:/work/billing"]);
  api.checkProviderHooks.mockResolvedValue("installed");
  api.leadProviderInstallations.mockResolvedValue([]);
  api.getSettings.mockResolvedValue({ default_agent: "claude" });
  api.listAgents.mockResolvedValue(descriptors(["claude", "codex"]));
  api.getAccounts.mockResolvedValue([
    { provider: "claude", account: { email: "a@b.c" }, usage: null, usage_supported: true },
    { provider: "codex", account: { login_label: "API Key" }, usage: null, usage_supported: false },
  ]);
  api.getSessionAdminPage.mockResolvedValue({ items: [], total: 0 });
});
afterEach(() => { cleanup(); delete (globalThis as Record<string, unknown>).__MEOWO_REMOTE__; });

describe("手机新建会话页", () => {
  it("点最近项目芯片选目录，不写第一句话也能启动", async () => {
    api.newSession.mockResolvedValue(-5);
    const onLaunched = vi.fn();
    render(<NewSessionPage prefill={{ cwd: "C:/work/web-app" }} onLaunched={onLaunched} onClose={vi.fn()} />);
    const chips = await screen.findByRole("radiogroup");
    await waitFor(() => expect(within(chips).getByRole("radio", { name: "billing" })).toBeTruthy());
    // 手机不抢焦点：一聚焦就弹软键盘盖住半屏。
    expect(document.activeElement).not.toBe(screen.getByTestId("nsp-input"));
    fireEvent.click(within(chips).getByRole("radio", { name: "billing" }));
    expect(within(chips).getByRole("radio", { name: "billing" }).getAttribute("aria-checked")).toBe("true");
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(onLaunched).toHaveBeenCalledWith(-5, "claude", "", []));
    expect(api.newSession.mock.calls[0][0]).toMatch(/billing$/);
  });

  it("点 Agent 名字在底部面板里换一家", async () => {
    render(<NewSessionPage prefill={{ cwd: "C:/work/web-app" }} onLaunched={vi.fn()} onClose={vi.fn()} />);
    fireEvent.click(await screen.findByTestId("nsp-agent"));
    fireEvent.click(await screen.findByTestId("nsp-agent-codex"));
    await waitFor(() => expect(screen.getByTestId("nsp-agent").textContent).toContain("Codex"));
    // 手机上 Agent 不再在输入框底部重复一枚胶囊。
    expect(document.querySelectorAll('[data-testid="nsp-agent"]').length).toBe(1);
  });

  it("「浏览…」逐级下钻后选中当前这一级", async () => {
    api.listSubdirectories.mockImplementation(async (path?: string) => (path === "C:/work/web-app/packages"
      ? { path: "C:/work/web-app/packages", parent: "C:/work/web-app", dirs: [] }
      : { path: "C:/work/web-app", parent: "C:/work", dirs: [{ name: "packages", path: "C:/work/web-app/packages" }] }));
    render(<NewSessionPage prefill={{ cwd: "C:/work/web-app" }} onLaunched={vi.fn()} onClose={vi.fn()} />);
    fireEvent.click(await screen.findByTestId("nsp-m-browse"));
    fireEvent.click(await screen.findByText("packages"));
    fireEvent.click(await screen.findByText(zh.newSession.pickHere));
    const chips = screen.getByRole("radiogroup");
    await waitFor(() => expect(within(chips).getByRole("radio", { name: "packages" }).getAttribute("aria-checked")).toBe("true"));
  });

  it("× 关掉新建页", async () => {
    const onClose = vi.fn();
    render(<NewSessionPage prefill={{}} onLaunched={vi.fn()} onClose={onClose} />);
    fireEvent.click(await screen.findByRole("button", { name: zh.newSession.cancel }));
    expect(onClose).toHaveBeenCalled();
  });

  it("尚未接入时手机上也能直接修复，不写去桌面端", async () => {
    api.checkProviderHooks.mockResolvedValue("missing");
    api.repairProviderHooks.mockResolvedValue({ status: "installed", reason: null });
    render(<NewSessionPage prefill={{ cwd: "C:/work/web-app" }} onLaunched={vi.fn()} />);
    fireEvent.click(await screen.findByText(zh.newSession.repairHooks));
    await waitFor(() => expect(api.repairProviderHooks).toHaveBeenCalledWith("claude"));
    expect(document.body.textContent).not.toMatch(/桌面端/);
  });

  it("没登录、没装 CLI 时说明为什么手机上做不了，不给死按钮", async () => {
    api.getAccounts.mockResolvedValue([{ provider: "claude", account: null, usage: null, usage_supported: true }]);
    api.listAgents.mockResolvedValue(descriptors(["claude"]));
    render(<NewSessionPage prefill={{ cwd: "C:/work/web-app" }} onLaunched={vi.fn()} />);
    expect(await screen.findByText(zh.newSession.loginOnHost)).toBeTruthy();
    expect(screen.queryByText(zh.newSession.login)).toBeNull();
    cleanup();
    api.listAgents.mockResolvedValue(descriptors([]));
    render(<NewSessionPage prefill={{ cwd: "C:/work/web-app" }} onLaunched={vi.fn()} />);
    expect(await screen.findByText(zh.newSession.installOnHost)).toBeTruthy();
    expect(screen.queryByText(zh.newSession.goInstall)).toBeNull();
  });
});
