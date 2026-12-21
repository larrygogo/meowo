// 按有序可靠通道分帧。
// v1（兼容旧端）：每条消息一个文本头 `id:len`，之后是 16KB 二进制块，严格串行。
// v2（握手协商后启用）：二进制头分片交错多路复用 + 高/普通两级优先级 + 取消帧，
// 小 RPC 不再被大图/长历史阻塞，取消的请求也不再占满带宽。
const V1_FRAME = 16 * 1024;
const V2_MAX_FRAME = 64 * 1024;
const V2_START = 1;
const V2_CHUNK = 2;
const V2_CANCEL = 3;
const V2_START_HEADER = 9; // [type(1), id(4), totalLen(4)]
const V2_CHUNK_HEADER = 5; // [type(1), id(4)]
const MAX = 49 * 1024 * 1024;
const MAX_QUEUE = 2 * MAX;
const HIGH_WATER = 2 * 1024 * 1024;
const LOW_WATER = 512 * 1024;
export const BULK_CHANNEL_ID = 100;
export const BULK_CHANNEL_LABEL = "meowo-bulk-v1";
export const DISCONNECTED_GRACE_MS = 5_000;

export type Priority = "high" | "normal";
export type Send = (id: number, bytes: Uint8Array, priority?: Priority) => void;
export type WireHandle = {
  send: Send;
  cancel: (id: number) => void;
  enableV2: (maxMessageSize?: number) => void;
  isV2: () => boolean;
};

type OutboundJob = {
  id: number;
  bytes: Uint8Array;
  at: number;
  v2: boolean;
};

function writeU32(target: Uint8Array, offset: number, value: number) {
  target[offset] = (value >>> 24) & 0xff;
  target[offset + 1] = (value >>> 16) & 0xff;
  target[offset + 2] = (value >>> 8) & 0xff;
  target[offset + 3] = value & 0xff;
}

function readU32(source: Uint8Array, offset: number) {
  return (
    ((source[offset] << 24) |
      (source[offset + 1] << 16) |
      (source[offset + 2] << 8) |
      source[offset + 3]) >>>
    0
  );
}

/** 编码免 Base64 的二进制上传帧：[0x00, metaLen(u16be), metaJsonUTF8, rawBytes]。
 *  普通 JSON 消息首字节恒为 `{`（0x7B），因此不会与现有 RPC/File 请求冲突。 */
export function encodeBinaryUpload(fileName: string, data: Uint8Array): Uint8Array {
  const meta = new TextEncoder().encode(JSON.stringify({ kind: "upload", fileName }));
  if (meta.length > 0xffff) throw new Error("remote/bad_payload");
  const packet = new Uint8Array(3 + meta.length + data.length);
  packet[0] = 0;
  packet[1] = (meta.length >>> 8) & 0xff;
  packet[2] = meta.length & 0xff;
  packet.set(meta, 3);
  packet.set(data, 3 + meta.length);
  return packet;
}

/** 解码二进制上传帧；返回 null 表示普通 JSON 消息。 */
export function decodeBinaryUpload(bytes: Uint8Array): { fileName: string; data: Uint8Array } | null {
  if (!bytes.length || bytes[0] !== 0) return null;
  if (bytes.length < 3) throw new Error("remote/bad_payload");
  const metaLen = (bytes[1] << 8) | bytes[2];
  if (3 + metaLen > bytes.length) throw new Error("remote/bad_payload");
  const meta = JSON.parse(new TextDecoder().decode(bytes.subarray(3, 3 + metaLen))) as {
    kind?: string;
    fileName?: string;
  };
  if (meta.kind !== "upload" || typeof meta.fileName !== "string") {
    throw new Error("remote/bad_payload");
  }
  return { fileName: meta.fileName, data: bytes.subarray(3 + metaLen) };
}

export function wireMux(
  dc: RTCDataChannel,
  receive: (id: number, bytes: Uint8Array) => void,
  onCancel?: (id: number) => void,
): WireHandle {
  dc.binaryType = "arraybuffer";
  let v2 = false;
  let v2ChunkLimit = V1_FRAME;
  // v1 单槽位重组
  let current: { id: number; data: Uint8Array; at: number } | null = null;
  // v2 多路复用重组表
  const incoming = new Map<number, { data: Uint8Array; at: number }>();

  dc.onmessage = ({ data }) => {
    if (typeof data === "string") {
      if (current || !/^\d{1,10}:\d{1,8}$/.test(data)) return dc.close();
      const [id, length] = data.split(":").map(Number);
      if (length < 1 || length > MAX) return dc.close();
      current = { id, data: new Uint8Array(length), at: 0 };
      return;
    }
    if (!(data instanceof ArrayBuffer) || !data.byteLength) return dc.close();
    const view = new Uint8Array(data);
    // v1 数据块：如果正在重组 v1 字符串头消息，优先按 v1 处理。
    if (current) {
      if (data.byteLength > V1_FRAME || current.at + data.byteLength > current.data.length) return dc.close();
      current.data.set(view, current.at);
      current.at += data.byteLength;
      if (current.at === current.data.length) {
        const complete = current;
        current = null;
        receive(complete.id, complete.data);
      }
      return;
    }
    if (!v2) return dc.close();
    const kind = view[0];
    if (kind === V2_CANCEL) {
      if (view.length !== V2_CHUNK_HEADER) return dc.close();
      const id = readU32(view, 1);
      incoming.delete(id);
      onCancel?.(id);
      return;
    }
    if (kind === V2_START) {
      if (view.length < V2_START_HEADER) return dc.close();
      const id = readU32(view, 1);
      const length = readU32(view, 5);
      const payload = view.subarray(V2_START_HEADER);
      if (length < 1 || length > MAX || payload.length > length || incoming.has(id)) return dc.close();
      if (payload.length === length) {
        receive(id, payload.slice());
        return;
      }
      const buf = new Uint8Array(length);
      buf.set(payload, 0);
      incoming.set(id, { data: buf, at: payload.length });
      return;
    }
    if (kind === V2_CHUNK) {
      if (view.length <= V2_CHUNK_HEADER) return dc.close();
      const id = readU32(view, 1);
      const slot = incoming.get(id);
      const payload = view.subarray(V2_CHUNK_HEADER);
      if (!slot || slot.at + payload.length > slot.data.length) return dc.close();
      slot.data.set(payload, slot.at);
      slot.at += payload.length;
      if (slot.at === slot.data.length) {
        incoming.delete(id);
        receive(id, slot.data);
      }
      return;
    }
    dc.close();
  };

  const highQueue: OutboundJob[] = [];
  const normalQueue: OutboundJob[] = [];
  let normalCursor = 0;
  let queued = 0;
  dc.bufferedAmountLowThreshold = LOW_WATER;

  const removeFrom = (list: OutboundJob[], id: number): boolean => {
    const idx = list.findIndex((job) => job.id === id);
    if (idx < 0) return false;
    const job = list[idx];
    // v1 的长度头已经发出后，对端只能按该长度收完；取消时也不能截断或插入取消帧。
    if (!job.v2 && job.at > 0) return false;
    queued -= job.bytes.length - job.at;
    list.splice(idx, 1);
    if (list === normalQueue && normalCursor >= list.length) normalCursor = 0;
    return job.at > 0;
  };

  const sendV2Chunk = (job: OutboundJob): boolean => {
    const isStart = job.at === 0;
    const headerLen = isStart ? V2_START_HEADER : V2_CHUNK_HEADER;
    const maxPayload = Math.max(V1_FRAME - V2_START_HEADER, v2ChunkLimit - headerLen);
    const slice = job.bytes.subarray(job.at, job.at + maxPayload);
    const frame = new Uint8Array(headerLen + slice.length);
    if (isStart) {
      frame[0] = V2_START;
      writeU32(frame, 1, job.id);
      writeU32(frame, 5, job.bytes.length);
    } else {
      frame[0] = V2_CHUNK;
      writeU32(frame, 1, job.id);
    }
    frame.set(slice, headerLen);
    dc.send(frame);
    job.at += slice.length;
    queued -= slice.length;
    return job.at === job.bytes.length;
  };

  const sendV1Chunk = (job: OutboundJob): boolean => {
    if (!job.at) dc.send(job.id + ":" + job.bytes.length);
    const chunk = job.bytes.subarray(job.at, job.at + V1_FRAME);
    dc.send(chunk as unknown as ArrayBufferView<ArrayBuffer>);
    job.at += chunk.length;
    queued -= chunk.length;
    return job.at === job.bytes.length;
  };

  const pump = () => {
    try {
      while ((highQueue.length || normalQueue.length) && dc.readyState === "open" && dc.bufferedAmount < HIGH_WATER) {
        let list: OutboundJob[];
        let idx: number;
        if (highQueue.length) {
          list = highQueue;
          idx = 0;
        } else {
          list = normalQueue;
          idx = v2 ? normalCursor % normalQueue.length : 0;
        }
        const job = list[idx];
        const done = job.v2 ? sendV2Chunk(job) : sendV1Chunk(job);
        if (done) {
          list.splice(idx, 1);
          if (list === normalQueue && normalQueue.length) normalCursor = idx % normalQueue.length;
          else if (list === normalQueue) normalCursor = 0;
        } else if (list === normalQueue && v2 && normalQueue.length > 1) {
          // 轮转调度普通优先级任务，避免大图上传饿死小缩略图。
          normalCursor = (idx + 1) % normalQueue.length;
        }
      }
    } catch {
      dc.close();
    }
  };
  dc.onbufferedamountlow = pump;

  return {
    send(id, bytes, priority = "normal") {
      if (dc.readyState !== "open" || bytes.length > MAX || queued + bytes.length > MAX_QUEUE) {
        dc.close();
        throw new Error("remote/unreachable");
      }
      if (!bytes.length) return;
      queued += bytes.length;
      // v1 分片没有消息 ID，传到一半插入列表响应会让旧网页断线。把所有 v1 消息
      // 放进不轮转的队列，协商升级时也先按原顺序发完，再让 v2 分片交错发送。
      const target = !v2 || priority === "high" ? highQueue : normalQueue;
      target.push({ id, bytes, at: 0, v2 });
      pump();
    },
    cancel(id) {
      const startedHigh = removeFrom(highQueue, id);
      const startedNormal = removeFrom(normalQueue, id);
      if (v2 && dc.readyState === "open" && (startedHigh || startedNormal)) {
        const frame = new Uint8Array(V2_CHUNK_HEADER);
        frame[0] = V2_CANCEL;
        writeU32(frame, 1, id);
        try {
          dc.send(frame);
        } catch {
          /* 通道已关时忽略 */
        }
      }
    },
    enableV2(maxMessageSize?: number) {
      v2 = true;
      if (typeof maxMessageSize === "number" && maxMessageSize >= 1024) {
        v2ChunkLimit = Math.min(V2_MAX_FRAME, Math.max(V1_FRAME, Math.floor(maxMessageSize)));
      } else {
        v2ChunkLimit = V2_MAX_FRAME;
      }
    },
    isV2() {
      return v2;
    },
  };
}

export function wire(dc: RTCDataChannel, receive: (id: number, bytes: Uint8Array) => void): Send {
  return wireMux(dc, receive).send;
}

export function connection(relays: RTCIceServer[] = []) {
  // 在使用 Fake-IP 的家庭网络实测，域名和 IPv4 地址探测会得到两个出口，
  // 加上单独的 IPv6 探测后才能得到第三个可跨网使用的候选。
  const servers = [
    { urls: "stun:162.159.207.0:3478" },
    { urls: "stun:stun.cloudflare.com:3478" },
  ];
  try {
    return new RTCPeerConnection({
      iceServers: [...servers, { urls: "stun:[2606:4700:49::]:3478" }, ...relays],
    });
  } catch (error) {
    if (!(error instanceof DOMException) || error.name !== "SyntaxError") throw error;
    return new RTCPeerConnection({ iceServers: [...servers, ...relays] });
  }
}

// 主站在内地 4G 下常被调度到欧洲、丢包严重。电脑同时挂在这些近处节点上，手机两边一起连，谁先通用谁。
// 节点只转发加密信令，房间规则与主站同一份代码（direct/standalone.mjs）。
const SIGNAL_MIRRORS: Record<string, string[]> = { "https://p2p.meowo.io": ["https://hk.p2p.meowo.io"] };

export function signalOrigins(origin: string) {
  return [origin, ...(SIGNAL_MIRRORS[origin] ?? [])];
}

export function signalUrl(origin: string, room: string, id: string) {
  return origin.replace(/^http/, "ws") + "/signal/" + room + "/" + id;
}

// 浏览器要等每个 STUN 服务器应答或重试到底才报告收集完成。实测只要一个服务器不应答，
// 完成就会拖到约 40 秒。拿到第一个公网映射后再等一小段，让其他出口和地址族跟上。
const SETTLE_MS = 600;
// 一个公网映射都没有时也不再久等：同网候选已就绪，电脑还能从手机的检查里发现对方地址。
const GATHER_LIMIT_MS = 3000;

// 受限网络下第二次协商给两端都留足收集时间。旧版电脑会忽略不认识的 SDP 属性。
export const ICE_RETRY_ATTRIBUTE = "a=x-meowo-ice-retry:1";

// 一次交换完整 SDP，避免逐个候选占用信令请求。STUN 无响应时仍可用同网候选。
export async function gather(pc: RTCPeerConnection, desc: RTCSessionDescriptionInit, retry = false): Promise<string> {
  // 只建一个数据通道。补齐浏览器已通过事件交付、尚未写进本地 SDP 的候选。
  // Chromium 事件里会多出 ufrag 和网络开销，用候选的前八个标准字段去重。
  const identity = (line: string) => line.split(/\s+/, 8).join(" ").toLowerCase();
  const candidates = new Map<string, string>();
  let finish = () => {};
  const done = new Promise<void>(resolve => { finish = resolve; });
  let settle: ReturnType<typeof setTimeout> | undefined;
  pc.onicecandidate = ({ candidate }) => {
    if (!candidate?.candidate) return;
    const line = "a=" + candidate.candidate;
    candidates.set(identity(line), line);
    if (!retry && !settle && line.split(/\s+/)[7] === "srflx") settle = setTimeout(finish, SETTLE_MS);
  };
  pc.onicegatheringstatechange = () => {
    if (pc.iceGatheringState === "complete") finish();
  };
  try {
    await pc.setLocalDescription(desc);
    if (pc.iceGatheringState !== "complete") {
      const limit = setTimeout(finish, GATHER_LIMIT_MS);
      await done;
      clearTimeout(limit);
    }
  } finally {
    clearTimeout(settle);
    pc.onicecandidate = null;
    pc.onicegatheringstatechange = null;
  }
  const sdp = pc.localDescription?.sdp;
  // 实测对接 0.9.4 时，即便邀请里没有候选，手机仍可向电脑发起 ICE 检查。
  // 电脑可从收到的检查中发现手机的地址，不能在发出邀请前就判定失败。
  if (!sdp) throw new Error("remote/unreachable");
  for (const line of sdp.split(/\r?\n/)) candidates.delete(identity(line));
  const extra = [...candidates.values()];
  if (retry && desc.type === "offer") extra.push(ICE_RETRY_ATTRIBUTE);
  return withCandidates(sdp, extra);
}

// 候选放在 end-of-candidates 之前，否则对端会忽略。
export function withCandidates(sdp: string, lines: string[]) {
  if (!lines.length) return sdp;
  const extra = lines.join("\r\n") + "\r\n";
  const end = sdp.indexOf("a=end-of-candidates");
  if (end >= 0) return sdp.slice(0, end) + extra + sdp.slice(end);
  return sdp.trimEnd() + "\r\n" + extra;
}

export function candidateCounts(sdp: string) {
  const counts = { hosts: 0, ipv4: 0, ipv6: 0, relays: 0 };
  for (const line of sdp.split(/\r?\n/)) {
    if (!line.startsWith("a=candidate:")) continue;
    const fields = line.split(/\s+/);
    if (fields[7] === "host") counts.hosts++;
    if (fields[7] === "relay") counts.relays++;
    if (fields[7] === "srflx") {
      if (fields[4].includes(":")) counts.ipv6++;
      else counts.ipv4++;
    }
  }
  return counts;
}

// 电脑只答复一个数据通道。保留已验证的指纹与 ICE 凭据，逐条加入地址，
// 避免一个无法解析的 .local 地址让其他路径也失效。
export async function acceptAnswer(pc: RTCPeerConnection, sdp: string) {
  const candidates: string[] = [];
  const description = sdp.split(/\r?\n/).filter(line => {
    if (line.startsWith("a=candidate:")) {
      candidates.push(line.slice(2));
      return false;
    }
    return line !== "a=end-of-candidates";
  }).join("\r\n");
  await pc.setRemoteDescription({ type: "answer", sdp: description });
  // 电脑也能主动发起连通性检查，所以即使浏览器拒绝了全部候选，仍等待检查结果。
  const results = await Promise.allSettled(candidates.map(candidate =>
    pc.addIceCandidate({ candidate, sdpMLineIndex: 0 })
  ));
  return results.filter(result => result.status === "fulfilled").length;
}

export type Route = "relay" | "lan" | "ipv6" | "ipv4";

const privateV4 = /^(10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.)/;

// 连上之后读当前选中的地址对，告诉用户这次走的是哪条路。Safari 不报 transport，退回找已提名的那对。
export async function connectionRoute(pc: RTCPeerConnection): Promise<Route | null> {
  const stats = await pc.getStats();
  let selected: string | undefined;
  stats.forEach(item => { if (item.type === "transport" && item.selectedCandidatePairId) selected = item.selectedCandidatePairId; });
  let pair: { localCandidateId: string; remoteCandidateId: string } | undefined;
  stats.forEach(item => {
    if (item.type === "candidate-pair" && (selected ? item.id === selected : item.nominated && item.state === "succeeded")) pair = item;
  });
  if (!pair) return null;
  const local = stats.get(pair.localCandidateId);
  const remote = stats.get(pair.remoteCandidateId);
  if (local?.candidateType === "relay" || remote?.candidateType === "relay") return "relay";
  const addresses = [local?.address, remote?.address].filter((a): a is string => Boolean(a) && !a.endsWith(".local"));
  if (local?.candidateType === "host" && (remote?.candidateType === "host" || addresses.some(a => privateV4.test(a)))) return "lan";
  return addresses.some(a => a.includes(":")) ? "ipv6" : "ipv4";
}
