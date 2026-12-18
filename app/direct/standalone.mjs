// 自建信令节点：给到 Cloudflare 线路不好的地区多一条近路。房间规则直接复用 worker.mjs，
// 两边行为一致；这里只补上 Durable Object 的那几个接口。TLS 交给前面的 Caddy。
// 运行：bun direct/standalone.mjs（PORT 默认 8787，只听本机）。
import { readFileSync, mkdirSync } from "node:fs";
import { Database } from "bun:sqlite";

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

// 连接统计：手机每次建连成功、失败，以及连上后断开，各发一条。不含配对密钥、房间号和 IP。
// device 是手机自己生成的随机号，只用来把同一台手机的记录串起来。
const DATA_DIR = process.env.STATE_DIRECTORY || "/var/lib/meowo-signal";
mkdirSync(DATA_DIR, { recursive: true });
const db = new Database(DATA_DIR + "/metrics.db");
db.run(`create table if not exists connects (
  at integer not null, ok integer not null, stage text, via text, route text,
  total_ms integer, ws_ms integer, answer_ms integer, open_ms integer, client text, steps text)`);
// 旧库没有后加的列，启动时补上；已有的列跳过。
const columns = new Set(db.query("select name from pragma_table_info('connects')").all().map(c => c.name));
for (const [name, type] of [["kind", "text"], ["device", "text"], ["up_ms", "integer"], ["away_ms", "integer"]]) {
  if (!columns.has(name)) db.run(`alter table connects add column ${name} ${type}`);
}
db.run("create index if not exists connects_at on connects(at)");
const insert = db.prepare(`insert into connects (at, ok, stage, via, route, total_ms, ws_ms, answer_ms, open_ms, client, steps, kind, device, up_ms, away_ms)
  values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`);
const word = (value, max = 24) => typeof value === "string" && /^[\w .:/()\u2192\u2717-]{0,700}$/.test(value) ? value.slice(0, max) : null;
const ms = (value, max = 600000) => Number.isFinite(value) && value >= 0 && value < max ? Math.round(value) : null;
const DAY = 86400000;
// 每个来源 IP 每分钟最多 20 条，挡住刷数据。IP 只在内存里计数，不落盘。
const budget = new Map();
setInterval(() => budget.clear(), 60000);

async function record(request, server) {
  // Caddy 反代过来，真实来源在 X-Forwarded-For 第一个。
  const ip = request.headers.get("x-forwarded-for")?.split(",")[0].trim() || server.requestIP(request)?.address || "";
  const used = (budget.get(ip) ?? 0) + 1;
  budget.set(ip, used);
  if (used > 20) return;
  try {
    const text = await request.text();
    if (text.length > 2048) return;
    const m = JSON.parse(text);
    insert.run(Date.now(), m.ok ? 1 : 0, word(m.stage), word(m.via, 8), word(m.route, 8),
      ms(m.total, DAY), ms(m.ws), ms(m.answer), ms(m.open), word(m.client, 40), word(m.steps, 600),
      m.kind === "drop" ? "drop" : "connect", typeof m.device === "string" && /^[0-9a-f]{8}$/.test(m.device) ? m.device : null,
      ms(m.up, 30 * DAY), ms(m.away, 30 * DAY));
  } catch (error) {
    console.error("metrics:", error?.message ?? error);
  }
}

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
    if (url.pathname === "/metrics") {
      // 手机页用 CORS fetch 发 text/plain（简单请求，无预检）。回 ACAO 只为浏览器不报错，响应体是空的。
      const from = request.headers.get("Origin");
      if (request.method !== "POST" || !GUEST_ORIGINS.includes(from)) return new Response(null, { status: 404 });
      return record(request, server).then(() => new Response(null, { status: 204, headers: { "Access-Control-Allow-Origin": from } }));
    }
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
