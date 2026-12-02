import { describe, expect, it } from "vitest";
import type { JournalBatch } from "../generated/contracts/JournalBatch";
import type { JournalItem } from "../generated/contracts/JournalItem";
import { JournalTimeline, journalToChatItems } from "./journal";

const msg = (id: string, ord: number, seq: number, text: string, role: "user" | "assistant" = "assistant"): JournalItem => ({
  id, ord, seq, createdAt: 0, updatedAt: 0, body: { kind: "message", role, text },
});
const batch = (from: number, cursor: number, items: JournalItem[], reset = false): JournalBatch => ({ sessionId: 7, from, cursor, items, reset });

describe("JournalTimeline", () => {
  it("同一条目按 id 更新，顺序按 ord", () => {
    const t = new JournalTimeline(7);
    expect(t.apply(batch(0, 2, [msg("u", 1, 1, "问", "user"), msg("a", 2, 2, "你")], true))).toBe("applied");
    expect(t.apply(batch(2, 3, [msg("a", 2, 3, "你好")]))).toBe("applied");
    expect(t.list().map((i) => (i.body.kind === "message" ? i.body.text : ""))).toEqual(["问", "你好"]);
    expect(t.cursor).toBe(3);
  });

  it("漏了一批时不收，等补齐", () => {
    const t = new JournalTimeline(7);
    t.apply(batch(0, 1, [msg("a", 1, 1, "你")], true));
    expect(t.apply(batch(3, 4, [msg("a", 1, 4, "你好啊")]))).toBe("gap");
    expect(t.cursor).toBe(1);
    // since(1) 补回来的一批：游标前进，内容是最新的。
    expect(t.apply(batch(1, 4, [msg("a", 1, 4, "你好啊")]))).toBe("applied");
    // 推送里同一批又来了：游标没前进，不动。
    expect(t.apply(batch(3, 4, [msg("a", 1, 4, "你好啊")]))).toBe("ignored");
  });

  it("别的会话的批次不收", () => {
    const t = new JournalTimeline(7);
    expect(t.apply({ ...batch(0, 1, [msg("a", 1, 1, "x")]), sessionId: 8 })).toBe("ignored");
  });
});

describe("journalToChatItems", () => {
  it("两条相邻回复不粘成一条", () => {
    const items = journalToChatItems([msg("a1", 1, 1, "先看看"), { ...msg("a2", 2, 2, "改好了"), body: { kind: "message", role: "assistant", text: "改好了", state: "running" } }]);
    expect(items.map((i) => i.type)).toEqual(["assistant_text", "assistant_text"]);
  });

  it("命令跑完带结果和退出码，进行中只有调用", () => {
    const done: JournalItem = { id: "c", ord: 1, seq: 1, createdAt: 0, updatedAt: 0, body: { kind: "tool_call", name: "shell", title: "ls", output: "a", state: "failed", exitCode: 2 } };
    const running: JournalItem = { ...done, id: "d", body: { kind: "tool_call", name: "shell", title: "pwd", state: "running" } };
    const items = journalToChatItems([done, running]);
    expect(items.map((i) => i.type)).toEqual(["tool_use", "tool_result", "tool_use"]);
    expect(items[1]).toMatchObject({ tool_use_id: "c", is_error: true, exit_code: 2, text: "a" });
  });

  it("改文件显示成编辑卡，回合条目不显示", () => {
    const items = journalToChatItems([
      { id: "f", ord: 1, seq: 1, createdAt: 0, updatedAt: 0, body: { kind: "diff", files: [{ path: "a.txt", kind: "add", patch: "hi" }], state: "completed" } },
      { id: "turn:t", ord: 2, seq: 2, createdAt: 0, updatedAt: 0, body: { kind: "turn", turnId: "t", state: "completed" } },
    ]);
    expect(items[0]).toMatchObject({ type: "tool_use", kind: "edit", summary: "a.txt" });
    expect(items).toHaveLength(2);
  });
});
