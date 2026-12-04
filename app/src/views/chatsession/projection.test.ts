import { describe, expect, it } from "vitest";
import type { JournalItem } from "../../generated/contracts/JournalItem";
import { journalAdmits, lastTextIndex, pendingRequests, projectTurns, turnCopyText, turnDurationMs } from "./projection";

let ord = 0;
const item = (id: string, body: JournalItem["body"], turnId: string | null = "t1", at = 0): JournalItem => {
  ord += 1;
  return { id, ord, seq: ord, createdAt: at, updatedAt: at, body, ...(turnId ? { turnId } : {}) };
};
const user = (id: string, text: string, turnId: string | null = "t1") => item(id, { kind: "message", role: "user", text }, turnId);
const reply = (id: string, text: string, turnId: string | null = "t1") => item(id, { kind: "message", role: "assistant", text }, turnId);
const tool = (id: string, turnId: string | null = "t1") =>
  item(id, { kind: "tool_call", name: "Bash", title: "ls", state: "completed" } as never, turnId);
const turn = (turnId: string, state: "running" | "completed", startedAt = 1, completedAt?: number) =>
  item(`turn:${turnId}`, { kind: "turn", turnId, state, startedAt, ...(completedAt ? { completedAt } : {}) }, turnId);

describe("对话时间线投影", () => {
  it("按回合归组，回合里相邻的工具归成一段过程，正文单独成段", () => {
    const turns = projectTurns([
      turn("t1", "completed", 10, 70),
      user("u1", "跑一下"),
      tool("c1"),
      tool("c2"),
      reply("a1", "好了"),
    ]);
    expect(turns).toHaveLength(1);
    expect(turns[0].running).toBe(false);
    expect(turns[0].segments.map((s) => s.kind)).toEqual(["user", "process", "text"]);
    expect(turns[0].segments[1].kind === "process" && turns[0].segments[1].items.map((i) => i.id)).toEqual(["c1", "c2"]);
    expect(lastTextIndex(turns[0].segments)).toBe(2);
    expect(turnDurationMs(turns[0])).toBe(60);
    expect(turnCopyText(turns[0])).toBe("好了");
  });

  it("插话：同一回合里的第二句用户消息留在本回合，在跑的回合标 running", () => {
    const turns = projectTurns([turn("t1", "running"), user("u1", "先做 A"), tool("c1"), user("u2", "再做 B"), reply("a1", "在做")]);
    expect(turns).toHaveLength(1);
    expect(turns[0].running).toBe(true);
    expect(turns[0].segments.map((s) => s.kind)).toEqual(["user", "process", "user", "text"]);
  });

  it("导入的旧条目没有回合：按用户消息切开", () => {
    const turns = projectTurns([user("u1", "一", null), reply("a1", "答一", null), user("u2", "二", null), tool("c1", null), reply("a2", "答二", null)]);
    expect(turns.map((t) => t.items.map((i) => i.id))).toEqual([["u1", "a1"], ["u2", "c1", "a2"]]);
  });

  it("空正文不成段；请求、计划、提示行各自成段；等待中的请求单独列出", () => {
    const pending = item("request:r1", { kind: "request", requestId: "r1", requestKind: "approval", toolName: "Bash", title: "rm", input: "{}", state: "pending" });
    const turns = projectTurns([
      turn("t1", "running"),
      reply("a0", "  "),
      item("p1", { kind: "status", presentation: "plan", text: "1. 改" }),
      pending,
      item("e1", { kind: "status", presentation: "error", text: "炸了" }),
    ]);
    expect(turns[0].segments.map((s) => s.kind)).toEqual(["plan", "request", "notice"]);
    expect(pendingRequests([pending]).map((i) => i.id)).toEqual(["request:r1"]);
  });

  it("只有回合行、还没内容的在跑回合也保留（显示进行中）；结束了的空回合不画", () => {
    expect(projectTurns([turn("t1", "running")])).toHaveLength(1);
    expect(projectTurns([turn("t0", "completed")])).toHaveLength(0);
  });

  it("等待卡出不出看日志：答过/撤回就收；日志里还没有这条时照活请求出（写库失败也不卡死）", () => {
    const req = (state: "pending" | "resolved" | "cancelled") =>
      item("request:r1", { kind: "request", requestId: "r1", requestKind: "approval", toolName: "Bash", title: "rm", input: "{}", state });
    expect(journalAdmits([req("pending")], "r1")).toBe(true);
    expect(journalAdmits([req("resolved")], "r1")).toBe(false);
    expect(journalAdmits([req("cancelled")], "r1")).toBe(false);
    expect(journalAdmits([req("pending")], "r2")).toBe(true);
    expect(journalAdmits([], "r1")).toBe(true);
    expect(journalAdmits(null, "r1")).toBe(true);
  });
});
