import { acceptAnswer, candidateCounts, connection, connectionRoute, gather, signalOrigins, signalUrl, wire, type Send } from "./channel";
import { directKeyFromLink, hex, openSignal, sealSignal, signalKeys } from "./pairing";

export const directMode = import.meta.env.MODE === "direct";
type Status = "empty" | "connecting" | "connected" | "failed";
type Failure = "directBrowser" | "directService" | "directOffline" | "directNoAnswer" | "directFailed"
  | "directAnswer" | "directHandshake";
type AddressCounts = ReturnType<typeof candidateCounts>;
type Diagnostic = {
  phone: AddressCounts;
  desktop: AddressCounts;
  accepted: number | null;
  phase: "SDP" | "ICE" | "DTLS" | "SCTP";
  relay: boolean;
};
let lastDiagnostic: Diagnostic | undefined;
export const directDiagnostic = () => lastDiagnostic;
let lastFailure: Failure = "directFailed";
let lastSteps = "";
/** 上次连接各步骤的耗时（page 是打开网页到开始连接用的时间），截图即可看出慢在哪一步。 */
export const directSteps = () => lastSteps;

// 中转凭据按配对房间缓存，下次扫码不用再等电脑回复。电脑没配中转也记一小时，免得每次空等。
const RELAY_KEY = "meowo.direct.relay";
const RELAY_WAIT_MS = 1500;
const SOCKETS = 2;
const EXTRA_SOCKETS_AT = [3000, 6000, 10000, 15000];
// 连接耗时报给电脑写进它的诊断日志，不经第三方。失败那次没有通道可走，先存着，下次连上补报。
const FAILED_KEY = "meowo.direct.failed";
const DEVICE_KEY = "meowo.direct.device";

function rememberFailure(line: string) {
  try {
    const kept = (JSON.parse(localStorage.getItem(FAILED_KEY) ?? "[]") as string[]).slice(-4);
    localStorage.setItem(FAILED_KEY, JSON.stringify([...kept, line]));
  } catch { /* 无持久化权限时不补报 */ }
}

function reportSteps(line: string) {
  let lines = [line];
  try {
    lines = [...(JSON.parse(localStorage.getItem(FAILED_KEY) ?? "[]") as string[]), line];
    localStorage.removeItem(FAILED_KEY);
  } catch { /* 只报本次 */ }
  // 旧版电脑不认这类请求，会回 400，忽略即可。
  for (const text of lines) void directRequest({ kind: "steps", text: text.slice(0, 1500) }).catch(() => {});
}

// 匿名线路统计，发给自建的香港节点（不经 Cloudflare）。不含密钥、房间号和对话内容。
const METRICS_URL = "https://hk.p2p.meowo.io/metrics";

function clientName() {
  const ua = navigator.userAgent;
  const ios = /OS (\d+)_/.exec(ua)?.[1];
  const android = /Android (\d+)/.exec(ua)?.[1];
  const browser = /MicroMessenger/.test(ua) ? "wechat" : /CriOS|Chrome/.test(ua) ? "chrome" : /Safari/.test(ua) ? "safari" : "other";
  return `${ios ? "ios" + ios : android ? "android" + android : "desktop"} ${browser}`;
}

// 随机设备号只用来把同一台手机的几条记录串起来看（比如反复断线的是不是同一台），和配对、账号都无关。
function deviceId() {
  try {
    let id = localStorage.getItem(DEVICE_KEY);
    if (!id) localStorage.setItem(DEVICE_KEY, id = hex(crypto.getRandomValues(new Uint8Array(4))));
    return id;
  } catch {
    return "";
  }
}

// 页面最近一次在后台待了多久。断线多半发生在锁屏、切后台之后，带上它才分得清原因。
let hiddenAt = 0;
let away = 0;
if (typeof document !== "undefined") document.addEventListener("visibilitychange", () => {
  if (document.hidden) hiddenAt = performance.now();
  else if (hiddenAt) away = performance.now() - hiddenAt;
});

type Metric = { kind: "connect" | "drop"; ok: boolean; stage: string; via: string; route: string; steps: string[]; up?: number };

function sendMetric({ kind, ok, stage, via, route, steps, up }: Metric) {
  // 只统计官方页面；自建 Worker 的用户数据不发到我们这里。
  if (!directMode || location.origin !== "https://p2p.meowo.io") return;
  const at = (name: string) => {
    const found = steps.find(s => s.startsWith(name + " "));
    return found ? Math.round(Number(found.split(" ").pop()?.replace("s", "")) * 1000) : undefined;
  };
  const last = steps[steps.length - 1] ?? "";
  // 不用 sendBeacon：页面设了 no-referrer，Safari 发 beacon 时 Origin 填 null，节点据此拒收。
  // CORS 模式的 fetch 带真实 Origin；text/plain 是简单请求，不触发预检，读不到响应也无妨。
  void fetch(METRICS_URL, {
    method: "POST", mode: "cors", keepalive: true, credentials: "omit",
    headers: { "Content-Type": "text/plain" },
    body: JSON.stringify({
      kind, ok, stage, via, route, client: clientName(), device: deviceId(),
      up: up === undefined ? undefined : Math.round(up), away: kind === "drop" ? Math.round(away) : undefined,
      total: Math.round(Number(last.split(" ").pop()?.replace("s", "")) * 1000),
      ws: at("ws " + via) ?? at("ws"), answer: at("answer"), open: at("open"),
      steps: steps.slice(1).join(" / ").slice(0, 600),
    }),
  }).catch(() => { /* 统计失败不影响使用 */ });
}

const describe = (id: string) => `${new Date().toISOString()} ${id.slice(0, 6) || "------"} ${navigator.userAgent.slice(-80)}`;

export function relayServers(text: string): RTCIceServer[] {
  const parsed: unknown = JSON.parse(text);
  const list = (parsed as { iceServers?: unknown })?.iceServers;
  if (!Array.isArray(list)) return [];
  return list.slice(0, 2).filter((item): item is RTCIceServer => {
    const { urls, username, credential } = (item ?? {}) as Record<string, unknown>;
    return Array.isArray(urls) && urls.length > 0 && urls.length <= 4 &&
      urls.every(url => typeof url === "string" && /^turns?:/.test(url)) &&
      typeof username === "string" && typeof credential === "string";
  });
}

function relayUntil(servers: RTCIceServer[]) {
  if (!servers.length) return Date.now() + 3600_000;
  const expires = Math.min(...servers.map(s => Number(String(s.username).split(":")[0]) * 1000));
  return Number.isFinite(expires) ? expires - 600_000 : 0;
}

export function saveRelay(room: string, servers: RTCIceServer[]) {
  try { localStorage.setItem(RELAY_KEY, JSON.stringify({ room, servers, until: relayUntil(servers) })); } catch { /* 隐私模式 */ }
}

// 只在电脑始终没回时记下「没有中转」。回复晚到也照样覆盖，不能被超时反过来抹掉。
export function waitForRelay(room: string, reply: Promise<RTCIceServer[]>): Promise<RTCIceServer[]> {
  let answered = false;
  void reply.then(() => { answered = true; });
  return Promise.race([
    reply,
    new Promise<RTCIceServer[]>(resolve => setTimeout(() => {
      if (!answered) saveRelay(room, []);
      resolve([]);
    }, RELAY_WAIT_MS)),
  ]);
}

export function loadRelay(room: string): RTCIceServer[] | null {
  try {
    const saved = JSON.parse(localStorage.getItem(RELAY_KEY) ?? "null") as { room?: string; servers?: RTCIceServer[]; until?: number } | null;
    if (saved?.room !== room || !Array.isArray(saved.servers) || !(Number(saved.until) > Date.now())) return null;
    return saved.servers;
  } catch {
    return null;
  }
}
export const directFailure = () => lastFailure;
let status: Status = "empty";
const listeners = new Set<() => void>();
export function subscribeDirect(fn: () => void) {
  listeners.add(fn);
  return () => { listeners.delete(fn); };
}
export const directStatus = () => status;
function report(value: Status) {
  status = value;
  listeners.forEach(fn => fn());
}

let activeKey = "";
let restored = false;
export const restoringDirect = () => restored;
let close: (() => void) | undefined;
let drop: ((why?: unknown) => void) | undefined;
let send: Send | undefined;
const pending = new Map<number, { resolve: (data: Uint8Array) => void; reject: (reason: unknown) => void }>();
let nextId = 0;
const decoder = new TextDecoder();

export function disconnectDirect() {
  close?.();
  activeKey = "";
  restored = false;
  report("empty");
}

export function connectDirect(key = activeKey, retry = true) {
  close?.();
  activeKey = key;
  if (!key) return report("empty");
  report("connecting");
  let stage: Failure = "directBrowser";
  let diagnostic: Diagnostic | undefined;
  let pc: RTCPeerConnection | undefined;
  const sockets: WebSocket[] = [];
  let signalId = "";
  let signalVia = "";
  let route = "";
  let openedAt = 0;
  let closed = false;
  let timer: ReturnType<typeof setTimeout>;
  const started = performance.now();
  const steps = [`page ${(started / 1000).toFixed(1)}s`];
  const mark = (name: string) => steps.push(`${name} ${((performance.now() - started) / 1000).toFixed(1)}s`);
  const dispose = () => {
    if (closed) return;
    closed = true;
    clearTimeout(timer);
    send = undefined;
    for (const socket of sockets) socket.close();
    pc?.close();
    for (const job of pending.values()) job.reject(new Error("remote/unreachable"));
    pending.clear();
  };
  // why 是断开的直接原因（通道关闭、探活超时、ICE 状态），事件回调传进来的 Event 不算。
  const failed = (why?: unknown) => {
    if (closed) return;
    const cause = typeof why === "string" ? why : "";
    lastDiagnostic = diagnostic;
    lastFailure = stage;
    mark(cause ? "✗ " + cause : "✗");
    lastSteps = steps.join(" → ");
    // 用着用着断开（多半是手机锁屏、切后台）记成 dropped，别和建连失败混在一起。
    const dropped = status === "connected";
    rememberFailure(`${describe(signalId)} ${dropped ? "dropped" : lastFailure} ${lastSteps}`);
    sendMetric(dropped
      ? { kind: "drop", ok: false, stage: cause || "unknown", via: signalVia, route, steps, up: performance.now() - openedAt }
      : { kind: "connect", ok: false, stage, via: signalVia, route: "", steps });
    const reconnect = status === "connected" && retry;
    dispose();
    if (reconnect) connectDirect(key, false);
    else report("failed");
  };
  close = dispose;
  drop = failed;
  timer = setTimeout(() => failed("timeout"), 24000);

  async function establish() {
    const keys = await signalKeys(key);
    if (closed) return;
    stage = "directService";
    // 出境线路丢包时，建连的包丢一个就要多等约 1 秒重发。同时开两条，用先连上的那条。
    let id = "";
    let via = "";
    const origins = signalOrigins(location.origin);
    let attempts = 0;
    const link = new Promise<WebSocket>((resolve, reject) => {
      let left = SOCKETS + EXTRA_SOCKETS_AT.length;
      const attempt = () => {
        if (closed || id) return;
        const tag = hex(crypto.getRandomValues(new Uint8Array(16)));
        // 主站和近处节点轮流开，两条首发各走一边。
        const origin = origins[attempts++ % origins.length];
        const candidate = new WebSocket(signalUrl(origin, keys.room, tag));
        sockets.push(candidate);
        candidate.onopen = () => {
          for (const other of sockets) {
            if (other === candidate) continue;
            other.onopen = other.onclose = null;
            other.close();
          }
          id = signalId = tag;
          via = signalVia = new URL(origin).hostname.split(".")[0];
          resolve(candidate);
        };
        candidate.onclose = () => { if (--left === 0) reject(new Error("remote/unreachable")); };
      };
      for (let i = 0; i < SOCKETS; i++) attempt();
      // 4G 到境外时好时坏，迟迟连不上时再补几条新连接，换个时机重走一遍握手。
      for (const delay of EXTRA_SOCKETS_AT) setTimeout(() => { if (closed || id) left--; else attempt(); }, delay);
    });
    let relayed: (servers: RTCIceServer[]) => void = () => {};
    const relayReply = new Promise<RTCIceServer[]>(resolve => { relayed = resolve; });
    let answered: (sealed: string) => void = () => {};
    // 每次都问电脑有没有自建中转，结果留到下次用。旧版电脑不回，等一会儿按没有处理。
    // 信令服务只认「问询在邀请之前」，邀请必须等问询发出后再发，否则连接会被断开。
    const asked = link.then(async socket => {
      mark(`ws ${via}`);
      socket.onclose = event => {
        mark(`close ${event.code}`);
        if (event.code === 4004) stage = "directOffline";
        failed();
      };
      socket.onmessage = ({ data }) => {
        if (typeof data !== "string" || !data.startsWith(id)) return failed();
        if (data[32] === "~") {
          void openSignal(keys, "relay:" + id, data.slice(33))
            .then(text => {
              const servers = relayServers(text);
              mark(`relay ${servers.length}`);
              saveRelay(keys.room, servers);
              relayed(servers);
            })
            .catch(() => relayed([]));
          return;
        }
        mark("answer");
        socket.onclose = socket.onmessage = null;
        socket.close();
        answered(data.slice(32));
      };
      const hello = await sealSignal(keys, "hello:" + id, "relay");
      if (closed) return;
      socket.send(id + "~" + hello);
      mark("hello");
    }).catch(() => {});
    const cached = loadRelay(keys.room);
    const relays = cached ?? await waitForRelay(keys.room, relayReply);
    if (cached) mark(`cached ${cached.length}`);
    if (closed) return;
    const peer = pc = connection(relays);
    const dc = peer.createDataChannel("meowo-v1");
    dc.onopen = () => {
      if (closed) return;
      clearTimeout(timer);
      mark("open");
      openedAt = performance.now();
      lastSteps = steps.join(" → ");
      send = wire(dc, (seq, bytes) => pending.get(seq)?.resolve(bytes));
      retry = true;
      report("connected");
      void connectionRoute(peer).then(found => {
        if (closed) return;
        route = found ?? "";
        reportSteps(`${describe(id)} ${found ?? "?"} ${lastSteps}`);
        sendMetric({ kind: "connect", ok: true, stage: "", via, route, steps });
      }).catch(() => {});
    };
    dc.onerror = () => failed("channel error");
    dc.onclose = () => failed("channel closed");
    peer.oniceconnectionstatechange = () => {
      if (closed || !diagnostic) return;
      if (["connected", "completed"].includes(peer.iceConnectionState) && diagnostic.phase !== "SCTP") {
        mark("ice");
        diagnostic.phase = "DTLS";
        stage = "directHandshake";
      }
    };
    peer.onconnectionstatechange = () => {
      if (closed) return;
      if (diagnostic && peer.connectionState === "connected") {
        diagnostic.phase = "SCTP";
        stage = "directHandshake";
      }
      // 首次探测时 disconnected 可以恢复。等浏览器确认失败或到达总超时。
      if (peer.connectionState === "failed" || peer.connectionState === "closed" ||
          (peer.connectionState === "disconnected" && status === "connected")) failed("peer " + peer.connectionState);
    };
    let local: string;
    answered = sealed => {
      void openSignal(keys, "answer:" + id, sealed)
        .then(async sdp => {
          if (closed) return;
          stage = "directAnswer";
          diagnostic = {
            phone: candidateCounts(local), desktop: candidateCounts(sdp), phase: "SDP", accepted: null, relay: relays.length > 0,
          };
          const accepted = await acceptAnswer(peer, sdp);
          if (closed) return;
          diagnostic.accepted = accepted;
          if (diagnostic.phase === "SDP") {
            stage = "directFailed";
            diagnostic.phase = "ICE";
          }
        })
        .catch(failed);
    };
    try {
      local = await gather(peer, await peer.createOffer());
      mark("gather");
    } catch {
      stage = "directBrowser";
      return failed();
    }
    if (closed) return;
    const socket = await link;
    const offer = await sealSignal(keys, "offer:" + id, local);
    await asked;
    if (closed) return;
    stage = "directNoAnswer";
    try {
      socket.send(id + offer);
      mark("offer");
    } catch { failed(); }
  }
  void establish().catch(failed);
}

function waitForPeer(signal: AbortSignal) {
  if (status !== "connecting") return;
  return new Promise<void>((resolve, reject) => {
    const finish = () => {
      if (status === "connecting" && !signal.aborted) return;
      unsubscribe();
      signal.removeEventListener("abort", finish);
      if (signal.aborted) reject(signal.reason);
      else resolve();
    };
    const unsubscribe = subscribeDirect(finish);
    signal.addEventListener("abort", finish, { once: true });
    finish();
  });
}

// 只有等待建连的请求可继续发送。已交给通道的写操作在断线时明确失败。
export async function directRequest(request: unknown, signal: AbortSignal = AbortSignal.timeout(60000)) {
  const key = activeKey;
  await waitForPeer(signal);
  if (signal.aborted) throw signal.reason;
  if (!send || key !== activeKey || pending.size >= 32) throw new Error("remote/unreachable");
  const id = ++nextId;
  const abort = () => pending.get(id)?.reject(signal.reason);
  try {
    const transmit = send;
    const bytes = await new Promise<Uint8Array>((resolve, reject) => {
      pending.set(id, { resolve, reject });
      signal.addEventListener("abort", abort, { once: true });
      transmit(id, new TextEncoder().encode(JSON.stringify(request)));
    });
    const end = bytes.indexOf(10);
    if (end < 0 || end > 16384) throw new Error("remote/bad_payload");
    const meta = JSON.parse(decoder.decode(bytes.subarray(0, end))) as { status: number; headers: [string, string][] };
    return { ...meta, body: bytes.slice(end + 1).buffer };
  } finally {
    signal.removeEventListener("abort", abort);
    pending.delete(id);
  }
}

export async function directRpc(command: string, body: string, signal?: AbortSignal | null): Promise<Response> {
  const data = await directRequest({ kind: "rpc", command, body }, signal ?? undefined);
  return new Response(data.body, { status: data.status, headers: data.headers });
}

// WebView 的图片和下载只能用 URL。浏览器只拿到当前页的随机句柄，
// 即使 Service Worker 失效，文件路径和配对密钥也不会出现在公网请求中。
const paths = new Map<string, string>();
const handles = new Map<string, string>();
export function directFileUrl(path: string, protocol?: string) {
  let id = handles.get(path);
  if (!id) {
    id = hex(crypto.getRandomValues(new Uint8Array(16)));
    handles.set(path, id);
    paths.set(id, path);
  }
  return (protocol === "meowo-view" ? "/view/asset" : "/file") + "?direct=" + id;
}

async function enableFiles() {
  navigator.serviceWorker.addEventListener("message", e => {
    if (e.source !== navigator.serviceWorker.controller || !e.ports[0]) return;
    const { id, kind, theme } = e.data;
    const path = paths.get(id);
    if (!path || !["file", "view", "download"].includes(kind)) return;
    const port = e.ports[0];
    const resource = kind === "view" ? { kind, path, theme } : { kind, path };
    void directRequest(resource).then(data => port.postMessage(data, [data.body]))
      .catch(() => port.postMessage(null));
  });
  await navigator.serviceWorker.register("/direct-files.js");
  await navigator.serviceWorker.ready;
}

// 手机锁屏或切后台后，电脑那头往往已经断开，手机这边的通道却仍显示 open，请求发进去要等满
// 60 秒才失败（症状：点进会话一直「正在加载」）。回到前台立刻探一次、平时每 15 秒探一次，
// 5 秒没回就当断线，直接重连。旧版电脑不认 ping 会回 400，有回应就算通。
const PROBE_EVERY_MS = 15000;
const PROBE_TIMEOUT_MS = 5000;
let probing = false;

export async function probeDirect() {
  if (probing || status !== "connected" || !send) return;
  probing = true;
  const key = activeKey;
  const fail = drop;
  const signal = AbortSignal.timeout(PROBE_TIMEOUT_MS);
  try {
    await directRequest({ kind: "ping" }, signal);
  } catch {
    if (signal.aborted && key === activeKey && fail === drop && status === "connected") fail?.("probe timeout");
  } finally {
    probing = false;
  }
}

export function bootDirect() {
  const stored = "meowo.direct.key";
  let key = directKeyFromLink(location.href, location.origin);
  restored = false;
  if (location.hash) history.replaceState(null, "", "/");
  try {
    if (key) localStorage.setItem(stored, key);
    else {
      key = localStorage.getItem(stored);
      restored = Boolean(key);
    }
  } catch { /* 无持久化权限时仍可用本次扫码 */ }
  if ("serviceWorker" in navigator) void enableFiles().catch(() => {});
  connectDirect(key ?? "");
  const resume = () => {
    if (document.hidden) return;
    if (status === "failed") connectDirect();
    else void probeDirect();
  };
  setInterval(() => { if (!document.hidden) void probeDirect(); }, PROBE_EVERY_MS);
  window.addEventListener("pageshow", resume);
  document.addEventListener("visibilitychange", resume);
  window.addEventListener("online", resume);
}

export function forgetDirect() {
  try {
    localStorage.removeItem("meowo.direct.key");
    localStorage.removeItem(RELAY_KEY);
  } catch { /* 隐私模式 */ }
  disconnectDirect();
}

export function hasDirectKey() {
  return Boolean(activeKey);
}
