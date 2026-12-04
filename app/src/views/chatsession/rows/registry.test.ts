import { describe, expect, it } from "vitest";
import type { JournalItem } from "../../../generated/contracts/JournalItem";
import { chatRows } from ".";
import { RowRegistry, rowKindOf } from "./registry";

const item = (body: JournalItem["body"]): JournalItem => ({ id: "x", ord: 1, seq: 1, createdAt: 0, updatedAt: 0, body });

describe("对话时间线行注册表", () => {
  it("行种类：消息按角色、提示行按 presentation，其余是条目种类", () => {
    expect(rowKindOf(item({ kind: "message", role: "reasoning", text: "想" }))).toBe("message:reasoning");
    expect(rowKindOf(item({ kind: "status", presentation: "retry", text: "" }))).toBe("status:retry");
    expect(rowKindOf(item({ kind: "diff", path: "a", files: [], state: "completed" } as never))).toBe("diff");
  });

  it("先找细种类，再找条目种类，都没有返回 null", () => {
    const A = () => null;
    const B = () => null;
    const rows = new RowRegistry().register("status", A).register("status:error", B);
    expect(rows.resolve(item({ kind: "status", presentation: "error", text: "" }))).toBe(B);
    expect(rows.resolve(item({ kind: "status", presentation: "retry", text: "" }))).toBe(A);
    expect(rows.resolve(item({ kind: "message", role: "user", text: "" }))).toBeNull();
  });

  it("对话页六种条目都有行：消息、思考、工具与改动、提示行、计划、请求", () => {
    expect(chatRows.resolve(item({ kind: "message", role: "user", text: "嗨" }))).not.toBeNull();
    expect(chatRows.resolve(item({ kind: "message", role: "assistant", text: "嗨" }))).not.toBeNull();
    expect(chatRows.resolve(item({ kind: "tool_call", name: "Bash", title: "ls", state: "completed" } as never))).not.toBeNull();
    expect(chatRows.resolve(item({ kind: "message", role: "reasoning", text: "想" }))).not.toBeNull();
    expect(chatRows.resolve(item({ kind: "request", requestId: "r", requestKind: "approval", toolName: "Bash", title: "", input: "{}", state: "resolved" }))).not.toBeNull();
    expect(chatRows.resolve(item({ kind: "status", presentation: "plan", text: "1" }))).not.toBe(chatRows.resolve(item({ kind: "status", presentation: "retry", text: "" })));
  });
});
