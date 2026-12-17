import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render } from "@testing-library/react";
import type { JournalItem } from "../../../generated/contracts/JournalItem";

vi.mock("../../../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../../api")>()),
  deliveredFileExists: vi.fn(async () => true),
}));

import { resetFoldMemory } from "../../chat/foldMemory";
import { JournalTranscript } from "../JournalTranscript";

/// 对话会话（日志时间线）：回合结束后交付卡挪到回答下面、答过的提问留在折叠外面（turnOutputs.tsx），
/// 和终端会话同一套规则。原先交付卡排在过程块里，回合一结束跟着过程块收起。

const t0 = Date.UTC(2026, 11, 4, 8, 0, 0);
const FILE_RECEIPT = `已交给用户\n[File: ${JSON.stringify({ name: "report.pdf", size: 2048, path: "C:/sent/report.pdf", caption: null })}]`;
const QUESTION = "报告要不要附原始数据？";

function turn(state: "running" | "completed"): JournalItem[] {
  let ord = 0;
  const add = (id: string, body: JournalItem["body"]): JournalItem => {
    ord += 1;
    return { id, ord, seq: ord, turnId: "t", createdAt: t0 + ord * 1000, updatedAt: t0 + ord * 1000, body };
  };
  const tool = (id: string, name: string, toolKind: string, output: string) =>
    add(id, { kind: "tool_call", name, toolKind, title: name, input: "{}", output, state: "completed" } as JournalItem["body"]);
  return [
    { id: "turn:t", ord: 0, seq: 0, turnId: "t", createdAt: t0, updatedAt: t0, body: { kind: "turn", turnId: "t", state, startedAt: t0, ...(state === "completed" ? { completedAt: t0 + 60_000 } : {}) } as JournalItem["body"] },
    add("u", { kind: "message", role: "user", text: "出一份报告", state: "completed" }),
    tool("c1", "Bash", "run", "ok"),
    tool("c2", "Bash", "run", "ok"),
    add("lead", { kind: "message", role: "assistant", text: "数据整理好了，问你一件事。", state: "completed" }),
    add("ask", { kind: "request", requestId: "r1", requestKind: "question", toolName: "AskUserQuestion", title: "AskUserQuestion",
      input: JSON.stringify({ questions: [{ question: QUESTION, options: [{ label: "附" }, { label: "不附" }] }] }), state: "resolved", answer: JSON.stringify({ [QUESTION]: "附" }) }),
    tool("f1", "mcp__meowo__send_file", "other", FILE_RECEIPT),
    tool("c3", "Bash", "run", "ok"),
    add("end", { kind: "message", role: "assistant", text: "报告发你了。", state: "completed" }),
  ];
}

const order = (root: HTMLElement) => [...root.querySelectorAll<HTMLElement>(".turn-fold.is-reply, .chat-message.is-assistant, .chat-file, .chat-ask-receipt")]
  .filter((el) => !el.closest(".turn-fold-body"))
  .map((el) => el.matches(".chat-file") ? "文件卡" : el.matches(".chat-ask-receipt") ? "提问" : el.matches(".turn-fold") ? "回合栏" : `正文:${el.textContent?.trim().slice(0, 4)}`);

afterEach(() => {
  cleanup();
  resetFoldMemory();
});

describe("对话会话：回合结束后交付卡和提问回执不跟过程一起折叠", () => {
  it("开着消息自动折叠：引出问题的话和回执在回合栏下面，文件卡在最后的回答下面", () => {
    const root = render(<JournalTranscript sessionId={9} items={turn("completed")} activity="idle" foldTurns />).container;
    expect(order(root)).toEqual(["回合栏", "正文:数据整理", "提问", "正文:报告发你", "文件卡"]);
    const receipt = root.querySelector(".chat-ask-receipt")!;
    expect(receipt.querySelector(".chat-ask-receipt-title")?.textContent).toBe(QUESTION);
    expect(receipt.querySelector(".chat-ask-receipt-answer")?.textContent).toBe("附");
    // 展开回合栏：整个回合按原顺序排回来，文件卡回到原位，同一张卡不画两遍。
    fireEvent.click(root.querySelector<HTMLElement>(".turn-fold.is-reply > .turn-fold-head")!);
    const inside = [...root.querySelectorAll<HTMLElement>(".turn-fold.is-reply > .turn-fold-body .chat-message.is-assistant, .turn-fold.is-reply > .turn-fold-body .chat-file, .turn-fold.is-reply > .turn-fold-body .chat-ask-receipt")]
      .map((el) => el.matches(".chat-file") ? "文件卡" : el.matches(".chat-ask-receipt") ? "提问" : `正文:${el.textContent?.trim().slice(0, 4)}`);
    expect(inside).toEqual(["正文:数据整理", "提问", "文件卡", "正文:报告发你"]);
    expect(root.querySelectorAll(".chat-file")).toHaveLength(1);
  });

  it("没开折叠：文件卡不收在过程块里，在原位单独成行", () => {
    const root = render(<JournalTranscript sessionId={9} items={turn("completed")} activity="idle" />).container;
    expect(order(root)).toEqual(["正文:数据整理", "提问", "文件卡", "正文:报告发你"]);
  });

  it("回合还在跑：文件卡原位显示，没有「见下方」", () => {
    const root = render(<JournalTranscript sessionId={9} items={turn("running")} activity="running" foldTurns />).container;
    expect(root.querySelector(".turn-fold.is-reply")).toBeNull();
    expect(root.textContent).not.toContain("见下方");
    expect(root.querySelectorAll(".chat-file")).toHaveLength(1);
  });
});

describe("对话会话：同一个提问只画一次", () => {
  it("有提问请求的回执时，发起提问的工具行不再画（2026-12-04 用户截图：上面一行「提问」、下面又一张回执）", () => {
    const items = turn("completed");
    const askAt = items.findIndex((item) => item.id === "ask");
    const call: JournalItem = {
      ...items[askAt], id: "ask-call", body: { kind: "tool_call", name: "AskUserQuestion", toolKind: "other", title: "AskUserQuestion",
        input: JSON.stringify({ questions: [{ question: QUESTION, options: [{ label: "附" }, { label: "不附" }] }] }),
        output: `Your questions have been answered: "${QUESTION}"="附". You can now continue.`, state: "completed" } as JournalItem["body"],
    };
    items.splice(askAt, 0, call);
    const root = render(<JournalTranscript sessionId={9} items={items} activity="idle" />).container;
    expect(root.querySelectorAll(".chat-ask-receipt")).toHaveLength(1);
    expect(root.textContent!.split(QUESTION).length - 1).toBe(1);
  });

  it("非 Claude 提问工具（ask_question / ask_user_question / question）有请求回执时同样只画一次，没有请求时按 ToolKind::Ask 画回执", () => {
    for (const toolName of ["ask_question", "ask_user_question", "question"]) {
      const items = turn("completed");
      const askAt = items.findIndex((item) => item.id === "ask");
      const call: JournalItem = {
        ...items[askAt],
        id: `ask-call-${toolName}`,
        body: {
          kind: "tool_call",
          name: toolName,
          toolKind: "ask",
          title: toolName,
          detail: { kind: "ask", questions: [QUESTION], answers: [{ question: QUESTION, answer: "附" }] },
          input: JSON.stringify({ questions: [{ question: QUESTION }] }),
          output: JSON.stringify({ "0": "附" }),
          state: "completed",
        } as JournalItem["body"],
      };
      items.splice(askAt, 0, call);
      const root = render(<JournalTranscript sessionId={9} items={items} activity="idle" />).container;
      expect(root.querySelectorAll(".chat-ask-receipt"), toolName).toHaveLength(1);
      cleanup();
    }

    // 没有单独的 request 条目（如导入的历史会话）：ToolKind::Ask 自己也能在时间线画出提问回执，不退化成普通工具行。
    const base = turn("completed");
    const askAt = base.findIndex((item) => item.id === "ask");
    const onlyTool = base.slice();
    onlyTool[askAt] = {
      ...base[askAt],
      id: "ask-only",
      body: {
        kind: "tool_call",
        name: "ask_question",
        toolKind: "ask",
        title: "ask_question",
        detail: { kind: "ask", questions: [QUESTION], answers: [{ question: QUESTION, answer: "不附" }] },
        input: JSON.stringify({ questions: [{ question: QUESTION }] }),
        output: "Selected: 不附",
        state: "completed",
      } as JournalItem["body"],
    };
    const root = render(<JournalTranscript sessionId={9} items={onlyTool} activity="idle" foldTurns />).container;
    expect(order(root)).toEqual(["回合栏", "正文:数据整理", "提问", "正文:报告发你", "文件卡"]);
    expect(root.querySelector(".chat-ask-receipt-answer")?.textContent).toBe("不附");
  });
});

describe("对话会话：被思考切开的回答不折前半段", () => {
  it("旁白收起，思考两边的两段回答都留着", () => {
    let ord = 0;
    const add = (id: string, body: JournalItem["body"]): JournalItem => {
      ord += 1;
      return { id, ord, seq: ord, turnId: "k", createdAt: t0 + ord * 1000, updatedAt: t0 + ord * 1000, body };
    };
    const items: JournalItem[] = [
      { id: "turn:k", ord: 0, seq: 0, turnId: "k", createdAt: t0, updatedAt: t0, body: { kind: "turn", turnId: "k", state: "completed", startedAt: t0, completedAt: t0 + 9000 } as JournalItem["body"] },
      add("u", { kind: "message", role: "user", text: "哪里慢", state: "completed" }),
      add("n", { kind: "message", role: "assistant", text: "我先读一下日志。", state: "completed" }),
      add("c", { kind: "tool_call", name: "Bash", toolKind: "run", title: "cat app.log", input: "{}", output: "ok", state: "completed" } as JournalItem["body"]),
      add("p1", { kind: "message", role: "assistant", text: "慢在数据库查询，", state: "completed" }),
      add("r", { kind: "message", role: "reasoning", text: "想一下", state: "completed" }),
      add("p2", { kind: "message", role: "assistant", text: "加个索引就好。", state: "completed" }),
    ];
    const root = render(<JournalTranscript sessionId={9} items={items} activity="idle" foldTurns />).container;
    expect(order(root)).toEqual(["回合栏", "正文:慢在数据", "正文:加个索引"]);
  });
});
