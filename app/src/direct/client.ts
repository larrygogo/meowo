import { acceptAnswer, candidateCounts, connection, gather, signalUrl, wire, type Send } from "./channel";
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
  let ws: WebSocket | undefined;
  let closed = false;
  let timer: ReturnType<typeof setTimeout>;
  const dispose = () => {
    if (closed) return;
    closed = true;
    clearTimeout(timer);
    send = undefined;
    ws?.close();
    pc?.close();
    for (const job of pending.values()) job.reject(new Error("remote/unreachable"));
    pending.clear();
  };
  const failed = () => {
    if (closed) return;
    lastDiagnostic = diagnostic;
    lastFailure = stage;
    const reconnect = status === "connected" && retry;
    dispose();
    if (reconnect) connectDirect(key, false);
    else report("failed");
  };
  close = dispose;
  timer = setTimeout(failed, 24000);

  async function establish() {
    const keys = await signalKeys(key);
    if (closed) return;
    const peer = pc = connection();
    const dc = peer.createDataChannel("meowo-v1");
    const id = hex(crypto.getRandomValues(new Uint8Array(16)));
    dc.onopen = () => {
      if (closed) return;
      clearTimeout(timer);
      send = wire(dc, (seq, bytes) => pending.get(seq)?.resolve(bytes));
      retry = true;
      report("connected");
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
      if (diagnostic && peer.connectionState === "connected") {
        diagnostic.phase = "SCTP";
        stage = "directHandshake";
      }
      // 首次探测时 disconnected 可以恢复。等浏览器确认失败或到达总超时。
      if (peer.connectionState === "failed" || peer.connectionState === "closed" ||
          (peer.connectionState === "disconnected" && status === "connected")) failed();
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
    if (!document.hidden && status === "failed") connectDirect();
  };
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
