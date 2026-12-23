// 直连网页独占域名。附件和沙箱视图只从发起请求的页面取，绝不回退公网。
self.addEventListener("install", event => event.waitUntil(self.skipWaiting()));
self.addEventListener("activate", event => event.waitUntil(self.clients.claim()));
self.addEventListener("fetch", event => {
  const url = new URL(event.request.url);
  if (url.origin !== self.location.origin) return;
  if (event.request.mode === "navigate" && url.pathname === "/") return event.respondWith(page(event));
  const id = url.searchParams.get("direct");
  const kind = { "/file": "file", "/download": "download", "/view/asset": "view" }[url.pathname];
  if (!kind || !id) return;
  event.respondWith(load(event, { id, kind, theme: url.searchParams.get("theme") || "light" }));
});

async function load(event, request) {
  const client = event.clientId && await self.clients.get(event.clientId);
  const pages = client ? [client] : await self.clients.matchAll({ type: "window" });
  if (!pages.length) return new Response(null, { status: 503 });
  return new Promise(resolve => {
    const ports = [];
    let settled = false;
    const finish = data => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      for (const port of ports) port.close();
      resolve(data ? new Response(data.body, { status: data.status, headers: data.headers }) : new Response(null, { status: 503 }));
    };
    const timer = setTimeout(() => finish(null), 61000);
    for (const page of pages) {
      const channel = new MessageChannel();
      channel.port1.onmessage = event => finish(event.data);
      try {
        page.postMessage(request, [channel.port2]);
        ports.push(channel.port1);
      } catch {
        channel.port1.close();
      }
    }
    if (!ports.length) finish(null);
  });
}

// 首页先用上次存下的，再去网上取新的。出境线路丢包时取一次首页要一两秒，脚本样式已长缓存，首页是最后一个要等的。
// 新首页和存的不同说明刚发过版，旧首页引用的文件可能已从服务器删掉，此时趁页面刚打开重新载入一次。
const PAGE_CACHE = "meowo-page";
const RELOAD_WITHIN_MS = 8000;

async function page(event) {
  const started = Date.now();
  const cache = await caches.open(PAGE_CACHE);
  const cached = await cache.match("/");
  const before = cached && await cached.clone().text();
  const fresh = fetch("/", { cache: "no-cache" }).then(async response => {
    if (!response.ok || response.redirected) return response;
    const text = await response.clone().text();
    await cache.put("/", response.clone());
    if (before && before !== text && Date.now() - started < RELOAD_WITHIN_MS) await reload(event);
    return response;
  });
  if (!cached) return fresh;
  event.waitUntil(fresh.catch(() => {}));
  return cached;
}

async function reload(event) {
  // 新首页取得很快时，页面可能还没建好，稍等再找。
  for (let tries = 0; tries < 10; tries++) {
    const client = event.resultingClientId && await self.clients.get(event.resultingClientId);
    const pages = client ? [client] : await self.clients.matchAll({ type: "window" });
    if (pages.length) {
      for (const page of pages) await page.navigate(page.url).catch(() => {});
      return;
    }
    await new Promise(resolve => setTimeout(resolve, 300));
  }
}
