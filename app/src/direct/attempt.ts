import { DISCONNECTED_GRACE_MS, acceptAnswer, candidateCounts, connection, gather, signalOrigins, signalUrl } from "./channel";
import { hex, openSignal, sealSignal, signalKeys } from "./pairing";

export type Failure = "directBrowser" | "directService" | "directOffline" | "directNoAnswer" | "directFailed"
  | "directAnswer" | "directHandshake";
type AddressCounts = ReturnType<typeof candidateCounts>;
export type Diagnostic = {
  phone: AddressCounts;
  desktop: AddressCounts;
  accepted: number | null;
  phase: "SDP" | "ICE" | "DTLS" | "SCTP";
  relay: boolean;
};

// 中转凭据按配对房间缓存，下次扫码不用再等电脑回复。电脑没配中转也记一小时，免得每次空等。
export const RELAY_KEY = "meowo.direct.relay";
const RELAY_WAIT_MS = 1500;
const SOCKETS = 2;
const EXTRA_SOCKETS_AT = [3000, 6000, 10000, 15000];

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
  let timer: ReturnType<typeof setTimeout>;
  return Promise.race([
    reply,
    new Promise<RTCIceServer[]>(resolve => {
      timer = setTimeout(() => {
        const cached = loadRelay(room);
        if (!cached) saveRelay(room, []);
        resolve(cached ?? []);
      }, RELAY_WAIT_MS);
    }),
  ]).finally(() => clearTimeout(timer));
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

export type Attempt = {
  id: string;
  via: string;
  stage: Failure;
  diagnostic?: Diagnostic;
  closed: boolean;
  close: () => void;
};

type Events = {
  mark: (step: string) => void;
  checking: (attempt: Attempt) => void;
  open: (attempt: Attempt, peer: RTCPeerConnection, dc: RTCDataChannel) => void;
  fail: (attempt: Attempt, why?: unknown) => void;
};

// 每次邀请独立持有信令和 WebRTC 资源。只有入选的通道才会接管请求和断线恢复。
export function startAttempt(key: string, retry: boolean, events: Events): Attempt {
  let pc: RTCPeerConnection | undefined;
  const sockets: WebSocket[] = [];
  const delays: ReturnType<typeof setTimeout>[] = [];
  let disconnectTimer: ReturnType<typeof setTimeout> | undefined;
  let relayed: (servers: RTCIceServer[]) => void = () => {};
  let opened = false;
  const attempt: Attempt = {
    id: "", via: "", stage: "directBrowser", closed: false,
    close() {
      if (attempt.closed) return;
      attempt.closed = true;
      relayed([]);
      clearTimeout(disconnectTimer);
      for (const delay of delays) clearTimeout(delay);
      for (const socket of sockets) {
        socket.onopen = socket.onmessage = socket.onclose = null;
        socket.close();
      }
      pc?.close();
    },
  };
  const failed = (why?: unknown) => {
    if (!attempt.closed) events.fail(attempt, why);
  };
  const mark = (step: string) => {
    if (!attempt.closed) events.mark(step);
  };

  async function establish() {
    const keys = await signalKeys(key);
    if (attempt.closed) return;
    attempt.stage = "directService";
    // 出境线路丢包时，建连的包丢一个就要多等约 1 秒重发。同时开两条，用先连上的那条。
    let id = "";
    const origins = signalOrigins(location.origin);
    let attempts = 0;
    const link = new Promise<WebSocket>((resolve, reject) => {
      let left = SOCKETS + EXTRA_SOCKETS_AT.length;
      const trySocket = () => {
        if (attempt.closed || id) return;
        const tag = hex(crypto.getRandomValues(new Uint8Array(16)));
        // 主站和近处节点轮流开，两条首发各走一边。
        const origin = origins[attempts++ % origins.length];
        const candidate = new WebSocket(signalUrl(origin, keys.room, tag));
        sockets.push(candidate);
        candidate.onopen = () => {
          if (attempt.closed || id) return;
          for (const other of sockets) {
            if (other === candidate) continue;
            other.onopen = other.onclose = null;
            other.close();
          }
          id = attempt.id = tag;
          attempt.via = new URL(origin).hostname.split(".")[0];
          resolve(candidate);
        };
        candidate.onclose = () => { if (--left === 0) reject(new Error("remote/unreachable")); };
      };
      for (let i = 0; i < SOCKETS; i++) trySocket();
      // 4G 到境外时好时坏，迟迟连不上时再补几条新连接，换个时机重走一遍握手。
      for (const delay of EXTRA_SOCKETS_AT) delays.push(setTimeout(trySocket, delay));
    });
    const relayReply = new Promise<RTCIceServer[]>(resolve => { relayed = resolve; });
    let answered: (sealed: string) => void = () => {};
    // 每次都问电脑有没有自建中转，结果留到下次用。旧版电脑不回，等一会儿按没有处理。
    // 信令服务只认「问询在邀请之前」，邀请必须等问询发出后再发，否则连接会被断开。
    const asked = link.then(async socket => {
      if (attempt.closed) return;
      mark(`ws ${attempt.via}`);
      socket.onclose = event => {
        mark(`close ${event.code}`);
        if (event.code === 4004) attempt.stage = "directOffline";
        failed();
      };
      socket.onmessage = ({ data }) => {
        if (typeof data !== "string" || !data.startsWith(id)) return failed();
        if (data[32] === "~") {
          void openSignal(keys, "relay:" + id, data.slice(33))
            .then(text => {
              if (attempt.closed) return;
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
      if (attempt.closed) return;
      socket.send(id + "~" + hello);
      mark("hello");
    }).catch(failed);
    // 首次沿用缓存来并行探测。补试等信令连上再向电脑确认，避免沿用旧的空缓存。
    if (retry) await asked;
    if (attempt.closed) return;
    const cached = retry ? null : loadRelay(keys.room);
    const relays = cached ?? await waitForRelay(keys.room, relayReply);
    if (cached) mark(`cached ${cached.length}`);
    if (attempt.closed) return;
    const peer = pc = connection(relays);
    const dc = peer.createDataChannel("meowo-v1");
    dc.onopen = () => {
      if (attempt.closed) return;
      opened = true;
      events.open(attempt, peer, dc);
    };
    dc.onerror = () => failed("channel error");
    dc.onclose = () => failed("channel closed");
    peer.oniceconnectionstatechange = () => {
      if (attempt.closed || !attempt.diagnostic) return;
      if (["connected", "completed"].includes(peer.iceConnectionState) && attempt.diagnostic.phase !== "SCTP") {
        mark("ice");
        attempt.diagnostic.phase = "DTLS";
        attempt.stage = "directHandshake";
      }
    };
    peer.onconnectionstatechange = () => {
      if (attempt.closed) return;
      if (peer.connectionState === "connected") {
        clearTimeout(disconnectTimer);
        disconnectTimer = undefined;
        if (attempt.diagnostic) {
          attempt.diagnostic.phase = "SCTP";
          attempt.stage = "directHandshake";
        }
      } else if (peer.connectionState === "disconnected" && opened) {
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
          if (attempt.closed) return;
          attempt.stage = "directAnswer";
          const phone = candidateCounts(local);
          const desktop = candidateCounts(sdp);
          // 凭据可能已缓存但 TURN 探测没有成功，也可能只有电脑拿到了中转地址。
          attempt.diagnostic = { phone, desktop, phase: "SDP", accepted: null, relay: phone.relays + desktop.relays > 0 };
          const accepted = await acceptAnswer(peer, sdp);
          if (attempt.closed) return;
          attempt.diagnostic.accepted = accepted;
          if (attempt.diagnostic.phase === "SDP") {
            attempt.stage = "directFailed";
            attempt.diagnostic.phase = "ICE";
            events.checking(attempt);
          }
        })
        .catch(failed);
    };
    try {
      local = await gather(peer, await peer.createOffer(), retry);
      mark("gather");
    } catch {
      if (attempt.closed) return;
      attempt.stage = "directBrowser";
      return failed();
    }
    if (attempt.closed) return;
    const socket = await link;
    const offer = await sealSignal(keys, "offer:" + id, local);
    await asked;
    if (attempt.closed) return;
    attempt.stage = "directNoAnswer";
    try {
      socket.send(id + offer);
      mark("offer");
    } catch { failed(); }
  }
  void establish().catch(failed);
  return attempt;
}
