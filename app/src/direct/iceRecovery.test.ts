import { afterEach, expect, it, vi } from "vitest";
import { connectDirect, directDiagnostic, directFailure, directStatus, disconnectDirect, loadRelay, saveRelay } from "./client";
import { openSignal, sealSignal, signalKeys } from "./pairing";
import { hostDirect } from "./host";

const key = "ab".repeat(32);
const v4 = "candidate:1 1 udp 9 203.0.113.9 12000 typ srflx raddr 0.0.0.0 rport 0";
const v6 = "candidate:2 1 udp 8 2001:db8::1 13000 typ srflx raddr :: rport 0";
const relay = "candidate:3 1 udp 7 203.0.113.8 14000 typ relay raddr 0.0.0.0 rport 0";
const sdp = (lines: string[]) => "v=0\r\n" + lines.map(line => "a=" + line + "\r\n").join("");
const turn = { urls: ["turn:203.0.113.8:3478"], username: "3000000000:meowo", credential: "c" };

class Peer {
  static all: Peer[] = [];
  channel = { onopen: () => {}, send: vi.fn(), bufferedAmount: 0, readyState: "open" };
  iceGatheringState = "complete";
  connectionState = "connecting";
  iceConnectionState = "checking";
  onconnectionstatechange = () => {};
  oniceconnectionstatechange = () => {};
  onicecandidate: ((event: { candidate: { candidate: string } }) => void) | null = null;
  localDescription = { sdp: sdp([v4, v6]) };
  constructor(public config: RTCConfiguration) { Peer.all.push(this); }
  createDataChannel() { return this.channel; }
  createOffer() { return { type: "offer" }; }
  createAnswer() { return { type: "answer" }; }
  setLocalDescription() {}
  setRemoteDescription = vi.fn();
  addIceCandidate = vi.fn();
  close = vi.fn();
  getStats() { return Promise.resolve(new Map()); }
  fail() {
    this.connectionState = "failed";
    this.onconnectionstatechange();
  }
}

class Socket {
  static all: Socket[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: string }) => void) | null = null;
  send = vi.fn<(message: string) => void>();
  close = vi.fn();
  constructor(public url: string) { Socket.all.push(this); }
}

afterEach(() => {
  disconnectDirect();
  localStorage.clear();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  Peer.all = [];
  Socket.all = [];
});

async function setup() {
  vi.useFakeTimers();
  vi.stubGlobal("WebSocket", Socket);
  vi.stubGlobal("RTCPeerConnection", Peer);
  const keys = await signalKeys(key);
  saveRelay(keys.room, []);
  return keys;
}

async function start(answer = sdp([v4])) {
  const keys = await setup();
  connectDirect(key);
  await vi.waitFor(() => expect(Peer.all).toHaveLength(1));
  const ws = Socket.all[0];
  const id = ws.url.slice(-32);
  ws.onopen?.();
  await vi.waitFor(() => expect(ws.send).toHaveBeenCalledTimes(2));
  ws.onmessage?.({ data: id + await sealSignal(keys, "answer:" + id, answer) });
  await vi.waitFor(() => expect(Peer.all[0].addIceCandidate).toHaveBeenCalledOnce());
  return { first: Peer.all[0], keys };
}

it("手机双栈、电脑只有 IPv4 时，ICE 卡住会另发一次邀请，先连上的通道独占请求", async () => {
  const { first, keys } = await start();
  await vi.advanceTimersByTimeAsync(3000);
  await vi.waitFor(() => expect(Socket.all).toHaveLength(4));
  const ws = Socket.all[2];
  const id = ws.url.slice(-32);
  expect(id).not.toBe(Socket.all[0].url.slice(-32));
  ws.onopen?.();
  await vi.waitFor(() => expect(ws.send).toHaveBeenCalledOnce());
  ws.onmessage?.({ data: id + "~" + await sealSignal(keys, "relay:" + id, JSON.stringify({ iceServers: [turn] })) });
  await vi.waitFor(() => expect(ws.send).toHaveBeenCalledTimes(2));
  expect(await openSignal(keys, "offer:" + id, ws.send.mock.calls[1][0].slice(32))).toContain("a=x-meowo-ice-retry:1");
  const second = Peer.all[1];
  expect(second.config.iceServers).toContainEqual(turn);
  expect(first.close).not.toHaveBeenCalled();
  ws.onmessage?.({ data: id + await sealSignal(keys, "answer:" + id, sdp([v4, v6])) });
  await vi.waitFor(() => expect(second.addIceCandidate).toHaveBeenCalledTimes(2));
  second.channel.onopen();
  expect(directStatus()).toBe("connected");
  expect(first.close).toHaveBeenCalledOnce();
  first.channel.onopen();
  first.fail();
  await vi.advanceTimersByTimeAsync(25000);
  expect(directStatus()).toBe("connected");
  expect(first.channel.send).not.toHaveBeenCalled();
  expect(second.channel.send).toHaveBeenCalled();
  expect(second.close).not.toHaveBeenCalled();
});

it("原连接先打通时取消补试，补试超时不能影响已连接的手机或覆盖新凭据", async () => {
  const { first, keys } = await start();
  await vi.advanceTimersByTimeAsync(3000);
  await vi.waitFor(() => expect(Socket.all).toHaveLength(4));
  Socket.all[2].onopen?.();
  await vi.waitFor(() => expect(Socket.all[2].send).toHaveBeenCalledOnce());
  first.channel.onopen();
  saveRelay(keys.room, [turn]);
  expect(Socket.all[2].close).toHaveBeenCalled();
  expect(Socket.all[3].close).toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(25000);
  expect(directStatus()).toBe("connected");
  expect(Peer.all).toHaveLength(1);
  expect(loadRelay(keys.room)).toEqual([turn]);
});

it("手机没有缓存中转时，电脑提供的中转地址也计入诊断", async () => {
  const { first } = await start(sdp([relay]));
  first.fail();
  await vi.advanceTimersByTimeAsync(25000);
  expect(directDiagnostic()?.relay).toBe(true);
});

it("电脑和手机都没拿到中转地址时，不把缓存的凭据当成可用地址", async () => {
  const keys = await setup();
  saveRelay(keys.room, [turn]);
  connectDirect(key, false);
  await vi.waitFor(() => expect(Peer.all).toHaveLength(1));
  const ws = Socket.all[0];
  const id = ws.url.slice(-32);
  ws.onopen?.();
  await vi.waitFor(() => expect(ws.send).toHaveBeenCalledTimes(2));
  ws.onmessage?.({ data: id + await sealSignal(keys, "answer:" + id, sdp([v4])) });
  await vi.waitFor(() => expect(Peer.all[0].addIceCandidate).toHaveBeenCalledOnce());
  Peer.all[0].fail();
  expect(directDiagnostic()?.relay).toBe(false);
});

it("ICE 提前失败会立即补试，两次都失败才显示错误，保留已收到的电脑诊断", async () => {
  const { first } = await start();
  first.fail();
  expect(directStatus()).toBe("connecting");
  await vi.waitFor(() => expect(Socket.all).toHaveLength(4));
  await vi.advanceTimersByTimeAsync(25000);
  expect(directStatus()).toBe("failed");
  expect(directFailure()).toBe("directFailed");
  expect(directDiagnostic()).toMatchObject({ phase: "ICE", desktop: { ipv4: 1, ipv6: 0 }, accepted: 1 });
  await vi.advanceTimersByTimeAsync(30000);
  expect(Peer.all.length).toBeLessThanOrEqual(2);
});

it("正常握手无需补试，主动断开后也不再发出邀请", async () => {
  const { first } = await start();
  first.iceConnectionState = "connected";
  first.oniceconnectionstatechange();
  await vi.advanceTimersByTimeAsync(4000);
  expect(Socket.all).toHaveLength(2);
  disconnectDirect();
  await vi.advanceTimersByTimeAsync(30000);
  expect(directStatus()).toBe("empty");
  expect(Socket.all).toHaveLength(2);
});

it.each([["IPv6", v6, null], ["TURN", relay, turn]] as const)("电脑在补试时保留超过 600 毫秒才返回的 %s 地址", async (_, late, server) => {
  const keys = await setup();
  const stop = hostDirect({ origin: "https://example.org", key }, async () => new ArrayBuffer(0), () => {}, async () => server);
  try {
    await vi.waitFor(() => expect(Socket.all).toHaveLength(1));
    const ws = Socket.all[0];
    const id = "a".repeat(32);
    const offer = sdp([v4, v6, "x-meowo-ice-retry:1"]);
    vi.spyOn(Peer.prototype, "setLocalDescription").mockImplementationOnce(function (this: Peer) {
      this.iceGatheringState = "gathering";
      this.localDescription = { sdp: sdp([v4]) };
      this.onicecandidate?.({ candidate: { candidate: v4 } });
    });
    ws.onmessage?.({ data: id + await sealSignal(keys, "offer:" + id, offer) });
    await vi.waitFor(() => expect(Peer.all[0]?.iceGatheringState).toBe("gathering"));
    await vi.advanceTimersByTimeAsync(1200);
    Peer.all[0].onicecandidate?.({ candidate: { candidate: late } });
    await vi.advanceTimersByTimeAsync(2000);
    await vi.waitFor(() => expect(ws.send).toHaveBeenCalledOnce());
    expect(await openSignal(keys, "answer:" + id, ws.send.mock.calls[0][0].slice(32))).toContain(late);
  } finally {
    stop();
    vi.restoreAllMocks();
  }
});
