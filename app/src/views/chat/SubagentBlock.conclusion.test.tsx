import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ChatItem } from "../../api";
import { collectSubagentReceipts } from "../../chat/reducer";
import { resetFoldMemory } from "./foldMemory";
import { SubagentBlock } from "./SubagentBlock";
import { TurnLiveContext } from "./toolState";
import type { ToolCall } from "./toolSteps";

// 展开拉侧车流的接口：这里只看结论段，不关心过程。
vi.mock("../../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../api")>()),
  getSubagentTranscript: vi.fn(() => Promise.resolve([])),
}));

afterEach(() => { cleanup(); resetFoldMemory(); });

const call: ToolCall = {
  id: "toolu_a", timestamp: "2026-12-05T01:00:00Z", name: "Agent", kind: "agent", summary: "查误报",
  subagent: { description: "查误报", agent_type: "general-purpose", count: 1 },
};

const result = (id: string, text: string, subagent: { running: number; completed: number; failed: number; task_id?: string; interrupted?: boolean }): ChatItem => ({
  type: "tool_result", id, timestamp: "2026-12-05T01:02:00Z", tool_use_id: subagent.task_id && id !== "r1" ? `toolu_${id}` : "toolu_a", text, is_error: false, subagent,
});

describe("子任务结论", () => {
  it("结论取归到委派名下的最后一条不在跑的回执：启动回执不算，续上后旧结论作废", () => {
    const launch = result("r1", "Async agent launched", { running: 1, completed: 0, failed: 0, task_id: "a1" });
    const note = result("r2", "报告另行送达", { running: 0, completed: 1, failed: 0, task_id: "a1" });
    const report = result("r3", "## 结论\n误报来自缓存", { running: 0, completed: 1, failed: 0, task_id: "a1" });
    expect(collectSubagentReceipts([launch]).conclusions.has("toolu_a")).toBe(false);
    expect(collectSubagentReceipts([launch, note, report]).conclusions.get("toolu_a")).toBe("## 结论\n误报来自缓存");
    const resumed = result("r4", "continued", { running: 1, completed: 0, failed: 0, task_id: "a1" });
    expect(collectSubagentReceipts([launch, report, resumed]).conclusions.has("toolu_a")).toBe(false);
    const stopped = result("r5", "stopped", { running: 0, completed: 0, failed: 0, task_id: "a1", interrupted: true });
    expect(collectSubagentReceipts([launch, stopped]).conclusions.has("toolu_a")).toBe(false);
  });

  it("已结束：展开区最上面先用 Markdown 显示结论，下面是过程", () => {
    const view = render(
      <SubagentBlock sessionId={7} item={call} outcome={{ running: 0, completed: 1, failed: 0 }} settled finishedAt="2026-12-05T01:02:00Z"
        conclusion={"## 结论\n误报来自**缓存**"} />,
    );
    const body = view.container.querySelector(".chat-subagent-body")!;
    const conclusion = body.querySelector("[data-testid=subagent-conclusion]")!;
    expect(body.firstElementChild).toBe(conclusion);
    expect(conclusion.querySelector("h2")?.textContent).toBe("结论");
    expect(conclusion.querySelector("strong")?.textContent).toBe("缓存");
    expect(body.querySelector(".chat-subagent-conclusion ~ .chat-subagent-section")?.textContent).toBe("过程");
  });

  it("在跑、被叫停、正文为空时不显示结论段", () => {
    const running = render(
      <TurnLiveContext.Provider value="running">
        <SubagentBlock sessionId={7} item={call} outcome={null} settled={false} conclusion="旧结论" />
      </TurnLiveContext.Provider>,
    );
    expect(running.container.querySelector(".chat-subagent-conclusion")).toBeNull();
    running.unmount();
    const stopped = render(<SubagentBlock sessionId={7} item={call} outcome={{ running: 0, completed: 0, failed: 0, interrupted: true }} settled conclusion="stopped" />);
    expect(stopped.container.querySelector(".chat-subagent-conclusion")).toBeNull();
    stopped.unmount();
    const blank = render(<SubagentBlock sessionId={7} item={call} outcome={{ running: 0, completed: 1, failed: 0 }} settled conclusion={"  \n"} />);
    expect(blank.container.querySelector(".chat-subagent-conclusion")).toBeNull();
    expect(blank.container.querySelector(".chat-subagent-section")).toBeNull();
  });
});
