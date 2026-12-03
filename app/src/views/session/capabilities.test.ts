import { describe, expect, it } from "vitest";
import { sessionCapabilities } from "./capabilities";

const facts = (over: Partial<{ acp: boolean; chatSession: boolean; chatMidTurnInput: boolean; acpFork: boolean }> = {}) =>
  ({ acp: false, chatSession: false, chatMidTurnInput: false, acpFork: false, ...over });

describe("会话能力", () => {
  it("终端会话有终端进程；宿主驱动的对话会话（ACP 或 Claude/Codex 对话）没有", () => {
    expect(sessionCapabilities(facts()).terminal).toBe(true);
    expect(sessionCapabilities(facts({ acp: true })).terminal).toBe(false);
    expect(sessionCapabilities(facts({ chatSession: true })).terminal).toBe(false);
  });
  it("对话会话的设置、发送、斜杠目录由宿主管，终端会话经 CLI", () => {
    const term = sessionCapabilities(facts());
    const chat = sessionCapabilities(facts({ acp: true }));
    expect([term.settingsViaHost, term.hostSend, term.agentSlashCatalog]).toEqual([false, false, false]);
    expect([chat.settingsViaHost, chat.hostSend, chat.agentSlashCatalog]).toEqual([true, true, true]);
  });
  it("回合中途接不住话的对话会话才排队", () => {
    expect(sessionCapabilities(facts({ acp: true })).queuesMidTurn).toBe(true);
    expect(sessionCapabilities(facts({ chatSession: true, chatMidTurnInput: true })).queuesMidTurn).toBe(false);
    expect(sessionCapabilities(facts()).queuesMidTurn).toBe(false);
  });
  it("分叉：对话会话按宿主报的，终端会话按插件的分叉命令", () => {
    expect(sessionCapabilities(facts({ acp: true, acpFork: true })).fork).toBe(true);
    expect(sessionCapabilities(facts({ acp: true }), { fork: { command: "/fork" } } as never).fork).toBe(false);
    expect(sessionCapabilities(facts(), { fork: { command: "/fork" } } as never).fork).toBe(true);
    expect(sessionCapabilities(facts(), null).fork).toBe(false);
  });
  it("历史还没取到时按终端会话算", () => {
    expect(sessionCapabilities(null).terminal).toBe(true);
  });
});
