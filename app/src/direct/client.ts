import {
  BULK_CHANNEL_ID,
  BULK_CHANNEL_LABEL,
  DISCONNECTED_GRACE_MS,
  acceptAnswer,
  candidateCounts,
  connection,
  encodeBinaryUpload,
  gather,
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
};
type Capabilities = { v?: number; mux?: boolean; bulk?: boolean; upload?: boolean; cancel?: boolean };

const MAX_BULK_INFLIGHT = 4;
const MAX_CONTROL_INFLIGHT = 24;

let lastDiagnostic: Diagnostic | undefined;
export const directDiagnostic = () => lastDiagnostic;
let lastFailure: Failure = "directFailed";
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
  clearTimeout(reconnectTimer);
  reconnectTimer = undefined;
  reconnectAttempt = 0;
  connectedOnce = false;
  close?.();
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
  clearTimeout(reconnectTimer);
  reconnectTimer = undefined;
  close?.();
  activeKey = key;
  if (!key) return report("empty");
  report("connecting");
  let stage: Failure = "directBrowser";
  let diagnostic: Diagnostic | undefined;
  let pc: RTCPeerConnection | undefined;
  let ws: WebSocket | undefined;
  let closed = false;
  let timer: ReturnType<typeof setTimeout>;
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
    ws?.close();
    pc?.close();
    rejectAll(new Error("remote/unreachable"));
  };
  const failed = (_why?: unknown) => {
    if (closed) return;
    lastDiagnostic = diagnostic;
    lastFailure = stage;
    const reconnect = retry && (status === "connected" || connectedOnce || restored);
    dispose();
    report("failed");
    if (reconnect) scheduleReconnect(key);
  };
  close = dispose;
  drop = failed;
  timer = setTimeout(failed, 24000);

  async function probeCapabilities(peer: RTCPeerConnection, wire: WireHandle) {
    try {
      const id = ++nextId;
      const bytes = await new Promise<Uint8Array>((resolve, reject) => {
        const capTimer = setTimeout(() => {
          controlPending.delete(id);
          reject(new Error("remote/timeout"));
        }, 5_000);
        controlPending.set(id, {
          resolve: data => { clearTimeout(capTimer); resolve(data); },
          reject: err => { clearTimeout(capTimer); reject(err); },
          wire,
        });
        wire.send(id, encoder.encode(JSON.stringify({ kind: "rpc", command: "direct_capabilities", body: "{}" })), "high");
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
          const bulkHandle = wireMux(bulk, (seq, data) => bulkPending.get(seq)?.resolve(data));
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
              for (const job of bulkPending.values()) job.reject(new Error("remote/unreachable"));
              bulkPending.clear();
              drainQueues();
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
    const peer = pc = connection();
    const dc = peer.createDataChannel("meowo-v1");
    const id = hex(crypto.getRandomValues(new Uint8Array(16)));
    dc.onopen = () => {
      if (closed) return;
      clearTimeout(timer);
      const wire = wireMux(dc, (seq, bytes) => controlPending.get(seq)?.resolve(bytes));
      controlWire = wire;
      retry = true;
      connectedOnce = true;
      reconnectAttempt = 0;
      report("connected");
      void probeCapabilities(peer, wire);
    };
    dc.onerror = dc.onclose = failed;
    peer.oniceconnectionstatechange = () => {
      if (closed || !diagnostic) return;
      if (["connected", "completed"].includes(peer.iceConnectionState) && diagnostic.phase !== "SCTP") {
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
        failed();
      }
    };
    // Safari 刷新时 WebRTC 会重建。信令握手可与地址探测并行，等两者完成再发一次邀请。
    stage = "directService";
    const socket = ws = new WebSocket(signalUrl(location.origin, keys.room, id));
    socket.onclose = event => {
      if (event.code === 4004) stage = "directOffline";
      failed();
    };
    socket.onmessage = ({ data }) => {
      if (typeof data !== "string" || !data.startsWith(id)) return failed();
      socket.onclose = socket.onmessage = null;
      socket.close();
      void openSignal(keys, "answer:" + id, data.slice(32))
        .then(async sdp => {
          if (closed) return;
          stage = "directAnswer";
          diagnostic = { phone: candidateCounts(local), desktop: candidateCounts(sdp), phase: "SDP", accepted: null };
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
    let local: string;
    try {
      local = await gather(peer, await peer.createOffer());
    } catch {
      stage = "directBrowser";
      return failed();
    }
    if (closed) return;
    const offer = await sealSignal(keys, "offer:" + id, local);
    if (closed) return;
    const invite = () => {
      if (closed) return;
      stage = "directNoAnswer";
      try { socket.send(id + offer); } catch { failed(); }
    };
    if (socket.readyState === WebSocket.OPEN) invite();
    else socket.onopen = invite;
  }
  void establish().catch(failed);
}

// 手机锁屏或切到后台后，浏览器可能仍把 RTCDataChannel 标成 open，实际的电脑端
// 已经断开。定期发一个很小的请求，避免下一次操作要等完整 RPC 超时才发现失联。
const PROBE_EVERY_MS = 15_000;
const PROBE_TIMEOUT_MS = 5_000;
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
      fail?.(signal?.aborted ? "probe timeout" : "probe failed");
    }
  } finally {
    probing = false;
  }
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
export async function directRequest(request: unknown, signal: AbortSignal = timeoutSignal(60_000)) {
  const payload = encoder.encode(JSON.stringify(request));
  return sendPayload(payload, isBulkPayload(request), signal);
}

/** v2 免 Base64 的二进制附件上传。调用前需确认 directCanBinaryUpload()。 */
export async function directUpload(
  fileName: string,
  data: Uint8Array,
  signal: AbortSignal = timeoutSignal(90_000),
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

let filesReady: Promise<void> | null = null;
async function enableFiles() {
  if (filesReady) return filesReady;
  filesReady = (async () => {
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
    if (!navigator.serviceWorker.controller) {
      await new Promise<void>(resolve => {
        const timer = setTimeout(resolve, 3_000);
        navigator.serviceWorker.addEventListener("controllerchange", () => {
          clearTimeout(timer);
          resolve();
        }, { once: true });
      });
    }
  })().catch(() => {
    filesReady = null;
  });
  return filesReady;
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
    if (status === "connected") void probeDirect();
    else connectDirect();
  };
  setInterval(() => { if (!document.hidden) void probeDirect(); }, PROBE_EVERY_MS);
  window.addEventListener("pageshow", resume);
  document.addEventListener("visibilitychange", resume);
  window.addEventListener("online", resume);
}

export function forgetDirect() {
  try { localStorage.removeItem("meowo.direct.key"); } catch { /* 隐私模式 */ }
  disconnectDirect();
}

export function hasDirectKey() {
  return Boolean(activeKey);
}
