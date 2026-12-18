import { afterEach, expect, it, vi } from "vitest";

afterEach(() => { vi.useRealTimers(); });
import { acceptAnswer, candidateCounts, connection, connectionRoute, gather } from "./channel";

it("分别统计 Wi-Fi 和移动网络探测到的 IPv4 和 IPv6 映射，避免误判网络", () => {
  const sdp = [
    "a=candidate:1 1 udp 10 private.local 11000 typ host",
    "a=candidate:2 1 udp 9 203.0.113.9 12000 typ srflx raddr 0.0.0.0 rport 0",
    "a=candidate:3 1 udp 8 2001:db8::1 13000 typ srflx raddr :: rport 0",
  ].join("\r\n");
  expect(candidateCounts(sdp)).toEqual({ hosts: 1, ipv4: 1, ipv6: 1 });
});

it("代理把 STUN 域名解析到另一出口时，两端仍可探测直连出口", () => {
  const Peer = vi.fn(function (this: object, _config: RTCConfiguration) {});
  vi.stubGlobal("RTCPeerConnection", Peer);
  try {
    connection();
    const urls = Peer.mock.calls[0][0].iceServers?.flatMap(server => server.urls);
    expect(urls).toContain("stun:stun.cloudflare.com:3478");
    expect(urls).toContain("stun:162.159.207.0:3478");
    expect(urls).toContain("stun:[2606:4700:49::]:3478");
    expect(urls?.every(url => url.startsWith("stun:"))).toBe(true);
  } finally {
    vi.unstubAllGlobals();
  }
});

it("浏览器拒绝 IPv6 的 STUN 地址时仍能发起 IPv4 连接", () => {
  const Peer = vi.fn(function (this: object, config: RTCConfiguration) {
    if (config.iceServers?.some(server => String(server.urls).includes("["))) {
      throw new DOMException("IPv6 URL", "SyntaxError");
    }
  });
  vi.stubGlobal("RTCPeerConnection", Peer);
  try {
    expect(connection()).toBeDefined();
    expect(Peer).toHaveBeenCalledTimes(2);
    expect(Peer.mock.calls[1][0].iceServers).toHaveLength(2);
  } finally {
    vi.unstubAllGlobals();
  }
});

it("手机暂时没有候选地址时，仍把邀请送给能提供地址的电脑", async () => {
  const desc = { type: "offer", sdp: "v=0\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n" } as const;
  const pc = {
    localDescription: desc,
    iceGatheringState: "complete",
    setLocalDescription: async () => {},
  } as unknown as RTCPeerConnection;
  await expect(gather(pc, desc)).resolves.toBe(desc.sdp);
});

it("浏览器没有生成连接描述时拒绝发出空邀请", async () => {
  const pc = {
    localDescription: null,
    iceGatheringState: "complete",
    setLocalDescription: async () => {},
  } as unknown as RTCPeerConnection;
  await expect(gather(pc, { type: "offer" })).rejects.toThrow("remote/unreachable");
});

it("邀请也包含浏览器仅通过事件报告的地址，并且同一候选只发一次", async () => {
  const host = "candidate:1 1 udp 10 test.local 12000 typ host";
  const external = "candidate:2 1 udp 9 203.0.113.1 13000 typ srflx raddr 0.0.0.0 rport 0";
  const desc = { type: "offer", sdp: "v=0\r\na=" + host + "\r\na=end-of-candidates\r\n" } as const;
  const pc = {
    localDescription: desc,
    iceGatheringState: "complete",
    setLocalDescription: async () => {
      for (const candidate of [host + " ufrag abc network-cost 10", external]) {
        pc.onicecandidate?.call(pc, { candidate: { candidate } } as RTCPeerConnectionIceEvent);
      }
    },
  } as unknown as RTCPeerConnection;
  expect(await gather(pc, desc)).toBe("v=0\r\na=" + host + "\r\na=" + external + "\r\na=end-of-candidates\r\n");
});

it("一个局域网地址被拒绝时，仍尝试其他地址并保留电脑指纹", async () => {
  const base = "v=0\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\na=mid:0\r\na=fingerprint:sha-256 11:22\r\n";
  const host = "candidate:1 1 udp 10 test.local 12000 typ host";
  const external = "candidate:2 1 udp 9 203.0.113.1 13000 typ srflx raddr 0.0.0.0 rport 0";
  const seen: string[] = [];
  const pc = {
    setRemoteDescription: async (desc: RTCSessionDescriptionInit) => {
      expect(desc).toEqual({ type: "answer", sdp: base });
    },
    addIceCandidate: async (item: RTCIceCandidateInit) => {
      expect(item.sdpMLineIndex).toBe(0);
      seen.push(item.candidate ?? "");
      if (item.candidate === host) throw new Error("bad host");
    },
  } as unknown as RTCPeerConnection;
  await acceptAnswer(pc, base + "a=" + host + "\r\na=" + external + "\r\na=end-of-candidates\r\n");
  expect(seen).toEqual([host, external]);
});

function pending(onLocal: (pc: RTCPeerConnection) => void = () => {}) {
  const desc = { type: "offer", sdp: "v=0\r\n" } as const;
  const pc = {
    localDescription: desc,
    iceGatheringState: "gathering",
    setLocalDescription: async () => onLocal(pc),
  } as unknown as RTCPeerConnection;
  return pc;
}

it("一个 STUN 服务器不应答时，拿到公网映射后短暂等待就发出邀请", async () => {
  vi.useFakeTimers();
  const external = "candidate:2 1 udp 9 203.0.113.1 13000 typ srflx raddr 0.0.0.0 rport 0";
  const pc = pending(pc => pc.onicecandidate?.call(pc, { candidate: { candidate: external } } as RTCPeerConnectionIceEvent));
  let sdp: string | undefined;
  void gather(pc, { type: "offer" }).then(value => { sdp = value; });
  await vi.advanceTimersByTimeAsync(599);
  expect(sdp).toBeUndefined();
  await vi.advanceTimersByTimeAsync(1);
  expect(sdp).toContain(external);
  expect(pc.onicecandidate).toBeNull();
  expect(pc.onicegatheringstatechange).toBeNull();
});

it("迟到的公网映射也算进邀请，不会因第一个映射提前截断", async () => {
  vi.useFakeTimers();
  const first = "candidate:2 1 udp 9 203.0.113.1 13000 typ srflx raddr 0.0.0.0 rport 0";
  const later = "candidate:3 1 udp 8 2001:db8::1 13001 typ srflx raddr :: rport 0";
  const pc = pending(pc => pc.onicecandidate?.call(pc, { candidate: { candidate: first } } as RTCPeerConnectionIceEvent));
  const result = gather(pc, { type: "offer" });
  await vi.advanceTimersByTimeAsync(400);
  pc.onicecandidate?.call(pc, { candidate: { candidate: later } } as RTCPeerConnectionIceEvent);
  await vi.advanceTimersByTimeAsync(200);
  const sdp = await result;
  expect(sdp).toContain(first);
  expect(sdp).toContain(later);
});

it("没有任何公网映射时最多等三秒，同网候选照常发出", async () => {
  vi.useFakeTimers();
  const host = "candidate:1 1 udp 10 test.local 12000 typ host";
  const pc = pending(pc => pc.onicecandidate?.call(pc, { candidate: { candidate: host } } as RTCPeerConnectionIceEvent));
  let sdp: string | undefined;
  void gather(pc, { type: "offer" }).then(value => { sdp = value; });
  await vi.advanceTimersByTimeAsync(2999);
  expect(sdp).toBeUndefined();
  await vi.advanceTimersByTimeAsync(1);
  expect(sdp).toContain(host);
});

it("浏览器先报告收集完成时立即发出，不等计时", async () => {
  vi.useFakeTimers();
  const pc = pending(pc => {
    setTimeout(() => {
      (pc as { iceGatheringState: string }).iceGatheringState = "complete";
      pc.onicegatheringstatechange?.call(pc, new Event("icegatheringstatechange"));
    }, 120);
  });
  let sdp: string | undefined;
  void gather(pc, { type: "offer" }).then(value => { sdp = value; });
  await vi.advanceTimersByTimeAsync(120);
  expect(sdp).toBe("v=0\r\n");
});

function statsOf(items: Record<string, unknown>[]) {
  const map = new Map(items.map(item => [item.id as string, item]));
  return { getStats: async () => map } as unknown as RTCPeerConnection;
}

it("按选中的地址对说明这次走中转、局域网还是公网直连", async () => {
  const pair = (local: object, remote: object, transport = true) => statsOf([
    ...(transport ? [{ id: "t", type: "transport", selectedCandidatePairId: "p" }] : []),
    { id: "p", type: "candidate-pair", localCandidateId: "l", remoteCandidateId: "r", nominated: true, state: "succeeded" },
    { id: "l", ...local }, { id: "r", ...remote },
  ]);
  expect(await connectionRoute(pair({ candidateType: "relay", address: "203.0.113.5" }, { candidateType: "srflx" }))).toBe("relay");
  expect(await connectionRoute(pair({ candidateType: "srflx" }, { candidateType: "relay" }))).toBe("relay");
  expect(await connectionRoute(pair({ candidateType: "host", address: "a.local" }, { candidateType: "host", address: "b.local" }))).toBe("lan");
  expect(await connectionRoute(pair({ candidateType: "host", address: "a.local" }, { candidateType: "prflx", address: "192.168.1.9" }))).toBe("lan");
  expect(await connectionRoute(pair({ candidateType: "srflx", address: "2001:db8::1" }, { candidateType: "prflx", address: "" }))).toBe("ipv6");
  // Safari 不报 transport，按已提名的那对判断。
  expect(await connectionRoute(pair({ candidateType: "srflx", address: "198.51.100.2" }, { candidateType: "srflx", address: "203.0.113.9" }, false))).toBe("ipv4");
  expect(await connectionRoute(statsOf([]))).toBeNull();
});
