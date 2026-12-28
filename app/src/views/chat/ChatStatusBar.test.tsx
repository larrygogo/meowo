import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { checkAgentUpdates, installAgent, profileTokenUsage } from "../../api";
import { openSettingsAt } from "../../settingsNav";
import type { ProviderUsage } from "../../api";
import { getAccounts, getSettings, listProfiles, refreshProfileUsage, type Settings } from "../../api";
import { zh } from "../../i18n/zh";
import { occluded } from "./BrowserPane";
import { ChatStatusBar } from "./ChatStatusBar";
import { ACTIVE_PROFILE_CHANGED } from "../island/useIslandUsage";
import { fmtResetShort, resetChatUsageCache, resetUsageDisplay } from "./chatAccountUsage";

const { listeners } = vi.hoisted(() => ({ listeners: new Map<string, (event: { payload: unknown }) => void>() }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (name: string, handler: (event: { payload: unknown }) => void) => {
    listeners.set(name, handler);
    return Promise.resolve(() => listeners.delete(name));
  },
}));

vi.mock("../../settingsNav", () => ({ openSettingsAt: vi.fn(), openAgentUsage: vi.fn() }));
vi.mock("../../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../api")>()),
  checkAgentUpdates: vi.fn(async () => []),
  profileTokenUsage: vi.fn(),
  installsInProgress: vi.fn(async () => []),
  installAgent: vi.fn(async () => {}),
  getLiveSessionsPage: vi.fn(async () => ({ items: [], next_cursor: null })),
  refreshProfileUsage: vi.fn(),
  listProfiles: vi.fn(async () => []),
  getSettings: vi.fn(async () => ({ usage_polling_disabled: [] })),
  getAccounts: vi.fn(async () => []),
}));
vi.mock("../../useAgents", () => ({
  // Antigravity 只能有一个账号（supports_profiles: false），悬停弹 ProviderPanel 而不是账号面板。
  useAgents: () => ({ agents: [{ id: "claude", supports_profiles: true, usage_name: "Claude" }, { id: "antigravity", supports_profiles: false, usage_name: "Antigravity" }, { id: "kimi", supports_profiles: true, usage_name: "Kimi" }], installed: [], name: (id: string) => id, reload: () => {} }),
}));

const usage = (pcts: number[]): ProviderUsage => ({
  note: null,
  lanes: pcts.map((p, i) => ({
    kind: i === 0 ? "five_hour" : "seven_day",
    used_pct: p, used: null, limit: null, unit: null,
    resets_at: new Date(Date.now() + (i === 0 ? 219 : 3 * 1440 + 13 * 60) * 60_000 + 20_000).toISOString(),
  })),
});

const bar = () => <ChatStatusBar />;
it("随主窗显示和隐藏 Meowo 更新提示", async () => {
  vi.mocked(refreshProfileUsage).mockResolvedValue(usage([20]));
  const main = new BroadcastChannel("meowo-update");
  try {
    main.onmessage = () => main.postMessage({ status: "ready", version: "2.0.0" });
    render(bar());
    const badge = await screen.findByRole("button", { name: /Meowo.*2\.0\.0/ });
    expect(badge.getAttribute("data-tip")).toContain(zh.sticker.updateReady);
    main.postMessage({ status: "latest" });
    await waitFor(() => expect(badge.isConnected).toBe(false));
  } finally {
    main.close();
  }
});
it("CLI 更新弹窗只在和浏览器重叠时遮挡网页，按 Esc 后恢复", async () => {
  vi.mocked(refreshProfileUsage).mockResolvedValue(usage([20]));
  vi.mocked(checkAgentUpdates).mockResolvedValueOnce([
    { provider: "codex", installed_version: "1", latest_version: "2", update_available: true },
  ]);
  render(bar());
  fireEvent.click(await screen.findByRole("button", { name: "可更新 1" }));
  const popup = screen.getByLabelText(zh.account.cliUpdates);
  popup.getBoundingClientRect = () => new DOMRect(480, 460, 320, 100);
  const browser = new DOMRect(400, 0, 400, 560);
  expect(occluded(browser)).toBe(true);
  expect(occluded(new DOMRect(0, 0, 400, 560))).toBe(false);
  fireEvent.keyDown(document, { key: "Escape" });
  expect(occluded(browser)).toBe(false);
});
it("在状态栏展开 CLI 更新并全部更新，重新检测无更新后隐藏", async () => {
  vi.mocked(refreshProfileUsage).mockResolvedValue(usage([20]));
  const info = { installed_version: "1", latest_version: "2", update_available: true };
  vi.mocked(checkAgentUpdates).mockResolvedValueOnce([
    { ...info, provider: "claude" },
    { ...info, provider: "kimi" },
    { ...info, provider: "codex", update_available: false },
  ]);
  render(bar());
  const button = await screen.findByRole("button", { name: "可更新 2" });
  fireEvent.click(button);
  expect(openSettingsAt).not.toHaveBeenCalled();
  expect(screen.getAllByText("1 → 2")).toHaveLength(2);
  fireEvent.click(screen.getByRole("button", { name: "全部更新" }));
  await waitFor(() => expect(installAgent).toHaveBeenCalledTimes(2));
  expect(installAgent).toHaveBeenCalledWith("claude");
  expect(installAgent).toHaveBeenCalledWith("kimi");
  fireEvent.focus(window);
  await waitFor(() => expect(button.isConnected).toBe(false));
  vi.mocked(checkAgentUpdates).mockResolvedValueOnce([{ ...info, provider: "kimi" }]);
  fireEvent.focus(window);
  const single = await screen.findByRole("button", { name: "可更新 1" });
  expect(single.getAttribute("aria-expanded")).toBe("false");
  fireEvent.click(single);
  expect(screen.queryByText("全部更新")).toBeNull();
  act(() => { listeners.get("install-done")?.({ payload: { provider: "kimi", ok: false } }); });
  fireEvent.click(await screen.findByRole("button", { name: "更新" }));
  await waitFor(() => expect(installAgent).toHaveBeenCalledTimes(3));
  expect(installAgent).toHaveBeenLastCalledWith("kimi");
});

/** 已登录的账号行（get_accounts）。 */
const acctRow = (provider: string, extra: Record<string, unknown> = {}) => ({ provider, account: { email: "a@b.c" }, usage: null, usage_supported: true, ...extra });
/** 一家的当前账号（list_profiles 里 active 的那个）。 */
const activeProfile = (id: string | null) => [{ id, name: "", active: true, account: { email: "a@b.c" }, set_aside: [] }];

/** 点状态条打开用量面板，再点 Claude 行打开账号面板（Orca 的子菜单）。 */
const openPanel = (chip: HTMLElement) => {
  fireEvent.click(chip);
  fireEvent.click(rowOf("claude"));
};
const rowOf = (provider: string) =>
  screen.getAllByTestId("chat-statusbar-provider-row").find((r) => r.dataset.provider === provider)!;

beforeEach(() => {
  resetChatUsageCache();
  resetUsageDisplay();
  vi.mocked(refreshProfileUsage).mockReset();
  // 默认只有 Claude 登录着，当前账号 p1。
  vi.mocked(listProfiles).mockImplementation(async (p) => (p === "claude" ? activeProfile("p1") : []) as never);
  vi.mocked(getAccounts).mockResolvedValue([acctRow("claude")] as never);
  vi.mocked(getSettings).mockResolvedValue({ usage_polling_disabled: [] } as unknown as Settings);
});
afterEach(() => cleanup());

describe("ChatStatusBar 底部状态条", () => {
  // 实拍 2026-11-30：两枚 token 都过期的账号原先列在「已登录」里，右边一直「登录查看使用情况」。
  it("凭据彻底失效的账号归到已退出一组，保留邮箱、写「登录已过期」，也不去查它的用量", async () => {
    vi.mocked(refreshProfileUsage).mockResolvedValue(usage([9, 79]));
    vi.mocked(listProfiles).mockResolvedValue([
      { id: "p1", name: "", active: true, account: { email: "me@x.com" }, set_aside: [] },
      { id: "dead", name: "", active: false, account: { email: "old@x.com", plan: "Max 20x", login_expired: true }, set_aside: [] },
    ] as never);
    render(bar());
    openPanel(await screen.findByTestId("chat-statusbar-usage"));
    const panel = await screen.findByTestId("chat-statusbar-panel");
    await waitFor(() => expect(panel.textContent).toContain("old@x.com"));
    const rows = screen.getAllByTestId("chat-statusbar-acct");
    const dead = rows.find((r) => r.textContent?.includes("old@x.com"))!;
    expect(dead.textContent).toContain(zh.chat.usageLoginExpired);
    expect(dead.querySelector(".ou-signin")).not.toBeNull();
    expect(refreshProfileUsage).not.toHaveBeenCalledWith("claude", "dead");
  });

  // 主人 2026-11-30：「orca 上可以显示我的所有供应商账号，meowo 只显示了 claude」。
  it("用量面板照 Orca 列出所有能查用量的 agent，各读各的当前账号", async () => {
    vi.mocked(getAccounts).mockResolvedValue([
      { provider: "claude", account: { email: "a@b.c" }, usage: null, usage_supported: true },
      { provider: "codex", account: { email: "a@b.c" }, usage: null, usage_supported: true },
      { provider: "kimi", account: null, usage: null, usage_supported: true },
      { provider: "antigravity", account: { email: "a@b.c" }, usage: null, usage_supported: true, relay_enabled: true },
    ] as never);
    vi.mocked(listProfiles).mockImplementation(async (p) => (p === "codex" ? activeProfile(null) : p === "claude" ? activeProfile("p1") : []) as never);
    vi.mocked(refreshProfileUsage).mockImplementation(async (p) => usage(p === "codex" ? [12] : [9, 79]));
    render(bar());
    fireEvent.click(await screen.findByTestId("chat-statusbar-usage"));
    await waitFor(() => expect(screen.getAllByTestId("chat-statusbar-provider-row").map((r) => r.dataset.provider)).toEqual(["claude", "codex"]));
    await waitFor(() => expect(refreshProfileUsage).toHaveBeenCalledWith("codex", null));
    await waitFor(() => expect(rowOf("codex").textContent).toContain("12%"));
    fireEvent.click(rowOf("codex"));
    expect(screen.getByTestId("chat-statusbar-panel").textContent).toContain("codex");
  });

  it("短倒计时：分钟 / 小时+分 / 天+小时", () => {
    const now = Date.parse("2026-11-28T00:00:00Z");
    expect(fmtResetShort("2026-11-28T00:12:00Z", now)).toBe("12m");
    expect(fmtResetShort("2026-11-28T03:39:00Z", now)).toBe("3h 39m");
    expect(fmtResetShort("2026-12-01T13:00:00Z", now)).toBe("3d 13h");
  });

  it("当前 API 账号只统计今天的本地 token，包含缓存", async () => {
    vi.mocked(getAccounts).mockResolvedValue([acctRow("claude", {
      account: null, active_is_api: true, active_profile_id: "relay", usage_supported: false,
    })] as never);
    const bucket = { startMs: Date.now(), input: 100, output: 20, cacheRead: 30, cacheWrite: 5 };
    vi.mocked(profileTokenUsage).mockResolvedValue({ supported: true, bucketMs: 900000,
      buckets: [bucket, { ...bucket, startMs: 0 }] });
    render(bar());
    const chip = await screen.findByTestId("chat-statusbar-usage");
    await waitFor(() => expect(chip.textContent).toContain("今天 155 tokens"));
    expect(profileTokenUsage).toHaveBeenCalledWith("claude", "relay");
    expect(refreshProfileUsage).not.toHaveBeenCalled();
    fireEvent.click(chip);
    expect(screen.getByRole("dialog").textContent).toContain("155 tokens");
  });

  it("切到 API 账号后不再挂着上一个账号的官方额度", async () => {
    vi.mocked(refreshProfileUsage).mockResolvedValue(usage([9, 79]));
    render(bar());
    const chip = await screen.findByTestId("chat-statusbar-usage");
    await waitFor(() => expect(chip.textContent).toContain("9%"));
    // 设置页切到 API 账号：后端只发账号事件，不发 settings-changed。
    vi.mocked(listProfiles).mockImplementation(async (p) =>
      (p === "claude" ? [{ id: "relay", name: "", active: true, account: null, set_aside: [], api: { host: "r.example" } }] : []) as never);
    await waitFor(() => expect(listeners.has(ACTIVE_PROFILE_CHANGED)).toBe(true));
    act(() => listeners.get(ACTIVE_PROFILE_CHANGED)!({ payload: "claude" }));
    await waitFor(() => expect(screen.queryByText("9%", { exact: false })).toBeNull());
  });

  it("不用悬停：挂上就读各家当前账号的额度并常驻显示 5h / 7 天", async () => {
    vi.mocked(refreshProfileUsage).mockResolvedValue(usage([9, 79]));
    render(bar());
    await waitFor(() => expect(refreshProfileUsage).toHaveBeenCalledWith("claude", "p1"));
    const chip = await screen.findByTestId("chat-statusbar-usage");
    await waitFor(() => expect(chip.textContent).toContain("9%"));
    expect(chip.textContent).toContain("3h 39m");
    expect(chip.textContent).toContain("79%");
    expect(chip.textContent).toContain("3d 13h");
    expect(chip.textContent).toContain(zh.chat.usageUsed);
  });

  it("点开详情：每个窗口一条进度条，≥90% 标红、≥80% 标黄；切到剩余后数字变、色阶不变", async () => {
    vi.mocked(refreshProfileUsage).mockResolvedValue(usage([92, 84]));
    render(bar());
    const chip = await screen.findByTestId("chat-statusbar-usage");
    await waitFor(() => expect(chip.textContent).toContain("92%"));
    openPanel(chip);
    const fills = () => [...screen.getByTestId("chat-statusbar-panel").querySelectorAll<HTMLElement>(".ou-window-bar .ou-bar-fill")];
    expect(fills()[0].className).toContain("is-urgent");
    expect(fills()[1].className).toContain("is-warning");
    fireEvent.click(screen.getAllByTestId("chat-statusbar-toggle")[0]);
    expect(chip.textContent).toContain(zh.chat.usageRemaining);
    expect(chip.textContent).toContain("8%");
    // 色阶始终按已用算（Orca：Tone always follows consumption），条长按显示的数字。
    expect(fills()[0].className).toContain("is-urgent");
    expect(fills()[0].style.width).toBe("8%");
    fireEvent.keyDown(document, { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("chat-statusbar-card")).toBeNull());
  });

  it("侧栏单独显示登录过期提示，点击可以打开用量面板", async () => {
    vi.mocked(refreshProfileUsage).mockRejectedValue("USAGE_EXPIRED");
    render(<ChatStatusBar inSidebar />);
    const warning = await screen.findByRole("button", { name: new RegExp(zh.chat.usageShortExpired) });
    fireEvent.click(warning);
    expect(await screen.findByTestId("chat-statusbar-card")).toBeTruthy();
    screen.getByTestId("chat-statusbar-provider-row").focus();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(document.activeElement).toBe(warning);
  });

  it("凭据过期且没有旧数字：⚠ + 短文案，详情说清原因、不给重试", async () => {
    vi.mocked(refreshProfileUsage).mockRejectedValue("USAGE_EXPIRED");
    render(bar());
    const chip = await screen.findByTestId("chat-statusbar-usage");
    await waitFor(() => expect(chip.textContent).toContain(zh.chat.usageShortExpired));
    openPanel(chip);
    expect(screen.getByRole("status").textContent).toContain(zh.account.usageExpired("Claude"));
    expect(screen.queryByTestId("chat-statusbar-retry")).toBeNull();
  });

  it("刷新钮强制再取；5 分钟内重挂不重复请求", async () => {
    vi.mocked(refreshProfileUsage).mockResolvedValue(usage([10]));
    const { unmount } = render(bar());
    const chip = await screen.findByTestId("chat-statusbar-usage");
    await waitFor(() => expect(chip.textContent).toContain("10%"));
    unmount();
    render(bar());
    await screen.findByTestId("chat-statusbar-usage");
    expect(refreshProfileUsage).toHaveBeenCalledTimes(1);
    await act(async () => { fireEvent.click(screen.getByTestId("chat-statusbar-refresh")); });
    await waitFor(() => expect(refreshProfileUsage).toHaveBeenCalledTimes(2));
  });

  it("设置里关了用量轮询：挂上不取，打开用量面板才取", async () => {
    vi.mocked(getSettings).mockResolvedValue({ usage_polling_disabled: ["claude"] } as unknown as Settings);
    vi.mocked(refreshProfileUsage).mockResolvedValue(usage([12]));
    render(bar());
    const chip = await screen.findByTestId("chat-statusbar-usage");
    await act(async () => { await Promise.resolve(); });
    expect(refreshProfileUsage).not.toHaveBeenCalled();
    fireEvent.click(chip);
    await waitFor(() => expect(refreshProfileUsage).toHaveBeenCalledWith("claude", "p1"));
    await waitFor(() => expect(chip.textContent).toContain("12%"));
  });

  it("没有一家能查用量：按钮写「使用量」、不发请求，点开还能去管理账号", async () => {
    vi.mocked(getAccounts).mockResolvedValue([acctRow("claude", { account: null })] as never);
    render(bar());
    const chip = await screen.findByTestId("chat-statusbar-usage");
    await waitFor(() => expect(chip.textContent).toBe(zh.chat.usageRosterTitle));
    expect(refreshProfileUsage).not.toHaveBeenCalled();
    fireEvent.click(chip);
    expect(screen.getByTestId("chat-statusbar-card").textContent).toContain(zh.chat.usageManageAccounts);
    expect(screen.queryAllByTestId("chat-statusbar-provider-row")).toHaveLength(0);
  });

  // 主人 2026-11-30 拿 Orca 截图对照：一行并排 Claude / Codex / Antigravity / Kimi。
  it("状态条一行并排所有已登录 agent：照 Orca 固定次序，读不到、查不了的不占位", async () => {
    vi.mocked(getAccounts).mockResolvedValue([
      { provider: "claude", account: { email: "a@b.c" }, usage: null, usage_supported: true },
      { provider: "codex", account: { email: "a@b.c" }, usage: null, usage_supported: true },
      { provider: "antigravity", account: { email: "a@b.c" }, usage: null, usage_supported: true },
      { provider: "opencode", account: { email: null }, usage: null, usage_supported: true },
      { provider: "kimi", account: null, usage: null, usage_supported: true },
    ] as never);
    const signedIn = [{ id: null, name: "", active: true, account: { email: "a@b.c" }, set_aside: [] }];
    vi.mocked(listProfiles).mockImplementation(async (p) => (p === "claude" ? activeProfile("p1") : signedIn) as never);
    const ag: ProviderUsage = { note: null, lanes: [
      { kind: "five_hour", used_pct: 0, used: null, limit: null, unit: null, resets_at: null, label: "Gemini" },
      { kind: "five_hour", used_pct: 0, used: null, limit: null, unit: null, resets_at: null, label: "Claude and GPT models" },
      { kind: "weekly", used_pct: 2, used: null, limit: null, unit: null, resets_at: null, label: "Claude and GPT models" },
    ] };
    vi.mocked(refreshProfileUsage).mockImplementation(async (p) => {
      if (p === "opencode") throw new Error("USAGE_UNSUPPORTED");
      return p === "codex" ? usage([12]) : p === "antigravity" ? ag : usage([14, 89]);
    });
    render(bar());
    // 不等打开面板，挂上就读各家当前账号。
    await waitFor(() => expect(refreshProfileUsage).toHaveBeenCalledWith("codex", null));
    const chip = await screen.findByTestId("chat-statusbar-usage");
    await waitFor(() => expect([...chip.querySelectorAll<HTMLElement>(".ou-seg[data-provider]")].map((e) => e.dataset.provider)).toEqual(["claude", "codex", "antigravity"]));
    expect(refreshProfileUsage).toHaveBeenCalledWith("opencode", null);
    expect(refreshProfileUsage).not.toHaveBeenCalledWith("kimi", expect.anything());
    // 一家多组额度：每组第一项前写组名，窗口写 5h / 周（Orca「Gemini 0% 5h · Claude/GPT 0% 5h · 2% 周」）。
    // 组和组之间不打「·」；面板里照接口原序，状态条组内 5 小时在前。
    const agSeg = chip.querySelector<HTMLElement>('.ou-seg[data-provider="antigravity"]')!;
    const parts = [...agSeg.querySelectorAll(".ou-group, .ou-num, .ou-muted")].map((e) => e.textContent);
    expect(parts).toEqual(["Gemini", "0% 5h", "Claude/GPT", "0% 5h", "·", "2% 周"]);
    // 刷新钮一次刷新所有家。
    vi.mocked(refreshProfileUsage).mockClear();
    fireEvent.click(screen.getByTestId("chat-statusbar-refresh"));
    await waitFor(() => expect(refreshProfileUsage).toHaveBeenCalledWith("antigravity", null));
    expect(refreshProfileUsage).toHaveBeenCalledWith("claude", "p1");
    expect(refreshProfileUsage).toHaveBeenCalledWith("codex", null);
    // 面板标题照 Orca「使用量 · 所有代理」，查不了的 opencode 不列。
    fireEvent.click(chip);
    expect(screen.getByTestId("chat-statusbar-card").textContent).toContain(`${zh.chat.usageRosterTitle}· ${zh.chat.usageRosterScope}`);
    // 照 Orca 按最紧的普通窗口从高到低排：Claude 89%、Codex 12%、Antigravity 2%。
    await waitFor(() => expect(screen.getAllByTestId("chat-statusbar-provider-row").map((r) => r.dataset.provider)).toEqual(["claude", "codex", "antigravity"]));
    // Claude / Codex 以外的悬停弹 Orca 的 ProviderPanel：名字、更新于、各窗口，没有账号列表。
    fireEvent.click(rowOf("antigravity"));
    const card = screen.getByTestId("chat-statusbar-provider-panel");
    // 名字照 Orca 叫服务名（后端 usage_name），不是「Antigravity CLI」。
    expect(card.textContent).toContain("Antigravity");
    expect([...card.querySelectorAll("[data-usage-window]")].map((e) => e.getAttribute("data-usage-window"))).toEqual(["Gemini · 5h", "Claude/GPT · 5h", `Claude/GPT · ${zh.chat.usageWeekly}`]);
    expect(screen.queryByTestId("chat-statusbar-roster")).toBeNull();
  });

  it("状态条照 Orca 的固定次序排，跟名单读回来的先后无关；名字用 usage_name", async () => {
    vi.mocked(getAccounts).mockResolvedValue([acctRow("kimi"), acctRow("codex"), acctRow("claude")] as never);
    const signedIn = [{ id: null, name: "", active: true, account: { email: "a@b.c" }, set_aside: [] }];
    vi.mocked(listProfiles).mockResolvedValue(signedIn as never);
    vi.mocked(refreshProfileUsage).mockResolvedValue(usage([10, 20]));
    render(bar());
    const chip = await screen.findByTestId("chat-statusbar-usage");
    await waitFor(() => expect([...chip.querySelectorAll<HTMLElement>(".ou-seg[data-provider]")].map((e) => e.dataset.provider)).toEqual(["claude", "codex", "kimi"]));
    fireEvent.click(chip);
    const row = await waitFor(() => rowOf("kimi"));
    expect(row.textContent).toContain("Kimi");
    expect(row.textContent).not.toContain("Kimi Code");
  });

  it("用量面板按各家最紧的普通窗口从高到低排，Fable 这类模型窗口不算", async () => {
    vi.mocked(getAccounts).mockResolvedValue([acctRow("claude"), acctRow("kimi")] as never);
    vi.mocked(listProfiles).mockImplementation(async (p) => (p === "kimi" ? activeProfile(null) : p === "claude" ? activeProfile("p1") : []) as never);
    vi.mocked(refreshProfileUsage).mockImplementation(async (p) => {
      if (p === "kimi") return usage([40]);
      const u = usage([10, 20]);
      u.lanes.push({ kind: "model_weekly", used_pct: 100, used: null, limit: null, unit: null, resets_at: null, label: "Fable" });
      return u;
    });
    render(bar());
    fireEvent.click(await screen.findByTestId("chat-statusbar-usage"));
    await waitFor(() => expect(screen.getAllByTestId("chat-statusbar-provider-row").map((r) => r.dataset.provider)).toEqual(["kimi", "claude"]));
  });
});

describe("ChatStatusBar 多账号面板（照 Orca 的 Claude 账号面板）", () => {
  const acct = (email: string, plan: string) => ({ email, display_name: null, login_label: null, plan, org: null });
  const rows = () => [
    { id: null, name: "", active: false, account: acct("me@example.com", "Max 5x"), set_aside: [] },
    { id: "p1", name: "工作", active: true, account: acct("work@example.com", "Max 20x"), set_aside: [] },
    { id: "p2", name: "", active: false, account: acct("side@example.com", "Pro"), set_aside: [] },
    { id: "p3", name: "", active: false, account: null, set_aside: [] },
  ] as unknown as Awaited<ReturnType<typeof listProfiles>>;

  it("列出系统默认和所有账号；其余账号一个接一个读，未登录的不读；当前账号打勾", async () => {
    vi.mocked(listProfiles).mockResolvedValue(rows());
    const pending: Record<string, (u: ProviderUsage) => void> = {};
    vi.mocked(refreshProfileUsage).mockImplementation((_p, profile) => new Promise((res) => { pending[String(profile)] = res; }));
    render(bar());
    await waitFor(() => expect(pending.p1).toBeTruthy());
    await act(async () => { pending.p1(usage([93, 64])); });
    openPanel(screen.getByTestId("chat-statusbar-usage"));
    await screen.findByTestId("chat-statusbar-roster");
    // 系统默认先问；它回来之前不问下一个（不会几个账号同时打官方接口）。
    await waitFor(() => expect(pending.null).toBeTruthy());
    expect(pending.p2).toBeUndefined();
    await act(async () => { pending.null(usage([16, 81])); });
    await waitFor(() => expect(pending.p2).toBeTruthy());
    await act(async () => { pending.p2(usage([5, 10])); });
    const calls = vi.mocked(refreshProfileUsage).mock.calls.map((c) => c[1]);
    expect(calls).toEqual(["p1", null, "p2"]);
    const rowsEl = screen.getAllByTestId("chat-statusbar-acct");
    expect(rowsEl).toHaveLength(4);
    expect(rowsEl[1].getAttribute("aria-current")).toBe("true");
    expect(rowsEl[1].querySelector(".ou-acct-check svg")).not.toBeNull();
    expect(rowsEl[2].textContent).toContain(zh.chat.usagePersonal);
    expect(rowsEl[0].textContent).toContain("81%");
    expect(rowsEl[3].textContent).toContain(zh.chat.usageSignIn);
  });

  it("60 秒内重开面板不再来一轮；点刷新不受限", async () => {
    vi.mocked(listProfiles).mockResolvedValue(rows().slice(0, 2));
    vi.mocked(refreshProfileUsage).mockResolvedValue(usage([10]));
    render(bar());
    const chip = await screen.findByTestId("chat-statusbar-usage");
    openPanel(chip);
    await waitFor(() => expect(refreshProfileUsage).toHaveBeenCalledTimes(2));
    fireEvent.click(chip);
    openPanel(chip);
    await screen.findByTestId("chat-statusbar-roster");
    expect(refreshProfileUsage).toHaveBeenCalledTimes(2);
    await act(async () => { fireEvent.click(screen.getByTestId("chat-statusbar-refresh-all")); });
    await waitFor(() => expect(refreshProfileUsage).toHaveBeenCalledTimes(4));
  });

  it("精简：状态条只留最紧的百分比，不带倒计时", async () => {
    vi.mocked(refreshProfileUsage).mockResolvedValue(usage([9, 79]));
    render(bar());
    const chip = await screen.findByTestId("chat-statusbar-usage");
    await waitFor(() => expect(chip.textContent).toContain("3h 39m"));
    fireEvent.click(chip);
    fireEvent.click(screen.getByTestId("chat-statusbar-mode-compact"));
    expect(chip.textContent).toContain("79%");
    expect(chip.textContent).not.toContain("9%·");
    expect(chip.textContent).not.toContain("3h 39m");
  });
});
