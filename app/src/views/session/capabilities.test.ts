import { describe, expect, it } from "vitest";
import { sessionCapabilities } from "./capabilities";

describe("会话能力", () => {
  it("终端会话有终端进程；宿主驱动的对话会话（ACP 或 Claude/Codex 对话）没有", () => {
    expect(sessionCapabilities({ acp: false, chatSession: false }).terminal).toBe(true);
    expect(sessionCapabilities({ acp: true, chatSession: false }).terminal).toBe(false);
    expect(sessionCapabilities({ acp: false, chatSession: true }).terminal).toBe(false);
  });
  it("对话会话的设置由宿主切，终端会话经 CLI", () => {
    expect(sessionCapabilities({ acp: false, chatSession: false }).settingsViaHost).toBe(false);
    expect(sessionCapabilities({ acp: true, chatSession: false }).settingsViaHost).toBe(true);
  });
  it("历史还没取到时按终端会话算", () => {
    expect(sessionCapabilities(null).terminal).toBe(true);
  });
});
