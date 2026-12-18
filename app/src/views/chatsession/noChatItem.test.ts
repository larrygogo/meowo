import { describe, expect, it } from "vitest";
import chatWindowSource from "../ChatWindow.tsx?raw";
// 会话菜单的导出已随标题栏会话操作搬到 features/sessionActions（ChatWindow 调它），外壳的检查把两处合起来看。
import sessionTitleActionsSource from "../../features/sessionActions/useSessionTitleActions.ts?raw";
// 轮询与预取随时间线搬到 features/timeline（ChatWindow 调它），同样合起来看。
import timelineSyncSource from "../../features/timeline/useTimelineSync.ts?raw";

// 对话会话直接读日志条目，不经 ChatItem（第四期：时间线；第五期：页面级功能、外壳、手机页）。源码里再出现就是退回去了。
// redteam-f6-1 问题 2 指出旧扫描能被绕过：只扫 rows/、turns/ 两层、剥注释的正则会吃掉含 // 的字符串后半行、
// 换名转出或直接用吃 ChatItem 的旧入口都拦不住。这里改成：整个 chatsession/ 递归扫；按行跳过注释行，不剥行内内容；
// 另按导入的名字拦吃 ChatItem 的入口，按 JSX 拦给 DockWork / UserMessageNav 传 items。

const sources = import.meta.glob(["./**/*.{ts,tsx}", "!./**/*.test.{ts,tsx}"], { query: "?raw", import: "default", eager: true }) as Record<string, string>;
/** 整个前端源码：查在 chatsession 外把吃 ChatItem 的入口换名转出（redteam-f6-2 指出的绕法）。 */
const allSources = import.meta.glob(["../../**/*.{ts,tsx}", "!../../**/*.test.{ts,tsx}", "!../../generated/**"], { query: "?raw", import: "default", eager: true }) as Record<string, string>;

/** 去掉整行注释（// 开头、块注释的 /* 与 * 行），保留代码行原样。 */
function codeLines(raw: string): string[] {
  return raw.split("\n").filter((line) => {
    const trimmed = line.trim();
    return !(trimmed.startsWith("//") || trimmed.startsWith("/*") || trimmed.startsWith("*"));
  });
}

/** 终端会话那边吃 ChatItem 的入口：对话会话该用各自的日志版（journalSteps、journalFacts）或中性入参版。 */
const CHAT_ITEM_ENTRIES = [
  "journalToChatItems", "reduceChatEvents", "Message", "Transcript", "TurnChanges", "collectFileChanges",
  "filesModifiedByRun", "toolStepsOfChat", "processStepsOfChat", "liveToolActivity", "userNavEntries", "countsAsUnseen",
  "collectBackgroundTasks", "collectSubagentReceipts", "latestPlan", "latestPlanReviewed", "buildTranscriptTodos",
  "chatDockTimeline", "sessionPullRequestUrls", "sessionTouchedPaths", "transcriptMarkdown", "finalAnswer",
  "conversationLinesOfChat", "liveTurnStart",
];

/** 一份源码里 import 进来的名字（含 `a as b` 的原名与别名、默认导入）。 */
function importedNames(code: string): string[] {
  const names: string[] = [];
  for (const match of code.matchAll(/import\s+(?:type\s+)?([\s\S]*?)\s+from\s+["'][^"']+["']/g)) {
    const clause = match[1];
    const named = /\{([\s\S]*)\}/.exec(clause);
    if (named) {
      for (const part of named[1].split(",")) {
        for (const word of part.replace(/\btype\b/g, "").split(/\s+as\s+/)) if (word.trim()) names.push(word.trim());
      }
    }
    const outside = clause.replace(/\{[\s\S]*\}/, "").replace(/,/g, " ").trim();
    if (outside) names.push(...outside.split(/\s+/).filter((word) => word !== "*" && word !== "as"));
  }
  return names;
}

describe("对话会话不经 ChatItem", () => {
  it("扫到了整个 chatsession 目录（含子目录和页面本身）", () => {
    const files = Object.keys(sources);
    expect(files).toEqual(expect.arrayContaining(["./ChatSessionPage.tsx", "./JournalTranscript.tsx", "./journalFacts.ts", "./journalSteps.ts", "./rows/ToolRow.tsx", "./turns/tails.tsx"]));
    expect(files.length).toBeGreaterThanOrEqual(20);
  });

  it.each(Object.entries(sources))("%s 不引用 ChatItem 及其派生类型", (file, raw) => {
    const hits = codeLines(raw).filter((line) => /\b(?:ChatItem|ToolUseItem|ToolResultItem|PromptAck)\b/.test(line));
    expect(hits, file).toEqual([]);
  });

  it.each(Object.entries(sources))("%s 不导入吃 ChatItem 的入口", (file, raw) => {
    const code = codeLines(raw).join("\n");
    expect(importedNames(code).filter((name) => CHAT_ITEM_ENTRIES.includes(name)), file).toEqual([]);
  });

  // 按名字拦不住的两种写法直接禁掉：命名空间导入（J.journalToChatItems）和动态 import()。目录里本来就没有。
  it.each(Object.entries(sources))("%s 不用命名空间导入、不用动态 import", (file, raw) => {
    const code = codeLines(raw).join("\n");
    expect(code, file).not.toMatch(/\bimport\s+\*\s+as\b/);
    expect(code, file).not.toMatch(/\bimport\s*\(/);
  });

  it("前端任何地方都不把吃 ChatItem 的入口换个名字转出去", () => {
    const names = CHAT_ITEM_ENTRIES.join("|");
    const reexport = new RegExp(String.raw`export\s*\{[^}]*\b(?:${names})\s+as\s+\w+|export\s+const\s+\w+\s*=\s*(?:${names})\b`);
    expect(Object.keys(allSources).length).toBeGreaterThan(200);
    const hits = Object.entries(allSources).filter(([, raw]) => reexport.test(codeLines(raw).join("\n"))).map(([file]) => file);
    expect(hits).toEqual([]);
    expect(reexport.test(`export { journalToChatItems as toRows } from "./journal";`)).toBe(true);
    expect(reexport.test(`export const toRows = journalToChatItems;`)).toBe(true);
  });

  it.each(Object.entries(sources))("%s 不给停靠栏、消息导航传 items", (file, raw) => {
    const code = codeLines(raw).join("\n");
    expect(code, file).not.toMatch(/<(?:DockWork|UserMessageNav)\b[^>]*\bitems=/);
  });

  it("外壳：不再把日志换成 ChatItem，手机轮询对日志会话不写外壳的时间线", () => {
    const code = codeLines(`${chatWindowSource}\n${sessionTitleActionsSource}\n${timelineSyncSource}`).join("\n");
    expect(code).not.toMatch(/\bjournalToChatItems\b/);
    expect(code).toMatch(/const journalOwned = next\.journal;/);
    // 预取快照对日志会话也不记 ChatItem。
    expect(code).toMatch(/items: next\.journal \? \[\] : reduceChatEvents/);
    // 外壳在对话会话下的 PR 链接、改过的文件、导出都读日志条目。
    expect(code).toMatch(/pullRequestUrlsOfSteps\(journalSteps\)/);
    expect(code).toMatch(/conversation: journalConversation/);
  });

  it("扫描本身拦得住：别名导入、类型引用、给停靠栏传 items 都会命中", () => {
    expect(importedNames(`import { journalToChatItems as toRows } from "../../chat/journal";`)).toContain("journalToChatItems");
    expect(importedNames(`import { type ChatItem, agentName } from "../../api";`)).toContain("ChatItem");
    expect(importedNames(`import { Message } from "../chat/Message";`).filter((name) => CHAT_ITEM_ENTRIES.includes(name))).toEqual(["Message"]);
    // 含 // 的字符串不会让同一行后半段逃过（旧扫描的漏洞）。
    expect(codeLines(`const url = "https://x"; journalToChatItems(list);`).join("\n")).toMatch(/journalToChatItems/);
    expect(`<DockWork sessionId={1} items={items} />`).toMatch(/<(?:DockWork|UserMessageNav)\b[^>]*\bitems=/);
  });
});
