import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { resetFoldMemory } from "./foldMemory";
import { TurnFold } from "./TurnFold";
import type { ProcessStep } from "./toolSteps";
import type { ToolKind } from "./ToolIcon";

afterEach(() => { cleanup(); resetFoldMemory(); });

let seq = 0;
function step(name: string, kind: ToolKind = "other", done = true): ProcessStep {
  const id = `t${(seq += 1)}`;
  return {
    kind: "tool", id,
    call: { id, timestamp: null, name, kind, summary: "" },
    result: done ? { id: `${id}:r`, timestamp: null, tool_use_id: id, text: "ok", is_error: false } : undefined,
  };
}

describe("折叠摘要按浏览器、集成分句", () => {
  it("完成态：浏览器与第三方 MCP 各自成句，不再并进「工具调用」", () => {
    const steps = [step("mcp__meowo__browser_open"), step("mcp__meowo__browser_click"), step("mcp__kimi-cu__click"), step("Bash", "run"), step("KillShell")];
    const view = render(<TurnFold id="f1" steps={steps} durationMs={null}>{null}</TurnFold>);
    expect(view.container.querySelector(".turn-fold-summary")?.textContent).toBe("用了 2 次浏览器 · 调用了 1 次集成 · 已运行 1 条命令 · 执行了 1 次工具调用");
  });

  it("在跑时的组头同样分开计数", () => {
    const steps = [step("mcp__meowo__browser_open"), step("mcp__linear__list_issues", "other", false)];
    const view = render(<TurnFold id="f2" steps={steps} durationMs={null} activity="running">{null}</TurnFold>);
    expect(view.container.querySelector(".turn-fold-sentence")?.textContent).toBe("正在调用 1 次集成");
    const done = [step("mcp__meowo__browser_open"), step("mcp__linear__list_issues")];
    view.rerender(<TurnFold id="f2" steps={done} durationMs={null} activity="running">{null}</TurnFold>);
    expect(view.container.querySelector(".turn-fold-sentence")).toBeNull();
    expect(view.container.textContent).toContain("用了 1 次浏览器 · 调用了 1 次集成");
  });
});
