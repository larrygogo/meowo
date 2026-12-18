import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { parseToolJson } from "./quoted";

type Invoke = <T = unknown>(command: string, args?: Record<string, unknown>) => Promise<T>;
type Point = { x: number; y: number };

const invoke: Invoke = <T,>(command: string, args: Record<string, unknown> = {}) =>
  browser.execute(async (cmd, payload) => {
    const api = (window as unknown as { __TAURI__?: { core?: { invoke?: Invoke } } }).__TAURI__?.core?.invoke;
    if (!api) throw new Error("当前窗口没有 Tauri E2E 桥");
    return api(cmd, payload);
  }, command, args) as Promise<T>;

async function findAppWindow(): Promise<string> {
  const current = await browser.getWindowHandle();
  for (const handle of await browser.getWindowHandles()) {
    await browser.switchToWindow(handle);
    const url = await browser.execute(() => location.href);
    if (!url.includes("about:blank")) return handle;
  }
  await browser.switchToWindow(current);
  throw new Error("找不到 Meowo 主窗口");
}

async function agentEvaluate<T>(expression: string): Promise<T> {
  const result = await invoke<{ text: string }>("browser_agent_e2e", {
    sessionId: 1,
    tool: "browser_evaluate",
    args: { expression },
  });
  return parseToolJson<T>(result.text);
}

const describeNative = process.platform === "win32" ? describe : describe.skip;

describeNative("面板浏览器：Agent 控制与人工接管", () => {
  let server: Server;
  let origin = "";
  let control = "";
  let paneId: number | null = null;
  /** 服务端最近一次收到的页面请求头（设备模拟要核对 UA 和附加请求头真的发出去了）。 */
  let lastHeaders: Record<string, string | string[] | undefined> = {};

  const nativeClick = async (point: Point) => {
    const trace = await invoke<string>("browser_pane_e2e_native_click", { id: paneId, ...point });
    await browser.pause(200);
    return trace;
  };
  const hitPoint = () => agentEvaluate<Point>(`(() => {
    const r = document.querySelector('#hit').getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  })()`);
  const framePoint = () => agentEvaluate<Point>(`(() => {
    const frame = document.querySelector('iframe');
    const outer = frame.getBoundingClientRect();
    const r = frame.contentDocument.querySelector('#frameHit').getBoundingClientRect();
    return { x: outer.left + r.left + r.width / 2, y: outer.top + r.top + r.height / 2 };
  })()`);
  const readClicks = () => agentEvaluate<number>("window.__clicks || 0");
  const readFrameClicks = () => agentEvaluate<number>("window.__frameClicks || 0");

  before(async () => {
    server = createServer((request, response) => {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      if (request.url?.startsWith("/emu")) {
        lastHeaders = request.headers;
        // /emu-wide 的 #far 放在 1000px 处：只有缩放映射对了，人工点击才落得到它（不缩放时那里在
        // 面板外）。其余页面不放超宽内容：手机模拟下超宽内容会让页面像真手机一样缩小装下。
        const far = request.url.startsWith("/emu-wide")
          ? `<button id="far" style="position:absolute;left:1000px;top:480px;width:240px;height:120px" onclick="window.__far=(window.__far||0)+1">Far</button>`
          : "";
        response.end(`<!doctype html><html><head><meta name="viewport" content="width=device-width"></head><body style="margin:0">${far}</body></html>`);
        return;
      }
      // 真实输入与快照覆盖：shadow DOM 里的按钮、同源 iframe 里的按钮和输入框，事件都记下 isTrusted。
      if (request.url === "/trusted") {
        response.end(`<!doctype html><html><body style="margin:0;padding:20px">
          <button id="t" onclick="(window.__t=window.__t||[]).push(event.isTrusted)">Trusted target</button>
          <input id="name" aria-label="Your name" value="old"
            oninput="(window.__in=window.__in||[]).push(event.isTrusted)"
            onkeydown="(window.__keys=window.__keys||[]).push(event.key+':'+event.isTrusted)">
          <x-card></x-card>
          <iframe src="/trusted-frame" style="display:block;margin-top:40px;width:400px;height:160px;border:6px solid #ccc;padding:4px"></iframe>
          <script>
            customElements.define('x-card', class extends HTMLElement {
              connectedCallback() {
                const root = this.attachShadow({ mode: 'open' });
                root.innerHTML = '<button>Shadow action</button>';
                root.querySelector('button').addEventListener('click', (e) => (window.__s = window.__s || []).push(e.isTrusted));
              }
            });
          </script>
        </body></html>`);
        return;
      }
      // 平滑滚动的长页（Bootstrap 5 默认开 scroll-behavior: smooth）：按钮在 9000px 处；带 maxlength 的框。
      if (request.url === "/smooth") {
        response.end(`<!doctype html><html><head><style>:root{scroll-behavior:smooth}</style></head><body style="margin:0">
          <input id="pin" aria-label="Pin code" maxlength="4">
          <div style="overflow-x:auto"><div role="button" style="width:3000px;height:30px" onclick="(window.__wide=window.__wide||[]).push(event.isTrusted)">Wide row</div></div>
          <div style="height:9000px"></div>
          <button id="deep" onclick="(window.__deep=window.__deep||[]).push(event.isTrusted)">Deep button</button>
        </body></html>`);
        return;
      }
      if (request.url === "/trusted-frame") {
        response.end(`<!doctype html><html><body style="margin:0;padding:30px">
          <button onclick="(parent.__f=parent.__f||[]).push(event.isTrusted)">Inner frame button</button>
        </body></html>`);
        return;
      }
      if (request.url === "/frame") {
        response.end(`<!doctype html><html><body>
          <button id="frameHit" onclick="parent.__frameClicks=(parent.__frameClicks||0)+1">Frame hit</button>
        </body></html>`);
        return;
      }
      response.end(`<!doctype html><html><body>
        <button id="hit" onclick="window.__clicks=(window.__clicks||0)+1">Hit</button>
        <iframe src="/frame"></iframe>
      </body></html>`);
    });
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    origin = `http://127.0.0.1:${(server.address() as AddressInfo).port}/`;

    control = await findAppWindow();
    await browser.switchToWindow(control);
    await invoke("mark_onboarding_seen");
    await invoke("browser_agent_e2e", { sessionId: 1, tool: "browser_open", args: { url: origin } });
    const panes = await invoke<{ id: number }[]>("browser_pane_list", { owner: 1 });
    paneId = panes.at(-1)?.id ?? null;
    expect(paneId).not.toBeNull();

    // 子 WebView 不出现在 WDIO handles 中；显示真实 chat 窗口并给页面一块可见区域。
    await invoke("open_chat_window", { sessionId: 1 });
    await browser.pause(1_000);
    await invoke("browser_pane_set_bounds", { id: paneId, x: 40, y: 80, width: 900, height: 600, visible: true });
    await browser.pause(300);
  });

  after(async () => {
    if (control && paneId !== null) {
      await browser.switchToWindow(control);
      await invoke("browser_pane_set_agent_paused", { id: paneId, paused: false });
      await invoke("browser_pane_close", { id: paneId });
    }
    if (server) await new Promise<void>((resolve, reject) => server.close((error) => error ? reject(error) : resolve()));
  });

  it("人工点击被锁、Agent 操作生效、接管恢复并中止长等待", async () => {
    const traces: string[] = [];
    expect(await readClicks()).toBe(0);
    const mainPoint = await hitPoint();
    const iframePoint = await framePoint();
    traces.push(`main=${JSON.stringify(mainPoint)} frame=${JSON.stringify(iframePoint)}`);
    traces.push(await nativeClick(mainPoint));
    expect(await readClicks()).toBe(0);

    await invoke("browser_agent_e2e", {
      sessionId: 1,
      tool: "browser_evaluate",
      args: { expression: "document.querySelector('#hit').click()" },
    });
    expect(await readClicks()).toBe(1);
    expect(await agentEvaluate<{ gate: string }>("({ gate: typeof window.__meowoInputGate })")).toEqual({ gate: "undefined" });

    const shot = await invoke<{ image?: string }>("browser_agent_e2e", {
      sessionId: 1,
      tool: "browser_screenshot",
      args: {},
    });
    expect(shot.image?.length ?? 0).toBeGreaterThan(1_000);

    traces.push(await nativeClick(iframePoint));
    expect(await readFrameClicks()).toBe(0);

    await browser.switchToWindow(control);
    await invoke("browser_pane_set_agent_paused", { id: paneId, paused: true });
    await browser.pause(300);
    traces.push(await nativeClick(mainPoint));
    traces.push(await nativeClick(iframePoint));
    await invoke("browser_pane_set_agent_paused", { id: paneId, paused: false });
    const clicksAfterHandback = await readClicks();
    if (clicksAfterHandback !== 2) throw new Error(`接管后点击计数 ${clicksAfterHandback}，原生轨迹：\n${traces.join("\n")}`);
    expect(clicksAfterHandback).toBe(2);
    expect(await readFrameClicks()).toBe(1);

    await browser.switchToWindow(control);
    const outcome = await browser.execute(async (id) => {
      const api = (window as unknown as { __TAURI__: { core: { invoke: Invoke } } }).__TAURI__.core.invoke;
      const waiting = api("browser_agent_e2e", {
        sessionId: 1,
        tool: "browser_wait_for",
        args: { seconds: 10 },
      }).then((value) => ({ ok: true, value }), (error) => ({ ok: false, message: String(error) }));
      await new Promise((resolve) => setTimeout(resolve, 300));
      await api("browser_pane_set_agent_paused", { id, paused: true });
      return waiting;
    }, paneId);
    expect(outcome).toHaveProperty("ok", false);
    expect(String((outcome as { message: unknown }).message)).toContain("browser/user_takeover");
  });

  it("快照进 iframe 和 shadow DOM、不写 DOM；点击、输入、按键是真实输入；人工输入仍被锁", async () => {
    const agent = (tool: string, args: Record<string, unknown> = {}) =>
      invoke<{ text: string }>("browser_agent_e2e", { sessionId: 1, tool, args });
    await browser.switchToWindow(control);
    await invoke("browser_pane_set_agent_paused", { id: paneId, paused: false });
    await invoke("browser_pane_set_bounds", { id: paneId, x: 40, y: 80, width: 900, height: 600, visible: true });
    await browser.pause(300);
    const page = await agent("browser_navigate", { url: `${origin}trusted` });
    const refOf = (text: string, label: string) => {
      const line = text.split("\n").find((l) => l.includes(`"${label}`));
      const ref = line?.match(/^\[(e\d+)\]/)?.[1];
      if (!ref) throw new Error(`快照里没有「${label}」：\n${text}`);
      return ref;
    };
    // 快照：shadow DOM 和 iframe 里的元素都有编号，网页 DOM（含 iframe 文档）里搜不到编号属性。
    const shadowRef = refOf(page.text, "Shadow action");
    const frameRef = refOf(page.text, "Inner frame button");
    expect(page.text).toContain("[iframe");
    expect(await agentEvaluate<number>("document.querySelectorAll('[data-meowo-ref]').length + document.querySelector('iframe').contentDocument.querySelectorAll('[data-meowo-ref]').length")).toBe(0);

    // 点击：主文档、shadow DOM、带边框和内边距的 iframe 里，事件都是 isTrusted。
    const clicked = await agent("browser_click", { ref: refOf(page.text, "Trusted target") });
    expect(clicked.text).toContain("已点击");
    await agent("browser_click", { ref: shadowRef });
    await agent("browser_click", { ref: frameRef });
    expect(await agentEvaluate<unknown>("[window.__t, window.__s, window.__f]")).toEqual([[true], [true], [true]]);

    // 输入：替换原有内容，input 事件 isTrusted；按键也是真实事件。
    const typed = await agent("browser_type", { ref: refOf(page.text, "Your name"), text: "Ada Lovelace" });
    expect(typed.text).not.toContain("改用脚本");
    expect(await agentEvaluate<string>("JSON.stringify(document.querySelector('#name').value)")).toBe("Ada Lovelace");
    expect(await agentEvaluate<boolean[]>("window.__in")).not.toContain(false);
    await agent("browser_press", { key: "ArrowLeft" });
    expect(await agentEvaluate<string[]>("window.__keys")).toContain("ArrowLeft:true");

    // 截图不带页面里的光晕和 agent 鼠标层；截完放回。
    await agent("browser_screenshot");
    expect(await agentEvaluate<string>("JSON.stringify(document.getElementById('__meowo_agent_cursor').style.display)")).toBe("block");

    // Agent 用真实输入之后，人工点击仍然被锁。
    const before = await agentEvaluate<number>("(window.__t || []).length");
    const target = await agentEvaluate<Point>("(() => { const r = document.querySelector('#t').getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()");
    await nativeClick(target);
    expect(await agentEvaluate<number>("(window.__t || []).length")).toBe(before);

    // 页面缩放 125%（用户在「…」菜单里调的）：真实点击仍点中 iframe 里靠下的按钮。
    await invoke("browser_pane_set_agent_paused", { id: paneId, paused: true });
    await invoke("browser_pane_action", { id: paneId, action: "zoom_in" });
    await invoke("browser_pane_action", { id: paneId, action: "zoom_in" });
    await invoke("browser_pane_set_agent_paused", { id: paneId, paused: false });
    await browser.pause(300);
    await agent("browser_click", { ref: frameRef });
    expect(await agentEvaluate<boolean[]>("window.__f")).toEqual([true, true]);
    await invoke("browser_pane_set_agent_paused", { id: paneId, paused: true });
    await invoke("browser_pane_action", { id: paneId, action: "zoom_reset" });
    await invoke("browser_pane_set_agent_paused", { id: paneId, paused: false });

    // 平滑滚动页：第一次点视口外的按钮就要点中（不能半路量坐标点空）；maxlength 框按网页规则截断，
    // 不退回脚本写出超长值。
    const smooth = await agent("browser_navigate", { url: `${origin}smooth` });
    await agent("browser_click", { ref: refOf(smooth.text, "Deep button") });
    expect(await agentEvaluate<boolean[]>("window.__deep || []")).toEqual([true]);
    const pin = await agent("browser_type", { ref: refOf(smooth.text, "Pin code"), text: "123456" });
    expect(pin.text).not.toContain("脚本");
    expect(await agentEvaluate<string>("JSON.stringify(document.querySelector('#pin').value)")).toBe("1234");
    // 同一段文字再输一次（重填、重试）：值不变也不退回脚本。
    const again = await agent("browser_type", { ref: refOf(smooth.text, "Pin code"), text: "123456" });
    expect(again.text).not.toContain("脚本");
    expect(await agentEvaluate<string>("JSON.stringify(document.querySelector('#pin').value)")).toBe("1234");
    // 比视口还宽的元素：点它露在视口里的部分。
    await agent("browser_click", { ref: refOf(smooth.text, "Wide row") });
    expect(await agentEvaluate<boolean[]>("window.__wide || []")).toEqual([true]);

    // 跳转后编号接着往后编：上一页的编号在新页面上报「找不到」，不会点到新页面的同号元素。
    const stale = refOf(smooth.text, "Deep button");
    await agent("browser_navigate", { url: `${origin}trusted` });
    const staleClick = await browser.execute(async (ref) => {
      const api = (window as unknown as { __TAURI__: { core: { invoke: Invoke } } }).__TAURI__.core.invoke;
      return api("browser_agent_e2e", { sessionId: 1, tool: "browser_click", args: { ref } }).then(() => "ok", (error) => String(error));
    }, stale);
    expect(staleClick).toContain("找不到元素");

    // 设备模拟把页面缩进面板时，真实点击照样落在元素上。
    await agent("browser_emulate", { device: "desktop" });
    await agent("browser_navigate", { url: `${origin}emu-wide` });
    const wide = await agent("browser_snapshot");
    await agent("browser_click", { ref: refOf(wide.text, "Far") });
    expect(await agentEvaluate<number>("window.__far || 0")).toBe(1);
    await agent("browser_emulate", { device: "reset" });
  });

  it("提示胶囊：浮在网页底部中间，网页被锁时仍能用真实鼠标点「我来接管」，接管后点「交还」，网页收起时跟着藏", async () => {
    type Bar = { exists: boolean; visible: boolean; x: number; y: number; width: number; height: number };
    const bar = () => invoke<Bar>("browser_pane_e2e_agent_bar", { id: paneId });
    const paused = async () => (await invoke<{ id: number; agentPaused?: boolean }[]>("browser_pane_list", { owner: 1 })).find((p) => p.id === paneId)?.agentPaused ?? false;
    const waitBar = async (want: boolean) => {
      for (let i = 0; i < 40; i += 1) {
        const now = await bar();
        if (now.exists && now.visible === want) return now;
        await browser.pause(100);
      }
      return bar();
    };
    // 胶囊按钮在最右：视图四周 12px 阴影留白，胶囊右内边距 6px，往按钮里再进 14px。
    const buttonOf = (b: Bar): Point => ({ x: b.x + b.width - 12 - 6 - 14, y: b.y + b.height / 2 });
    const capture = async (name: string, trace: string) => {
      const out = process.env.AGENT_BAR_SHOTS;
      const at = /origin=\((-?\d+), (-?\d+)\)/.exec(trace);
      if (!out || !at) return;
      const scale = await browser.execute(() => window.devicePixelRatio);
      const [x, y, w, h] = [Number(at[1]), Number(at[2]), Math.round(900 * scale), Math.round(600 * scale)];
      const { execFileSync } = await import("node:child_process");
      execFileSync("powershell", ["-NoProfile", "-Command",
        `Add-Type -AssemblyName System.Drawing; $b = New-Object System.Drawing.Bitmap ${w}, ${h}; $g = [System.Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(${x}, ${y}, 0, 0, $b.Size); $b.Save('${out}/${name}.png'); $g.Dispose(); $b.Dispose()`]);
    };

    await invoke("browser_pane_set_agent_paused", { id: paneId, paused: false });
    await invoke("browser_agent_e2e", { sessionId: 1, tool: "browser_navigate", args: { url: origin } });
    const snap = await invoke<{ text: string }>("browser_agent_e2e", { sessionId: 1, tool: "browser_snapshot", args: {} });
    const hitRef = snap.text.split("\n").find((l) => l.includes('"Hit'))?.match(/^\[(e\d+)\]/)?.[1];
    // 点一下让页内鼠标和「这一步」标签出来（截图取证用）；点击本身由前面的用例验证。
    if (hitRef) await invoke("browser_agent_e2e", { sessionId: 1, tool: "browser_click", args: { ref: hitRef } });
    let shown = await waitBar(true);
    await browser.pause(400);
    shown = await bar();
    await capture("bar-active", await invoke<string>("browser_pane_e2e_native_click", { id: paneId, x: 880, y: 300 }).catch((e) => String(e)));
    expect(shown.visible).toBe(true);
    // 网页 900×600：胶囊水平居中，贴着底边。
    expect(Math.abs(shown.x + shown.width / 2 - 450)).toBeLessThan(1.5);
    expect(600 - (shown.y + shown.height)).toBeLessThan(10);
    expect(shown.width).toBeLessThan(600);
    // 胶囊定宽：这一步的字变长（打开一个很长的网址）时宽度不变，「我来接管」不跟着跳。
    await invoke("browser_agent_e2e", { sessionId: 1, tool: "browser_navigate", args: { url: `${origin}?${"long-query-".repeat(12)}` } });
    await browser.pause(400);
    const afterLong = await bar();
    expect([afterLong.x, afterLong.width, afterLong.height]).toEqual([shown.x, shown.width, shown.height]);

    // 网页此刻锁着人工输入（EnableWindow），点胶囊上的按钮照样生效。
    const takeTrace = await nativeClick(buttonOf(shown));
    for (let i = 0; i < 20 && !(await paused()); i += 1) await browser.pause(100);
    expect([await paused(), takeTrace]).toEqual([true, takeTrace]);
    expect(takeTrace).toContain("enabled=0");

    // 接管后胶囊换成「交还」，宽度变了要重新量位置。
    await browser.pause(500);
    const pausedBar = await bar();
    expect(pausedBar.visible).toBe(true);
    const resumeTrace = await nativeClick(buttonOf(pausedBar));
    await capture("bar-paused-after-click", resumeTrace);
    for (let i = 0; i < 20 && (await paused()); i += 1) await browser.pause(100);
    expect([await paused(), resumeTrace]).toEqual([false, resumeTrace]);

    // 交还后 agent 没在操作：胶囊藏起。网页收起（切到别的页签）时也藏。
    expect((await waitBar(false)).visible).toBe(false);
    await invoke("browser_agent_e2e", { sessionId: 1, tool: "browser_snapshot", args: {} });
    expect((await waitBar(true)).visible).toBe(true);
    await invoke("browser_pane_set_bounds", { id: paneId, x: 40, y: 80, width: 900, height: 600, visible: false });
    expect((await waitBar(false)).visible).toBe(false);
    await invoke("browser_pane_set_bounds", { id: paneId, x: 40, y: 80, width: 900, height: 600, visible: true });
    expect((await waitBar(true)).visible).toBe(true);
    await invoke("browser_pane_set_agent_paused", { id: paneId, paused: true });
    await browser.pause(600);
    await capture("bar-paused", takeTrace);
    await invoke("browser_pane_set_agent_paused", { id: paneId, paused: false });

    // Agent 连续操作时收起面板：每步操作的状态广播带的是改完那一刻的快照，晚到的广播不能把刚
    // 藏起的胶囊又显示出来（曾经留在对话输入框上面）。多轮让广播和收起交错。
    for (let round = 0; round < 6; round += 1) {
      await invoke("browser_pane_set_bounds", { id: paneId, x: 40, y: 80, width: 900, height: 600, visible: true });
      await browser.execute((id) => {
        const api = (window as unknown as { __TAURI__: { core: { invoke: Invoke } } }).__TAURI__.core.invoke;
        for (let i = 0; i < 12; i += 1) {
          void api("browser_agent_e2e", { sessionId: 1, tool: "browser_evaluate", args: { expression: "1" } }).catch(() => {});
        }
        setTimeout(() => void api("browser_pane_set_bounds", { id, x: 40, y: 80, width: 900, height: 600, visible: false }), 15);
      }, paneId);
      await browser.pause(1_200);
      expect([round, (await bar()).visible]).toEqual([round, false]);
    }
    await invoke("browser_pane_set_bounds", { id: paneId, x: 40, y: 80, width: 900, height: 600, visible: true });
  });

  it("设备模拟：快照报视口，桌面/手机切换改尺寸与请求，跳转和拖面板后保持，缩放后人工点击落点正确，接管时拒绝，还原恢复", async () => {
    const agent = (tool: string, args: Record<string, unknown> = {}) =>
      invoke<{ text: string }>("browser_agent_e2e", { sessionId: 1, tool, args });
    // 与快照同一口径：媒体查询看到的视口（手机模拟下页面缩小装超宽内容时 innerWidth 不准）。
    const size = () => agentEvaluate<[number, number]>("(() => { const s = (window.visualViewport && visualViewport.scale) || 1; return [Math.round(innerWidth * s), Math.round(innerHeight * s)]; })()");
    const emulationOf = async () => (await invoke<{ id: number; emulation: unknown }[]>("browser_pane_list", { owner: 1 }))
      .find((pane) => pane.id === paneId)?.emulation ?? null;
    await browser.switchToWindow(control);
    await invoke("browser_pane_set_agent_paused", { id: paneId, paused: false });
    await invoke("browser_pane_set_bounds", { id: paneId, x: 40, y: 80, width: 900, height: 600, visible: true });
    await browser.pause(300);

    // 预判：未模拟时快照写出面板实际视口。
    const opened = await agent("browser_navigate", { url: `${origin}emu` });
    expect(opened.text).toContain("视口：900×600（未模拟");

    // 桌面：只改尺寸不刷新（页面上的标记还在），视口变成 1280×800。
    await agentEvaluate("window.__marker = 1");
    const desktop = await agent("browser_emulate", { device: "desktop" });
    expect(desktop.text).toContain("模拟桌面 1280×800");
    expect(desktop.text).not.toContain("已刷新");
    expect(await size()).toEqual([1280, 800]);
    expect(await agentEvaluate<number>("window.__marker || 0")).toBe(1);

    // 手机 + 附加请求头：自动刷新，服务端收到 iPhone UA 和附加头。
    const mobile = await agent("browser_emulate", { device: "mobile", headers: { "X-Meowo-Test": "e2e" } });
    expect(mobile.text).toContain("已刷新");
    expect(await size()).toEqual([390, 844]);
    expect(String(lastHeaders["user-agent"])).toContain("iPhone");
    expect(lastHeaders["x-meowo-test"]).toBe("e2e");
    expect((await agentEvaluate<{ ua: string }>("({ ua: navigator.userAgent })")).ua).toContain("iPhone");
    const wire = JSON.stringify(await emulationOf());
    expect(wire).toContain("X-Meowo-Test");
    expect(wire).not.toContain("e2e");

    // 跳转后仍保持：同源跳转，以及换渲染进程的跨域跳转（127.0.0.1 → localhost）。
    await agent("browser_navigate", { url: `${origin}emu?next=1` });
    expect(await size()).toEqual([390, 844]);
    expect(String(lastHeaders["user-agent"])).toContain("iPhone");
    await agent("browser_navigate", { url: `${origin.replace("127.0.0.1", "localhost")}emu?cross=1` });
    expect(await size()).toEqual([390, 844]);
    expect(String(lastHeaders["user-agent"])).toContain("iPhone");
    expect(lastHeaders["x-meowo-test"]).toBe("e2e");

    // 桌面模拟比面板大：缩到面板里。接管后按缩放后的屏幕位置人工点 #far，要点得中。
    await agent("browser_emulate", { device: "desktop" });
    await agent("browser_navigate", { url: `${origin}emu-wide` });
    expect(await size()).toEqual([1280, 800]);
    const scale = Math.min(900 / 1280, 600 / 800);
    const far = await agentEvaluate<Point>(`(() => { const r = document.querySelector('#far').getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()`);
    await browser.switchToWindow(control);
    await invoke("browser_pane_set_agent_paused", { id: paneId, paused: true });
    await browser.pause(300);
    const trace = await nativeClick({ x: far.x * scale, y: far.y * scale });

    // 接管中 Agent 改模拟被拒，状态不变。
    const refused = await browser.execute(async () => {
      const api = (window as unknown as { __TAURI__: { core: { invoke: Invoke } } }).__TAURI__.core.invoke;
      return api("browser_agent_e2e", { sessionId: 1, tool: "browser_emulate", args: { device: "mobile" } })
        .then(() => "ok", (error) => String(error));
    });
    expect(refused).toContain("browser/user_takeover");
    expect(JSON.stringify(await emulationOf())).toContain('"width":1280');
    await invoke("browser_pane_set_agent_paused", { id: paneId, paused: false });
    const farClicks = await agentEvaluate<number>("window.__far || 0");
    if (farClicks !== 1) throw new Error(`缩放后人工点击没落到 #far（${farClicks}），轨迹：${trace}`);

    // 拖窄面板：视口仍是模拟值，缩放按新面板重算——用新比例算的屏幕位置人工点 #far 仍点得中。
    await invoke("browser_pane_set_bounds", { id: paneId, x: 40, y: 80, width: 600, height: 500, visible: true });
    await browser.pause(400);
    expect(await size()).toEqual([1280, 800]);
    const narrowScale = Math.min(600 / 1280, 500 / 800);
    await invoke("browser_pane_set_agent_paused", { id: paneId, paused: true });
    await browser.pause(300);
    const narrowTrace = await nativeClick({ x: far.x * narrowScale, y: far.y * narrowScale });
    await invoke("browser_pane_set_agent_paused", { id: paneId, paused: false });
    const narrowClicks = await agentEvaluate<number>("window.__far || 0");
    if (narrowClicks !== 2) throw new Error(`拖窄后人工点击没落到 #far（${narrowClicks}），轨迹：${narrowTrace}`);
    // 收起面板：视口仍是模拟值。
    await browser.switchToWindow(control);
    await invoke("browser_pane_set_bounds", { id: paneId, x: 0, y: 0, width: 0, height: 0, visible: false });
    await browser.pause(300);
    expect(await size()).toEqual([1280, 800]);

    // 还原：回到面板尺寸和默认 UA。
    await invoke("browser_pane_set_bounds", { id: paneId, x: 40, y: 80, width: 900, height: 600, visible: true });
    await browser.pause(300);
    // 还原前是「桌面」（没改 UA 和请求头），只动尺寸，不用刷新。
    const reset = await agent("browser_emulate", { device: "reset" });
    expect(reset.text).toContain("已还原为面板实际大小");
    expect(reset.text).not.toContain("已刷新");
    expect(await size()).toEqual([900, 600]);
    expect((await agentEvaluate<{ ua: string }>("({ ua: navigator.userAgent })")).ua).not.toContain("iPhone");
    expect(String(lastHeaders["user-agent"])).not.toContain("iPhone");
    expect(lastHeaders["x-meowo-test"]).toBeUndefined();
    expect(await emulationOf()).toBeNull();

    // 参数不对：中文报错，不改状态。
    const bad = await browser.execute(async () => {
      const api = (window as unknown as { __TAURI__: { core: { invoke: Invoke } } }).__TAURI__.core.invoke;
      return api("browser_agent_e2e", { sessionId: 1, tool: "browser_emulate", args: { device: "watch" } })
        .then(() => "ok", (error) => String(error));
    });
    expect(bad).toContain("device 只能是");
    expect(await emulationOf()).toBeNull();
  });
});
