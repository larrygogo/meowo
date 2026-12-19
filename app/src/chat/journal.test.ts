import { describe, expect, it } from "vitest";
import type { JournalBatch } from "../generated/contracts/JournalBatch";
import type { JournalItem } from "../generated/contracts/JournalItem";
import { editOutcome } from "../views/chat/ToolActivity";
import { JournalTimeline, journalToChatItems, parseNoticeKind, parseRequestKind, parseRetryKind } from "./journal";

const msg = (id: string, ord: number, seq: number, text: string, role: "user" | "assistant" = "assistant"): JournalItem => ({
  id, ord, seq, createdAt: 0, updatedAt: 0, body: { kind: "message", role, text },
});
const batch = (from: number, cursor: number, items: JournalItem[], reset = false): JournalBatch => ({ sessionId: 7, from, cursor, items, reset });
const texts = (t: JournalTimeline) => t.list().map((i) => (i.body.kind === "message" ? i.body.text : i.id));

describe("JournalTimeline", () => {
  it("跨页后台命令可在切回后更新和收尾，迟到确认也能补进来，向上翻页不重复", () => {
    const t = new JournalTimeline(7);
    const shell = (seq: number, background: boolean): JournalItem => ({
      id: "long", ord: 1, seq, createdAt: 0, updatedAt: seq,
      body: { kind: "tool_call", name: "shell", toolKind: "run", title: "cmd", state: background ? "running" : "completed", background },
    });
    const tail = { ...batch(0, 3, [msg("c", 3, 3, "末尾")], true), hasMore: true };
    t.apply({ ...tail, turns: [shell(1, true)] });
    expect(t.floor).toBe(3);
    t.apply(batch(3, 4, [shell(4, true)]));
    expect(t.list()[0].seq).toBe(4);
    t.apply(batch(4, 5, [shell(5, false)]));
    expect(texts(t)).toEqual(["末尾"]);
    t.prepend(batch(0, 4, [shell(4, true), msg("b", 2, 2, "中间")]));
    expect(texts(t)).toEqual(["long", "中间", "末尾"]);
    expect(t.list()[0].seq).toBe(5);
    const late = new JournalTimeline(7);
    late.apply(tail);
    late.apply(batch(3, 4, [shell(4, true)]));
    expect(texts(late)).toEqual(["long", "末尾"]);
  });

  it("同一条目按 id 更新，顺序按 ord", () => {
    const t = new JournalTimeline(7);
    expect(t.apply(batch(0, 2, [msg("u", 1, 1, "问", "user"), msg("a", 2, 2, "你")], true))).toBe("applied");
    expect(t.apply(batch(2, 3, [msg("a", 2, 3, "你好")]))).toBe("applied");
    expect(texts(t)).toEqual(["问", "你好"]);
    expect(t.cursor).toBe(3);
  });

  it("长会话分页：尾部一页记下沿，往上翻前插；下沿以下的晚到更新不收", () => {
    const t = new JournalTimeline(7);
    t.apply({ ...batch(0, 9, [msg("c", 3, 3, "三"), msg("d", 4, 4, "四")], true), hasMore: true });
    expect(t.floor).toBe(3);
    expect(t.hasMore).toBe(true);
    // 下沿以下的旧条目更新推来了：不收
    t.apply(batch(9, 10, [msg("a", 1, 10, "一（改）")]));
    expect(texts(t)).toEqual(["三", "四"]);
    expect(t.cursor).toBe(10);
    // 往上翻：前插，读到头了
    t.prepend({ ...batch(0, 10, [msg("a", 1, 10, "一（改）"), msg("b", 2, 2, "二")]), hasMore: false });
    expect(texts(t)).toEqual(["一（改）", "二", "三", "四"]);
    expect([t.floor, t.hasMore, t.cursor]).toEqual([null, false, 10]);
  });

  it("长回合被分页截断时：快照附带的 turns 进时间线但不拉低 floor，且回合收尾推送不受 floor 丢弃", () => {
    const t = new JournalTimeline(7);
    const turn = (seq: number, state: "running" | "completed", completedAt?: number): JournalItem => ({
      id: "turn:t1", ord: 1, seq, turnId: "t1", createdAt: 1000, updatedAt: completedAt ?? 1000,
      body: { kind: "turn", turnId: "t1", state, startedAt: 1000, ...(completedAt !== undefined ? { completedAt } : {}) },
    });
    const tail: JournalItem[] = [
      { ...msg("m5", 5, 5, "第五步"), turnId: "t1" },
      { ...msg("m6", 6, 6, "第六步"), turnId: "t1" },
    ];
    t.apply({ ...batch(0, 6, tail, true), turns: [turn(1, "running")], hasMore: true });
    // floor 仍由 items 决定（ord=5），向上翻页不会跳过 ord=2..4。
    expect(t.floor).toBe(5);
    expect(t.hasMore).toBe(true);
    expect(t.list().map((i) => i.id)).toEqual(["turn:t1", "m5", "m6"]);
    // 回合结束时，turn:t1 的 ord(1) < floor(5)，但更新必须被接收，不能卡死在 running。
    expect(t.apply(batch(6, 7, [turn(7, "completed", 9000)]))).toBe("applied");
    const updatedTurn = t.list().find((i) => i.id === "turn:t1");
    expect(updatedTurn?.body).toEqual({ kind: "turn", turnId: "t1", state: "completed", startedAt: 1000, completedAt: 9000 });
  });

  it("漏了一批时不收，等补齐；补齐后重复推来的不动", () => {
    const t = new JournalTimeline(7);
    t.apply(batch(0, 1, [msg("a", 1, 1, "你")], true));
    expect(t.apply(batch(3, 4, [msg("a", 1, 4, "你好啊")]))).toBe("gap");
    expect(t.cursor).toBe(1);
    expect(t.apply(batch(1, 4, [msg("a", 1, 4, "你好啊")]))).toBe("applied");
    expect(t.apply(batch(3, 4, [msg("a", 1, 4, "你好啊")]))).toBe("ignored");
  });

  it("快照到之前的推送先存着，快照到了按顺序补上", () => {
    const t = new JournalTimeline(7);
    // 推送先到（快照读库更早），不判漏批、不丢。
    expect(t.apply(batch(2, 3, [msg("b", 3, 3, "第二句")]))).toBe("ignored");
    expect(t.apply(batch(0, 2, [msg("u", 1, 1, "问", "user"), msg("a", 2, 2, "第一句")], true))).toBe("applied");
    expect(texts(t)).toEqual(["问", "第一句", "第二句"]);
    expect(t.cursor).toBe(3);
  });

  it("比手里旧的快照晚到时不回退（做空审查 1 的复现）", () => {
    const t = new JournalTimeline(7);
    t.apply(batch(0, 5, [msg("c", 1, 5, "进行中")], true));
    t.apply(batch(5, 7, [msg("c", 1, 6, "完成"), msg("d", 2, 7, "新条目")]));
    expect(t.apply(batch(0, 5, [msg("c", 1, 5, "进行中")], true))).toBe("ignored");
    expect(texts(t)).toEqual(["完成", "新条目"]);
    expect(t.cursor).toBe(7);
  });

  it("快照前存着的推送乱序到达：按先后重放，接不上的报 gap（做空审查 2 的复现）", () => {
    const t = new JournalTimeline(7);
    t.apply(batch(6, 7, [msg("d", 2, 7, "后")]));
    t.apply(batch(5, 6, [msg("c", 1, 6, "前")]));
    expect(t.apply(batch(0, 5, [msg("c", 1, 5, "旧")], true))).toBe("applied");
    expect(texts(t)).toEqual(["前", "后"]);
    expect(t.cursor).toBe(7);
    const u = new JournalTimeline(7);
    u.apply(batch(8, 9, [msg("e", 3, 9, "缺了 6~8")]));
    expect(u.apply(batch(0, 5, [msg("c", 1, 5, "旧")], true))).toBe("gap");
    expect(u.cursor).toBe(5);
  });

  it("别的会话的批次不收", () => {
    const t = new JournalTimeline(7);
    expect(t.apply({ ...batch(0, 1, [msg("a", 1, 1, "x")], true), sessionId: 8 })).toBe("ignored");
  });
});

describe("journalToChatItems", () => {
  it("两条相邻回复不粘成一条", () => {
    const items = journalToChatItems([msg("a1", 1, 1, "先看看"), { ...msg("a2", 2, 2, "改好了"), body: { kind: "message", role: "assistant", text: "改好了", state: "running" } }]);
    expect(items.map((i) => i.type)).toEqual(["assistant_text", "assistant_text"]);
  });

  it("命令带类别和详情；跑完有结果和退出码，中断标已中断", () => {
    const done: JournalItem = { id: "c", ord: 1, seq: 1, createdAt: 0, updatedAt: 0, body: { kind: "tool_call", name: "shell", toolKind: "run", detail: { kind: "command", command: "ls", description: null }, title: "ls", output: "a", state: "failed", exitCode: 2 } };
    const stopped: JournalItem = { ...done, id: "d", body: { kind: "tool_call", name: "shell", toolKind: "run", title: "sleep 9", state: "interrupted" } };
    const running: JournalItem = { ...done, id: "e", body: { kind: "tool_call", name: "shell", toolKind: "run", title: "pwd", state: "running" } };
    const items = journalToChatItems([done, stopped, running]);
    expect(items.map((i) => i.type)).toEqual(["tool_use", "tool_result", "tool_use", "tool_result", "tool_use"]);
    expect(items[0]).toMatchObject({ kind: "run", detail: { kind: "command", command: "ls" } });
    expect(items[1]).toMatchObject({ tool_use_id: "c", is_error: true, exit_code: 2, text: "a" });
    expect(items[3]).toMatchObject({ is_error: false, interrupted: true });
  });

  it("改文件显示成带补丁和增删行数的改动卡（做空审查 1 的复现）", () => {
    const diff: JournalItem = { id: "f", ord: 1, seq: 1, createdAt: 0, updatedAt: 0, body: { kind: "diff", state: "completed", files: [
      { path: "a.txt", op: "update", hunks: [{ old_start: 3, new_start: 3, lines: [" ctx", "-old", "+new"] }], added: 1, removed: 1, truncated: false },
    ] } };
    const items = journalToChatItems([diff]);
    expect(items[0]).toMatchObject({ type: "tool_use", kind: "edit", summary: "a.txt" });
    const use = items[0] as Extract<typeof items[number], { type: "tool_use" }>;
    const result = items[1] as Extract<typeof items[number], { type: "tool_result" }>;
    const outcome = editOutcome(use, result);
    expect(outcome.files.map((f) => [f.path, f.delta?.added, f.delta?.removed, f.patch?.length])).toEqual([["a.txt", 1, 1, 1]]);
  });

  it("只新建文件的是写入；Meowo 的工具保留全名", () => {
    const add: JournalItem = { id: "w", ord: 1, seq: 1, createdAt: 0, updatedAt: 0, body: { kind: "diff", state: "completed", files: [
      { path: "n.txt", op: "add", hunks: [{ old_start: 0, new_start: 1, lines: ["+hi"] }], added: 1, removed: 0, truncated: false },
    ] } };
    const choices: JournalItem = { id: "x", ord: 2, seq: 2, createdAt: 0, updatedAt: 0, body: { kind: "tool_call", name: "mcp__meowo__offer_choices", toolKind: "other", title: "mcp__meowo__offer_choices", output: "ok", state: "completed" } };
    const items = journalToChatItems([add, choices]);
    expect(items[0]).toMatchObject({ kind: "write" });
    expect(items[2]).toMatchObject({ type: "tool_use", name: "mcp__meowo__offer_choices" });
  });

  it("中断和错误进时间线，回合条目不显示", () => {
    const items = journalToChatItems([
      { id: "i", ord: 1, seq: 1, createdAt: 0, updatedAt: 0, body: { kind: "status", text: "", presentation: "interrupted" } },
      { id: "e", ord: 2, seq: 2, createdAt: 0, updatedAt: 0, body: { kind: "status", text: "额度用完", presentation: "error" } },
      { id: "turn:t", ord: 3, seq: 3, createdAt: 0, updatedAt: 0, body: { kind: "turn", turnId: "t", state: "completed" } },
    ]);
    expect(items.map((i) => i.type)).toEqual(["meta", "turn_error"]);
  });

  it("计划变成带计划正文的工具卡、重试变成分隔行，不再丢掉", () => {
    const items = journalToChatItems([
      { id: "p", ord: 1, seq: 1, createdAt: 0, updatedAt: 0, body: { kind: "status", text: "# 改登录页\n1. 拆表单", presentation: "plan" } },
      { id: "r", ord: 2, seq: 2, createdAt: 0, updatedAt: 0, body: { kind: "status", text: "Backend down", label: "2", presentation: "retry" } },
    ] as never);
    const plan = items.find((i) => i.type === "tool_use");
    expect(plan).toMatchObject({ name: "update_plan", summary: "改登录页", plan: "# 改登录页\n1. 拆表单" });
    const retry = items.find((i) => i.type === "meta");
    expect(retry && retry.type === "meta" ? parseRetryKind(retry.kind) : null).toEqual({ label: "2", text: "Backend down" });
  });

  it("派子代理的工具卡变成子任务块：调用挂描述和子线程数，回执挂结局", () => {
    const tool = (id: string, state: string, threads?: string[]) => ({
      id, ord: 1, seq: 1, createdAt: 0, updatedAt: 0,
      body: { kind: "tool_call", name: "spawn_agent", toolKind: "agent", title: "查一下", state, ...(threads ? { subagent: { threads } } : {}) },
    });
    const done = journalToChatItems([tool("a", "completed", ["t1", "t2"])] as never);
    expect(done[0]).toMatchObject({ type: "tool_use", subagent: { description: "查一下", count: 2 } });
    expect(done[1]).toMatchObject({ type: "tool_result", subagent: { completed: 2, failed: 0 } });
    const stopped = journalToChatItems([tool("b", "interrupted")] as never);
    expect(stopped[0]).toMatchObject({ subagent: { count: 1 } });
    expect(stopped[1]).toMatchObject({ subagent: { completed: 0, interrupted: true } });
    // 还在跑：只有调用，没有回执（子任务块显示进行中）
    expect(journalToChatItems([tool("c", "running")] as never)).toHaveLength(1);
  });
});

describe("审批与提问记录", () => {
  const req = (state: "pending" | "resolved" | "cancelled", extra: Record<string, unknown> = {}): JournalItem => ({
    id: "request:r1", ord: 1, seq: 1, createdAt: 0, updatedAt: 0,
    body: { kind: "request", requestId: "r1", requestKind: "approval", toolName: "Bash", title: "Bash", input: JSON.stringify({ command: "rm a.txt" }), state, ...extra } as never,
  });
  const record = (item: JournalItem) => {
    const out = journalToChatItems([item]);
    return out.length === 1 && out[0].type === "meta" ? parseRequestKind(out[0].kind) : null;
  };
  it("等待中的不画（审批表弹卡），答过、撤回的留一行记录", () => {
    expect(journalToChatItems([req("pending")])).toHaveLength(0);
    expect(record(req("resolved", { answer: "deny" }))).toEqual({ outcome: "deny", question: false, plan: false, text: "rm a.txt" });
    expect(record(req("cancelled"))?.outcome).toBe("cancelled");
    expect(record(req("resolved", { answer: "allow", subject: "plan", plan: "1. 改", toolName: "ExitPlanMode", title: "ExitPlanMode", input: "{}" }))).toMatchObject({ outcome: "allow", plan: true, text: "1. 改" });
  });
  it("提问记录显示答案", () => {
    const q = req("resolved", { requestKind: "question", toolName: "AskUserQuestion", title: "AskUserQuestion", answer: JSON.stringify({ "用哪个？": "方案 A" }) });
    expect(record(q)).toMatchObject({ outcome: "answered", question: true, text: "方案 A" });
  });
});

describe("状态条目：清空、普通提示、读不懂的", () => {
  // redteam-10 F2：契约 JournalBody 注释写「读不懂的按普通提示显示」，以前直接丢。
  it("清空画成已清空分隔行，提示和未知种类按文字分隔行，空的不画", () => {
    const status = (id: string, text: string, presentation: string, label?: string): JournalItem => ({
      id, ord: 1, seq: 1, createdAt: 0, updatedAt: 0, body: { kind: "status", text, presentation, ...(label ? { label } : {}) },
    });
    const kinds = journalToChatItems([
      status("c", "", "clear"),
      status("n", "已切到只读", "notice"),
      status("u", "", "someday", "新来的提示"),
      status("e", "", "someday"),
    ]).map((item) => (item.type === "meta" ? item.kind : item.type));
    expect(kinds).toEqual(["context-cleared", "notice:已切到只读", "notice:新来的提示"]);
    expect(parseNoticeKind("notice:已切到只读")).toBe("已切到只读");
    expect(parseNoticeKind("retry:{}")).toBeNull();
  });
});
