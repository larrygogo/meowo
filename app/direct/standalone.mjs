// 自建信令节点：给到 Cloudflare 线路不好的地区多一条近路。房间规则直接复用 worker.mjs，
// 两边行为一致；这里只补上 Durable Object 的那几个接口。TLS 交给前面的 Caddy。
// 运行：bun direct/standalone.mjs（PORT 默认 8787，只听本机）。
import { readFileSync } from "node:fs";

const PORT = Number(process.env.PORT || 8787);
// 手机页始终从主站加载，自建节点只接受主站来的手机连接。
const GUEST_ORIGINS = (process.env.GUEST_ORIGINS || "https://p2p.meowo.io").split(",");
const HOST_ORIGINS = ["http://tauri.localhost", "https://tauri.localhost", "tauri://localhost", "http://localhost:1268"];
const MAX_SOCKETS = Number(process.env.MAX_SOCKETS || 20000);

const source = readFileSync(new URL("./worker.mjs", import.meta.url), "utf8")
  .replace(/^import .*$/m, "")
  .replace("export default", "const worker =")
  .replace("export class Room", "class Room");
class DurableObject { constructor(ctx, env) { this.ctx = ctx; this.env = env; } }
globalThis.WebSocketRequestResponsePair ??= class {};
const { Room, route } = new Function("DurableObject", source + "\nreturn { Room, route };")(DurableObject);

const rooms = new Map();
let total = 0;

function roomFor(name) {
  let entry = rooms.get(name);
  if (!entry) {
    const sockets = new Set();
    const live = tag => [...sockets].filter(ws => ws.readyState === 1 && (!tag || ws.tag === tag));
    const ctx = { setWebSocketAutoResponse() {}, getTags: ws => [ws.tag], getWebSockets: live };
    entry = { sockets, live, room: new Room(ctx, {}) };
    rooms.set(name, entry);
  }
  return entry;
}

// Durable Object 的 WebSocket 接口：附件随连接保存，关闭后状态立刻变为 CLOSED。
function wrap(raw, tag) {
  let attachment;
  return {
    raw, tag,
    get readyState() { return raw.readyState; },
    send(message) { raw.send(message); },
    close(code, reason) { try { raw.close(code, reason); } catch { /* 已关闭 */ } },
    serializeAttachment(value) { attachment = value; },
    deserializeAttachment() { return attachment; },
  };
}

const server = Bun.serve({
  hostname: "127.0.0.1",
  port: PORT,
  fetch(request, server) {
    const url = new URL(request.url);
    if (url.pathname === "/health") return new Response("ok");
    const match = route.exec(url.pathname);
    if (!match || url.search || request.headers.get("Upgrade")?.toLowerCase() !== "websocket") {
      return new Response(null, { status: 404 });
    }
    const [, name, tag] = match;
    const origin = request.headers.get("Origin");
    if (tag === "host" ? !HOST_ORIGINS.includes(origin) : !GUEST_ORIGINS.includes(origin)) {
      return new Response(null, { status: 403 });
    }
    if (total >= MAX_SOCKETS) return new Response(null, { status: 503 });
    const entry = roomFor(name);
    if (tag === "host") {
      for (const stale of entry.live("host")) stale.close(1000, "replaced");
    } else {
      // 电脑没连这个节点（旧版或刚断开）时直接拒绝，手机不会在这里白等，照常走主站。
      if (!entry.live("host").length) return new Response(null, { status: 404 });
      if (entry.live(tag).length || entry.live().length >= 9) return new Response(null, { status: 429 });
    }
    return server.upgrade(request, { data: { name, tag } }) ? undefined : new Response(null, { status: 400 });
  },
  websocket: {
    maxPayloadLength: 64 * 1024,
    idleTimeout: 120,
    open(raw) {
      const entry = roomFor(raw.data.name);
      raw.data.socket = wrap(raw, raw.data.tag);
      entry.sockets.add(raw.data.socket);
      total++;
    },
    message(raw, message) {
      if (message === "ping") return raw.send("pong");
      rooms.get(raw.data.name)?.room.webSocketMessage(raw.data.socket, typeof message === "string" ? message : null);
    },
    close(raw) {
      const entry = rooms.get(raw.data.name);
      if (!entry || !entry.sockets.delete(raw.data.socket)) return;
      total--;
      if (!entry.sockets.size) rooms.delete(raw.data.name);
    },
  },
});

console.log(`meowo signal listening on ${server.hostname}:${server.port}`);
