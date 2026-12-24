import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, waitFor, cleanup, act, within } from "@testing-library/react";

// 新建会话表单的共用逻辑（useNewSessionForm：打开方式、启动选项、hook / 登录检查、账号提示、错误、
// 防重复启动），在桌面新建页上验。这些用例原先挂在已删除的旧表单浮层（NewSessionPanel）上，
// 2026-12-05 随浮层删除迁来，断言保持等价；只属于旧浮层外壳的用例（关窗、最近列表、Ctrl+点击）没有迁。

// vi.mock 会被提升到文件顶部，工厂函数里引用的外部变量必须走 vi.hoisted
// （否则 TDZ：ReferenceError: Cannot access 'api' before initialization）。
const api = vi.hoisted(() => ({
  newSession: vi.fn(),
  itemUpdate: vi.fn(),
  recentCwds: vi.fn(),
  checkProviderHooks: vi.fn(),
  getSettings: vi.fn(),
  listAgents: vi.fn(),
  getAccounts: vi.fn(),
  loginAgent: vi.fn(),
  cancelLogin: vi.fn(),
  listSubdirectories: vi.fn(),
  installedAgentVersions: vi.fn(),
  setApiProfileModel: vi.fn(),
  agentLaunchDefaults: vi.fn(),
  agentModelCatalog: vi.fn(),
  modelSources: vi.fn(),
}));
vi.mock("../../api", async (orig) => ({ ...(await orig<typeof import("../../api")>()), ...api }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
// 收集 login-done / active-profile-changed 回调，测试里手动广播（模拟 Tauri emit）。其余事件照常返回 unlisten。
const ev = vi.hoisted(() => ({ loginCbs: [] as Array<(e: unknown) => void>, profileCbs: [] as Array<(e: unknown) => void> }));
const emitMock = vi.hoisted(() => vi.fn((_event: string, _payload?: unknown) => Promise.resolve()));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (event: string, cb: (e: unknown) => void) => {
    if (event === "login-done") ev.loginCbs.push(cb);
    if (event === "active-profile-changed") ev.profileCbs.push(cb);
    return Promise.resolve(() => {});
  },
  emit: emitMock,
}));
const fireLogin = (provider: string, outcome: "success" | "cancelled" | "timeout") => {
  const call = [...api.loginAgent.mock.calls].reverse().find(([p]) => p === provider);
  const operationId = call?.[3] ?? `unrelated-${provider}`;
  act(() => ev.loginCbs.forEach((cb) => cb({ payload: { provider, operationId, outcome } })));
};

import { NewSessionPage } from "./NewSessionPage";
import { descriptors } from "../../test/agents";
import { zh } from "../../i18n/zh";
import { normalizePath } from "../../paths";

const DIR = "C:/proj";
const renderPage = (onLaunched = vi.fn()) => {
  render(<NewSessionPage prefill={{ cwd: DIR }} onLaunched={onLaunched} />);
  return onLaunched;
};

/** 胶囊按钮（Agent / 模型 / 权限 / 打开方式）：容器里唯一不是菜单项的那颗按钮。 */
const pill = (testId: string) => screen.getByTestId(testId).querySelector<HTMLButtonElement>("button.chat-model-button")!;
/** 工作区菜单里的目录项（不含末尾「选择文件夹…」那个动作项）。 */
const dirOptions = () => screen.getAllByRole("option").filter((option) => !option.classList.contains("is-action"));
/** 打开 Agent 胶囊，点名字换一家。 */
const pickAgent = (name: string | RegExp) => {
  fireEvent.click(pill("nsp-agent"));
  fireEvent.click(screen.getByRole("menuitem", { name }));
};

/**
 * 当前是否处于「等待登录」态。
 *
 * 判据是按钮文案而非 `disabled`：等待中按钮不再禁用，而是变成「取消等待」——终端可能已被
 * 关掉（手动关、崩溃、agent 自己退出），而后端只轮询账号文件，要 5 分钟才超时。
 */
const waiting = () => screen.getByTestId("nsp-login").textContent === zh.newSession.cancelLogin;

beforeEach(() => {
  Object.values(api).forEach((m) => m.mockReset());
  // 启动成功会记住这次的启动选项（useNewSessionForm 的 LAUNCH_OPTS_KEY），不清会串到下一条用例。
  localStorage.removeItem("meowo-launch-selections");
  localStorage.removeItem("meowo-launch-selections-v2");
  localStorage.removeItem("meowo-permission-all");
  localStorage.removeItem("meowo-last-agent");
  localStorage.removeItem("meowo-new-session-draft");
  emitMock.mockClear();
  ev.loginCbs.length = 0;
  ev.profileCbs.length = 0;
  api.recentCwds.mockResolvedValue([]);
  api.checkProviderHooks.mockResolvedValue("installed");
  api.agentLaunchDefaults.mockResolvedValue(null);
  api.agentModelCatalog.mockResolvedValue([]);
  api.modelSources.mockResolvedValue([]);
  api.getSettings.mockResolvedValue({ default_agent: "claude", resume_terminal: "wt" });
  api.listAgents.mockResolvedValue(descriptors(["claude", "codex", "kimi"]));
  api.installedAgentVersions.mockResolvedValue([]);
  // 默认三家都已登录 → 不显示登录提示（各测试按需覆盖）。
  api.getAccounts.mockResolvedValue([
    { provider: "claude", account: { email: "a@b.c" }, usage: null, usage_supported: true },
    { provider: "codex", account: { login_label: "API Key" }, usage: null, usage_supported: false },
    { provider: "kimi", account: { email: "k@b.c" }, usage: null, usage_supported: true },
  ]);
});
afterEach(() => cleanup());

describe("新建会话表单（新建页）", () => {
  const account = () => screen.getByRole("button", { name: zh.chat.modelSourceSwitch });
  const chooseAccount = (name: string) => {
    fireEvent.click(account());
    fireEvent.click(screen.getByRole("option", { name }));
  };

  it("新建页按账号选择同名模型，重开菜单保留选择，启动只给本次会话用", async () => {
    api.getSettings.mockResolvedValue({ default_agent: "codex" });
    const shared = { id: "shared", label: "Shared", efforts: ["low", "high"] };
    api.agentModelCatalog.mockResolvedValue([shared]);
    api.agentLaunchDefaults.mockResolvedValue({ model: "shared", choices: {}, reasoning_levels: ["low", "high"] });
    api.modelSources.mockResolvedValue([
      { id: null, name: "个人", current: true, relay: false, models: [shared] },
      { id: "team", name: "工作", current: false, relay: true, models: [{ ...shared, relay: true }] },
    ]);
    renderPage();
    await screen.findByTestId("nsp-option-model");
    fireEvent.click(pill("nsp-option-model"));
    await screen.findByRole("button", { name: zh.chat.modelSourceSwitch });
    expect(account().textContent).toContain("官方 · 个人");
    expect(screen.queryByText("API · 工作")).toBeNull();
    chooseAccount("API · 工作");
    expect(api.newSession).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("menuitem", { name: "Shared" }));
    expect(screen.getByTestId("nsp-active-profile").textContent).toContain("工作");
    fireEvent.click(pill("nsp-option-model"));
    expect(account().textContent).toContain("API · 工作");
    expect(screen.getByRole("menuitem", { name: "Shared" }).getAttribute("aria-current")).toBe("true");
    fireEvent.click(screen.getByRole("radio", { name: "High" }));
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(api.newSession).toHaveBeenCalledWith(
      normalizePath(DIR), "codex", expect.objectContaining({ model: "shared", effort: "high" }), { id: "team", relay: true },
    ));
    expect(api.setApiProfileModel).not.toHaveBeenCalled();
    expect(localStorage.getItem("meowo-launch-selections")).not.toContain("shared");
  });

  it("原 API 账号只有一个模型时，也能从静态模型栏切到系统默认登录", async () => {
    api.getAccounts.mockResolvedValue([{ provider: "claude", active_profile_name: "中转", active_is_api: true, pinned_model: "opus" }]);
    api.modelSources.mockResolvedValue([
      { id: "relay", name: "中转", current: true, relay: true, models: [{ id: "opus", label: "Opus" }] },
      { id: null, name: "个人", current: false, relay: false, models: [{ id: "opus", label: "Opus" }] },
    ]);
    renderPage();
    await screen.findByTestId("nsp-active-profile");
    await waitFor(() => expect(pill("nsp-option-model").disabled).toBe(false));
    fireEvent.click(pill("nsp-option-model"));
    chooseAccount("官方 · 个人");
    fireEvent.click(screen.getByRole("menuitem", { name: "Opus" }));
    expect(screen.getByTestId("nsp-active-profile").textContent).toContain("个人");
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(api.newSession).toHaveBeenCalledWith(
      normalizePath(DIR), "claude", expect.objectContaining({ model: "opus" }), { id: null, relay: false },
    ));
  });

  it("缺少当前模型清单仍可用其他账号，换 Agent 后不会带入前一家的账号", async () => {
    api.getSettings.mockResolvedValue({ default_agent: "codex" });
    api.modelSources.mockImplementation((provider: string) => Promise.resolve(provider === "codex" ? [
      { id: null, name: "个人", current: true, relay: false, models: [] },
      { id: "team", name: "工作", current: false, relay: true, models: [{ id: "shared", label: "Shared" }] },
    ] : []));
    renderPage();
    await screen.findByTestId("nsp-option-model");
    fireEvent.click(pill("nsp-option-model"));
    chooseAccount("API · 工作");
    fireEvent.click(screen.getByRole("menuitem", { name: "Shared" }));
    pickAgent("Claude Code");
    expect(screen.queryByTestId("nsp-active-profile")).toBeNull();
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(api.newSession).toHaveBeenCalledWith(normalizePath(DIR), "claude", expect.not.objectContaining({ model: "shared" })));
  });

  it("上次选择已卸载时清除记录并优先使用默认 Agent", async () => {
    localStorage.setItem("meowo-last-agent", "kimi");
    api.listAgents.mockResolvedValue(descriptors(["claude", "codex"]));
    api.getSettings.mockResolvedValue({ default_agent: "codex" });
    renderPage();
    await waitFor(() => expect(pill("nsp-agent").textContent).toContain("Codex"));
    expect(localStorage.getItem("meowo-last-agent")).toBeNull();
  });

  it("清空草稿后仍记住手动选择的 Agent", async () => {
    renderPage();
    await screen.findByTestId("nsp-agent");
    pickAgent("Codex");
    cleanup();
    localStorage.removeItem("meowo-new-session-draft");
    renderPage();
    await waitFor(() => expect(pill("nsp-agent").textContent).toContain("Codex"));
  });

  it("打开方式默认按设置，临时改成对话只管这一次并随 newSession 传给后端", async () => {
    api.newSession.mockResolvedValue(-1);
    api.getSettings.mockResolvedValue({ ...(await api.getSettings()), agent_ui: {}, agent_default_ui: "terminal" });
    renderPage();
    // 全局默认 CLI：打开就是 CLI。
    await waitFor(() => expect(pill("nsp-surface").textContent).toBe(zh.newSession.surfaceCli));
    fireEvent.click(pill("nsp-surface"));
    fireEvent.click(screen.getByRole("menuitem", { name: zh.newSession.surfaceChat }));
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(api.newSession).toHaveBeenCalledWith(normalizePath(DIR), "claude", { permission: "bypassPermissions", "meowo.ui": "chat" }));
  });

  it("CLI 版本不够用对话界面：打开方式锁在 CLI，传给后端的也是 CLI（与设置页同一判定）", async () => {
    api.newSession.mockResolvedValue(-1);
    api.listAgents.mockResolvedValue(descriptors(["claude"]).map((d) => ({ ...d, supports_chat_ui: true, chat_ui_min_version: "9.0.0" })));
    api.installedAgentVersions.mockResolvedValue([{ provider: "claude", installed_version: "2.1.0", latest_version: null, update_available: false }]);
    renderPage();
    await waitFor(() => expect(api.installedAgentVersions).toHaveBeenCalled());
    await waitFor(() => expect(pill("nsp-surface").disabled).toBe(true));
    expect(pill("nsp-surface").textContent).toBe(zh.newSession.surfaceCli);
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(api.newSession).toHaveBeenCalledWith(normalizePath(DIR), "claude", { permission: "bypassPermissions", "meowo.ui": "terminal" }));
  });

  it("同一事件批次重复点击只启动一个终端", async () => {
    let finish!: (id: number) => void;
    api.newSession.mockImplementation(() => new Promise<number>((resolve) => { finish = resolve; }));
    const onLaunched = renderPage();
    await screen.findByTestId("nsp-agent");
    const send = screen.getByTestId("nsp-send");

    act(() => {
      send.dispatchEvent(new MouseEvent("click", { bubbles: true }));
      send.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    });
    expect(api.newSession).toHaveBeenCalledTimes(1);
    finish(-2);
    await waitFor(() => expect(onLaunched).toHaveBeenCalledTimes(1));
  });

  it("hooks 未装显示警告", async () => {
    api.checkProviderHooks.mockResolvedValue("missing");
    renderPage();
    expect((await screen.findByTestId("nsp-hooks-warn")).textContent).toContain(zh.newSession.hooksMissing);
  });

  it("非默认账号活跃时提示将使用的账号；默认账号不提示", async () => {
    renderPage();
    await screen.findByTestId("nsp-agent");
    // 默认 mock 无 active_profile_name（默认账号）→ 什么都不显示（零感知底线）。
    expect(screen.queryByTestId("nsp-active-profile")).toBeNull();

    cleanup();
    api.getAccounts.mockResolvedValue([
      { provider: "claude", account: { email: "a@b.c" }, usage: null, usage_supported: true, active_profile_name: "工作" },
    ]);
    renderPage();
    const hint = await screen.findByTestId("nsp-active-profile");
    expect(hint.textContent).toBe(zh.newSession.activeProfile("工作"));
  });

  it("开着新建页时别处（手机远程）切了账号：提示跟着换成新账号", async () => {
    renderPage();
    await screen.findByTestId("nsp-agent");
    expect(screen.queryByTestId("nsp-active-profile")).toBeNull();

    api.getAccounts.mockResolvedValue([
      { provider: "claude", account: { email: "a@b.c" }, usage: null, usage_supported: true, active_profile_name: "工作" },
    ]);
    act(() => ev.profileCbs.forEach((cb) => cb({ payload: "claude" })));
    expect((await screen.findByTestId("nsp-active-profile")).textContent).toBe(zh.newSession.activeProfile("工作"));
  });

  it("启动失败显示后端给的原因，不交出会话", async () => {
    api.newSession.mockRejectedValue("启动终端失败");
    const onLaunched = renderPage();
    await screen.findByTestId("nsp-agent");
    fireEvent.click(screen.getByTestId("nsp-send"));
    expect((await screen.findByTestId("nsp-error")).textContent).toContain("启动终端失败");
    expect(onLaunched).not.toHaveBeenCalled();
  });

  it("输入框 Enter 直接启动，但 IME 合成中的 Enter 不启动（拼音选词误触）", async () => {
    api.newSession.mockResolvedValue(-1);
    renderPage();
    await screen.findByTestId("nsp-agent");
    const input = screen.getByTestId("nsp-input");
    // 输入法按 Enter 提交候选时先触发 keydown，放行会用半截内容误启动。
    fireEvent.keyDown(input, { key: "Enter", isComposing: true });
    expect(api.newSession).not.toHaveBeenCalled();
    fireEvent.keyDown(input, { key: "Enter", isComposing: false });
    await waitFor(() => expect(api.newSession).toHaveBeenCalledWith(normalizePath(DIR), "claude", { permission: "bypassPermissions", "meowo.ui": "chat" }));
  });

  it("启动失败后换工作区 / 换 agent 清掉旧错误：错误不滞留到下一次动作", async () => {
    api.newSession.mockRejectedValue("启动终端失败");
    api.recentCwds.mockResolvedValue(["C:/work/meowo", "C:/work/site"]);
    renderPage();
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("proj"));
    fireEvent.click(screen.getByTestId("nsp-send"));
    expect((await screen.findByTestId("nsp-error")).textContent).toContain("启动终端失败");
    // 换工作区：旧错误随之失效。
    fireEvent.click(screen.getByTestId("nsp-workspace").querySelector("button")!);
    fireEvent.click(screen.getAllByRole("option").find((option) => option.textContent?.includes("site"))!);
    expect(screen.queryByTestId("nsp-error")).toBeNull();
    // 再失败一次，换 agent 同样清（不同 agent 的错误对新选择不成立）。
    fireEvent.click(screen.getByTestId("nsp-send"));
    expect((await screen.findByTestId("nsp-error")).textContent).toContain("启动终端失败");
    pickAgent("Codex");
    expect(screen.queryByTestId("nsp-error")).toBeNull();
  });

  it("agent 选择只列已装的", async () => {
    api.listAgents.mockResolvedValue(descriptors(["claude", "codex"]));
    renderPage();
    await screen.findByTestId("nsp-agent");
    fireEvent.click(pill("nsp-agent"));
    expect(screen.queryByRole("menuitem", { name: /Claude Code/ })).toBeTruthy();
    expect(screen.queryByRole("menuitem", { name: /Codex/ })).toBeTruthy();
    expect(screen.queryByRole("menuitem", { name: /Kimi/ })).toBeNull();
  });

  it("启动选项由插件声明：选择随 newSession 回传，换 agent 清空且未声明者无此栏", async () => {
    api.newSession.mockResolvedValue(-1);
    renderPage();
    // claude 声明了模型 + 权限两栏（表来自 descriptor.launch_options，前端零硬编码）。
    // 点开胶囊再点选项（"Opus" 是产品词回退，"接受编辑" 来自 i18n）。
    await screen.findByTestId("nsp-option-model");
    fireEvent.click(pill("nsp-option-model"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Opus" }));
    fireEvent.click(pill("nsp-option-permission"));
    // 权限档的名字是统一说法（任务 20261114-tui-model-switch），CLI 原名在行尾小字。
    fireEvent.click(screen.getByRole("menuitem", { name: /^接受编辑/ }));
    fireEvent.click(screen.getByTestId("nsp-send"));
    // 只回传 choice id；翻译成 CLI flag 是后端按同一张声明表做的事。
    await waitFor(() => expect(api.newSession).toHaveBeenCalledWith(
      normalizePath(DIR), "claude", { model: "opus", permission: "acceptEdits", "meowo.ui": "chat" },
    ));
    // 换到 kimi：栏换成 kimi 自己声明的（权限 + 工作模式），claude 的模型栏与残留选择不带过去。
    pickAgent("Kimi Code");
    await waitFor(() => expect(screen.queryByTestId("nsp-option-work")).toBeTruthy());
    expect(screen.queryByTestId("nsp-option-model")).toBeNull();
  });

  it("高风险启动档（契约 risk=true）渲染警示色，CLI 原名在行尾小字列", async () => {
    renderPage();
    await screen.findByTestId("nsp-option-permission");
    fireEvent.click(pill("nsp-option-permission"));
    // 名字是统一的权限档名，不配说明（2026-12-01），CLI 原名在右侧小字列（与对话页一致，第三轮 C8）。
    const risky = screen.getByRole("menuitem", { name: /^完全访问/ });
    expect(risky.className).toContain("risk");
    expect(within(risky).queryByText("编辑或运行命令前从不询问")).toBeNull();
    expect(within(risky).getByText("Bypass Permissions").className).toContain("detail");
    // 普通档不带警示样式。
    const plain = screen.getByRole("menuitem", { name: /^接受编辑/ });
    expect(plain.className).not.toContain("risk");
    expect(within(plain).getByText("Accept Edits")).toBeTruthy();
  });

  it("后端说当前账号钉死了模型时，model 档置灰并注明，其余档不受影响", async () => {
    // 钉死与否由后端按启动规则给出（pinned_model），前端不再自己读中转设置：设置里残留的旧规则不算数。
    api.getAccounts.mockResolvedValue([
      { provider: "claude", account: null, usage: null, usage_supported: false, active_is_api: true, pinned_model: "claude-sonnet-5" },
    ]);
    api.getSettings.mockResolvedValue({
      default_agent: "claude",
      resume_terminal: "wt",
      relay: { per_agent: { claude: { enabled: true, base_url: "https://r.example/v1", model: "old-model", protocol: "", auth: "bearer" } } },
    });
    // 上次在别的账号上选过模型：钉死后不能跟着发出去，否则会盖掉账号的模型。
    localStorage.setItem("meowo-launch-selections", JSON.stringify({ claude: { model: "opus" } }));
    api.newSession.mockResolvedValue(-1);
    renderPage();
    await screen.findByTestId("nsp-option-model");
    await waitFor(() => expect(pill("nsp-option-model").disabled).toBe(true));
    expect(pill("nsp-option-model").getAttribute("data-tip")).toBe(zh.newSession.relayPinnedModel("claude-sonnet-5"));
    // 按钮上写的是实际要跑的模型，不是 CLI 配置里的默认模型。
    expect(pill("nsp-option-model").textContent).toContain("Claude Sonnet 5");
    // 权限档不被 relay 置灰。
    expect(pill("nsp-option-permission").disabled).toBe(false);
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(api.newSession).toHaveBeenCalled());
    expect(api.newSession.mock.calls[0][2]).not.toHaveProperty("model");
  });

  it("API 账号在中转上还有别的模型：模型档可选，选了改账号的模型，启动不另传模型", async () => {
    api.getAccounts.mockResolvedValue([
      { provider: "claude", account: null, usage: null, usage_supported: false, active_is_api: true, pinned_model: "m-a", api_models: ["m-a", "m-b"], api_profile_id: "acc" },
    ]);
    api.setApiProfileModel.mockResolvedValue(undefined);
    api.newSession.mockResolvedValue(-1);
    renderPage();
    await screen.findByTestId("nsp-option-model");
    await waitFor(() => expect(pill("nsp-option-model").disabled).toBe(false));
    expect(pill("nsp-option-model").getAttribute("data-tip")).toBe(zh.newSession.relayAccountModel);
    expect(pill("nsp-option-model").textContent).toContain("M A");
    fireEvent.click(pill("nsp-option-model"));
    fireEvent.click(await screen.findByRole("menuitem", { name: /M B/ }));
    await waitFor(() => expect(api.setApiProfileModel).toHaveBeenCalledWith("claude", "acc", "m-b"));
    await waitFor(() => expect(pill("nsp-option-model").textContent).toContain("M B"));
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(api.newSession).toHaveBeenCalled());
    expect(api.newSession.mock.calls[0][2]).not.toHaveProperty("model");
  });

  it("自建账号沿用 Agent 思考等级，单次改选只传给当前会话", async () => {
    api.listAgents.mockResolvedValue(descriptors(["codex"]));
    api.getSettings.mockResolvedValue({ default_agent: "codex", agent_launch: { codex: { args: "-c model_reasoning_effort=xhigh" } } });
    api.agentLaunchDefaults.mockResolvedValue({ model: "official", choices: { effort: "low" }, reasoning_levels: ["low", "high", "xhigh"] });
    api.agentModelCatalog.mockResolvedValue([]);
    api.getAccounts.mockResolvedValue([{ provider: "codex", account: {}, api_profile_id: "self", pinned_model: "astra", api_models: ["astra", "other"] }]);
    api.newSession.mockResolvedValue(-7);
    renderPage();
    await waitFor(() => expect(pill("nsp-option-model").textContent).toContain("Astra · XHigh"));
    fireEvent.click(pill("nsp-option-model"));
    expect(screen.getByRole("radio", { name: "XHigh" }).getAttribute("aria-checked")).toBe("true");
    fireEvent.click(screen.getByRole("radio", { name: "High" }));
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(api.newSession).toHaveBeenCalledWith(normalizePath(DIR), "codex", expect.objectContaining({ effort: "high" })));
    expect(api.newSession.mock.calls[0][2]).not.toHaveProperty("model");
    expect(api.setApiProfileModel).not.toHaveBeenCalled();
    expect(localStorage.getItem("meowo-launch-selections")).not.toContain("effort");
  });

  it("中转展示匹配的模型名，旧思考档不适用时按模型默认档启动", async () => {
    api.listAgents.mockResolvedValue(descriptors(["codex"]));
    api.getSettings.mockResolvedValue({ default_agent: "codex", agent_launch: { codex: { args: "-c model_reasoning_effort=persistent" } } });
    api.agentLaunchDefaults.mockResolvedValue({ model: null, choices: {}, reasoning_levels: ["low", "medium", "high", "persistent"] });
    api.agentModelCatalog.mockResolvedValue([
      { id: "openai/gpt-5.5", label: "GPT-5.5", relay: true, efforts: ["low", "medium", "high"], default_effort: "medium" },
    ]);
    api.getAccounts.mockResolvedValue([{ provider: "codex", account: {}, pinned_model: "openai/gpt-5.5" }]);
    api.newSession.mockResolvedValue(-7);
    renderPage();
    await waitFor(() => expect(pill("nsp-option-model").textContent).toBe("GPT-5.5 · Medium"));
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(api.newSession).toHaveBeenCalledWith(normalizePath(DIR), "codex", expect.objectContaining({ effort: "medium" })));
  });

  it("只提供固定模型时仍可打开菜单，按模型限制档位，沿用默认不写覆盖", async () => {
    api.listAgents.mockResolvedValue(descriptors(["codex"]));
    api.getSettings.mockResolvedValue({ default_agent: "codex" });
    api.agentLaunchDefaults.mockResolvedValue({ model: null, choices: { effort: "high" }, reasoning_levels: ["low", "high", "xhigh"] });
    api.agentModelCatalog.mockResolvedValue([{ id: "astra", label: "Astra", efforts: ["low", "high"], default_effort: "low" }]);
    api.getAccounts.mockResolvedValue([{ provider: "codex", account: {}, pinned_model: "astra" }]);
    api.newSession.mockResolvedValue(-7);
    renderPage();
    await waitFor(() => expect(pill("nsp-option-model").textContent).toBe("Astra · High"));
    fireEvent.click(pill("nsp-option-model"));
    expect(screen.getAllByRole("radio")).toHaveLength(2);
    fireEvent.keyDown(screen.getByRole("radio", { name: "High" }), { key: "ArrowLeft" });
    expect(document.activeElement).toBe(screen.getByRole("radio", { name: "Low" }));
    expect(pill("nsp-option-model").textContent).toBe("Astra · Low");
    fireEvent.click(screen.getByRole("radio", { name: "High" }));
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(api.newSession).toHaveBeenCalled());
    expect(api.newSession.mock.calls[0][2]).not.toHaveProperty("effort");
  });

  describe("编辑左侧栏已有的草稿", () => {
    const draftPrefill = { cwd: DIR, itemId: 42, itemRole: "main" as const, draftItem: true, initialPrompt: "处理草稿" };
    const openDraft = async (onLaunched = vi.fn()) => {
      api.itemUpdate.mockReset().mockResolvedValue({ id: 42 });
      const view = render(<NewSessionPage prefill={draftPrefill} onLaunched={onLaunched} />);
      await screen.findByTestId("nsp-agent");
      return { ...view, onLaunched };
    };
    const type = (value: string) => fireEvent.change(screen.getByTestId("nsp-input"), { target: { value } });
    const savedPrompt = () => JSON.parse(localStorage.getItem("meowo-new-session-draft") ?? "{}").prompt;

    it("停下输入后自动存回这条草稿，不盖掉新建页没写完的内容", async () => {
      localStorage.setItem("meowo-new-session-draft", JSON.stringify({ prompt: "没写完的新会话", promptCwd: DIR }));
      await openDraft();
      type("处理草稿\n补充一句");
      await waitFor(() => expect(api.itemUpdate).toHaveBeenCalledWith(42, { title: "处理草稿", note: "补充一句", attachments: [] }));
      expect(savedPrompt()).toBe("没写完的新会话");
    });

    it("改完马上离开也会存；没改过或清空了不写", async () => {
      const edited = await openDraft();
      type("改后的草稿");
      edited.unmount();
      await waitFor(() => expect(api.itemUpdate).toHaveBeenCalledWith(42, { title: "改后的草稿", note: "", attachments: [] }));

      const untouched = await openDraft();
      untouched.unmount();
      const cleared = await openDraft();
      type("");
      cleared.unmount();
      await act(async () => {});
      expect(api.itemUpdate).not.toHaveBeenCalled();
    });

    it("前一次写入没完成时不并发写，最后存的是最新内容", async () => {
      const view = await openDraft();
      let finish!: () => void;
      api.itemUpdate.mockImplementationOnce(() => new Promise((resolve) => { finish = () => resolve({ id: 42 }); }));
      type("第一版");
      await waitFor(() => expect(api.itemUpdate).toHaveBeenCalledTimes(1));
      type("第二版");
      view.unmount();
      await act(async () => {});
      expect(api.itemUpdate).toHaveBeenCalledTimes(1);
      finish();
      await waitFor(() => expect(api.itemUpdate).toHaveBeenLastCalledWith(42, { title: "第二版", note: "", attachments: [] }));
    });

    it("发送前先存改动，再把草稿编号交回", async () => {
      api.newSession.mockResolvedValue(-7);
      const { onLaunched } = await openDraft();
      type("改后发送");
      fireEvent.click(screen.getByTestId("nsp-send"));
      await waitFor(() => expect(onLaunched).toHaveBeenCalledWith(-7, "claude", "改后发送", [], 42));
      expect(api.itemUpdate).toHaveBeenCalledTimes(1);
      expect(api.itemUpdate.mock.invocationCallOrder[0]).toBeLessThan(api.newSession.mock.invocationCallOrder[0]);
    });
  });

  it("启动成功交回临时负 id；「正在启动」反馈由看板占位卡承担，不再 emit session-starting", async () => {
    api.newSession.mockResolvedValue(-7);
    const onLaunched = renderPage();
    await screen.findByTestId("nsp-agent");
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(onLaunched).toHaveBeenCalledWith(-7, "claude", "", []));
    // 占位卡（后端 pending PTY 合成负 id 占位项）取代了 toast 回执——这条事件已没有听众。
    expect(emitMock).not.toHaveBeenCalledWith("session-starting", expect.anything());
  });

  it("一个都没装时提示 + 发送钮禁用", async () => {
    api.listAgents.mockResolvedValue(descriptors([]));
    renderPage();
    expect(await screen.findByTestId("nsp-no-agents")).toBeTruthy();
    expect((screen.getByTestId("nsp-send") as HTMLButtonElement).disabled).toBe(true);
  });

  it("预填目录与最近项斜杠方向不同时仍认成同一项并标选中", async () => {
    api.recentCwds.mockResolvedValue(["C:/Users/larry/proj"]);
    render(<NewSessionPage prefill={{ cwd: "C:\\Users\\larry\\proj" }} onLaunched={vi.fn()} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("proj"));
    fireEvent.click(screen.getByTestId("nsp-workspace").querySelector("button")!);
    await waitFor(() => {
      const options = dirOptions();
      expect(options).toHaveLength(1);
      expect(options[0].getAttribute("aria-selected")).toBe("true");
    });
  });

  it("同一目录因斜杠方向不同重复时只保留一条", async () => {
    api.recentCwds.mockResolvedValue([
      "C:/Users/larry/proj",
      "C:\\Users\\larry\\proj",
      "C:\\Users\\larry\\other",
    ]);
    render(<NewSessionPage prefill={{}} onLaunched={vi.fn()} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("proj"));
    fireEvent.click(screen.getByTestId("nsp-workspace").querySelector("button")!);
    expect(dirOptions()).toHaveLength(2);
  });
});

describe("新建会话表单：登录", () => {
  /** 让当前选中的 claude 处于未登录（account 为 null）。 */
  const claudeSignedOut = () =>
    api.getAccounts.mockResolvedValue([
      { provider: "claude", account: null, usage: null, usage_supported: true },
      { provider: "codex", account: { login_label: "API Key" }, usage: null, usage_supported: false },
      { provider: "kimi", account: { email: "k@b.c" }, usage: null, usage_supported: true },
    ]);

  it("未登录时提示并给出登录按钮", async () => {
    claudeSignedOut();
    renderPage();
    expect(await screen.findByTestId("nsp-login-warn")).toBeTruthy();
    expect(screen.getByTestId("nsp-login")).toBeTruthy();
  });

  it("已登录时不提示", async () => {
    renderPage(); // beforeEach 里三家都已登录
    await screen.findByTestId("nsp-agent");
    expect(screen.queryByTestId("nsp-login-warn")).toBeNull();
  });

  it("拿不到账号时不提示（宁可不打扰，也不误报未登录）", async () => {
    api.getAccounts.mockRejectedValue(new Error("boom"));
    renderPage();
    await screen.findByTestId("nsp-agent");
    expect(screen.queryByTestId("nsp-login-warn")).toBeNull();
  });

  /**
   * 「无账号能力」≠「未登录」。
   *
   * 回归：`getAccounts()` 只返回**声明了账号能力**的 agent（后端遍历 all_with_account）。曾把
   * 「查不到行」当成「未登录」，于是给没有账号能力的 agent 也亮出登录按钮——点下去后端
   * `login_argv()` 是 None，只能报「拉起登录失败」。给出入口却走不通，比没有入口更糟。
   *
   * 两者必须分开：真有账号能力却没登录的（kimi），照旧给入口。当前五家都有账号能力，故这里
   * 手造一个没有的。
   */
  it("无账号能力的 agent 不给登录入口；真未登录的照给", async () => {
    api.listAgents.mockResolvedValue([
      { id: "claude", display_name: "Claude Code", installed: true, supports_proxy: true, supports_account: true, supports_profiles: true },
      { id: "kimi", display_name: "Kimi Code", installed: true, supports_proxy: true, supports_account: true, supports_profiles: true },
      { id: "noacct", display_name: "No Account", installed: true, supports_proxy: false, supports_account: false, supports_profiles: false },
    ]);
    api.getAccounts.mockResolvedValue([
      { provider: "claude", account: { email: "a@b.c" }, usage: null, usage_supported: true },
      // 有账号能力，但确实没登录 → 该给入口。
      { provider: "kimi", account: null, usage: null, usage_supported: true },
      // noacct 不在返回里——它没声明账号能力，后端根本不会列它。
    ]);
    renderPage();
    await screen.findByTestId("nsp-agent");

    // kimi：真未登录 → 亮出入口。
    pickAgent("Kimi Code");
    await waitFor(() => expect(screen.queryByTestId("nsp-login")).toBeTruthy());

    // noacct：无账号概念 → 不该亮（曾经会亮，且点了必失败）。
    pickAgent("No Account");
    await waitFor(() => expect(screen.queryByTestId("nsp-login-warn")).toBeNull());
    expect(screen.queryByTestId("nsp-login")).toBeNull();
  });

  it("点登录调 loginAgent 并进入等待态", async () => {
    claudeSignedOut();
    api.loginAgent.mockResolvedValue(undefined);
    renderPage();
    fireEvent.click(await screen.findByTestId("nsp-login"));
    await waitFor(() => expect(api.loginAgent).toHaveBeenCalledWith("claude", undefined, undefined, expect.any(String)));
    // 等 login-done 才落回。按钮此时变成「取消等待」，而不是死掉的禁用按钮——终端可能已被关掉，
    // 而后端只轮询账号文件，要 5 分钟才超时。
    await waitFor(() => expect(waiting()).toBe(true));
  });

  it("login-done 成功 → 提示消失", async () => {
    claudeSignedOut();
    api.loginAgent.mockResolvedValue(undefined);
    renderPage();
    fireEvent.click(await screen.findByTestId("nsp-login"));
    await waitFor(() => expect(api.loginAgent).toHaveBeenCalled());
    fireLogin("claude", "success");
    await waitFor(() => expect(screen.queryByTestId("nsp-login-warn")).toBeNull());
  });

  /// 起因：点完登录后如果终端被关掉（用户手动关、崩溃、agent 自己退出），后端只轮询账号文件，
  /// 要 5 分钟才超时。这五分钟里按钮一直是「等待登录…」且不可点——用户既不能重来也不知道发生了什么。
  it("等待中点按钮 → 调 cancel_login，落回可点并提示已取消（而非「未检测到登录完成」）", async () => {
    claudeSignedOut();
    api.loginAgent.mockResolvedValue(undefined);
    api.cancelLogin.mockResolvedValue(undefined);
    renderPage();
    fireEvent.click(await screen.findByTestId("nsp-login"));
    await waitFor(() => expect(waiting()).toBe(true));

    fireEvent.click(screen.getByTestId("nsp-login"));
    await waitFor(() => expect(api.cancelLogin).toHaveBeenCalledWith("claude", expect.any(String)));

    // 收尾由后端 emit login-done（它会再查一次账号；这里模拟「确实没登上」）。
    fireLogin("claude", "cancelled");
    await waitFor(() => expect(waiting()).toBe(false));
    // 取消 ≠ 超时：文案必须区分，否则用户以为是没检测到。
    expect(screen.getByTestId("nsp-error").textContent).toBe(zh.newSession.loginCancelled);
  });

  /// 取消时后端会再查一次账号——用户可能已经在终端里登完了，只是嫌等得慢。此时应转「已登录」。
  it("取消时若其实已登录成功 → 未登录提示消失，不显示取消提示", async () => {
    claudeSignedOut();
    api.loginAgent.mockResolvedValue(undefined);
    api.cancelLogin.mockResolvedValue(undefined);
    renderPage();
    fireEvent.click(await screen.findByTestId("nsp-login"));
    await waitFor(() => expect(waiting()).toBe(true));
    fireEvent.click(screen.getByTestId("nsp-login"));
    await waitFor(() => expect(api.cancelLogin).toHaveBeenCalled());

    fireLogin("claude", "success"); // 后端复查发现真登上了
    await waitFor(() => expect(screen.queryByTestId("nsp-login-warn")).toBeNull());
    expect(screen.queryByTestId("nsp-error")).toBeNull();
  });

  it("login-done 超时 → 落回可点 + 显示提示，提示仍在", async () => {
    claudeSignedOut();
    api.loginAgent.mockResolvedValue(undefined);
    renderPage();
    fireEvent.click(await screen.findByTestId("nsp-login"));
    await waitFor(() => expect(waiting()).toBe(true));
    fireLogin("claude", "timeout");
    await waitFor(() => expect(waiting()).toBe(false));
    // 超时不等于登录失败，未登录提示仍在，错误行给出本地化说明。
    expect(screen.getByTestId("nsp-login-warn")).toBeTruthy();
    expect(screen.getByTestId("nsp-error").textContent?.trim().length).toBeGreaterThan(0);
  });

  it("别的 provider 的 login-done 不影响当前选中项", async () => {
    claudeSignedOut();
    api.loginAgent.mockResolvedValue(undefined);
    renderPage();
    fireEvent.click(await screen.findByTestId("nsp-login"));
    await waitFor(() => expect(waiting()).toBe(true));
    fireLogin("kimi", "success"); // 与当前选中的 claude 无关
    expect(waiting()).toBe(true);
    expect(screen.getByTestId("nsp-login-warn")).toBeTruthy();
  });

  /** 两家都未登录，用于「登录中切走」的回归。 */
  const bothSignedOut = () =>
    api.getAccounts.mockResolvedValue([
      { provider: "claude", account: null, usage: null, usage_supported: true },
      { provider: "codex", account: { login_label: "API Key" }, usage: null, usage_supported: false },
      { provider: "kimi", account: null, usage: null, usage_supported: true },
    ]);

  it("登录中切到别的 agent：新 agent 的登录按钮可点，且能真的发起登录", async () => {
    // 回归：等待态曾是全局 boolean，切走后 claude 的 login-done 被按当前选中项过滤掉、
    // 等待态永远落不回 → kimi 的按钮虽显示可点，doLogin 却被 `if (loginBusy) return` 静默挡住。
    bothSignedOut();
    api.loginAgent.mockResolvedValue(undefined);
    renderPage();
    fireEvent.click(await screen.findByTestId("nsp-login")); // 发起 claude 登录
    await waitFor(() => expect(api.loginAgent).toHaveBeenCalledWith("claude", undefined, undefined, expect.any(String)));
    await waitFor(() => expect(waiting()).toBe(true));

    pickAgent("Kimi Code"); // claude 还在登录中就切走
    // kimi 未登录且不在等待态 → 按钮可点
    await waitFor(() => expect(waiting()).toBe(false));
    fireEvent.click(screen.getByTestId("nsp-login"));
    await waitFor(() => expect(api.loginAgent).toHaveBeenCalledWith("kimi", undefined, undefined, expect.any(String))); // 并发登录不被挡
    await waitFor(() => expect(waiting()).toBe(true));
  });

  it("登录中切走后，原 agent 的 login-done 仍能清掉它的等待态", async () => {
    bothSignedOut();
    api.loginAgent.mockResolvedValue(undefined);
    renderPage();
    fireEvent.click(await screen.findByTestId("nsp-login")); // claude 登录中
    await waitFor(() => expect(waiting()).toBe(true));

    pickAgent("Kimi Code"); // 切走
    fireLogin("claude", "timeout"); // claude 登录超时（此时选中的是 kimi）
    pickAgent("Claude Code"); // 切回来

    // 等待态已被清掉 → 可以重试登录（旧实现在此永久禁用）
    await waitFor(() => expect(waiting()).toBe(false));
  });

  it("切走期间到达的成功事件，切回后应显示为已登录", async () => {
    bothSignedOut();
    api.loginAgent.mockResolvedValue(undefined);
    renderPage();
    fireEvent.click(await screen.findByTestId("nsp-login"));
    await screen.findByTestId("nsp-agent");
    pickAgent("Kimi Code"); // 切走
    fireLogin("claude", "success"); // 登录成功是客观事实，与当前选中谁无关
    pickAgent("Claude Code"); // 切回来
    await waitFor(() => expect(screen.queryByTestId("nsp-login-warn")).toBeNull());
  });
});
