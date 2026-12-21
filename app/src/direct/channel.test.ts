import { afterEach, describe, expect, it, vi } from "vitest";
import { connectDirect, directCanBinaryUpload, directRequest, directUpload, disconnectDirect, saveRelay } from "./client";
import { signalKeys } from "./pairing";

afterEach(() => { vi.useRealTimers(); });
import {
  acceptAnswer,
  candidateCounts,
  connection,
  connectionRoute,
  decodeBinaryUpload,
  encodeBinaryUpload,
  gather,
  wireMux,
} from "./channel";

it("分别统计 Wi-Fi 和移动网络探测到的 IPv4 和 IPv6 映射，避免误判网络", () => {
  const sdp = [
    "a=candidate:1 1 udp 10 private.local 11000 typ host",
    "a=candidate:2 1 udp 9 203.0.113.9 12000 typ srflx raddr 0.0.0.0 rport 0",
    "a=candidate:3 1 udp 8 2001:db8::1 13000 typ srflx raddr :: rport 0",
  ].join("\r\n");
  expect(candidateCounts(sdp)).toEqual({ hosts: 1, ipv4: 1, ipv6: 1, relays: 0 });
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

function createPairChannels() {
  const closed = { a: false, b: false };
  const make = (self: "a" | "b") => {
    const dc = {
      binaryType: "arraybuffer",
      readyState: "open",
      bufferedAmount: 0,
      bufferedAmountLowThreshold: 0,
      onmessage: null as ((e: { data: unknown }) => void) | null,
      onbufferedamountlow: null as (() => void) | null,
      send(data: string | ArrayBuffer | ArrayBufferView) {
        if (closed[self]) throw new Error("closed");
        const peer = self === "a" ? b : a;
        if (typeof data === "string") {
          peer.onmessage?.({ data } as MessageEvent);
        } else if (data instanceof ArrayBuffer) {
          peer.onmessage?.({ data: data.slice(0) } as MessageEvent);
        } else {
          const copy = new Uint8Array(data.byteLength);
          copy.set(new Uint8Array(data.buffer, data.byteOffset, data.byteLength));
          peer.onmessage?.({ data: copy.buffer } as MessageEvent);
        }
      },
      close() {
        closed[self] = true;
        dc.readyState = "closed";
      },
    };
    return dc as unknown as RTCDataChannel;
  };
  const a = make("a");
  const b = make("b");
  return { a, b, closed };
}

it("v2 二进制上传编解码无损保留文件名与原始字节，普通 JSON 返回 null", () => {
  const raw = new Uint8Array([0, 1, 2, 255, 128, 64]);
  const packet = encodeBinaryUpload("截图 01.png", raw);
  expect(decodeBinaryUpload(packet)).toEqual({ fileName: "截图 01.png", data: raw });
  const json = new TextEncoder().encode(JSON.stringify({ kind: "rpc", command: "ping", body: "{}" }));
  expect(decodeBinaryUpload(json)).toBeNull();
});

it("v2 多路复用优先发送高优先级小消息，不被大消息阻塞", () => {
  const sent: (string | Uint8Array)[] = [];
  const received: { id: number; bytes: Uint8Array }[] = [];
  const dc = {
    binaryType: "arraybuffer",
    readyState: "open",
    bufferedAmount: 0,
    bufferedAmountLowThreshold: 0,
    onmessage: null as ((e: { data: unknown }) => void) | null,
    onbufferedamountlow: null as (() => void) | null,
    send(data: string | Uint8Array) {
      if (data instanceof Uint8Array) {
        const copy = new Uint8Array(data);
        sent.push(copy);
        dc.bufferedAmount += 1024 * 1024;
      } else {
        sent.push(data);
      }
    },
    close() {
      dc.readyState = "closed";
    },
  };
  const sender = wireMux(dc as unknown as RTCDataChannel, () => {});
  const receiver = wireMux(
    {
      binaryType: "arraybuffer",
      readyState: "open",
      bufferedAmount: 0,
      bufferedAmountLowThreshold: 0,
      onmessage: null,
      onbufferedamountlow: null,
      send() {},
      close() {},
    } as unknown as RTCDataChannel,
    (id, bytes) => received.push({ id, bytes }),
  );
  sender.enableV2(16 * 1024);
  receiver.enableV2(16 * 1024);

  // 压满发送窗口后再入队大包（普通）和小包（高优先级）。
  dc.bufferedAmount = 3 * 1024 * 1024;
  sender.send(1, new Uint8Array(40 * 1024).fill(7), "normal");
  sender.send(2, new Uint8Array([9, 8, 7]), "high");
  expect(sent).toHaveLength(0);

  // 释放一格窗口，高优先级消息 id=2 必须最先发出。
  dc.bufferedAmount = 0;
  dc.onbufferedamountlow?.call(dc as unknown as RTCDataChannel);
  expect(sent.length).toBeGreaterThan(0);
  const firstFrame = sent[0] as Uint8Array;
  const firstId = ((firstFrame[1] << 24) | (firstFrame[2] << 16) | (firstFrame[3] << 8) | firstFrame[4]) >>> 0;
  expect(firstId).toBe(2);
});

it("v2 取消帧会通知对端并清理重组缓冲", () => {
  const { a, b } = createPairChannels();
  const cancelled: number[] = [];
  const received: number[] = [];
  const tx = wireMux(a, () => {});
  const rx = wireMux(b, (id) => received.push(id), (id) => cancelled.push(id));
  tx.enableV2(16 * 1024);
  rx.enableV2(16 * 1024);

  // 模拟先发了部分数据，再发 cancel。
  (a as unknown as { bufferedAmount: number }).bufferedAmount = 0;
  const big = new Uint8Array(60 * 1024).fill(1);
  // 截断第二帧之前通过 cancel 通知对端
  let count = 0;
  const origSend = a.send.bind(a);
  a.send = ((data: string | ArrayBuffer | ArrayBufferView) => {
    if (++count === 2) {
      (a as unknown as { bufferedAmount: number }).bufferedAmount = 3 * 1024 * 1024;
    }
    origSend(data as string);
  }) as RTCDataChannel["send"];

  tx.send(42, big, "normal");
  tx.cancel(42);
  expect(cancelled).toEqual([42]);
  expect(received).toEqual([]);
});

it("v1 旧端未升级时仍能正常收发字符串头分帧", () => {
  const { a, b } = createPairChannels();
  const received: { id: number; bytes: Uint8Array }[] = [];
  const tx = wireMux(a, () => {});
  wireMux(b, (id, bytes) => received.push({ id, bytes }));
  const payload = new TextEncoder().encode("{\"ok\":true}");
  tx.send(7, payload);
  expect(received).toHaveLength(1);
  expect(received[0].id).toBe(7);
  expect(new TextDecoder().decode(received[0].bytes)).toBe("{\"ok\":true}");
});

it.each(["priority", "cancel", "upgrade"])("v1 大文件暂停后必须发完原消息再发下一条（%s）", scenario => {
  const { a, b, closed } = createPairChannels();
  const received: [number, number][] = [];
  const tx = wireMux(a, () => {});
  const rx = wireMux(b, (id, bytes) => received.push([id, bytes.length]));
  // 模拟浏览器发到一半缓冲区满，此时列表请求的响应排到了文件后面。
  const send = a.send.bind(a);
  let paused = false;
  a.send = ((data: string | ArrayBufferView) => {
    send(data as string);
    if (!paused && typeof data !== "string") {
      paused = true;
      Object.assign(a, { bufferedAmount: 3 * 1024 * 1024 });
    }
  }) as RTCDataChannel["send"];
  tx.send(1, new Uint8Array(48 * 1024));
  expect(received).toEqual([]);
  if (scenario === "cancel") tx.cancel(1);
  if (scenario === "upgrade") {
    tx.enableV2();
    rx.enableV2();
  }
  tx.send(2, new Uint8Array([7]), "high");
  Object.assign(a, { bufferedAmount: 0 });
  a.onbufferedamountlow?.(new Event("bufferedamountlow"));
  expect(closed).toEqual({ a: false, b: false });
  expect(received).toEqual([[1, 48 * 1024], [2, 1]]);
});

describe("直连客户端通道切换", () => {
  afterEach(() => {
    disconnectDirect();
    localStorage.clear();
    vi.unstubAllGlobals();
  });

  async function openPair(version: 1 | 2) {
    const control = createPairChannels();
    const bulk = createPairChannels();
    const key = "ab".repeat(32);
    saveRelay((await signalKeys(key)).room, []);
    // 只代替浏览器建连，保留真实的能力协商、请求分流和收发帧。
    vi.stubGlobal("WebSocket", class { close() {} });
    vi.stubGlobal("RTCPeerConnection", class {
      createDataChannel(label: string) { return label === "meowo-v1" ? control.a : bulk.a; }
      createOffer() { return new Promise(() => {}); }
      getStats() { return new Promise(() => {}); }
      close() {}
    });
    const envelope = (value: unknown, status = 200) =>
      new TextEncoder().encode(JSON.stringify({ status, headers: [] }) + "\n" + JSON.stringify(value));
    const requests: number[] = [];
    const host = wireMux(control.b, (id, bytes) => {
      if (!decodeBinaryUpload(bytes) && JSON.parse(new TextDecoder().decode(bytes)).command === "direct_capabilities") {
        host.send(id, envelope({ v: 2, bulk: true, upload: true }, version === 2 ? 200 : 400));
        if (version === 2) host.enableV2();
      } else requests.push(id);
    });
    const files = wireMux(bulk.b, id => requests.push(id));
    files.enableV2();
    connectDirect(key);
    await vi.waitFor(() => expect(control.a.onopen).toBeTypeOf("function"));
    control.a.onopen?.(new Event("open"));
    await vi.waitFor(() => expect(directCanBinaryUpload()).toBe(version === 2));
    return { bulk: bulk.a, host, files, requests, envelope };
  }

  it.each([1, 2] as const)("文件通道不可用时，v%i 控制通道可收回历史、文件和上传结果", async version => {
    const { host, requests, envelope } = await openPair(version);
    const signal = AbortSignal.timeout(1000);
    const replies = Promise.all([
      directRequest({ kind: "rpc", command: "get_chat_history", body: '{"offset":0}' }, signal),
      directRequest({ kind: "file", path: "a" }, signal),
      version === 2 ? directUpload("a.png", new Uint8Array([1]), signal)
        : directRequest({ kind: "rpc", command: "save_pasted_attachment", body: "{}" }, signal),
    ]);
    await vi.waitFor(() => expect(requests).toHaveLength(3));
    for (const id of requests) host.send(id, envelope("ok"));
    expect((await replies).map(r => r.status)).toEqual([200, 200, 200]);
  });

  it("文件通道开关只影响发到该通道的请求，控制通道上在途的文件仍能收到回复", async () => {
    const { bulk, host, files, requests, envelope } = await openPair(2);
    const signal = AbortSignal.timeout(1000);
    const first = directRequest({ kind: "file" }, signal);
    await vi.waitFor(() => expect(requests).toHaveLength(1));
    bulk.onopen?.(new Event("open"));
    const second = directRequest({ kind: "file" }, signal);
    await vi.waitFor(() => expect(requests).toHaveLength(2));
    const settled = Promise.allSettled([first, second]);
    files.send(requests[0], envelope("wrong channel", 404));
    bulk.onclose?.(new Event("close"));
    host.send(requests[0], envelope("ok"));
    expect(await settled).toMatchObject([
      { status: "fulfilled", value: { status: 200 } },
      { status: "rejected", reason: new Error("remote/unreachable") },
    ]);
  });
});
