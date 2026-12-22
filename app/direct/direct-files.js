// 直连网页独占域名。附件和沙箱视图只从发起请求的页面取，绝不回退公网。
self.addEventListener("install", event => event.waitUntil(self.skipWaiting()));
self.addEventListener("activate", event => event.waitUntil(self.clients.claim()));
self.addEventListener("fetch", event => {
  const url = new URL(event.request.url);
  if (url.origin !== self.location.origin) return;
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
