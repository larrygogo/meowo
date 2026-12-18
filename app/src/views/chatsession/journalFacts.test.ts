import { describe, expect, it } from "vitest";
import type { ChatItem } from "../../api";
import { journalToChatItems } from "../../chat/journal";
import { buildTranscriptTodos } from "../../chat/transcriptTodos";
import type { JournalBody } from "../../generated/contracts/JournalBody";
import type { JournalItem } from "../../generated/contracts/JournalItem";
import { en } from "../../i18n/en";
import { zh } from "../../i18n/zh";
import { journalSampleItems, JOURNAL_SAMPLE_T0 } from "../../test/journalSamples";
import { chatDockTimeline } from "../chat/DockWork";
import { finalAnswer, finalLine, linesMarkdown, transcriptMarkdown } from "../chat/exportMarkdown";
import { sessionTouchedPaths, touchedPathsOfCalls } from "../chat/gitDiff";
import { liveToolActivity } from "../chat/RunningBar";
import { pullRequestUrlsOfSteps, sessionPullRequestUrls } from "../chat/sessionPrs";
import type { SessionLive } from "../chat/toolState";
import { countsAsUnseen } from "../chat/useStickToBottom";
import { userNavEntries } from "../chat/UserMessageNav";
import {
  journalCalls, journalContentCount, journalConversationLines, journalDockFacts, journalHasOutput, journalLastUserAt,
  journalLiveTool, journalNavEntries, journalPromptHistory, journalRecentTexts, journalShowsAnything, journalTurnCalls,
  journalTurnStartedAt,
} from "./journalFacts";
import { promptRecallText } from "../chat/promptRecall";

// 页面级功能改为直接读日志条目（第五期）。同一份内容，日志侧和原来的 ChatItem 侧（journalToChatItems 换出来
// 再交给终端会话那套函数）逐项比；不一致的地方单独成例，写明为什么日志侧对。

/** Claude 对话会话里会出现、样例里没有的几类：任务清单、gh 建 PR、编辑文件、在跑的子代理、本机地址。 */
function claudeExtras(): JournalItem[] {
  const out: JournalItem[] = [];
  let ord = 1000;
  let clock = JOURNAL_SAMPLE_T0 + 3_600_000;
  const add = (id: string, body: JournalBody, turnId?: string, spanMs = 1_000) => {
    const createdAt = clock;
    clock += spanMs;
    out.push({ id, ord: ++ord, seq: ord, ...(turnId ? { turnId } : {}), createdAt, updatedAt: clock, body });
  };
  add("turn:x1", { kind: "turn", turnId: "x1", state: "completed", startedAt: clock, completedAt: clock + 60_000 }, "x1", 0);
  add("xu1", { kind: "message", role: "user", text: "把注册页做完，建个 PR", state: "completed" }, "x1");
  add("xt1", { kind: "tool_call", name: "TaskCreate", toolKind: "other", title: "抽出共用规则", input: "{}", output: "Task #1 created successfully", state: "completed" }, "x1");
  add("xt2", { kind: "tool_call", name: "TaskCreate", toolKind: "other", title: "补测试", input: "{}", output: "Task #2 created successfully", state: "completed" }, "x1");
  add("xt3", { kind: "tool_call", name: "TaskUpdate", toolKind: "other", title: "{\"taskId\":\"1\",\"status\":\"completed\"}", input: "{}", output: "Updated", state: "completed" }, "x1");
  add("xe1", { kind: "tool_call", name: "Edit", toolKind: "edit", title: "src/Signup.tsx", detail: { kind: "edit", path: "src/Signup.tsx", old: "a", new: "b", replace_all: false, truncated: false }, output: "ok", state: "completed" }, "x1");
  add("xb1", { kind: "tool_call", name: "Bash", toolKind: "run", title: "bun run dev", detail: { kind: "command", command: "bun run dev", description: null }, output: "ready on http://localhost:5173/", state: "completed", exitCode: 0 }, "x1");
  add("xp1", { kind: "tool_call", name: "Bash", toolKind: "run", title: "gh pr create --fill", detail: { kind: "command", command: "gh pr create --fill", description: "建 PR" }, output: "https://github.com/acme/web/pull/42", state: "completed", exitCode: 0 }, "x1");
  add("xp2", { kind: "tool_call", name: "Bash", toolKind: "run", title: "gh pr list", detail: { kind: "command", command: "gh pr list", description: null }, output: "https://github.com/acme/web/pull/7", state: "completed", exitCode: 0 }, "x1");
  add("xa1", { kind: "message", role: "assistant", text: "PR 建好了：https://github.com/acme/web/pull/42", state: "completed" }, "x1");
  // 回合 2：在跑，派了一个还没回来的子代理，命令在跑。
  add("turn:x2", { kind: "turn", turnId: "x2", state: "running", startedAt: clock }, "x2", 0);
  add("xu2", { kind: "message", role: "user", text: "再看看别的页", state: "completed" }, "x2");
  add("xs1", { kind: "tool_call", name: "Task", toolKind: "agent", title: "检查设置页", input: "{}", state: "running" }, "x2");
  add("xe2", { kind: "tool_call", name: "Write", toolKind: "write", title: "src/Settings.tsx", detail: { kind: "write", path: "src/Settings.tsx", content: "x", lines: 1, truncated: false }, output: "ok", state: "completed" }, "x2");
  add("xb2", { kind: "tool_call", name: "Bash", toolKind: "run", title: "bun test", detail: { kind: "command", command: "bun test", description: "跑测试" }, state: "running" }, "x2");
  return out;
}

const cases: Array<[string, JournalItem[]]> = [
  ["样例 zh", journalSampleItems("zh")],
  ["样例 en", journalSampleItems("en")],
  ["Claude 任务清单、PR、编辑、在跑的子代理", claudeExtras()],
  ["两份接起来", [...journalSampleItems("zh"), ...claudeExtras()]],
];

/** 每个前缀都比一遍：流式过程中任何一刻两边都要一致。 */
const prefixes = (list: JournalItem[]) => list.map((_, index) => list.slice(0, index + 1));

// 终端会话那份「有没有输出」「最后一条用户消息的时刻」（ChatSessionPage 原来的写法）。
function chatHasOutput(items: ChatItem[]): boolean {
  for (let index = items.length - 1; index >= 0; index -= 1) {
    if (items[index].type === "user_text") return false;
    if (items[index].type !== "meta") return true;
  }
  return false;
}
function chatLastUserAt(items: ChatItem[]): number | null {
  for (let index = items.length - 1; index >= 0; index -= 1) {
    const item = items[index];
    if (item.type === "user_text") return Date.parse(item.timestamp ?? "");
  }
  return null;
}

// 终端会话那份 ↑ 历史（ChatWindow 的写法：user_text 逐条交给共用的 promptRecallText）。不再手抄规则：手抄曾把
// 路径正则抄错、和被测代码错在同一处，测试照样过（redteam-f6-3）。
function chatPromptHistory(items: ChatItem[]): string[] {
  return items.flatMap((item) => (item.type === "user_text" ? [promptRecallText(item.text)] : [])).filter((text) => text.length > 0);
}

describe.each(cases)("页面级功能直接读日志：%s", (_name, list) => {
  it("未读计数、有没有输出、有没有内容：每个前缀与 ChatItem 侧一致", () => {
    for (const prefix of prefixes(list)) {
      const items = journalToChatItems(prefix);
      expect(journalContentCount(prefix)).toBe(items.filter(countsAsUnseen).length);
      expect(journalHasOutput(prefix)).toBe(chatHasOutput(items));
      expect(journalShowsAnything(prefix)).toBe(items.length > 0);
    }
  });

  it("最后一条用户消息的时刻：同一刻，日志侧带毫秒（ChatItem 的时间串只到秒）", () => {
    for (const prefix of prefixes(list)) {
      const at = journalLastUserAt(prefix);
      const old = chatLastUserAt(journalToChatItems(prefix));
      expect(at === null ? null : Math.floor(at / 1000) * 1000).toBe(old);
    }
  });

  it("↑ 取回的历史：每个前缀与 ChatItem 侧一致", () => {
    for (const prefix of prefixes(list)) expect(journalPromptHistory(prefix)).toEqual(chatPromptHistory(journalToChatItems(prefix)));
  });

  it("用户消息导航与 ChatItem 侧一致", () => {
    expect(journalNavEntries(list)).toEqual(userNavEntries(journalToChatItems(list)));
  });

  it("运行条上在跑的工具：每个前缀与 ChatItem 侧一致", () => {
    for (const dict of [zh, en]) {
      for (const prefix of prefixes(list)) {
        const old = liveToolActivity(journalToChatItems(prefix), dict);
        const turns = prefix.filter((item) => item.body.kind === "turn");
        const last = turns[turns.length - 1]?.body;
        const running = last?.kind === "turn" && last.state === "running";
        // 日志侧只看最近一个回合在不在跑（运行条也只在跑着时出）；ChatItem 侧回合收场后调用都有回执，同样给不出。
        // 「两份接起来」里样例的回合 4 停在在跑、后面又开了新回合：新回合开了旧回合就不是「此刻」，日志侧不再报它。
        expect(journalLiveTool(prefix, dict)).toEqual(running ? old : null);
      }
    }
  });

  it("停靠栏：任务清单、计划、审没审过与 ChatItem 侧一致", () => {
    for (const prefix of prefixes(list)) {
      const items = journalToChatItems(prefix);
      const lastUserIdx = items.reduce((acc, item, index) => (item.type === "user_text" ? index : acc), -1);
      const facts = journalDockFacts(prefix, { activity: "running", alive: true }, new Map());
      const old = chatDockTimeline(items);
      expect(facts.todos).toEqual(buildTranscriptTodos(items, lastUserIdx, new Map()));
      expect(facts.plan).toBe(old.plan);
      expect(facts.planReviewed).toBe(old.planReviewed);
    }
  });

  it("子代理：状态、名称、id 与 ChatItem 侧一致；后台命令两边都没有", () => {
    const lives: SessionLive[] = [
      { activity: "running", alive: true }, { activity: "waiting", alive: true },
      { activity: "idle", alive: true }, { activity: "idle", alive: false },
    ];
    for (const live of lives) {
      for (const prefix of prefixes(list)) {
        const facts = journalDockFacts(prefix, live, new Map()).backgroundTasks;
        const old = chatDockTimeline(journalToChatItems(prefix), live).backgroundTasks;
        const pick = (task: { id: string; name: string; state: string; probeId?: string }) => [task.id, task.name, task.state, task.probeId];
        expect(facts.subagents.map(pick)).toEqual(old.subagents.map(pick));
        expect(facts.bash).toEqual([]);
        expect(old.bash).toEqual([]);
      }
    }
  });

  it("外壳：PR 链接、改过的文件、本轮改过的文件、命令文本、本机地址与 ChatItem 侧一致", () => {
    for (const prefix of prefixes(list)) {
      const items = journalToChatItems(prefix);
      const steps = journalCalls(prefix);
      expect(pullRequestUrlsOfSteps(steps)).toEqual(sessionPullRequestUrls(items));
      expect(touchedPathsOfCalls(steps.map((step) => step.call), "C:/repo")).toEqual(sessionTouchedPaths(items, "C:/repo"));
      let start = items.length;
      while (start > 0 && items[start - 1].type !== "user_text") start -= 1;
      expect(touchedPathsOfCalls(journalTurnCalls(prefix).map((step) => step.call), "C:/repo")).toEqual(sessionTouchedPaths(items.slice(start), "C:/repo"));
      const commands = steps.flatMap((step) => (step.call.detail?.kind === "command" ? [step.call.detail.command] : []));
      const oldCommands = items.flatMap((item) => (item.type === "tool_use" && item.detail?.kind === "command" ? [item.detail.command] : []));
      expect(commands).toEqual(oldCommands);
      const oldTexts = items.slice(-200).flatMap((item) => (item.type === "user_text" || item.type === "assistant_text" || item.type === "tool_result" ? [item.text] : []));
      // 本机地址从这些文本里抽：顺序与内容一致即可（空串两边都抽不出东西）。
      expect(journalRecentTexts(prefix).filter(Boolean)).toEqual(oldTexts.filter(Boolean));
    }
  });

  it("导出：Markdown 与最终回答与 ChatItem 侧一致", () => {
    const labels = { title: "会话", user: "你", agent: "Claude Code" };
    const items = journalToChatItems(list);
    expect(linesMarkdown(journalConversationLines(list), labels)).toBe(transcriptMarkdown(items, labels));
    expect(finalLine(journalConversationLines(list))).toBe(finalAnswer(items));
  });
});

describe("日志侧与 ChatItem 侧不一样、日志侧对的地方", () => {
  // 原先换成 ChatItem 后回执用调用的时刻，时长恒为 0；2026-12-04 回执改用条目跑完那一刻，两边一致了。
  it("子代理时长：日志条目有真实的开始和收场时刻；换成 ChatItem 后回执用跑完那一刻，时长也对", () => {
    const list = journalSampleItems("zh");
    const facts = journalDockFacts(list, { activity: "idle", alive: false }, new Map()).backgroundTasks.subagents;
    const old = chatDockTimeline(journalToChatItems(list), { activity: "idle", alive: false }).backgroundTasks.subagents;
    // 样例里 c4 跑了 30 秒（journalSamples.ts 里 spanMs=30_000）。
    expect(facts.find((task) => task.id === "c4")?.durationMs).toBe(30_000);
    expect(old.find((task) => task.id === "c4")?.durationMs).toBe(30_000);
  });

  // 2026-12-04 用户手机截图：时间线上两个后台子任务写着「运行中 1 分 20 秒」，子任务面板却是「已完成 0 秒」。
  it("后台子代理：启动回执到了、结局没来，面板与时间线一样算在跑；进程退出后算已停止", () => {
    const at = JOURNAL_SAMPLE_T0;
    const list: JournalItem[] = [
      { id: "u", ord: 1, seq: 1, turnId: "t1", createdAt: at, updatedAt: at, body: { kind: "message", role: "user", text: "去调研", state: "completed" } },
      { id: "a", ord: 2, seq: 2, turnId: "t1", createdAt: at + 1, updatedAt: at + 2,
        body: { kind: "tool_call", name: "Agent", toolKind: "agent", title: "调研 Orca", input: "{}", output: "Async agent launched successfully.", state: "running" } },
    ];
    // 回合已结束（idle），后台子代理照样在跑。
    const alive = journalDockFacts(list, { activity: "idle", alive: true }, new Map()).backgroundTasks.subagents;
    expect(alive.map((task) => [task.state, task.durationMs])).toEqual([["run", null]]);
    expect(chatDockTimeline(journalToChatItems(list), { activity: "idle", alive: true }).backgroundTasks.subagents.map((task) => task.state)).toEqual(["run"]);
    const gone = journalDockFacts(list, { activity: "idle", alive: false }, new Map()).backgroundTasks.subagents;
    expect(gone.map((task) => task.state)).toEqual(["stop"]);
  });

  // 2026-12-05 手机实拍：后台命令还在跑，停靠栏却没有「后台命令」——日志侧原先写死了空数组。
  it("后台命令：结局没来时停靠栏列出它，回合停了也算在跑；进程退出算已停止；定稿后不再列", () => {
    const at = JOURNAL_SAMPLE_T0;
    const bash = (body: Partial<Extract<JournalBody, { kind: "tool_call" }>>): JournalItem => ({ id: "b", ord: 2, seq: 2, turnId: "t1", createdAt: at + 1, updatedAt: at + 2,
      body: { kind: "tool_call", name: "Bash", toolKind: "run", title: "sleep 180", detail: { kind: "command", command: "sleep 180", description: "起一个后台命令" },
        output: "Command running in background with ID: bkprcziwu.", state: "running", background: true, ...body } });
    const user: JournalItem = { id: "u", ord: 1, seq: 1, turnId: "t1", createdAt: at, updatedAt: at, body: { kind: "message", role: "user", text: "跑一下", state: "completed" } };
    const live = { activity: "idle", alive: true } as const;
    const tasks = journalDockFacts([user, bash({})], live, new Map()).backgroundTasks;
    expect(tasks.bash.map((task) => [task.id, task.name, task.meta, task.state])).toEqual([["b", "起一个后台命令", "$ sleep 180", "run"]]);
    expect(tasks.subagents).toEqual([]);
    // 换成 ChatItem 后（手机页导航、旧时间线）终端会话那套同样认出它在跑。
    expect(chatDockTimeline(journalToChatItems([user, bash({})]), live).backgroundTasks.bash.map((task) => task.state)).toEqual(["run"]);
    expect(journalDockFacts([user, bash({})], { activity: "idle", alive: false }, new Map()).backgroundTasks.bash.map((task) => task.state)).toEqual(["stop"]);
    expect(journalDockFacts([user, bash({ state: "completed", background: undefined })], live, new Map()).backgroundTasks.bash).toEqual([]);
  });

  it("连续纯图片消息：新时间线每条各有锚点，导航逐条列；终端会话把它们并成一组只列组首", () => {
    const image = (id: string, ord: number): JournalItem => ({
      id, ord, seq: ord, turnId: "i1", createdAt: JOURNAL_SAMPLE_T0 + ord, updatedAt: JOURNAL_SAMPLE_T0 + ord,
      body: { kind: "message", role: "user", text: `[Image: source: C:/tmp/${id}.png]`, state: "completed" },
    });
    const list = [image("p1", 1), image("p2", 2)];
    expect(journalNavEntries(list).map((entry) => entry.id)).toEqual(["p1", "p2"]);
    expect(userNavEntries(journalToChatItems(list)).map((entry) => entry.id)).toEqual(["p1"]);
  });

  it("↑ 历史的特殊消息：附件指令头、纯图片、交接注入与 ChatItem 侧一致", () => {
    const msg = (id: string, ord: number, text: string): JournalItem => ({
      id, ord, seq: ord, turnId: "h1", createdAt: JOURNAL_SAMPLE_T0 + ord, updatedAt: JOURNAL_SAMPLE_T0 + ord,
      body: { kind: "message", role: "user", text, state: "completed" },
    });
    const list = [
      msg("h1", 1, "[Image: source: C:/tmp/shot.png]"),
      msg("h2", 2, "看看这张 [Image: source: C:/tmp/a.png]"),
      msg("h3", 3, "   "),
      msg("h4", 4, "普通一句"),
    ];
    expect(journalPromptHistory(list)).toEqual(chatPromptHistory(journalToChatItems(list)));
    expect(journalPromptHistory(list)).toContain("普通一句");
  });

  // redteam-f6-3 抓到：分隔符正则少了反斜杠时，Windows 路径的纯图片消息取回的是整条路径；对照函数抄错同一处测不出来。
  // 这里写死期望值，不靠对照函数。
  it("↑ 历史：Windows 路径的纯图片消息取回文件名", () => {
    const item: JournalItem = {
      id: "w1", ord: 1, seq: 1, turnId: "w", createdAt: JOURNAL_SAMPLE_T0, updatedAt: JOURNAL_SAMPLE_T0,
      body: { kind: "message", role: "user", text: "[Image: source: C:\\Users\\me\\Pictures\\shot.png]", state: "completed" },
    };
    expect(journalPromptHistory([item])).toEqual(["shot.png"]);
    expect(chatPromptHistory(journalToChatItems([item]))).toEqual(["shot.png"]);
  });

  it("导入的旧会话没有回合条目：末尾没收场的调用，日志侧不算在跑（ChatItem 侧按最后一条用户消息之后算在跑）", () => {
    const at = JOURNAL_SAMPLE_T0;
    const list: JournalItem[] = [
      { id: "u", ord: 1, seq: 1, createdAt: at, updatedAt: at, body: { kind: "message", role: "user", text: "查一下", state: "completed" } },
      { id: "s", ord: 2, seq: 2, createdAt: at + 1, updatedAt: at + 1, body: { kind: "tool_call", name: "Task", toolKind: "agent", title: "看设置页", input: "{}", state: "running" } },
    ];
    // 导入的会话是从 CLI 的会话文件读出来的，没有 Meowo 的回合条目，也就没人还在跑它：末尾那条调用是 CLI 退出时
    // 留下的半截。日志侧不报在跑的工具、子代理按已停止算；ChatItem 侧会把它当成正在跑。
    expect(journalLiveTool(list, zh)).toBeNull();
    expect(liveToolActivity(journalToChatItems(list), zh)).not.toBeNull();
    const live: SessionLive = { activity: "running", alive: true };
    expect(journalDockFacts(list, live, new Map()).backgroundTasks.subagents.map((task) => task.state)).toEqual(["stop"]);
    expect(chatDockTimeline(journalToChatItems(list), live).backgroundTasks.subagents.map((task) => task.state)).toEqual(["run"]);
  });

  // 2026-12-17 用户实拍：单回合超过 200 条分页后用户消息不在首屏，但后端经 turns 补回了运行中回合行。
  it("长回合超过首屏分页：用户消息不在列表里时，journalTurnStartedAt 仍从运行中回合行取真实起点", () => {
    const startedAt = 1_797_491_672_719;
    const list: JournalItem[] = [
      { id: "turn:t1", ord: 1, seq: 1, turnId: "t1", createdAt: startedAt, updatedAt: startedAt, body: { kind: "turn", turnId: "t1", state: "running", startedAt } },
      { id: "a1", ord: 250, seq: 250, turnId: "t1", createdAt: startedAt + 60_000, updatedAt: startedAt + 60_000, body: { kind: "message", role: "assistant", text: "还在跑", state: "completed" } },
      { id: "c1", ord: 251, seq: 251, turnId: "t1", createdAt: startedAt + 61_000, updatedAt: startedAt + 61_000, body: { kind: "tool_call", name: "shell", toolKind: "run", title: "cargo test", detail: { kind: "command", command: "cargo test", description: "跑测试" }, state: "running" } },
    ];
    expect(journalLastUserAt(list)).toBeNull();
    expect(journalTurnStartedAt(list)).toBe(startedAt);
    expect(journalLiveTool(list, zh)?.text).toBe("跑测试");
    // 回合结束后不再沿用旧回合的 startedAt，退回最后一条用户消息（本页没有则为 null）。
    const done: JournalItem[] = [
      { ...list[0], seq: 252, updatedAt: startedAt + 70_000, body: { kind: "turn", turnId: "t1", state: "completed", startedAt, completedAt: startedAt + 70_000 } },
      ...list.slice(1),
    ];
    expect(journalTurnStartedAt(done)).toBeNull();
  });
});
