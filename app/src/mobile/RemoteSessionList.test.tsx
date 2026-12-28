import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({
  getSettings: vi.fn(),
  getAccounts: vi.fn(),
  openNewSessionWindow: vi.fn(),
}));
vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));
// 侧栏本体有自己的测试，这里只看列表页的导航：换成一个占位，免得拉起整套会话数据。
vi.mock("../views/ChatSidebar", async () => ({ ChatSidebar: () => <div data-testid="sidebar" />, SidebarHeaderSlot: (await import("react")).createContext<HTMLElement | null>(null) }));

import { RemoteSessionList } from "./RemoteSessionList";

/** 手机列表页的底栏：设置和新建原先是右上角齿轮与侧栏里的一行，改成底栏后三个入口都要到得了。 */
describe("RemoteSessionList 底栏", () => {
  beforeEach(() => {
    api.getSettings.mockResolvedValue({ keep_awake_while_running: true, bark_url: "", bark_paused: false });
    api.getAccounts.mockResolvedValue([]);
    api.openNewSessionWindow.mockResolvedValue(undefined);
  });
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

  const renderList = () => render(<RemoteSessionList activeId={0} approvalAwaitingIds={new Set()} onSelect={() => {}} />);

  it("默认在「会话」屏，底栏三项齐全", () => {
    renderList();
    const nav = screen.getByRole("navigation", { name: "导航" });
    expect(Array.from(nav.querySelectorAll("button")).map((b) => b.textContent)).toEqual(["会话", "新建", "设置"]);
    expect(screen.getByRole("button", { name: "会话" }).getAttribute("aria-current")).toBe("page");
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("会话");
    expect(screen.getByTestId("sidebar").closest("[hidden]")).toBeNull();
  });

  it("「设置」切到设置屏：全部开关可达，会话列表藏起来但不卸载；再点「会话」切回", async () => {
    renderList();
    fireEvent.click(screen.getByRole("button", { name: "设置" }));
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("设置");
    expect(screen.getByRole("button", { name: "设置" }).getAttribute("aria-current")).toBe("page");
    // 外观是导航行（当前值写在行尾），三选一在子页里。
    expect(screen.getByRole("button", { name: /外观/ })).toBeTruthy();
    expect(await screen.findByRole("switch", { name: "运行时防止休眠" })).toBeTruthy();
    expect(screen.getByTestId("sidebar").closest("[hidden]")).not.toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "会话" }));
    expect(screen.queryByRole("switch", { name: "运行时防止休眠" })).toBeNull();
    expect(screen.getByTestId("sidebar").closest("[hidden]")).toBeNull();
    // jsdom 调 history.back() 不发 popstate；补上它以免 backPending 阻塞下一条用例压栈。
    window.dispatchEvent(new PopStateEvent("popstate", { state: null }));
  });

  it("设置分层：导航行推进子页，子页盖住底栏；返回回到设置首页（浏览器返回同样）", async () => {
    api.getAccounts.mockResolvedValue([{ provider: "claude", account: { email: "a@b.c" }, usage: { lanes: [{ kind: "five_hour", used_pct: 62 }, { kind: "seven_day", used_pct: 38 }] }, usage_supported: true, relay_enabled: false }]);
    renderList();
    fireEvent.click(screen.getByRole("button", { name: "设置" }));
    const settingsHistoryState = window.history.state as { meowoLayer?: string } | null;
    expect(settingsHistoryState?.meowoLayer).toBeTruthy();
    // 首页每家一行，行尾是用得最多的那条额度；账号列表和用量条不在首页摊开。
    const row = await screen.findByRole("button", { name: /Claude.*已用 62%/ });
    expect(screen.queryByRole("progressbar")).toBeNull();
    fireEvent.click(row);
    expect(screen.getByRole("region", { name: "Claude" })).toBeTruthy();
    expect(screen.queryByRole("navigation", { name: "导航" })).toBeNull();
    expect((await screen.findAllByRole("progressbar")).length).toBe(2);
    fireEvent.click(screen.getByRole("button", { name: "返回设置" }));
    expect(screen.queryByRole("region", { name: "Claude" })).toBeNull();
    expect(screen.getByRole("navigation", { name: "导航" })).toBeTruthy();
    // 点返回会退掉子页那条历史；模拟浏览器退回到「设置」那条历史记录（保留外层 meowoLayer）。
    window.dispatchEvent(new PopStateEvent("popstate", { state: settingsHistoryState }));

    fireEvent.click(screen.getByRole("button", { name: /外观/ }));
    const radios = screen.getAllByRole("radio");
    expect(radios.map((r) => r.textContent)).toEqual(["跟随系统", "浅色", "深色"]);
    fireEvent.click(radios[2]);
    expect(radios[2].getAttribute("aria-checked")).toBe("true");
    // 右滑返回 = popstate：先退回设置首页，不离开页面。
    window.dispatchEvent(new PopStateEvent("popstate", { state: settingsHistoryState }));
    await screen.findByRole("button", { name: /外观.*深色/ });

    // 文字大小：首页只是一行带当前值的导航行，滑杆在子页里。
    expect(screen.queryByRole("slider")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /文字大小.*默认/ }));
    expect(screen.getByRole("region", { name: "文字大小" })).toBeTruthy();
    expect(screen.getByRole("slider", { name: "文字大小" })).toBeTruthy();
  });

  it("「新建」走新建会话接口，不切屏", () => {
    renderList();
    fireEvent.click(screen.getByRole("button", { name: "新建" }));
    expect(api.openNewSessionWindow).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "会话" }).getAttribute("aria-current")).toBe("page");
  });
});
