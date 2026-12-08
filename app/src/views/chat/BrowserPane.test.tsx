import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn((_cmd: string, _args?: unknown) => Promise.resolve(null as unknown)) }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("../../platform", () => ({ isWindows: () => true }));
import type { BrowserPaneInfo } from "../../api";
import { BrowserPane, browserTabTitle, localUrlsIn, occluded } from "./BrowserPane";
import { isLocalDevUrl, openInPanel, setPanelLinkHandler } from "./panelLinks";

// jsdom 没有 ResizeObserver；这里只关心下发了什么，不关心尺寸变化。
globalThis.ResizeObserver ??= class { observe() {} unobserve() {} disconnect() {} } as unknown as typeof ResizeObserver;

afterEach(() => {
  cleanup();
  invoke.mockClear();
  setPanelLinkHandler(null);
});

const pane = (over: Partial<BrowserPaneInfo> = {}): BrowserPaneInfo => ({ id: 5, owner: 1, url: "http://localhost:5173/", title: "", loading: false, agentActive: false, agentPaused: false, zoom: 1, downloads: [], permission: null, blocked: null, ...over });

describe("面板浏览器", () => {
  // 三条提示条的文字要同一条左缘：权限条、拦截条原先没有前置图标，文字比下载条靠左 22px。
  it("权限条与拦截条都带前置图标，和下载条同一格", () => {
    const { container, rerender } = render(<BrowserPane info={pane({ permission: { id: 1, kind: "camera", host: "a.test" } })} visible suggestions={[]} />);
    expect(container.querySelector(".browser-pane-notice.is-permission > svg.browser-pane-notice-icon")).toBeTruthy();
    rerender(<BrowserPane info={pane({ blocked: { id: 2, kind: "camera", host: "a.test" } })} visible suggestions={[]} />);
    expect(container.querySelector(".browser-pane-notice.is-blocked > svg.browser-pane-notice-icon")).toBeTruthy();
  });

  it("页签名：标题优先，其次主机名，空白页叫新标签页", () => {
    expect(browserTabTitle(pane({ title: "Vite App" }), "新标签页")).toBe("Vite App");
    expect(browserTabTitle(pane(), "新标签页")).toBe("localhost:5173");
    expect(browserTabTitle(pane({ url: "about:blank" }), "新标签页")).toBe("新标签页");
  });

  it("从对话里挑本机地址：去重、最近的在前、去掉句末标点", () => {
    const texts = [
      "先跑 http://localhost:3000 看看",
      "服务起来了：http://127.0.0.1:8080/app。",
      "改完了，打开 http://localhost:3000 刷新一下；外网 https://example.com 不算",
    ];
    expect(localUrlsIn(texts)).toEqual(["http://localhost:3000", "http://127.0.0.1:8080/app"]);
  });

  it("菜单或弹窗盖到浏览器区域时算被挡住", () => {
    const root = document.createElement("div");
    const menu = document.createElement("div");
    menu.setAttribute("role", "menu");
    root.appendChild(menu);
    menu.getBoundingClientRect = () => new DOMRect(100, 100, 80, 60);
    expect(occluded(new DOMRect(150, 120, 300, 300), root)).toBe(true);
    expect(occluded(new DOMRect(400, 400, 300, 300), root)).toBe(false);
  });

  it("地址栏回车交给后端导航；空白页显示建议地址，点了就打开", () => {
    render(<BrowserPane info={pane({ url: "about:blank" })} visible suggestions={["http://localhost:5173"]} />);
    fireEvent.click(screen.getByRole("button", { name: "http://localhost:5173" }));
    expect(invoke).toHaveBeenCalledWith("browser_pane_navigate", { id: 5, url: "http://localhost:5173" });
    const input = screen.getByRole("textbox", { name: "搜索或输入网址" });
    fireEvent.change(input, { target: { value: "github.com" } });
    fireEvent.submit(input.closest("form")!);
    expect(invoke).toHaveBeenCalledWith("browser_pane_navigate", { id: 5, url: "github.com" });
  });

  it("agent 操作时显示提示，可以接管；接管后可以交还", () => {
    const { rerender } = render(<BrowserPane info={pane({ agentActive: true })} visible suggestions={[]} />);
    expect(screen.getByRole("status").textContent).toContain("Agent 正在控制此页面");
    // 网页四周不再留边框（原生网页尺寸不随 Agent 开停变化），「归 Agent」由页面里的光晕表达。
    expect(document.querySelector(".browser-pane-view")?.classList.contains("is-agent")).toBe(false);
    expect(screen.getByRole("textbox", { name: "搜索或输入网址" }).hasAttribute("disabled")).toBe(true);
    expect(screen.getByRole("button", { name: "后退" }).hasAttribute("disabled")).toBe(true);
    expect(screen.getByRole("button", { name: "我来接管" }).hasAttribute("disabled")).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "我来接管" }));
    expect(invoke).toHaveBeenCalledWith("browser_pane_set_agent_paused", { id: 5, paused: true });
    rerender(<BrowserPane info={pane({ agentPaused: true })} visible suggestions={[]} />);
    expect(screen.getByRole("textbox", { name: "搜索或输入网址" }).hasAttribute("disabled")).toBe(false);
    expect(screen.getByRole("button", { name: "后退" }).hasAttribute("disabled")).toBe(false);
    // 接管后：提示条写「你在操作」、谁暂停了、接管多久；交还按钮是主按钮，带上 Agent 的名字。
    expect(screen.getByRole("status").textContent).toContain("你在操作Agent 已暂停 · 0:00");
    rerender(<BrowserPane info={pane({ agentPaused: true, agentName: "Claude" })} visible suggestions={[]} />);
    expect(screen.getByRole("status").textContent).toContain("Claude 已暂停");
    expect(screen.getByRole("button", { name: "交还 Claude" }).classList.contains("is-resume")).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "交还 Claude" }));
    expect(invoke).toHaveBeenCalledWith("browser_pane_set_agent_paused", { id: 5, paused: false });
    rerender(<BrowserPane info={pane()} visible suggestions={[]} />);
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("提示条写出是哪个 agent、在做哪一步", () => {
    render(<BrowserPane info={pane({ agentActive: true, agentName: "Kimi", agentAction: { kind: "click", target: "登录" } })} visible suggestions={[]} />);
    const status = screen.getByRole("status").textContent ?? "";
    expect(status).toContain("Kimi 正在操作此页面");
    expect(status).toContain("点击「登录」");
  });

  it("agent 控制时网页权限仍由用户答复，不随人工导航一起锁住", () => {
    render(<BrowserPane info={pane({ agentActive: true, permission: { id: 1, kind: "camera", host: "a.test" } })} visible suggestions={[]} />);
    fireEvent.click(screen.getByRole("button", { name: "允许" }));
    expect(invoke).toHaveBeenCalledWith("browser_pane_answer_permission", { id: 5, permission: 1, allow: true });
  });

  it("「…」菜单：显示当前缩放，能放大、打印", () => {
    render(<BrowserPane info={pane({ zoom: 1.25 })} visible suggestions={[]} />);
    fireEvent.click(screen.getByRole("button", { name: "更多" }));
    expect(screen.getByRole("menuitem", { name: /重置缩放/ }).textContent).toContain("125%");
    fireEvent.click(screen.getByRole("menuitem", { name: "放大" }));
    expect(invoke).toHaveBeenCalledWith("browser_pane_action", { id: 5, action: "zoom_in" });
    fireEvent.click(screen.getByRole("button", { name: "更多" }));
    fireEvent.click(screen.getByRole("menuitem", { name: /打印/ }));
    expect(invoke).toHaveBeenCalledWith("browser_pane_action", { id: 5, action: "print" });
  });

  it("设备模拟：「…」菜单能选设备，当前设备标「当前」；没模拟时不给还原项", () => {
    const { rerender } = render(<BrowserPane info={pane()} visible suggestions={[]} />);
    fireEvent.click(screen.getByRole("button", { name: "更多" }));
    expect(screen.queryByRole("menuitem", { name: /还原为面板尺寸/ })).toBeNull();
    fireEvent.click(screen.getByRole("menuitem", { name: /模拟桌面/ }));
    expect(invoke).toHaveBeenCalledWith("browser_pane_emulate", expect.objectContaining({ id: 5, device: "desktop" }));
    rerender(<BrowserPane info={pane({ emulation: { metrics: { device: "mobile", width: 390, height: 844 }, userAgent: "iPhone", headerNames: [] } })} visible suggestions={[]} />);
    fireEvent.click(screen.getByRole("button", { name: "更多" }));
    expect(screen.getByRole("menuitem", { name: /模拟手机/ }).textContent).toContain("当前");
    fireEvent.click(screen.getByRole("menuitem", { name: /还原为面板尺寸/ }));
    expect(invoke).toHaveBeenCalledWith("browser_pane_emulate", expect.objectContaining({ id: 5, device: "reset" }));
  });

  it("设备模拟：可自定义尺寸，记住最近用过的并出现在菜单里", () => {
    localStorage.removeItem("meowo-browser-emu-recent");
    render(<BrowserPane info={pane()} visible suggestions={[]} />);
    fireEvent.click(screen.getByRole("button", { name: "更多" }));
    fireEvent.click(screen.getByRole("menuitem", { name: /自定义尺寸/ }));
    const dialog = screen.getByRole("dialog", { name: "自定义模拟尺寸" });
    fireEvent.change(screen.getByRole("textbox", { name: /宽/ }), { target: { value: "50" } });
    expect(dialog.textContent).toContain("200～4096");
    fireEvent.click(screen.getByRole("button", { name: "应用" }));
    expect(invoke).not.toHaveBeenCalledWith("browser_pane_emulate", expect.anything());
    fireEvent.change(screen.getByRole("textbox", { name: /宽/ }), { target: { value: "412" } });
    fireEvent.change(screen.getByRole("textbox", { name: /高/ }), { target: { value: "915" } });
    fireEvent.click(screen.getByRole("checkbox", { name: /触屏手机/ }));
    fireEvent.click(screen.getByRole("button", { name: "应用" }));
    expect(invoke).toHaveBeenCalledWith("browser_pane_emulate", { id: 5, device: "mobile", width: 412, height: 915, userAgent: null });
    fireEvent.click(screen.getByRole("button", { name: "更多" }));
    fireEvent.click(screen.getByRole("menuitem", { name: /模拟 412×915（触屏）/ }));
    expect(invoke).toHaveBeenLastCalledWith("browser_pane_emulate", { id: 5, device: "mobile", width: 412, height: 915, userAgent: null });
  });

  it("设备模拟：地址栏旁标出设备和尺寸，悬停说明改了 UA 和哪些请求头，点一下还原；Agent 控制时不能点", () => {
    const emulation = { metrics: { device: "custom" as const, width: 1440, height: 900 }, userAgent: "Bot", headerNames: ["X-Test", "Accept-Language"] };
    const { rerender } = render(<BrowserPane info={pane({ emulation })} visible suggestions={[]} />);
    const chip = screen.getByRole("button", { name: /正在模拟/ });
    expect(chip.textContent).toBe("自定义 1440×900");
    expect(chip.getAttribute("data-tip")).toContain("UA 已改");
    expect(chip.getAttribute("data-tip")).toContain("X-Test, Accept-Language");
    fireEvent.click(chip);
    expect(invoke).toHaveBeenCalledWith("browser_pane_emulate", expect.objectContaining({ id: 5, device: "reset" }));
    rerender(<BrowserPane info={pane({ emulation, agentActive: true })} visible suggestions={[]} />);
    expect(screen.getByRole("button", { name: /正在模拟/ }).hasAttribute("disabled")).toBe(true);
    rerender(<BrowserPane info={pane()} visible suggestions={[]} />);
    expect(screen.queryByRole("button", { name: /正在模拟/ })).toBeNull();
  });

  it("网页的权限请求在面板里答：允许 / 阻止，答复送达前按钮锁住防连点", () => {
    const ask = { id: 1, kind: "downloads", host: "httpbin.org" };
    const { rerender } = render(<BrowserPane info={pane({ permission: ask })} visible suggestions={[]} />);
    expect(screen.getByRole("alert").textContent).toContain("httpbin.org 想要下载多个文件");
    fireEvent.click(screen.getByRole("button", { name: "允许" }));
    expect(invoke).toHaveBeenCalledWith("browser_pane_answer_permission", { id: 5, permission: 1, allow: true });
    // 后端还没推新状态前再点无效：后端每次答的是排在最前的一条，连点会误答下一条。
    // 锁用 aria-disabled 不用 disabled（做空第一轮 #4）：焦点留在按钮上，不被踢到 body。
    expect(screen.getByRole("button", { name: "阻止" }).getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: "阻止" }));
    expect(invoke.mock.calls.filter(([command]) => command === "browser_pane_answer_permission")).toHaveLength(1);
    // 无关的状态推送（标题、加载状态变了）同一条请求仍锁着（做空审查：按对象引用会提前解锁）。
    rerender(<BrowserPane info={pane({ permission: { ...ask }, title: "x", loading: true })} visible suggestions={[]} />);
    expect(screen.getByRole("button", { name: "阻止" }).getAttribute("aria-disabled")).toBe("true");
    // 下一条请求（编号不同，哪怕内容相同）推来就解锁。
    rerender(<BrowserPane info={pane({ permission: { ...ask, id: 2 } })} visible suggestions={[]} />);
    fireEvent.click(screen.getByRole("button", { name: "阻止" }));
    expect(invoke).toHaveBeenCalledWith("browser_pane_answer_permission", { id: 5, permission: 2, allow: false });
    // 不认识的种类给通用说法；答完就没有提示了。
    rerender(<BrowserPane info={pane({ permission: { id: 3, kind: "window_management", host: "a.test" } })} visible suggestions={[]} />);
    expect(screen.getByRole("alert").textContent).toContain("a.test 想要使用额外权限");
    rerender(<BrowserPane info={pane()} visible suggestions={[]} />);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("阻止之后留一条「已阻止」：可刷新重试，可收起；有新的请求时让位", () => {
    const blocked = { id: 7, kind: "downloads", host: "httpbin.org" };
    const { rerender } = render(<BrowserPane info={pane({ blocked })} visible suggestions={[]} />);
    expect(screen.getByRole("status").textContent).toContain("已阻止 httpbin.org 下载多个文件");
    fireEvent.click(screen.getByRole("button", { name: "刷新重试" }));
    expect(invoke).toHaveBeenCalledWith("browser_pane_action", { id: 5, action: "reload" });
    // 新请求在等答复时只显示请求本身。
    rerender(<BrowserPane info={pane({ blocked, permission: { id: 8, kind: "camera", host: "a.test" } })} visible suggestions={[]} />);
    expect(screen.queryByText(/已阻止/)).toBeNull();
    rerender(<BrowserPane info={pane({ blocked })} visible suggestions={[]} />);
    fireEvent.click(screen.getByRole("button", { name: "关闭" }));
    expect(screen.queryByText(/已阻止/)).toBeNull();
    // 再阻止一条（编号不同）照常出来。
    rerender(<BrowserPane info={pane({ blocked: { ...blocked, id: 9 } })} visible suggestions={[]} />);
    expect(screen.getByText(/已阻止/)).not.toBeNull();
  });

  it("下载提示：下载中、已下载（打开文件夹）、失败；收起后下一次下载照常出来", () => {
    const item = (id: number, state: "progress" | "done" | "failed") => ({ id, fileName: "report.csv", state });
    const { rerender } = render(<BrowserPane info={pane({ downloads: [item(1, "progress")] })} visible suggestions={[]} />);
    expect(screen.getByRole("status").textContent).toContain("正在下载 report.csv");
    expect(screen.queryByRole("button", { name: "打开文件夹" })).toBeNull();

    rerender(<BrowserPane info={pane({ downloads: [item(1, "done")] })} visible suggestions={[]} />);
    expect(screen.getByRole("status").textContent).toContain("已下载 report.csv");
    fireEvent.click(screen.getByRole("button", { name: "打开文件夹" }));
    expect(invoke).toHaveBeenCalledWith("browser_pane_reveal_download", { id: 5, download: 1 });

    fireEvent.click(screen.getByRole("button", { name: "关闭" }));
    expect(screen.queryByRole("status")).toBeNull();

    // 只显示最新一条。
    rerender(<BrowserPane info={pane({ downloads: [item(1, "done"), item(2, "failed")] })} visible suggestions={[]} />);
    expect(screen.getByRole("status").textContent).toContain("report.csv 下载失败");
    expect(screen.queryByRole("button", { name: "打开文件夹" })).toBeNull();
  });

  it("卸载时把原生视图藏起来（它不会跟着 DOM 消失）", () => {
    const { unmount } = render(<BrowserPane info={pane()} visible suggestions={[]} />);
    invoke.mockClear();
    unmount();
    expect(invoke).toHaveBeenCalledWith("browser_pane_set_bounds", expect.objectContaining({ id: 5, visible: false }));
  });
});

describe("对话里的链接", () => {
  it("只有本机地址交给面板，其余照旧走系统浏览器", () => {
    expect(isLocalDevUrl("http://localhost:5173/a")).toBe(true);
    expect(isLocalDevUrl("http://127.0.0.1:8000")).toBe(true);
    expect(isLocalDevUrl("https://example.com")).toBe(false);
    expect(isLocalDevUrl("http://tauri.localhost/")).toBe(false);
    const handler = vi.fn();
    expect(openInPanel("http://localhost:5173")).toBe(false);
    setPanelLinkHandler(handler);
    expect(openInPanel("https://example.com")).toBe(false);
    expect(openInPanel("http://localhost:5173")).toBe(true);
    expect(handler).toHaveBeenCalledWith("http://localhost:5173");
  });
});
