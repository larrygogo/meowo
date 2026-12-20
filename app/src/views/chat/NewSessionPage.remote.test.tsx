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
  localStorage.removeItem("meowo-last-agent");
  localStorage.removeItem("meowo-new-session-draft");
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
  it("手机选取中转模型后随本次新会话提交", async () => {
    api.newSession.mockResolvedValue(-5);
    api.getAccounts.mockResolvedValue([
      { provider: "claude", account: null, usage: null, usage_supported: false, active_is_api: true, pinned_model: "m-a", api_models: ["m-a", "m-b"], api_profile_id: "acc" },
    ]);
    render(<NewSessionPage prefill={{ cwd: "C:/work/web-app" }} onLaunched={vi.fn()} onClose={vi.fn()} />);
    const model = await screen.findByTestId("nsp-option-model");
    await waitFor(() => expect(model.textContent).toContain("M A"));
    fireEvent.click(model.querySelector("button") ?? model);
    fireEvent.click(await screen.findByRole("menuitem", { name: /M B/ }));
    expect(model.textContent).toContain("M B");
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(api.newSession).toHaveBeenCalledWith(expect.any(String), "claude", expect.objectContaining({ model: "m-b", relay_profile: "acc" })));
  });

  it("点最近项目芯片选目录，不写第一句话也能启动", async () => {
    api.newSession.mockResolvedValue(-5);
    const onLaunched = vi.fn();
    render(<NewSessionPage prefill={{ cwd: "C:/work/web-app" }} onLaunched={onLaunched} onClose={vi.fn()} />);
    const chips = await screen.findByRole("group", { name: zh.newSession.dir });
    await waitFor(() => expect(within(chips).getByRole("button", { name: "billing" })).toBeTruthy());
    // 手机不抢焦点：一聚焦就弹软键盘盖住半屏。
    expect(document.activeElement).not.toBe(screen.getByTestId("nsp-input"));
    fireEvent.click(within(chips).getByRole("button", { name: "billing" }));
    // 选中的挪到打头那枚「当前目录」上，原来的当前目录退成快捷项。
    expect(screen.getByTestId("nsp-m-workspace").textContent).toContain("billing");
    expect(within(chips).getByRole("button", { name: "web-app" })).toBeTruthy();
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(onLaunched).toHaveBeenCalledWith(-5, "claude", "", []));
    expect(api.newSession.mock.calls[0][0]).toMatch(/billing$/);
  });

  it("触屏上回车换行不启动，Ctrl+Enter 仍启动", async () => {
    const matchMedia = window.matchMedia;
    window.matchMedia = ((query: string) => ({ matches: query === "(pointer: coarse)", addEventListener() {}, removeEventListener() {} })) as never;
    try {
      api.newSession.mockResolvedValue(-6);
      const onLaunched = vi.fn();
      render(<NewSessionPage prefill={{ cwd: "C:/work/web-app" }} onLaunched={onLaunched} onClose={vi.fn()} />);
      const input = screen.getByTestId("nsp-input");
      expect(input.getAttribute("enterkeyhint")).toBe("enter");
      fireEvent.change(input, { target: { value: "第一段" } });
      fireEvent.keyDown(input, { key: "Enter" });
      await new Promise((resolve) => setTimeout(resolve, 20));
      expect(api.newSession).not.toHaveBeenCalled();
      fireEvent.keyDown(input, { key: "Enter", ctrlKey: true });
      await waitFor(() => expect(onLaunched).toHaveBeenCalled());
    } finally {
      window.matchMedia = matchMedia;
    }
  });

  it("最近目录多时，排在后面的从「当前目录」底部面板一下选中，不用横滑到底", async () => {
    const many = ["a", "b", "c", "d", "e", "f", "g", "oldest"].map((name) => "C:/work/" + name);
    api.recentCwds.mockResolvedValue(many);
    render(<NewSessionPage prefill={{ cwd: "C:/work/a" }} onLaunched={vi.fn()} onClose={vi.fn()} />);
    const chips = await screen.findByRole("group", { name: zh.newSession.dir });
    await waitFor(() => expect(within(chips).getByRole("button", { name: "b" })).toBeTruthy());
    // 一排只放当前 + 3 个快捷项，最老的不在芯片里。
    expect(within(chips).getAllByRole("button").length).toBe(4);
    expect(within(chips).queryByRole("button", { name: "oldest" })).toBeNull();
    fireEvent.click(screen.getByTestId("nsp-m-workspace"));
    const sheet = await screen.findByTestId("nsp-m-ws-sheet");
    fireEvent.click(within(sheet).getByText("oldest"));
    await waitFor(() => expect(screen.getByTestId("nsp-m-workspace").textContent).toContain("oldest"));
    expect(screen.queryByTestId("nsp-m-ws-sheet")).toBeNull();
  });

  it("点 Agent 名字在底部面板里换一家", async () => {
    render(<NewSessionPage prefill={{ cwd: "C:/work/web-app" }} onLaunched={vi.fn()} onClose={vi.fn()} />);
    fireEvent.click(await screen.findByTestId("nsp-agent"));
    fireEvent.click(await screen.findByTestId("nsp-agent-codex"));
    await waitFor(() => expect(screen.getByTestId("nsp-agent").textContent).toContain("Codex"));
    // 手机上 Agent 不再在输入框底部重复一枚胶囊。
    expect(document.querySelectorAll('[data-testid="nsp-agent"]').length).toBe(1);
  });

  it("「浏览其他目录」逐级下钻后选中当前这一级", async () => {
    api.listSubdirectories.mockImplementation(async (path?: string) => (path === "C:/work/web-app/packages"
      ? { path: "C:/work/web-app/packages", parent: "C:/work/web-app", dirs: [] }
      : { path: "C:/work/web-app", parent: "C:/work", dirs: [{ name: "packages", path: "C:/work/web-app/packages" }] }));
    render(<NewSessionPage prefill={{ cwd: "C:/work/web-app" }} onLaunched={vi.fn()} onClose={vi.fn()} />);
    fireEvent.click(await screen.findByTestId("nsp-m-workspace"));
    fireEvent.click(await screen.findByTestId("nsp-m-browse"));
    // 不叠面板：工作区面板先收起，再出逐级浏览。
    expect(screen.queryByTestId("nsp-m-ws-sheet")).toBeNull();
    fireEvent.click(await screen.findByText("packages"));
    fireEvent.click(await screen.findByText(zh.newSession.pickHere));
    await waitFor(() => expect(screen.getByTestId("nsp-m-workspace").textContent).toContain("packages"));
  });

  // 原在旧表单浮层上验（2026-12-05 随浮层删除迁来）：两级都列不了时把原因说出来，此前纯静默，点了「浏览」像卡死（自审 L12）。
  it("浏览时当前目录和磁盘列表都列不了：面板里说出原因", async () => {
    api.listSubdirectories.mockRejectedValue("权限拒绝");
    render(<NewSessionPage prefill={{ cwd: "C:/work/web-app" }} onLaunched={vi.fn()} onClose={vi.fn()} />);
    fireEvent.click(await screen.findByTestId("nsp-m-workspace"));
    fireEvent.click(await screen.findByTestId("nsp-m-browse"));
    const browser = await screen.findByTestId("ns-dirbrowse");
    expect((await within(browser).findByRole("alert")).textContent).toContain("权限拒绝");
    // 先试当前目录，再退到磁盘列表，两级都试过才报。
    expect(api.listSubdirectories).toHaveBeenCalledWith("C:\\work\\web-app");
    expect(api.listSubdirectories).toHaveBeenCalledWith(undefined);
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
