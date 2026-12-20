import {
  BULK_CHANNEL_ID,
  BULK_CHANNEL_LABEL,
  DISCONNECTED_GRACE_MS,
  acceptAnswer,
  candidateCounts,
  connection,
  connectionRoute,
  encodeBinaryUpload,
  gather,
  signalOrigins,
  signalUrl,
  wireMux,
  type Priority,
  type WireHandle,
} from "./channel";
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
type Capabilities = { v?: number; mux?: boolean; bulk?: boolean; upload?: boolean; cancel?: boolean };

const MAX_BULK_INFLIGHT = 4;
const MAX_CONTROL_INFLIGHT = 24;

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
let reconnectTimer: ReturnType<typeof setTimeout> | undefined;
let reconnectAttempt = 0;
let connectedOnce = false;
let controlWire: WireHandle | undefined;
let bulkWire: WireHandle | undefined;
let bulkOpen = false;
let capabilities: Capabilities = {};

type PendingEntry = {
  resolve: (data: Uint8Array) => void;
  reject: (reason: unknown) => void;
  wire: WireHandle;
};
const controlPending = new Map<number, PendingEntry>();
const bulkPending = new Map<number, PendingEntry>();
const controlQueue: (() => void)[] = [];
const bulkQueue: (() => void)[] = [];
let nextId = 0;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

function timeoutSignal(ms: number): AbortSignal {
  try {
    return AbortSignal.timeout(ms);
  } catch {
    const controller = new AbortController();
    setTimeout(() => controller.abort(), ms);
    return controller.signal;
  }
}

export const directCanBinaryUpload = () => Boolean(capabilities.upload && controlWire?.isV2());

function responseWire(channel: RTCDataChannel): WireHandle {
  const wire = wireMux(channel, (id, bytes) => {
    // 限流按请求类型分组，回复按发送时的实际通道匹配。旧桌面或文件通道尚未
    // 打开时，历史、文件和上传请求都借用控制通道，切换后在途回复仍从原路回来。
    const entry = controlPending.get(id) ?? bulkPending.get(id);
    if (entry?.wire === wire) entry.resolve(bytes);
  });
  return wire;
}

function drainQueues() {
  while (controlPending.size < MAX_CONTROL_INFLIGHT && controlQueue.length) {
    controlQueue.shift()!();
  }
  while (bulkPending.size < MAX_BULK_INFLIGHT && bulkQueue.length) {
    bulkQueue.shift()!();
  }
}

function isBulkPayload(request: unknown): boolean {
  if (!request || typeof request !== "object") return false;
  const r = request as { kind?: string; command?: string; body?: string };
  if (r.kind === "file" || r.kind === "download" || r.kind === "view") return true;
  if (r.kind === "rpc" && r.command === "save_pasted_attachment") return true;
  if (r.kind === "rpc" && r.command === "get_chat_history" && typeof r.body === "string") {
    try {
      const args = JSON.parse(r.body) as { offset?: number };
      return !args.offset;
    } catch {
      return false;
    }
  }
  return false;
}

export function disconnectDirect() {
  close?.();
  clearTimeout(reconnectTimer);
  reconnectTimer = undefined;
  reconnectAttempt = 0;
  connectedOnce = false;
  activeKey = "";
  restored = false;
  report("empty");
}

function rejectAll(reason: unknown) {
  for (const job of controlPending.values()) job.reject(reason);
  controlPending.clear();
  for (const job of bulkPending.values()) job.reject(reason);
  bulkPending.clear();
  controlQueue.length = 0;
  bulkQueue.length = 0;
}

const RECONNECT_DELAYS_MS = [500, 1_000, 2_000, 4_000, 8_000, 15_000] as const;

function scheduleReconnect(key: string) {
  if (!key || reconnectTimer || activeKey !== key || document.hidden) return;
  const delay = RECONNECT_DELAYS_MS[Math.min(reconnectAttempt, RECONNECT_DELAYS_MS.length - 1)];
  reconnectAttempt += 1;
  reconnectTimer = setTimeout(() => {
    reconnectTimer = undefined;
    if (activeKey !== key || status === "connected" || document.hidden) return;
    connectDirect(key, true);
  }, delay);
}

export function connectDirect(key = activeKey, retry = true) {
  close?.();
  clearTimeout(reconnectTimer);
  reconnectTimer = undefined;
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
  let disconnectTimer: ReturnType<typeof setTimeout> | undefined;
  const dispose = () => {
    if (closed) return;
    closed = true;
    clearTimeout(timer);
    clearTimeout(disconnectTimer);
    controlWire = undefined;
    bulkWire = undefined;
    bulkOpen = false;
    capabilities = {};
    for (const socket of sockets) socket.close();
    pc?.close();
    rejectAll(new Error("remote/unreachable"));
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
    const reconnect = retry && (status === "connected" || connectedOnce || restored);
    dispose();
    report("failed");
    if (reconnect) scheduleReconnect(key);
  };
  close = dispose;
  drop = failed;
  timer = setTimeout(() => failed("timeout"), 24000);

  async function probeCapabilities(peer: RTCPeerConnection, wire: WireHandle) {
    try {
      const id = ++nextId;
      let capTimer: ReturnType<typeof setTimeout>;
      const bytes = await new Promise<Uint8Array>((resolve, reject) => {
        capTimer = setTimeout(() => reject(new Error("remote/timeout")), 5_000);
        controlPending.set(id, { resolve, reject, wire });
        wire.send(id, encoder.encode(JSON.stringify({ kind: "rpc", command: "direct_capabilities", body: "{}" })), "high");
      }).finally(() => {
        clearTimeout(capTimer);
        controlPending.delete(id);
        drainQueues();
      });
      if (closed || controlWire !== wire) return;
      const end = bytes.indexOf(10);
      if (end < 0) return;
      const meta = JSON.parse(decoder.decode(bytes.subarray(0, end))) as { status: number };
      if (meta.status !== 200) return;
      const caps = JSON.parse(decoder.decode(bytes.subarray(end + 1))) as Capabilities;
      if (caps.v !== 2) return;
      capabilities = caps;
      const maxMsg = peer.sctp?.maxMessageSize;
      wire.enableV2(maxMsg);
      if (caps.bulk) {
        try {
          const bulk = peer.createDataChannel(BULK_CHANNEL_LABEL, {
            negotiated: true,
            id: BULK_CHANNEL_ID,
            ordered: true,
          });
          const bulkHandle = responseWire(bulk);
          bulkHandle.enableV2(maxMsg);
          bulk.onopen = () => {
            if (closed || controlWire !== wire) return;
            bulkWire = bulkHandle;
            bulkOpen = true;
          };
          bulk.onclose = bulk.onerror = () => {
            if (bulkWire === bulkHandle) {
              bulkWire = undefined;
              bulkOpen = false;
              for (const job of bulkPending.values()) {
                if (job.wire === bulkHandle) job.reject(new Error("remote/unreachable"));
              }
            }
          };
        } catch {
          /* 预协商通道不可用时自动退回 controlWire 的 v2 多路复用 */
        }
      }
    } catch {
      /* 旧版桌面不支持 direct_capabilities，静默保持 v1 兼容模式 */
    }
  }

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
      const wire = responseWire(dc);
      controlWire = wire;
      connectedOnce = true;
      reconnectAttempt = 0;
      report("connected");
      void probeCapabilities(peer, wire);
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
      if (peer.connectionState === "connected") {
        clearTimeout(disconnectTimer);
        disconnectTimer = undefined;
        if (diagnostic) {
          diagnostic.phase = "SCTP";
          stage = "directHandshake";
        }
      } else if (peer.connectionState === "disconnected" && status === "connected") {
        // 移动网络短时抖动可能自动恢复，给足宽限期再判失联。
        if (!disconnectTimer) {
          disconnectTimer = setTimeout(failed, DISCONNECTED_GRACE_MS);
        }
      } else if (peer.connectionState === "failed" || peer.connectionState === "closed") {
        failed("peer " + peer.connectionState);
      }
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

async function sendPayload(
  payload: Uint8Array,
  bulk: boolean,
  signal: AbortSignal,
): Promise<{ status: number; headers: [string, string][]; body: ArrayBuffer }> {
  const key = activeKey;
  await waitForPeer(signal);
  if (signal.aborted) throw signal.reason;
  if (!controlWire || key !== activeKey) throw new Error("remote/unreachable");

  const useBulk = bulk;
  const maxActive = useBulk ? MAX_BULK_INFLIGHT : MAX_CONTROL_INFLIGHT;
  const pendingMap = useBulk ? bulkPending : controlPending;
  const queue = useBulk ? bulkQueue : controlQueue;
  const priority: Priority = useBulk ? "normal" : "high";

  if (pendingMap.size >= maxActive) {
    await new Promise<void>((resolve, reject) => {
      const start = () => {
        signal.removeEventListener("abort", onAbort);
        resolve();
      };
      const onAbort = () => {
        const idx = queue.indexOf(start);
        if (idx >= 0) queue.splice(idx, 1);
        reject(signal.reason);
      };
      signal.addEventListener("abort", onAbort, { once: true });
      queue.push(start);
    });
  }
  if (signal.aborted) throw signal.reason;
  if (!controlWire || key !== activeKey) throw new Error("remote/unreachable");

  // 大文件/上传优先走独立的 meowo-bulk-v1 通道；不可用时退回 controlWire 的 v2 多路复用。
  const targetWire = useBulk && bulkOpen && bulkWire ? bulkWire : controlWire;
  const id = ++nextId;
  const abort = () => {
    const entry = pendingMap.get(id);
    if (!entry) return;
    entry.wire.cancel(id);
    entry.reject(signal.reason);
  };
  try {
    const bytes = await new Promise<Uint8Array>((resolve, reject) => {
      pendingMap.set(id, { resolve, reject, wire: targetWire });
      signal.addEventListener("abort", abort, { once: true });
      try {
        targetWire.send(id, payload, priority);
      } catch (err) {
        reject(err);
      }
    });
    const end = bytes.indexOf(10);
    if (end < 0 || end > 16384) throw new Error("remote/bad_payload");
    const meta = JSON.parse(decoder.decode(bytes.subarray(0, end))) as { status: number; headers: [string, string][] };
    return { ...meta, body: bytes.slice(end + 1).buffer };
  } finally {
    signal.removeEventListener("abort", abort);
    pendingMap.delete(id);
    drainQueues();
  }
}

// 只有等待建连的请求可继续发送。已交给通道的写操作在断线时明确失败。
export async function directRequest(request: unknown, signal: AbortSignal = timeoutSignal(60000)) {
  const payload = encoder.encode(JSON.stringify(request));
  return sendPayload(payload, isBulkPayload(request), signal);
}

/** v2 免 Base64 的二进制附件上传。调用前需确认 directCanBinaryUpload()。 */
export async function directUpload(
  fileName: string,
  data: Uint8Array,
  signal: AbortSignal = timeoutSignal(90000),
): Promise<Response> {
  const payload = encodeBinaryUpload(fileName, data);
  const res = await sendPayload(payload, true, signal);
  return new Response(res.body, { status: res.status, headers: res.headers });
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

const DEFAULT_VIEW_CSP =
  "default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval' blob:; style-src 'unsafe-inline'; " +
  "img-src data: blob:; font-src data:; media-src data: blob:; worker-src blob:; " +
  "connect-src 'none'; form-action 'none'; frame-src 'none'; base-uri 'none'";

/** 将 HTTP CSP 响应头转换成适合 `<iframe srcdoc>` 的 meta 标签，去掉仅 HTTP 有效的指令。 */
export function withInlineCsp(html: string, headerCsp?: string | null): string {
  const directives = (headerCsp || DEFAULT_VIEW_CSP)
    .split(";")
    .map(part => part.trim())
    .filter(part => part && !/^frame-ancestors\b/i.test(part) && !/^sandbox\b/i.test(part));
  const csp = (directives.length ? directives.join("; ") : DEFAULT_VIEW_CSP).replace(/"/g, "&quot;");
  const meta = `<meta http-equiv="Content-Security-Policy" content="${csp}">`;
  const trimmed = html.trimStart();
  if (/^<!doctype\b/i.test(trimmed)) {
    const end = trimmed.indexOf(">");
    if (end >= 0) return trimmed.slice(0, end + 1) + meta + trimmed.slice(end + 1);
  }
  return meta + html;
}

/** 直连模式下直接经数据通道拉取 HTML 视图卡，绕开 iOS Safari 下 SW + sandbox iframe 的空白 bug。 */
export async function directViewHtml(
  id: string,
  theme: "light" | "dark",
  signal?: AbortSignal,
): Promise<string> {
  if (!/^[0-9a-f]{32}$/.test(id)) throw new Error("view/missing");
  const data = await directRequest({ kind: "view", path: `${id}.html`, theme }, signal);
  if (data.status < 200 || data.status >= 300) throw new Error(`remote/http_${data.status}`);
  const csp = data.headers.find(([k]) => k.toLowerCase() === "content-security-policy")?.[1];
  return withInlineCsp(decoder.decode(data.body), csp);
}

const filesListeners = new Set<() => void>();
export function onDirectFilesReady(fn: () => void) {
  filesListeners.add(fn);
  return () => { filesListeners.delete(fn); };
}

let filesReady: Promise<void> | null = null;
async function enableFiles() {
  if (filesReady) return filesReady;
  filesReady = (async () => {
    navigator.serviceWorker.addEventListener("message", e => {
      const ctrl = navigator.serviceWorker.controller;
      // clients.claim() 切换瞬间 controller 可能短暂为 null，不要静默丢弃导致 SW 挂满 61s 超时。
      if ((ctrl && e.source !== ctrl) || !e.ports[0]) return;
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
    if (!navigator.serviceWorker.controller) {
      await new Promise<void>(resolve => {
        const timer = setTimeout(resolve, 3_000);
        navigator.serviceWorker.addEventListener("controllerchange", () => {
          clearTimeout(timer);
          resolve();
        }, { once: true });
      });
    }
    filesListeners.forEach(fn => fn());
  })().catch(() => {
    filesReady = null;
  });
  return filesReady;
}

// 手机锁屏或切后台后，电脑那头往往已经断开，手机这边的通道却仍显示 open，请求发进去要等满
// 60 秒才失败（症状：点进会话一直「正在加载」）。回到前台立刻探一次、平时每 15 秒探一次，
// 5 秒没回就当断线，直接重连。旧版电脑不认 ping 会回 400，有回应就算通。
const PROBE_EVERY_MS = 15000;
const PROBE_TIMEOUT_MS = 5000;
let probing = false;

export async function probeDirect() {
  if (probing || status !== "connected" || !controlWire) return;
  probing = true;
  const key = activeKey;
  const fail = drop;
  const signal = timeoutSignal(PROBE_TIMEOUT_MS);
  try {
    await directRequest({ kind: "ping" }, signal);
  } catch {
    if (key === activeKey && fail === drop && status === "connected") {
      fail?.(signal.aborted ? "probe timeout" : "probe failed");
    }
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
    if (document.hidden || !activeKey) return;
    if (status !== "connected") connectDirect();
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
