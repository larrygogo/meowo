import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { parseToolJson } from "./quoted";

type Invoke = <T = unknown>(command: string, args?: Record<string, unknown>) => Promise<T>;

const invoke: Invoke = <T,>(command: string, args: Record<string, unknown> = {}) =>
  browser.execute(async (cmd, payload) => {
    const api = (window as unknown as { __TAURI__?: { core?: { invoke?: Invoke } } }).__TAURI__?.core?.invoke;
    if (!api) throw new Error("当前窗口没有 Tauri E2E 桥");
    return api(cmd, payload);
  }, command, args) as Promise<T>;

async function findAppWindow(): Promise<string> {
  for (const handle of await browser.getWindowHandles()) {
    await browser.switchToWindow(handle);
    const url = await browser.execute(() => location.href);
    if (!url.includes("about:blank")) return handle;
  }
  throw new Error("找不到 Meowo 主窗口");
}

// #304：macOS 上 browser_navigate 曾在新文档提交前就返回旧页面的快照，编号随即失效，
// 下一步点击报「找不到元素」。不用原生点击，所以各平台都跑（browser-control 只在 Windows 跑）。
describe("面板浏览器：跳转后直接用返回的编号", () => {
  let server: Server;
  let origin = "";
  let paneId: number | null = null;
  const agent = (tool: string, args: Record<string, unknown> = {}) =>
    invoke<{ text: string }>("browser_agent_e2e", { sessionId: 1, tool, args });
  const refOf = (text: string, label: string) => {
    const ref = text.split("\n").find((l) => l.includes(`"${label}`))?.match(/^\[(e\d+)\]/)?.[1];
    if (!ref) throw new Error(`快照里没有「${label}」：\n${text}`);
    return ref;
  };

  before(async () => {
    server = createServer((request, response) => {
      const path = new URL(request.url ?? "/", "http://x").pathname;
      const send = () => {
        response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
        response.end(`<!doctype html><html><body>
          <p>page ${path}</p>
          <button onclick="(window.__hits=window.__hits||[]).push(location.pathname)">Go ${path}</button>
        </body></html>`);
      };
      // 慢一点回第一个字节：新文档提交前旧文档一直是 complete，正好是 #304 的竞态窗口。
      if (path.startsWith("/slow")) setTimeout(send, 800);
      else send();
    });
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    origin = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;

    await browser.switchToWindow(await findAppWindow());
    await invoke("mark_onboarding_seen");
    await agent("browser_open", { url: `${origin}/blank` });
    const panes = await invoke<{ id: number }[]>("browser_pane_list", { owner: 1 });
    paneId = panes.at(-1)?.id ?? null;
    expect(paneId).not.toBeNull();
  });

  after(async () => {
    if (paneId !== null) await invoke("browser_pane_close", { id: paneId });
    if (server) await new Promise<void>((resolve, reject) => server.close((error) => error ? reject(error) : resolve()));
  });

  it("连续跳转：返回目标页的快照，编号能直接点", async () => {
    for (const path of ["/", "/slow/a", "/b", "/slow/c", "/slow/c?again=1"]) {
      const page = await agent("browser_navigate", { url: `${origin}${path}` });
      const pathname = new URL(`${origin}${path}`).pathname;
      expect(page.text).toContain(`page ${pathname}`);
      const clicked = await agent("browser_click", { ref: refOf(page.text, `Go ${pathname}`) });
      expect(clicked.text).toContain("已点击");
      const hits = parseToolJson<string[]>(
        (await agent("browser_evaluate", { expression: "window.__hits || []" })).text,
      );
      expect(hits).toEqual([pathname]);
    }
  });

  it("刷新：返回新文档的快照，编号能直接点", async () => {
    await agent("browser_navigate", { url: `${origin}/slow/r` });
    await agent("browser_evaluate", { expression: "window.__old = 1" });
    const page = await agent("browser_reload");
    const fresh = parseToolJson<number>((await agent("browser_evaluate", { expression: "window.__old || 0" })).text);
    expect(fresh).toBe(0);
    const clicked = await agent("browser_click", { ref: refOf(page.text, "Go /slow/r") });
    expect(clicked.text).toContain("已点击");
  });
});
