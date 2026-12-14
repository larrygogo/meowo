import { describe, expect, it } from "vitest";
import type { ChatItem } from "../../api";
import { journalToChatItems } from "../../chat/journal";
import { journalSampleItems } from "../../test/journalSamples";
import type { JournalItem } from "../../generated/contracts/JournalItem";
import { journalProcessStep, journalToolStep, journalToolSteps } from "./journalSteps";

// 新时间线从条目直接拼卡片入参，页面级的导航、搜索和手机页还读 journalToChatItems（与后端 to_chat_items 同规则）。
// 两份必须画出同一张卡：样例里每类条目逐条比，ChatItem 去掉 type 判别后应当和这里拼的一模一样。
const strip = ({ type: _type, ...rest }: ChatItem) => rest;

describe("日志条目 → 工具卡入参", () => {
  const samples = [...journalSampleItems("zh"), ...journalSampleItems("en")];

  it("每条工具调用、改动、计划拼出的调用和回执，与 journalToChatItems 换出的一致", () => {
    let tools = 0;
    for (const item of samples) {
      const chat = journalToChatItems([item]);
      const use = chat.find((entry) => entry.type === "tool_use");
      const result = chat.find((entry) => entry.type === "tool_result");
      const step = journalToolStep(item);
      if (!use) {
        expect(step, item.id).toBeNull();
        continue;
      }
      tools += 1;
      expect(step?.call, item.id).toEqual(strip(use));
      expect(step?.result, item.id).toEqual(result ? strip(result) : undefined);
    }
    expect(tools).toBeGreaterThanOrEqual(20);
  });

  it("后台子代理：有启动回执、结局未到时记成在跑，和 journalToChatItems 一致（2026-12-04 实拍「已完成 0 秒」）", () => {
    const item: JournalItem = {
      id: "claude:tool:toolu_bg", ord: 1, seq: 1, turnId: "t", createdAt: 1_000, updatedAt: 2_000,
      body: { kind: "tool_call", name: "Agent", toolKind: "agent", title: "调研", input: "{}", output: "Async agent launched successfully.", state: "running" },
    } as JournalItem;
    const step = journalToolStep(item);
    expect(step?.result?.subagent).toEqual({ running: 1, completed: 0, failed: 0 });
    const chat = journalToChatItems([item]);
    expect(step?.result).toEqual(strip(chat.find((entry) => entry.type === "tool_result")!));
    // 普通在跑的委派（还没有回执）：照旧没有回执。
    const plain = { ...item, body: { ...item.body, output: undefined } } as JournalItem;
    expect(journalToolStep(plain)?.result).toBeUndefined();
    expect(journalToChatItems([plain]).some((entry) => entry.type === "tool_result")).toBe(false);
    // Antigravity ACP 后台子代理：ACP 不返回启动文本，靠 background=true 标成在跑，与 journalToChatItems 一致。
    const agyBg: JournalItem = {
      ...item,
      id: "acp:tool:call_1",
      body: { kind: "tool_call", name: "invoke_subagent", toolKind: "agent", title: "Table Auditor", input: "{}", state: "running", background: true },
    } as JournalItem;
    const agyStep = journalToolStep(agyBg);
    expect(agyStep?.result?.subagent).toEqual({ running: 1, completed: 0, failed: 0 });
    expect(agyStep?.result).toEqual(strip(journalToChatItems([agyBg]).find((entry) => entry.type === "tool_result")!));
  });

  // 2026-12-05 手机实拍：后台命令还在跑，工具行写着「已中断」——条目 running、没有回执，被当成回合停了没结果。
  it("后台命令：标了 background 的在跑调用给启动回执、记成在后台跑，和 journalToChatItems 一致；流式输出中的命令不算", () => {
    const item: JournalItem = {
      id: "claude:tool:toolu_01KyecK9pugXuf7KM1hEigaQ", ord: 1, seq: 1, turnId: "t", createdAt: 1_000, updatedAt: 2_000,
      body: { kind: "tool_call", name: "Bash", toolKind: "run", title: "sleep 180",
        detail: { kind: "command", command: "sleep 180", description: "起一个后台命令" },
        output: "Command running in background with ID: bkprcziwu.", state: "running", background: true },
    } as JournalItem;
    const result = journalToolStep(item)?.result;
    expect(result).toMatchObject({ background: true, is_error: false, subagent: { running: 1, completed: 0, failed: 0 } });
    const { background: _background, ...rest } = result!;
    expect(rest).toEqual(strip(journalToChatItems([item]).find((entry) => entry.type === "tool_result")!));
    // Codex 的命令在跑时输出一段段流进来，没有 background：照旧没有回执。
    const streaming = { ...item, body: { ...item.body, background: undefined } } as JournalItem;
    expect(journalToolStep(streaming)?.result).toBeUndefined();
    expect(journalToChatItems([streaming]).some((entry) => entry.type === "tool_result")).toBe(false);
    // 结局通知回来：条目定稿、标记撤掉，就是一条普通的已完成命令。
    const done = { ...item, body: { ...item.body, state: "completed", background: undefined } } as JournalItem;
    expect(journalToolStep(done)?.result).toMatchObject({ is_error: false });
    expect(journalToolStep(done)?.result?.background).toBeUndefined();
  });

  it("工具状态：在跑没有回执，失败、中断、退出码照实带上", () => {
    const byId = new Map(journalSampleItems().map((item) => [item.id, journalToolStep(item)]));
    expect(byId.get("c7")?.result).toBeUndefined();
    expect(byId.get("c2")?.result).toMatchObject({ is_error: true, exit_code: 1 });
    expect(byId.get("c6")?.result).toMatchObject({ is_error: false, interrupted: true });
    expect(byId.get("c3")?.result).toMatchObject({ is_error: false, exit_code: 0 });
  });

  it("派子代理：调用带任务描述，回执带结局", () => {
    const step = journalToolStep(journalSampleItems().find((item) => item.id === "c4")!);
    expect(step?.call.subagent).toEqual({ description: "检查其他表单有没有同样的问题", agent_type: null, count: 1 });
    expect(step?.result?.subagent).toEqual({ running: 0, completed: 1, failed: 0 });
  });

  it("只新建文件的改动算写入，其余算编辑；计划卡带正文和标题", () => {
    const byId = new Map(journalSampleItems().map((item) => [item.id, journalToolStep(item)]));
    expect(byId.get("d1")?.call).toMatchObject({ name: "apply_patch", kind: "edit", summary: "src/LoginForm.tsx" });
    expect(byId.get("d2")?.call).toMatchObject({ kind: "write" });
    expect(byId.get("p1")?.call).toMatchObject({ name: "update_plan", summary: "注册页校验" });
    expect(byId.get("p1")?.call.plan).toContain("抽出共用的 rules");
  });

  it("过程步骤：思考按在写与否分，工具带回执；回复、提示行、请求不算", () => {
    const steps = journalSampleItems().map((item) => [item.id, journalProcessStep(item)] as const);
    const of = (id: string) => steps.find(([sid]) => sid === id)?.[1];
    expect(of("r1")).toEqual({ kind: "thinking", id: "r1", streaming: false });
    expect(of("r4")).toEqual({ kind: "thinking", id: "r4", streaming: true });
    expect(of("c1")).toMatchObject({ kind: "tool", id: "c1" });
    for (const id of ["u1", "a1", "s1", "q1", "turn:t1"]) expect(of(id), id).toBeNull();
  });

  it("一段条目里的工具调用按出现顺序", () => {
    expect(journalToolSteps(journalSampleItems()).map((step) => step.call.id)).toEqual(
      ["c1", "c2", "d1", "d2", "c3", "p1", "c4", "c5", "c6", "c7"]);
  });
});

// 对话会话里工具耗时永远不显示：回执用了调用的 createdAt，耗时恒为 0。
describe("工具回执的时间", () => {
  it("回执用条目跑完那一刻（updatedAt），和调用之间的差就是耗时", () => {
    const item = { id: "c", ord: 1, seq: 1, turnId: "t", createdAt: 1_000, updatedAt: 4_000,
      body: { kind: "tool_call", name: "Bash", toolKind: "run", title: "ls", input: "{}", output: "ok", state: "completed" } } as unknown as JournalItem;
    const step = journalToolStep(item)!;
    expect(Date.parse(step.result!.timestamp!) - Date.parse(step.call.timestamp!)).toBe(3_000);
  });
});
