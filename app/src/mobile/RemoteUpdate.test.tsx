import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RemoteUpdateStatus } from "../api";
import { zh } from "../i18n/zh";

const api = vi.hoisted(() => ({
  remoteUpdateStatus: vi.fn(),
  remoteUpdateCheck: vi.fn(),
  remoteUpdateStart: vi.fn(),
  remoteHostAlive: vi.fn(),
}));
vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));
const restart = vi.hoisted(() => ({ running: 0 }));
vi.mock("../updateRestart", () => ({ sessionsInterruptedByRestart: async () => restart.running }));
const confirm = vi.hoisted(() => ({ appConfirm: vi.fn(async () => true) }));
vi.mock("../confirm", () => confirm);

import { RemoteUpdatePanel } from "./RemoteUpdate";

const status = (over: Partial<RemoteUpdateStatus> = {}): RemoteUpdateStatus => ({
  current: "0.9.0-beta.2",
  phase: "idle",
  version: null,
  downloaded: 0,
  total: null,
  error: null,
  ...over,
});

/** 推进轮询一跳并等它的 promise 落地。 */
const tick = async (ms = 1000) => {
  await act(async () => { await vi.advanceTimersByTimeAsync(ms); });
};

/// 手机设置 › 软件更新：打开就检查，点一次「更新并重启」，电脑那边下载、安装、重启，手机跟进度、重连后刷新。
describe("RemoteUpdatePanel", () => {
  beforeEach(() => {
    vi.useFakeTimers({ toFake: ["setTimeout", "setInterval", "clearInterval", "clearTimeout", "Date"] });
    restart.running = 0;
    api.remoteUpdateStatus.mockResolvedValue(status());
    api.remoteUpdateCheck.mockResolvedValue({ current: "0.9.0-beta.2", available: "0.9.0-beta.3", body: "- 修了一个 bug" });
    api.remoteUpdateStart.mockResolvedValue(undefined);
    // 默认电脑不在线：重连期间的探测失败。
    api.remoteHostAlive.mockRejectedValue(new Error("Failed to fetch"));
  });
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.clearAllMocks();
  });

  it("打开即检查：显示电脑上的版本、新版本号和更新说明", async () => {
    render(<RemoteUpdatePanel reload={() => {}} />);
    await tick(0);
    expect(screen.getByText("Meowo 0.9.0-beta.3")).toBeTruthy();
    expect(screen.getByText(zh.remote.updateFrom("0.9.0-beta.2"))).toBeTruthy();
    expect(screen.getByText(zh.remote.updateChipBeta)).toBeTruthy();
    expect(screen.getByText(/修了一个 bug/)).toBeTruthy();
    expect(screen.getByRole("button", { name: zh.remote.updateNow })).toBeTruthy();
  });

  // 2026-12-06 用户实拍：页面一打开就一直闪。默认 reload 是内联箭头函数，每次渲染都变，带着打开时的检查反复重跑。
  it("不传 reload（真实用法）、父组件反复重渲染：只检查一次，不循环", async () => {
    const { rerender } = render(<RemoteUpdatePanel />);
    await tick(0);
    for (let i = 0; i < 3; i++) {
      rerender(<RemoteUpdatePanel reload={() => {}} />);
      await tick(1000);
    }
    expect(api.remoteUpdateStatus).toHaveBeenCalledTimes(1);
    expect(api.remoteUpdateCheck).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: zh.remote.updateNow })).toBeTruthy();
  });

  it("已是最新：不显示更新按钮，给「重新检查」", async () => {
    api.remoteUpdateCheck.mockResolvedValue({ current: "0.9.0-beta.3", available: null, body: null });
    render(<RemoteUpdatePanel reload={() => {}} />);
    await tick(0);
    expect(screen.getByText(zh.updater.latest)).toBeTruthy();
    expect(screen.queryByRole("button", { name: zh.remote.updateNow })).toBeNull();
    expect(screen.getByRole("button", { name: zh.updater.recheck })).toBeTruthy();
  });

  it("一键更新全程：下载进度 → 安装 → 断线等重连 → 新版本起来后刷新页面", async () => {
    const reload = vi.fn();
    render(<RemoteUpdatePanel reload={reload} />);
    await tick(0);
    api.remoteUpdateStatus.mockResolvedValue(status({ phase: "downloading", version: "0.9.0-beta.3", downloaded: 40, total: 100 }));
    fireEvent.click(screen.getByRole("button", { name: zh.remote.updateNow }));
    await tick(0);
    expect(api.remoteUpdateStart).toHaveBeenCalledTimes(1);
    // 没有运行中的会话：不弹确认。
    expect(confirm.appConfirm).not.toHaveBeenCalled();
    expect(screen.getByText(zh.updater.downloadingPct(40))).toBeTruthy();

    api.remoteUpdateStatus.mockResolvedValue(status({ phase: "installing", version: "0.9.0-beta.3", downloaded: 100, total: 100 }));
    await tick();
    expect(screen.getByText(zh.remote.updateInstalling)).toBeTruthy();

    api.remoteUpdateStatus.mockRejectedValue(new Error("Failed to fetch"));
    await tick();
    expect(screen.getByText(zh.remote.updateReconnecting)).toBeTruthy();

    api.remoteUpdateStatus.mockResolvedValue(status({ current: "0.9.0-beta.3" }));
    await tick();
    expect(screen.getByText(zh.remote.updateDone("0.9.0-beta.3"))).toBeTruthy();
    expect(reload).not.toHaveBeenCalled();
    await tick(1500);
    expect(reload).toHaveBeenCalledTimes(1);
  });

  // 2026-12-06 实测：更新到的 beta.3 没有 remote_update_status，手机一直等到超时。
  it("装上的新版没有进度命令：电脑能应答就当重启完成，显示新版本并刷新", async () => {
    const reload = vi.fn();
    render(<RemoteUpdatePanel reload={reload} />);
    await tick(0);
    api.remoteUpdateStatus.mockResolvedValue(status({ phase: "installing", version: "0.9.0-beta.3" }));
    fireEvent.click(screen.getByRole("button", { name: zh.remote.updateNow }));
    await tick(0);
    api.remoteUpdateStatus.mockRejectedValue(new Error("remote/not_found"));
    await tick();
    // 电脑还没回来：等。
    expect(screen.getByText(zh.remote.updateReconnecting)).toBeTruthy();
    api.remoteHostAlive.mockResolvedValue("windows");
    await tick();
    expect(screen.getByText(zh.remote.updateDone("0.9.0-beta.3"))).toBeTruthy();
    await tick(1500);
    expect(reload).toHaveBeenCalledTimes(1);
  });

  it("有运行中的会话先确认，取消就不更新", async () => {
    restart.running = 2;
    confirm.appConfirm.mockResolvedValueOnce(false);
    render(<RemoteUpdatePanel reload={() => {}} />);
    await tick(0);
    fireEvent.click(screen.getByRole("button", { name: zh.remote.updateNow }));
    await tick(0);
    expect(confirm.appConfirm).toHaveBeenCalledWith(zh.updater.restartConfirm(2), expect.objectContaining({ danger: true }));
    expect(api.remoteUpdateStart).not.toHaveBeenCalled();
  });

  it("电脑上已经在更新（另一台手机点过）：打开就跟进度，不重新检查", async () => {
    api.remoteUpdateStatus.mockResolvedValue(status({ phase: "downloading", version: "0.9.0-beta.3", downloaded: 1, total: null }));
    render(<RemoteUpdatePanel reload={() => {}} />);
    await tick(0);
    expect(api.remoteUpdateCheck).not.toHaveBeenCalled();
    expect(screen.getByText(zh.updater.downloading)).toBeTruthy();
  });

  // 2026-12-06 用户实拍：检查时 GitHub 抖了一下，页面上是「更新失败：Error: Could not fetch a valid release JSON from the remote」。
  it("检查失败：说「检查更新失败」，不露插件的英文原文；点重试重新检查", async () => {
    api.remoteUpdateCheck.mockRejectedValueOnce(new Error("Could not fetch a valid release JSON from the remote"));
    render(<RemoteUpdatePanel reload={() => {}} />);
    await tick(0);
    expect(screen.getByText(zh.updater.error)).toBeTruthy();
    expect(screen.queryByText(/Could not fetch/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: zh.updater.retry }));
    await tick(0);
    expect(screen.getByText(zh.remote.updateChipBeta)).toBeTruthy();
  });

  it("失败：显示原因，更新窗口正在回到正式版时说清楚", async () => {
    render(<RemoteUpdatePanel reload={() => {}} />);
    await tick(0);
    api.remoteUpdateStatus.mockResolvedValue(status({ phase: "failed", error: "update/rollback_in_progress" }));
    fireEvent.click(screen.getByRole("button", { name: zh.remote.updateNow }));
    await tick(0);
    expect(screen.getByText(zh.remote.updateRollbackBusy)).toBeTruthy();
    expect(screen.getByRole("button", { name: zh.updater.retry })).toBeTruthy();
  });
});
