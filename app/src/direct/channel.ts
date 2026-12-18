// 按有序可靠通道分帧。每条消息一个文本头，之后是指定长度的二进制块。
// 只有收齐后才能执行写操作，连接中断时丢弃半包，避免重放按键和发送消息。
const FRAME = 16 * 1024;
const MAX = 49 * 1024 * 1024;
const MAX_QUEUE = 2 * MAX;
export type Send = (id: number, bytes: Uint8Array) => void;

export function wire(dc: RTCDataChannel, receive: (id: number, bytes: Uint8Array) => void): Send {
  dc.binaryType = "arraybuffer";
  let current: { id: number; data: Uint8Array; at: number } | null = null;
  dc.onmessage = ({ data }) => {
    if (typeof data === "string") {
      if (current || !/^\d{1,10}:\d{1,8}$/.test(data)) return dc.close();
      const [id, length] = data.split(":").map(Number);
      if (length < 1 || length > MAX) return dc.close();
      current = { id, data: new Uint8Array(length), at: 0 };
      return;
    }
    if (!(data instanceof ArrayBuffer) || !current || !data.byteLength || data.byteLength > FRAME ||
        current.at + data.byteLength > current.data.length) return dc.close();
    current.data.set(new Uint8Array(data), current.at);
    current.at += data.byteLength;
    if (current.at === current.data.length) {
      const complete = current;
      current = null;
      receive(complete.id, complete.data);
    }
  };
  const queue: { id: number; bytes: Uint8Array; at: number }[] = [];
  let queued = 0;
  dc.bufferedAmountLowThreshold = 128 * 1024;
  const pump = () => {
    try {
      while (queue.length && dc.readyState === "open" && dc.bufferedAmount < 512 * 1024) {
        const job = queue[0];
        if (!job.at) dc.send(job.id + ":" + job.bytes.length);
        const chunk = job.bytes.slice(job.at, job.at + FRAME);
        dc.send(chunk);
        job.at += chunk.length;
        queued -= chunk.length;
        if (job.at === job.bytes.length) queue.shift();
      }
    } catch {
      dc.close();
    }
  };
  dc.onbufferedamountlow = pump;
  return (id, bytes) => {
    if (dc.readyState !== "open" || bytes.length > MAX || queued + bytes.length > MAX_QUEUE) {
      dc.close();
      throw new Error("remote/unreachable");
    }
    queued += bytes.length;
    queue.push({ id, bytes, at: 0 });
    pump();
  };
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

// 一次交换完整 SDP，避免逐个候选占用信令请求。STUN 无响应时仍可用同网候选。
export async function gather(pc: RTCPeerConnection, desc: RTCSessionDescriptionInit): Promise<string> {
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
    if (!settle && line.split(/\s+/)[7] === "srflx") settle = setTimeout(finish, SETTLE_MS);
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
  return withCandidates(sdp, [...candidates.values()]);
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
  const counts = { hosts: 0, ipv4: 0, ipv6: 0 };
  for (const line of sdp.split(/\r?\n/)) {
    if (!line.startsWith("a=candidate:")) continue;
    const fields = line.split(/\s+/);
    if (fields[7] === "host") counts.hosts++;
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
