import { describe, expect, it } from "vitest";
import { conclusionBody } from "./SubagentBlock";

describe("子任务结论去掉机器字段", () => {
  it("kimi 回执开头的 agent_id…[summary] 头去掉", () => {
    const raw = ["agent_id: agent-0", "actual_subagent_type: explore", "status: completed", "stop_reason: completed", "", "[summary]", "## 结论", "不建议判定完成。"].join("\n");
    // 头和 [summary] 之间隔空行、不隔空行都要认。
    const tight = ["agent_id: agent-0", "status: completed", "[summary]", "## 结论", "不建议判定完成。"].join("\n");
    expect(conclusionBody(tight)).toBe("## 结论\n不建议判定完成。");
    expect(conclusionBody(raw)).toBe("## 结论\n不建议判定完成。");
  });

  it("claude 回执末尾的 agentId 行和 usage 块去掉", () => {
    const raw = ["结论正文", "", "agentId: abc123 (use SendMessage to continue)", "<usage>total_tokens: 100", "tool_uses: 3</usage>"].join("\n");
    expect(conclusionBody(raw)).toBe("结论正文");
  });

  it("正文里提到这些字样（不在行首或不在头尾）不误删", () => {
    const raw = "回执里会带 agent_id: 和 [summary] 字样，\n这里只是在讲协议。";
    expect(conclusionBody(raw)).toBe(raw);
  });
});
