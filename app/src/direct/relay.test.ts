import { afterEach, expect, it, vi } from "vitest";
import { loadRelay, relayServers, saveRelay, waitForRelay } from "./client";
import { hostDirect } from "./host";
import { openSignal, sealSignal, signalKeys } from "./pairing";

const turn = { urls: ["turn:203.0.113.5:3478?transport=udp", "turn:203.0.113.5:3478?transport=tcp"], username: "", credential: "c" };
afterEach(() => {
  localStorage.clear();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("只接受电脑发来的 TURN 中转，丢弃其他地址和缺凭据的条目", () => {
  const text = JSON.stringify({ iceServers: [
    { ...turn, username: "1:meowo" },
    { urls: ["stun:evil.example:3478"], username: "u", credential: "c" },
    { urls: ["turn:a:1"], credential: "c" },
  ] });
  expect(relayServers(text)).toEqual([{ ...turn, username: "1:meowo" }]);
  expect(relayServers("{}")).toEqual([]);
});

it("中转凭据按配对缓存，提前十分钟作废；电脑没配中转时只记一小时", () => {
  vi.useFakeTimers();
  vi.setSystemTime(1_700_000_000_000);
  const server = { ...turn, username: `${1_700_000_000 + 3600}:meowo` };
  saveRelay("room-a", [server]);
  expect(loadRelay("room-a")).toEqual([server]);
  expect(loadRelay("room-b")).toBeNull();
  vi.setSystemTime(1_700_000_000_000 + 3000_000);
  expect(loadRelay("room-a")).toBeNull();
  saveRelay("room-a", []);
  expect(loadRelay("room-a")).toEqual([]);
  vi.setSystemTime(1_700_000_000_000 + 3000_000 + 3600_000);
  expect(loadRelay("room-a")).toBeNull();
});

it("电脑及时回了中转，等待超时后也不会把缓存改成没有中转", async () => {
  vi.useFakeTimers();
  const server = { ...turn, username: `${Math.floor(Date.now() / 1000) + 3600}:meowo` };
  const reply = Promise.resolve([server]).then(servers => {
    saveRelay("room-a", servers);
    return servers;
  });
  await expect(waitForRelay("room-a", reply)).resolves.toEqual([server]);
  await vi.advanceTimersByTimeAsync(2000);
  expect(loadRelay("room-a")).toEqual([server]);
});

it("电脑一直不回时按没有中转处理，并记住这个结果", async () => {
  vi.useFakeTimers();
  const result = waitForRelay("room-a", new Promise(() => {}));
  await vi.advanceTimersByTimeAsync(1500);
  await expect(result).resolves.toEqual([]);
  expect(loadRelay("room-a")).toEqual([]);
});

class FakeSocket {
  static last: FakeSocket;
  readyState = 1;
  sent: string[] = [];
  onopen?: () => void;
  onmessage?: (event: { data: string }) => void;
  onclose?: (event: { reason: string }) => void;
  constructor(public url: string) { FakeSocket.last = this; }
  send(data: string) { this.sent.push(data); }
  close() {}
}

it("电脑只把中转凭据发给能解开问询的配对手机", async () => {
  vi.stubGlobal("WebSocket", Object.assign(FakeSocket, { OPEN: 1 }));
  const key = "ab".repeat(32);
  const keys = await signalKeys(key);
  const server = { ...turn, username: "9:meowo" };
  const stop = hostDirect({ origin: "https://p2p.meowo.io", key }, async () => new ArrayBuffer(0), () => {}, async () => server);
  await vi.waitFor(() => expect(FakeSocket.last).toBeDefined());
  const ws = FakeSocket.last;
  const id = "0".repeat(32);
  ws.onmessage?.({ data: id + "~" + await sealSignal(await signalKeys("cd".repeat(32)), "hello:" + id, "relay") });
  ws.onmessage?.({ data: id + "~" + await sealSignal(keys, "hello:" + id, "relay") });
  await vi.waitFor(() => expect(ws.sent).toHaveLength(1));
  expect(ws.sent[0].slice(0, 33)).toBe(id + "~");
  expect(JSON.parse(await openSignal(keys, "relay:" + id, ws.sent[0].slice(33)))).toEqual({ iceServers: [server] });
  stop();
});
