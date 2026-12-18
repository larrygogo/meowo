// @vitest-environment node
import { describe, expect, it } from "vitest";
import { openSignal, sealSignal, signalKeys, directKeyFromLink } from "./pairing";

describe("直连配对", () => {
  const key = "ab".repeat(32);
  const origin = "https://meowo.example.workers.dev";

  it("只接受当前部署的配对码，拒绝普通手机桥凭据", () => {
    expect(directKeyFromLink(origin + "/#direct=" + key, origin)).toBe(key);
    expect(directKeyFromLink(origin + "/#direct=" + key, "https://other.example.workers.dev")).toBeNull();
    expect(directKeyFromLink(origin + "/#token=" + key, origin)).toBeNull();
    expect(directKeyFromLink(origin + "/#direct=abc", origin)).toBeNull();
  });

  it("协商服务只得到房间摘要和密文，其他会话不能复用应答", async () => {
    const keys = await signalKeys(key);
    const second = await signalKeys("cd".repeat(32));
    expect(keys.room).not.toBe(key);
    const first = await sealSignal(keys, "answer:1", "private SDP");
    expect(first).not.toContain("private SDP");
    expect(await openSignal(keys, "answer:1", first)).toBe("private SDP");
    await expect(openSignal(keys, "answer:2", first)).rejects.toThrow();
    await expect(openSignal(keys, "offer:1", first)).rejects.toThrow();
    await expect(openSignal(second, "answer:1", first)).rejects.toThrow();
  });
});
