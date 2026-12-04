import { describe, expect, it } from "vitest";
import { agentSurface, globalSurface, withAgentSurface } from "./sessionSurface";

describe("新建会话的打开方式（对话 / CLI）", () => {
  it("老设置没有全局默认：默认对话；不支持对话的那家永远是 CLI", () => {
    expect(globalSurface(null)).toBe("chat");
    expect(agentSurface({ agent_ui: {}, agent_default_ui: undefined as unknown as string }, "claude", true)).toBe("chat");
    expect(agentSurface({ agent_ui: { claude: "chat" }, agent_default_ui: "chat" }, "claude", false)).toBe("terminal");
  });

  it("这家单独选的压过全局默认，认不出的值当没选", () => {
    const settings = { agent_ui: { codex: "terminal", kimi: "bogus" }, agent_default_ui: "chat" };
    expect(agentSurface(settings, "codex", true)).toBe("terminal");
    expect(agentSurface(settings, "kimi", true)).toBe("chat");
    expect(agentSurface({ ...settings, agent_default_ui: "terminal" }, "kimi", true)).toBe("terminal");
  });

  it("选的和全局默认一样就去掉这家的键，之后跟着全局默认变", () => {
    const settings = { agent_ui: { codex: "terminal" }, agent_default_ui: "chat" };
    expect(withAgentSurface(settings, "codex", "chat")).toEqual({});
    expect(withAgentSurface(settings, "kimi", "terminal")).toEqual({ codex: "terminal", kimi: "terminal" });
  });
});
