import { afterEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { mapDirectPort } from "./portMapping";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
afterEach(() => vi.resetAllMocks());
const offer = "a=ice-ufrag:guest\r\na=ice-pwd:abcdefghijklmnopqrstuvwxyz\r\n";
const answer = "v=0\r\na=ice-ufrag:host\r\na=ice-pwd:zyxwvutsrqponmlkjihgfedcba\r\na=end-of-candidates\r\n";
const route = { local: "192.168.1.12", internal: 52345, external: 58111, address: "203.0.113.18", handle: "test" };

it("电脑只给手机额外发送网关分配的公网地址，断开时释放一次", async () => {
  vi.mocked(invoke).mockResolvedValue(route);
  const peer = { addIceCandidate: vi.fn(async () => {}) } as unknown as RTCPeerConnection;
  const mapping = await mapDirectPort(peer, "key", offer, answer);
  expect(mapping?.answer).toContain("203.0.113.18 58111 typ srflx");
  expect(mapping?.answer).not.toContain(route.local);
  expect(mapping?.answer.endsWith("a=end-of-candidates\r\n")).toBe(true);
  expect(peer.addIceCandidate).toHaveBeenCalledWith(expect.objectContaining({ candidate: expect.stringContaining("192.168.1.12 52345 typ host") }));
  mapping?.close();
  mapping?.close();
  expect(invoke).toHaveBeenCalledTimes(2);
  expect(invoke).toHaveBeenLastCalledWith("direct_port_close", { handle: "test" });
});

it("网关不可用或本地候选被拒绝时，原连接仍能继续", async () => {
  const peer = { addIceCandidate: vi.fn().mockRejectedValue(new Error("closed")) } as unknown as RTCPeerConnection;
  vi.mocked(invoke).mockResolvedValueOnce(null).mockResolvedValueOnce(route).mockResolvedValue(undefined);
  expect(await mapDirectPort(peer, "key", offer, answer)).toBeNull();
  expect(await mapDirectPort(peer, "key", offer, answer)).toBeNull();
  expect(invoke).toHaveBeenLastCalledWith("direct_port_close", { handle: "test" });
});
