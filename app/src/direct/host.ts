import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { connection, gather, signalOrigins, signalUrl, wire, withCandidates } from "./channel";
import { openSignal, sealSignal, signalKeys } from "./pairing";
import { mapDirectPort } from "./portMapping";

type Config = { origin: string; key: string };
type Respond = (key: string, request: unknown) => Promise<ArrayBuffer>;
type Relay = () => Promise<RTCIceServer | null>;
type Log = (line: string) => void;

const NO_CONTENT = new TextEncoder().encode(JSON.stringify({ status: 204, headers: [] }) + "\n");

function serve(dc: RTCDataChannel, key: string, respond: Respond, log: Log) {
  let active = 0;
  const send = wire(dc, (id, bytes) => {
    if (++active > 32) return dc.close();
    void (async () => {
      let data: Uint8Array;
      try {
        const request: unknown = JSON.parse(new TextDecoder().decode(bytes));
        // 手机报来的连接耗时由电脑自己写日志，手机不能借这条路往电脑写别的。
        const steps = request as { kind?: unknown; text?: unknown };
        if (steps.kind === "ping") data = NO_CONTENT;
        else if (steps.kind === "steps" && typeof steps.text === "string") {
          log("phone " + steps.text.slice(0, 1500));
          data = NO_CONTENT;
        } else data = new Uint8Array(await respond(key, request));
      } catch (error) {
        const status = error === "remote/too_large" ? 413 : 400;
        data = new TextEncoder().encode(JSON.stringify({ status, headers: [] }) + "\n");
      } finally {
        active--;
      }
      if (dc.readyState === "open") send(id, data);
    })().catch(() => dc.close());
  });
}

export function hostDirect(
  config: Config, respond: Respond, status: (online: boolean) => void, relay: Relay = async () => null, log: Log = () => {},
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
    const close = () => {
      if (peers.get(id) !== close) return;
      if (!opened) report(`✗ ${pc.connectionState}`);
      clearTimeout(expiry);
      peers.delete(id);
      mapping?.close();
      pc.close();
    };
    peers.set(id, close);
    const expiry = setTimeout(close, 18000);
    pc.onconnectionstatechange = () => {
      if (["failed", "closed", "disconnected"].includes(pc.connectionState)) close();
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
      serve(channel, config.key, respond, log);
    };
    let mapped: ReturnType<typeof mapDirectPort> | undefined;
    try {
      await pc.setRemoteDescription({ type: "offer", sdp });
      const local = await pc.createAnswer();
      // 网关不支持映射时要等应答超时，和地址收集同时进行，不叠加等待。
      mapped = mapDirectPort(pc, config.key, sdp, local.sdp ?? "");
      const answer = await gather(pc, local);
      mapping = await mapped;
      if (peers.get(id) !== close) return mapping?.close();
      const sealed = await sealSignal(await keys, "answer:" + id, withCandidates(answer, mapping ? [mapping.candidate] : []));
      if (peers.get(id) === close) {
        ws.send(id + sealed);
        mark(mapping ? "answer+map" : "answer");
      }
    } catch {
      close();
      if (!mapping) void mapped?.then(item => item?.close());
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
    ws.onclose = event => {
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
  events.onmessage = e => { if (e.data === "status") report(online); };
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
        line => void invoke("diag_log", { scope: "direct", message: `${new URL(origin).hostname.split(".")[0]} ${line}` }).catch(() => {})));
      stop = () => stops.forEach(fn => fn());
    }
  }
  await listen("direct-changed", () => void refresh());
  await refresh();
}
