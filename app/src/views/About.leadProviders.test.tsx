import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { StrictMode } from "react";

const api = vi.hoisted(() => ({ leadProviderInstallations: vi.fn(), setLeadProviderEnabled: vi.fn() }));
vi.mock("../api", async (original) => ({ ...(await original<typeof import("../api")>()), ...api }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(() => Promise.resolve(false)) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));

import { LeadProviderRows } from "./About";
import type { LeadProviderInstallationDto } from "../api";
import { zh } from "../i18n/zh";
import { formatBackendError } from "../i18n/errors";

function row(provider: string, values: Partial<LeadProviderInstallationDto> = {}): LeadProviderInstallationDto {
  return { provider, name: provider, profileId: null, profileName: null, version: "test", configured: true, supported: true, managed: false, installed: false, assetsInstalled: false, hooksInstalled: false, automaticContinue: false, notes: [], reason: null, ...values };
}
beforeEach(() => { api.leadProviderInstallations.mockResolvedValue([row("codex"), row("kimi"), row("opencode")]); });
afterEach(() => { cleanup(); vi.clearAllMocks(); });

describe("Lead 按 Provider / 账号独立安装", () => {
  it("默认账号装过 Lead 不代表当前账号已安装，切换后按真实账号标记", async () => {
    api.leadProviderInstallations.mockResolvedValue([
      row("kimi", { managed: true, installed: true, automaticContinue: true }),
      row("kimi", { profileId: "work", profileName: "工作" }),
    ]);
    const { rerender } = render(<LeadProviderRows activeProfiles={{ kimi: "work" }} />);
    const active = (await screen.findByText("当前账号")).closest(".row");
    expect(active?.textContent).toContain("kimi · 工作");
    expect(active?.textContent).toContain(zh.settings.leadNotInstalled);
    expect(screen.getByText(/用 Lead/)).toBeTruthy();
    rerender(<LeadProviderRows activeProfiles={{}} />);
    const fallback = screen.getByText("当前账号").closest(".row");
    expect(fallback?.textContent).toContain("kimi · 默认账号");
    expect(fallback?.textContent).toContain("终端");
  });

  it("共享目录账号说明无法单装的原因", () => {
    expect(formatBackendError("lead/shared_profile", "zh")).toContain("共用默认目录");
    expect(formatBackendError("lead/shared_profile", "en")).toContain("default directory");
  });

  it("StrictMode重新挂载后旧查询晚到不能覆盖本轮安装状态", async () => {
    let oldResult!: (rows: LeadProviderInstallationDto[]) => void;
    let currentResult!: (rows: LeadProviderInstallationDto[]) => void;
    api.leadProviderInstallations.mockReturnValueOnce(new Promise<LeadProviderInstallationDto[]>((resolve) => { oldResult = resolve; }))
      .mockReturnValueOnce(new Promise<LeadProviderInstallationDto[]>((resolve) => { currentResult = resolve; }));
    render(<StrictMode><LeadProviderRows /></StrictMode>);
    await waitFor(() => expect(api.leadProviderInstallations).toHaveBeenCalledTimes(2));
    await act(async () => { currentResult([row("opencode")]); });
    expect(await screen.findByRole("button", { name: `${zh.settings.leadInstall} opencode` })).toBeTruthy();
    await act(async () => { oldResult([row("kimi")]); });
    expect(screen.queryByRole("button", { name: `${zh.settings.leadInstall} kimi` })).toBeNull();
    expect(screen.getByRole("button", { name: `${zh.settings.leadInstall} opencode` })).toBeTruthy();
  });
  it("安装单个 CLI 后保留其他项，并明确自动继续仍不可用", async () => {
    api.setLeadProviderEnabled.mockResolvedValue(row("opencode", { managed: true, installed: true, assetsInstalled: true, hooksInstalled: true }));
    render(<LeadProviderRows />);
    fireEvent.click(await screen.findByRole("button", { name: `${zh.settings.leadInstall} opencode` }));
    await waitFor(() => expect(api.setLeadProviderEnabled).toHaveBeenCalledWith("opencode", null, true));
    expect(await screen.findByText(zh.settings.leadInstalledNoContinue)).toBeTruthy();
    expect(screen.queryByText(zh.settings.leadInstalled)).toBeNull();
    expect(screen.getAllByText(zh.settings.leadNotInstalled)).toHaveLength(2);
    expect(screen.getByRole("button", { name: `${zh.settings.leadUninstall} opencode` })).toBeTruthy();
  });

  // 「自动继续的副作用说明」（LeadCap::continue_notes）唯一的一条出自 gemini（对话框开着时也会开新一轮），
  // 随 gemini 退役删除。机制保留；有 provider 再声明说明时补回渲染用例。

  it("未知版本仍允许卸载托管文件，不允许重新安装", async () => {
    const old = row("kimi", { supported: false, managed: true, reason: "lead/version_unsupported" });
    api.leadProviderInstallations.mockResolvedValue([old]); api.setLeadProviderEnabled.mockResolvedValue({ ...old, managed: false });
    render(<LeadProviderRows />);
    const install = await screen.findByRole("button", { name: `${zh.settings.leadInstall} kimi` });
    expect((install as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText(formatBackendError(old.reason!, "zh"))).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: `${zh.settings.leadUninstall} kimi` }));
    await waitFor(() => expect(api.setLeadProviderEnabled).toHaveBeenCalledWith("kimi", null, false));
    await waitFor(() => expect(screen.queryByRole("button", { name: `${zh.settings.leadUninstall} kimi` })).toBeNull());
  });

  it("操作只指向选中账号，同一请求未完成时不能重复提交", async () => {
    api.leadProviderInstallations.mockResolvedValue([row("codex"), row("codex", { profileId: "work", profileName: "工作" })]);
    let finish!: (value: LeadProviderInstallationDto) => void;
    api.setLeadProviderEnabled.mockReturnValue(new Promise<LeadProviderInstallationDto>((resolve) => { finish = resolve; }));
    render(<LeadProviderRows />);
    const button = await screen.findByRole("button", { name: `${zh.settings.leadInstall} codex · 工作` });
    fireEvent.click(button); fireEvent.click(button);
    expect(api.setLeadProviderEnabled).toHaveBeenCalledTimes(1);
    expect(api.setLeadProviderEnabled).toHaveBeenCalledWith("codex", "work", true);
    finish(row("codex", { profileId: "work", profileName: "工作", managed: true, installed: true }));
    expect(await screen.findByRole("button", { name: `${zh.settings.leadUninstall} codex · 工作` })).toBeTruthy();
    expect(screen.getByRole("button", { name: `${zh.settings.leadInstall} codex · 默认账号` })).toBeTruthy();
  });

  it("安装失败显示双语错误，保留原状态，允许重试", async () => {
    api.setLeadProviderEnabled.mockRejectedValue("lead/user_file_exists");
    render(<LeadProviderRows />);
    const button = await screen.findByRole("button", { name: `${zh.settings.leadInstall} opencode` });
    fireEvent.click(button);
    expect((await screen.findByRole("alert")).textContent).toContain(formatBackendError("lead/user_file_exists", "zh"));
    await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
    expect(screen.getAllByText(zh.settings.leadNotInstalled)).toHaveLength(3);
  });
});
