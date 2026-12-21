import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  BULK_CHANNEL_ID,
  BULK_CHANNEL_LABEL,
  DISCONNECTED_GRACE_MS,
  ICE_RETRY_ATTRIBUTE,
  connection,
  decodeBinaryUpload,
  gather,
  signalOrigins,
  signalUrl,
  wireMux,
  withCandidates,
  type Priority,
  type WireHandle,
} from "./channel";
import { openSignal, sealSignal, signalKeys } from "./pairing";
import { mapDirectPort } from "./portMapping";

type Config = { origin: string; key: string };
type Respond = (key: string, request: unknown) => Promise<ArrayBuffer>;
type Relay = () => Promise<RTCIceServer | null>;
type Log = (line: string) => void;
type RespondUpload = (key: string, fileName: string, data: Uint8Array) => Promise<ArrayBuffer>;

const NO_CONTENT = new TextEncoder().encode(JSON.stringify({ status: 204, headers: [] }) + "\n");

const MAX_CONTROL_ACTIVE = 16;
const MAX_BULK_ACTIVE = 4;
const MAX_QUEUED_JOBS = 256;

const encoder = new TextEncoder();
const decoder = new TextDecoder();

function isBulkRequest(request: unknown): boolean {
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

function jsonResponse(status: number, body: unknown): Uint8Array {
  return encoder.encode(
    JSON.stringify({ status, headers: [["content-type", "application/json"]] }) +
      "\n" +
      JSON.stringify(body),
  );
}

function serve(
  pc: RTCPeerConnection,
  controlChannel: RTCDataChannel,
  key: string,
  respond: Respond,
  respondUpload: RespondUpload,
  log: Log,
) {
  let controlActive = 0;
  let bulkActive = 0;
  let v2Upgraded = false;
  const controlQueue: (() => void)[] = [];
  const bulkQueue: (() => void)[] = [];
  const cancelled = new Set<string>();

  const cancelKey = (channel: "control" | "bulk", id: number) => `${channel}:${id}`;

  const drain = () => {
    while (controlActive < MAX_CONTROL_ACTIVE && controlQueue.length) {
      const run = controlQueue.shift()!;
      controlActive++;
      run();
    }
    while (bulkActive < MAX_BULK_ACTIVE && bulkQueue.length) {
      const run = bulkQueue.shift()!;
      bulkActive++;
      run();
    }
  };

  let bulkWire: WireHandle | undefined;
  let controlWire: WireHandle;

  const ensureBulkChannel = () => {
    if (v2Upgraded) return;
    v2Upgraded = true;
    // 先等 capability 响应（仍按 v1 帧）入队发完，再切到 v2 发送帧。
    // 此时客户端已能接收 v2 二进制帧。
    const maxMsg = pc.sctp?.maxMessageSize;
    controlWire.enableV2(maxMsg);
    try {
      const bulk = pc.createDataChannel(BULK_CHANNEL_LABEL, {
        negotiated: true,
        id: BULK_CHANNEL_ID,
        ordered: true,
      });
      bulk.onerror = () => {
        bulkWire = undefined;
      };
      bulk.onclose = () => {
        bulkWire = undefined;
      };
      bulkWire = wireMux(
        bulk,
        (id, bytes) => handleIncoming("bulk", bulk, bulkWire!, id, bytes),
        (id) => {
          cancelled.add(cancelKey("bulk", id));
          bulkWire?.cancel(id);
        },
      );
      bulkWire.enableV2(maxMsg);
    } catch {
      // 浏览器不支持预协商通道时继续走 controlWire 的 v2 多路复用。
      bulkWire = undefined;
    }
  };

  const handleIncoming = (
    lane: "control" | "bulk",
    dc: RTCDataChannel,
    wireHandle: WireHandle,
    id: number,
    bytes: Uint8Array,
  ) => {
    const token = cancelKey(lane, id);
    let upload: { fileName: string; data: Uint8Array } | null = null;
    let request: unknown;
    try {
      upload = decodeBinaryUpload(bytes);
      if (!upload) request = JSON.parse(decoder.decode(bytes));
    } catch {
      if (dc.readyState === "open") {
        wireHandle.send(id, encoder.encode(JSON.stringify({ status: 400, headers: [] }) + "\n"), "high");
      }
      return;
    }

    // 手机报来的连接耗时由电脑自己写日志，手机不能借这条路往电脑写别的。
    if (!upload && request && typeof request === "object") {
      const steps = request as { kind?: unknown; text?: unknown };
      if (steps.kind === "ping") {
        if (dc.readyState === "open") wireHandle.send(id, NO_CONTENT, "high");
        return;
      }
      if (steps.kind === "steps" && typeof steps.text === "string") {
        log("phone " + steps.text.slice(0, 1500));
        if (dc.readyState === "open") wireHandle.send(id, NO_CONTENT, "high");
        return;
      }
    }

    // 能力协商由桌面宿主直接应答，不走 Rust，也不影响旧版桌面（旧版返回 400/404，客户端保持 v1）。
    if (
      !upload &&
      request &&
      typeof request === "object" &&
      (request as { kind?: string; command?: string }).kind === "rpc" &&
      (request as { command?: string }).command === "direct_capabilities"
    ) {
      if (dc.readyState === "open") {
        wireHandle.send(
          id,
          jsonResponse(200, { v: 2, mux: true, bulk: true, upload: true, cancel: true }),
          "high",
        );
      }
      ensureBulkChannel();
      return;
    }

    const bulk = Boolean(upload) || isBulkRequest(request);
    const targetQueue = bulk ? bulkQueue : controlQueue;
    const priority: Priority = bulk ? "normal" : "high";
    if (controlQueue.length + bulkQueue.length >= MAX_QUEUED_JOBS) {
      if (dc.readyState === "open") {
        wireHandle.send(id, jsonResponse(503, "remote/busy"), priority);
      }
      return;
    }

    targetQueue.push(() => {
      void (async () => {
        if (cancelled.delete(token)) return;
        let data: Uint8Array;
        try {
          if (upload) {
            data = new Uint8Array(await respondUpload(key, upload.fileName, upload.data));
          } else {
            data = new Uint8Array(await respond(key, request));
          }
        } catch (error) {
          const status = error === "remote/too_large" ? 413 : 400;
          data = encoder.encode(JSON.stringify({ status, headers: [] }) + "\n");
        }
        if (cancelled.delete(token)) return;
        if (dc.readyState === "open") {
          wireHandle.send(id, data, priority);
        }
      })()
        .catch(() => {
          if (dc.readyState === "open") dc.close();
        })
        .finally(() => {
          cancelled.delete(token);
          if (bulk) bulkActive--;
          else controlActive--;
          drain();
        });
    });
    drain();
  };

  controlWire = wireMux(
    controlChannel,
    (id, bytes) => handleIncoming("control", controlChannel, controlWire, id, bytes),
    (id) => {
      cancelled.add(cancelKey("control", id));
      controlWire.cancel(id);
    },
  );
}

export function hostDirect(
  config: Config,
  respond: Respond,
  status: (online: boolean) => void,
  relay: Relay = async () => null,
  log: Log = () => {},
  respondUpload: RespondUpload = async () => {
    throw "remote/bad_payload";
  },
) {
  const peers = new Map<string, () => void>();
  let stopped = false;
  let socket: WebSocket | undefined;
  let retry: ReturnType<typeof setTimeout> | undefined;
  let heartbeat: ReturnType<typeof setInterval> | undefined;
  let delay = 1000;
  const keys = signalKeys(config.key);

  // 手机建连前先问中转。凭据只发给能解开这条问询的配对手机。
  async function answerRelay(ws: WebSocket, id: string, sealed: string) {
    await openSignal(await keys, "hello:" + id, sealed);
    const server = await relay().catch(() => null);
    const reply = await sealSignal(await keys, "relay:" + id, JSON.stringify({ iceServers: server ? [server] : [] }));
    if (!stopped && socket === ws) ws.send(id + "~" + reply);
  }

  async function accept(ws: WebSocket, packet: string) {
    const id = packet.slice(0, 32);
    if (!/^[0-9a-f]{32}$/.test(id) || packet.length > 32768) return;
    if (packet[32] === "~") return answerRelay(ws, id, packet.slice(33));
    const sdp = await openSignal(await keys, "offer:" + id, packet.slice(32));
    const started = performance.now();
    const steps: string[] = [];
    const mark = (name: string) => steps.push(`${name} ${((performance.now() - started) / 1000).toFixed(1)}s`);
    const report = (end: string) => log(`host ${id.slice(0, 6)} offer → ${steps.join(" → ")}${steps.length ? " → " : ""}${end}`);
    if (stopped || socket !== ws || peers.has(id)) return;
    const server = await relay().catch(() => null);
    if (stopped || socket !== ws || peers.has(id)) return;
    // 手机断网或关页时，旧连接要等浏览器判定断开才释放。满了就先收掉最早的，不让新扫码石沉大海。
    mark(server ? "relay" : "no-relay");
    while (peers.size >= 8) peers.values().next().value?.();
    const pc = connection(server ? [server] : []);
    let mapping: Awaited<ReturnType<typeof mapDirectPort>> = null;
    let opened = false;
    let disconnectTimer: ReturnType<typeof setTimeout> | undefined;
    const close = () => {
      if (peers.get(id) !== close) return;
      if (!opened) report(`✗ ${pc.connectionState}`);
      clearTimeout(expiry);
      clearTimeout(disconnectTimer);
      peers.delete(id);
      mapping?.close();
      pc.close();
    };
    peers.set(id, close);
    const expiry = setTimeout(close, 18000);
    pc.onconnectionstatechange = () => {
      if (pc.connectionState === "connected") {
        clearTimeout(disconnectTimer);
        disconnectTimer = undefined;
      } else if (pc.connectionState === "disconnected") {
        if (!disconnectTimer) {
          disconnectTimer = setTimeout(close, DISCONNECTED_GRACE_MS);
        }
      } else if (["failed", "closed"].includes(pc.connectionState)) {
        close();
      }
    };
    pc.ondatachannel = ({ channel }) => {
      if (channel.label !== "meowo-v1") return close();
      pc.ondatachannel = () => close();
      clearTimeout(expiry);
      opened = true;
      mark("open");
      report("ok");
      channel.onclose = close;
      channel.onerror = close;
      serve(pc, channel, config.key, respond, respondUpload, log);
    };
    let mapped: ReturnType<typeof mapDirectPort> | undefined;
    try {
      await pc.setRemoteDescription({ type: "offer", sdp });
      const local = await pc.createAnswer();
      // 网关不支持映射时要等应答超时，和地址收集同时进行，不叠加等待。
      mapped = mapDirectPort(pc, config.key, sdp, local.sdp ?? "");
      const answer = await gather(pc, local, sdp.split(/\r?\n/).includes(ICE_RETRY_ATTRIBUTE));
      mapping = await mapped;
      if (peers.get(id) !== close) return mapping?.close();
      const sealed = await sealSignal(
        await keys,
        "answer:" + id,
        withCandidates(answer, mapping ? [mapping.candidate] : []),
      );
      if (peers.get(id) === close) {
        ws.send(id + sealed);
        mark(mapping ? "answer+map" : "answer");
      }
    } catch {
      close();
      if (!mapping) void mapped?.then((item) => item?.close());
    }
  }

  async function connect() {
    const { room } = await keys;
    if (stopped) return;
    const ws = new WebSocket(signalUrl(config.origin, room, "host"));
    socket = ws;
    let healthy = true;
    ws.onopen = () => {
      if (stopped) return ws.close();
      status(true);
      delay = 1000;
      heartbeat = setInterval(() => {
        if (!healthy || ws.readyState !== WebSocket.OPEN) return ws.close();
        healthy = false;
        ws.send("ping");
      }, 30000);
    };
    ws.onmessage = ({ data }) => {
      if (data === "pong") healthy = true;
      else if (typeof data === "string") void accept(ws, data).catch(() => {});
    };
    ws.onclose = (event) => {
      clearInterval(heartbeat);
      if (stopped) return;
      status(false);
      if (event.reason === "replaced") {
        for (const close of peers.values()) close();
        return;
      }
      retry = setTimeout(() => void connect().catch(() => status(false)), delay);
      delay = Math.min(30000, delay * 2);
    };
  }
  void connect().catch(() => status(false));
  return () => {
    stopped = true;
    clearTimeout(retry);
    clearInterval(heartbeat);
    socket?.close();
    for (const close of peers.values()) close();
  };
}

// 只在常驻主窗启动。设置窗口关闭、聊天窗口切换都不应中断手机连接。
export async function startDirectHost() {
  const events = new BroadcastChannel("meowo.direct.status");
  let online = false;
  let stop: (() => void) | undefined;
  let sequence = 0;
  const report = (ready: boolean) => {
    online = ready;
    events.postMessage(ready);
  };
  events.onmessage = (e) => {
    if (e.data === "status") report(online);
  };
  async function refresh() {
    const current = ++sequence;
    stop?.();
    report(false);
    const config = await invoke<Config | null>("direct_config");
    if (config && current === sequence && typeof RTCPeerConnection === "function") {
      // 主站和近处节点各挂一条，任一条在线就算在线。手机从哪条来，就从哪条答复。
      const origins = signalOrigins(config.origin);
      const online = new Set<string>();
      const stops = origins.map(origin => hostDirect({ ...config, origin },
        (key, request) => invoke<ArrayBuffer>("direct_request", { key, request }),
        ready => {
          if (ready) online.add(origin);
          else online.delete(origin);
          report(online.size > 0);
        },
        () => invoke<RTCIceServer | null>("direct_relay"),
        line => void invoke("diag_log", { scope: "direct", message: `${new URL(origin).hostname.split(".")[0]} ${line}` }).catch(() => {}),
        (key, fileName, data) =>
          invoke<ArrayBuffer>("direct_upload", data, {
            headers: {
              "x-meowo-key": key,
              "x-meowo-filename": encodeURIComponent(fileName),
            },
          })));
      stop = () => stops.forEach(fn => fn());
    }
  }
  await listen("direct-changed", () => void refresh());
  await refresh();
}
