import { describe, expect, it } from "vitest";
import { hasNoDeadline } from "./requestCard";

describe("审批卡时限", () => {
  it("对话界面宿主的审批与提问不设时限，hook 审批照旧", () => {
    expect(hasNoDeadline("acp-12-toolu_1-1700000000000")).toBe(true);
    expect(hasNoDeadline("chat-q-12-toolu_2-1700000000000")).toBe(true);
    expect(hasNoDeadline("b1f0c2d4-hook-request")).toBe(false);
  });
});
