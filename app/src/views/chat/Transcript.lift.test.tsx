import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render } from "@testing-library/react";
import type { ChatItem } from "../../api";
import { resetFoldMemory } from "./foldMemory";
import type { TurnActivity } from "./toolState";

vi.mock("../../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../api")>()),
  deliveredFileExists: vi.fn(async () => true),
}));

import { ChatCwdContext } from "./ToolActivity";
import { Transcript } from "./Transcript";
import { parseAskAnswers } from "./turnOutputs";

/// 回合结束后，交付卡与提问回执不跟过程一起折叠（turnOutputs.tsx）。
/// 2026-12-04 用户实拍：「消息自动折叠」把 send_file 发来的安装包收进了「用时」那一栏。

const at = (s: number) => new Date(Date.UTC(2026, 11, 4, 8, 0, s)).toISOString();
const user = (id: string, s: number, text: string): ChatItem => ({ type: "user_text", id, timestamp: at(s), text });
const say = (id: string, s: number, text: string): ChatItem => ({ type: "assistant_text", id, timestamp: at(s), text });
const call = (id: string, s: number, name: string, kind: string, summary: string): ChatItem =>
  ({ type: "tool_use", id, timestamp: at(s), name, kind, summary } as ChatItem);
const done = (id: string, s: number, text: string, is_error = false): ChatItem =>
  ({ type: "tool_result", id: `${id}-r`, timestamp: at(s), tool_use_id: id, text, is_error } as ChatItem);
const run = (id: string, s: number, command: string): ChatItem[] => [call(id, s, "Bash", "run", JSON.stringify({ command })), done(id, s + 1, "ok")];
const FILE_RECEIPT = `已交给用户\n[File: ${JSON.stringify({ name: "Meowo_setup.exe", size: 1024, path: "C:/sent/Meowo_setup.exe", caption: "新的安装包" })}]`;

const show = (items: ChatItem[], activity: TurnActivity = "idle", foldTurns = true) => render(
  <ChatCwdContext.Provider value={null}>
    <Transcript sessionId={77} items={items} activity={activity} alive={activity !== "idle"} foldTurns={foldTurns} />
  </ChatCwdContext.Provider>,
).container;

/** 时间线顶层节点的大致顺序：回合栏、正文、文件卡、提问回执。 */
const order = (root: HTMLElement) => [...root.querySelectorAll<HTMLElement>(".turn-fold.is-reply, .chat-message.is-assistant, .chat-file, .chat-ask-receipt")]
  .filter((el) => !el.closest(".turn-fold-body"))
  .map((el) => el.matches(".chat-file") ? "文件卡" : el.matches(".chat-ask-receipt") ? "提问" : el.matches(".turn-fold") ? "回合栏" : `正文:${el.textContent?.trim().slice(0, 4)}`);

afterEach(() => {
  cleanup();
  resetFoldMemory();
});

describe("交付卡不跟过程一起折叠", () => {
  const reply: ChatItem[] = [
    user("u1", 0, "本地编译一下"),
    say("a1", 1, "开始编译。"),
    ...run("b1", 2, "bun run tauri build"),
    say("a2", 10, "编好了，发给你。"),
    call("f1", 11, "mcp__meowo__send_file", "other", JSON.stringify({ path: "C:/x/Meowo_setup.exe" })),
    done("f1", 12, FILE_RECEIPT),
    ...run("b2", 13, "git status"),
    say("a3", 20, "装好后这样试。"),
  ];

  it("回合结束：收起时文件卡在最后的回答下面；展开后整个回合按原顺序排回来，卡在原位", () => {
    const root = show(reply);
    expect(order(root)).toEqual(["回合栏", "正文:装好后这", "文件卡"]);
    fireEvent.click(root.querySelector<HTMLElement>(".turn-fold.is-reply > .turn-fold-head")!);
    const inside = [...root.querySelectorAll<HTMLElement>(".turn-fold.is-reply > .turn-fold-body > .chat-message.is-assistant, .turn-fold.is-reply > .turn-fold-body .chat-file")]
      .map((el) => el.matches(".chat-file") ? "文件卡" : `正文:${el.textContent?.trim().slice(0, 4)}`);
    expect(inside).toEqual(["正文:开始编译", "正文:编好了，", "文件卡", "正文:装好后这"]);
    expect(root.querySelectorAll(".chat-file")).toHaveLength(1);
    expect(root.textContent).not.toContain("见下方");
  });

  it("回合还在跑：文件卡原位显示，不留「见下方」", () => {
    const root = show(reply, "running");
    expect(root.querySelector(".turn-fold.is-reply")).toBeNull();
    expect(root.textContent).not.toContain("见下方");
    expect(root.querySelectorAll(".chat-file")).toHaveLength(1);
  });

  it("没有收尾的话、只交了文件的回复：过程照样收起，文件卡就是结果", () => {
    const items: ChatItem[] = [
      user("u1", 0, "把日志打包发我"),
      ...run("b1", 1, "tar czf logs.tgz logs"),
      ...run("b2", 3, "ls -la logs.tgz"),
      call("f1", 5, "mcp__meowo__send_file", "other", "{}"),
      done("f1", 6, FILE_RECEIPT),
    ];
    const root = show(items);
    expect(order(root)).toEqual(["回合栏", "文件卡"]);
  });

  it("没发出去的（文件不存在）不挪：是过程里的一次失败，跟过程一起收，回答下面没有它", () => {
    const failed = reply.map((entry) => entry.id === "f1-r" ? done("f1", 12, "文件不存在：C:/x/Meowo_setup.exe", true) : entry);
    const root = show(failed);
    expect(order(root)).toEqual(["回合栏", "正文:装好后这"]);
  });

  it("只干活没说话的回复也收起；之前说过的最后一段话留在外面", () => {
    const items: ChatItem[] = [
      user("u1", 0, "格式化一下"),
      say("a1", 1, "我跑一下格式化。"),
      ...run("b1", 2, "bun run fmt"),
      ...run("b2", 5, "git diff --stat"),
    ];
    const root = show(items);
    expect(order(root)).toEqual(["回合栏", "正文:我跑一下"]);
    expect(root.querySelector(".turn-fold.is-reply .chat-flat-steps")).toBeNull();
  });

  it("没开「消息自动折叠」：文件卡照旧原位显示", () => {
    const root = show(reply, "idle", false);
    expect(root.querySelector(".turn-fold.is-reply")).toBeNull();
    expect(root.textContent).not.toContain("见下方");
    expect(order(root)).toEqual(["正文:开始编译", "正文:编好了，", "文件卡", "正文:装好后这"]);
  });
});

describe("提问回执不跟过程一起折叠", () => {
  const question = "要合并到 main 吗？推荐：等 CI 全绿后由我合并（本仓库开着 \"--auto\" 会立刻合并）。";
  const items: ChatItem[] = [
    user("u1", 0, "做完了吗"),
    ...run("b1", 1, "gh pr checks"),
    say("a1", 3, "改完了，有一件事要你定。"),
    call("q1", 4, "AskUserQuestion", "other", JSON.stringify({ questions: [{ question, header: "合并", options: [{ label: "先不合并" }, { label: "合并" }] }] })),
    done("q1", 30, `Your questions have been answered: "${question}"="先不合并". You can now continue with these answers in mind.`),
    ...run("b2", 31, "git push"),
    say("a2", 40, "好，先不合并，已推送。"),
  ];

  it("回合结束：引出问题的话和问答回执留在回答前面，过程收起", () => {
    const root = show(items);
    expect(order(root)).toEqual(["回合栏", "正文:改完了，", "提问", "正文:好，先不"]);
    const receipt = root.querySelector(".chat-ask-receipt")!;
    expect(receipt.querySelector(".chat-ask-receipt-verdict")?.textContent).toBe("问：");
    expect(receipt.querySelector(".chat-ask-receipt-title")?.textContent).toBe(question);
    expect(receipt.querySelector(".chat-ask-receipt-answer")?.textContent).toBe("先不合并");
  });

  it("还没答：时间线里只有一行「等你回答」，作答卡在输入框上方", () => {
    const root = show(items.slice(0, 5), "waiting");
    const receipt = root.querySelector(".chat-ask-receipt")!;
    expect(receipt.classList.contains("is-pending")).toBe(true);
    expect(receipt.querySelector(".chat-ask-receipt-verdict")?.textContent).toBe("等你回答：");
    expect(receipt.querySelector(".chat-ask-receipt-answer")).toBeNull();
  });

  it("拒答：写「提问已取消」，不列答案", () => {
    const rejected = [...items.slice(0, 5), done("q1", 30, "The user doesn't want to proceed with this tool use.", true), say("a2", 40, "好的。")];
    const receipt = show(rejected).querySelector(".chat-ask-receipt")!;
    expect(receipt.querySelector(".chat-ask-receipt-verdict")?.textContent).toBe("提问已取消：");
    expect(receipt.querySelector(".chat-ask-receipt-answer")).toBeNull();
  });
});

describe("parseAskAnswers", () => {
  it("题目里带引号、等号也能按题目切开；多题各对各的答案", () => {
    const q1 = "用 \"a\"=\"b\" 还是别的？";
    const q2 = "第二题";
    const text = `Your questions have been answered: "${q1}"="别的", "${q2}"="选项 B". You can now continue with these answers in mind.`;
    expect(parseAskAnswers(text, [q1, q2])).toEqual([{ question: q1, answer: "别的" }, { question: q2, answer: "选项 B" }]);
  });

  it("旧版开头、题目未知（参数被截断）时按引号配对", () => {
    const text = 'User has answered your questions: "范围"="先只做对话窗 (Recommended)", "字体"="内置". You can now continue.';
    expect(parseAskAnswers(text, [])).toEqual([
      { question: "范围", answer: "先只做对话窗 (Recommended)" },
      { question: "字体", answer: "内置" },
    ]);
  });
});

describe("哪几段话留在回合栏外面（同 Orca 的 nativeChatTurnAnswerRows）", () => {
  const think = (id: string, s: number): ChatItem => ({ type: "reasoning", id, timestamp: at(s), text: "想一下" } as ChatItem);

  it("后面跟着干活的旁白收起；被思考切成两半的回答，前后两半都留着", () => {
    const items: ChatItem[] = [
      user("u1", 0, "看看哪里慢"),
      say("a1", 1, "我先读一下日志。"),
      ...run("b1", 2, "cat app.log"),
      say("a2", 5, "慢在数据库查询，"),
      think("r1", 6),
      say("a3", 8, "加个索引就好。"),
    ];
    expect(order(show(items))).toEqual(["回合栏", "正文:慢在数据", "正文:加个索引"]);
  });

  it("连着说的两段话（中间没干活）都留着，之前干活前的旁白收起", () => {
    const items: ChatItem[] = [
      user("u1", 0, "做完了吗"),
      say("a1", 1, "我跑一下测试。"),
      ...run("b1", 2, "bun run test"),
      say("a2", 9, "测试都过了。"),
      say("a3", 10, "可以合并。"),
    ];
    expect(order(show(items))).toEqual(["回合栏", "正文:测试都过", "正文:可以合并"]);
  });

  it("思考之后又去干活：思考前那段是旁白，收起", () => {
    const items: ChatItem[] = [
      user("u1", 0, "修一下"),
      say("a1", 1, "先看看代码，"),
      think("r1", 2),
      ...run("b1", 3, "rg login"),
      say("a2", 6, "修好了。"),
    ];
    expect(order(show(items))).toEqual(["回合栏", "正文:修好了。"]);
  });
});

// 子任务块不跟着回合折叠收起（Orca native-chat 的 outlivesTurn）：派了几个、结果如何常常就是这一回合的产出。
describe("子任务块留在回合栏外面", () => {
  it("收在过程块里的子任务，收起时单独露出来；展开后回到过程块里，不画两份", () => {
    const task = { ...call("s1", 3, "Agent", "other", JSON.stringify({ description: "查调用方" })), subagent: { description: "查调用方", agent_type: null, count: 1 } } as ChatItem;
    const items: ChatItem[] = [
      user("u1", 0, "改个函数名"),
      say("a1", 1, "先查一下谁在用。"),
      ...run("b1", 2, "rg oldName"),
      task,
      done("s1", 20, "找到 3 处"),
      ...run("b2", 21, "bun run test"),
      say("a2", 30, "改好了。"),
    ];
    const root = show(items);
    const outside = [...root.querySelectorAll(".chat-subagent")].filter((el) => !el.closest(".turn-fold-body"));
    expect(outside).toHaveLength(1);
    expect(order(root)).toEqual(["回合栏", "正文:改好了。"]);
    fireEvent.click(root.querySelector<HTMLElement>(".turn-fold.is-reply > .turn-fold-head")!);
    expect(root.querySelectorAll(".chat-subagent").length).toBeLessThanOrEqual(1);
  });
});
