// 派出任务的场景（tasks）：停靠区一个入口，列出执行者、Agent 自带的子任务和后台命令。右侧面板看执行者的对话、审批和记录。
// ?tasks=busy（默认，含提问和审批）| calm（都在跑）| states（出错、完成、暂停、停止）| own（只有自带的）| none（什么都没派）；?open=0 不展开面板。
import type { ChatHistory } from "../src/api";
import type { Delegation } from "../src/generated/contracts/Delegation";
import type { DelegationEvent } from "../src/generated/contracts/DelegationEvent";
import type { JournalBody } from "../src/generated/contracts/JournalBody";
import type { JournalItem } from "../src/generated/contracts/JournalItem";
import { chatUi, descriptors } from "../src/test/agents";
import { savePanel } from "../src/views/chat/panelTabs";
import { CHAT_SESSION_ID, FIXED_NOW } from "./fixtures";

type Lang = "zh" | "en";
const CWD = "C:/dev/web-app";
const WORDS = {
  zh: {
    ask: "登录页校验、导出接口的测试、依赖升级，这三件事一起做。",
    plan: "三件事互不相关，我同时派出去，各用自己的 worktree。有结果我会逐件核对。",
    goals: ["统一登录页的表单校验规则", "给导出接口补上单元测试", "升级构建依赖并确认能打包", "整理旧的错误码说明"],
    news: ["已把三处校验改成共用规则，正在跑测试", "空表导出时返回空文件还是报错？", "已升级 12 个依赖，准备重新安装", "已合并重复的错误码，共 34 条"],
    work: "先看现有的导出实现和测试，再确定要补哪些情况。",
    found: "空表时现在会返回 `500`。两种处理都说得通，需要你定一下。",
    approve: "安装升级后的依赖",
    subtasks: ["查清导出接口的调用方", "核对依赖的许可证"], server: "启动开发服务", types: "类型检查",
  },
  en: {
    ask: "Do these three together: sign-in validation, export API tests and dependency upgrades.",
    plan: "These are unrelated, so I will run them side by side, each in its own worktree, and review every result.",
    goals: ["Unify the sign-in form validation rules", "Add unit tests for the export API", "Upgrade build dependencies and verify the bundle", "Tidy up the old error code notes"],
    news: ["Three checks now share one rule set, running tests", "Should an empty table export an empty file or fail?", "Upgraded 12 dependencies, ready to reinstall", "Merged duplicate codes, 34 in total"],
    work: "I will read the current export code and tests, then decide which cases are missing.",
    found: "An empty table currently returns `500`. Both options are reasonable, so I need your call.",
    approve: "Install the upgraded dependencies",
    subtasks: ["Find every caller of the export API", "Check dependency licences"], server: "Start the dev server", types: "Type check",
  },
};

function journal(bodies: JournalBody[], state: "running" | "completed" = "running"): JournalItem[] {
  const start = FIXED_NOW - 240_000;
  const turn: JournalBody = { kind: "turn", turnId: "t", state, startedAt: start };
  return [turn, ...bodies].map((body, i) => ({
    id: `i${i}`, ord: i, seq: i + 1, turnId: "t", createdAt: start + i * 9000, updatedAt: start + i * 9000 + (body.kind === "tool_call" ? 48_000 : 0), body,
  }));
}
const say = (role: "user" | "assistant", text: string): JournalBody => ({ kind: "message", role, text, state: "completed" });

export function taskSceneMock(lang: Lang, q: URLSearchParams, chat: (cmd: string) => unknown) {
  const w = WORDS[lang];
  const mode = q.get("tasks") ?? "busy";
  const event = (n: number, kind: DelegationEvent["kind"], body: string): DelegationEvent => ({
    id: `e${n}-${kind}`, dispatchId: `d${n}`, version: 2, kind, body, evidence: null, createdAt: FIXED_NOW - 60_000 * (6 - n) - (kind === "request" ? 95_000 : 0),
    delivery: kind === "progress" ? "recorded" : "acked", claimId: null, targetId: kind === "request" ? 100 + n : CHAT_SESSION_ID, senderId: 100 + n,
  });
  const task = (n: number, state: Delegation["state"], news: DelegationEvent["kind"]): Delegation => ({
    runId: `r${n}`, taskId: `task${n}`, number: n, parentId: CHAT_SESSION_ID, childId: 100 + n, childNativeId: `n${n}`, dispatchId: `d${n}`,
    version: 2, generation: 1, goal: w.goals[n - 1], cwd: CWD, profileId: null, provider: "claude", model: "claude-sonnet-5-6",
    workspaceWrite: true, state, canReassign: false, events: [event(n, "request", w.goals[n - 1]), event(n, news, w.news[n - 1])],
  });
  const all = mode === "none" || mode === "own" ? [] : mode === "calm"
    ? [task(1, "running", "progress"), task(2, "running", "progress"), task(3, "running", "progress")]
    : mode === "states" ? [
      { ...task(1, "failed", "failure"), canReassign: true, events: [event(1, "request", w.goals[0]), event(1, "failure", "delegation/resume_failed")] },
      task(2, "submitted", "result"), task(3, "paused", "progress"), task(4, "stopped", "progress"),
    ]
    : [task(1, "running", "progress"), task(2, "waiting", "question"), task(3, "running", "progress"), task(4, "submitted", "result")];
  const waiting = mode === "busy" ? [103] : [];
  const command = "bun install --frozen-lockfile=false";
  const helper = (title: string, state: "running" | "completed"): JournalBody =>
    ({ kind: "tool_call", name: "Agent", toolKind: "agent", title, detail: null, state, background: state === "running", output: "ok" });
  const shell = (title: string, line: string, state: "running" | "completed"): JournalBody =>
    ({ kind: "tool_call", name: "Bash", toolKind: "run", title: line, detail: { kind: "command", command: line, description: title }, output: "ok", state, background: state === "running" });
  const own = mode === "none" ? [] : [helper(w.subtasks[1], "completed"), helper(w.subtasks[0], "running"), shell(w.types, "bunx tsc --noEmit", "completed"), shell(w.server, "bun run dev", "running")];
  const logs: Record<number, JournalItem[]> = {
    [CHAT_SESSION_ID]: journal([say("user", w.ask), say("assistant", w.plan), ...own]),
    101: journal([say("user", w.goals[0]), say("assistant", w.news[0])]),
    102: journal([say("user", w.goals[1]), say("assistant", w.work),
      { kind: "tool_call", name: "Read", toolKind: "read", title: "src/export/table.ts", detail: { kind: "read", path: "src/export/table.ts", offset: null, limit: null }, output: "182 lines", state: "completed" },
      { kind: "tool_call", name: "Bash", toolKind: "run", title: "bun test src/export", detail: { kind: "command", command: "bun test src/export", description: null }, output: "4 pass\n1 fail", state: "failed", exitCode: 1 },
      say("assistant", w.found)], "completed"),
    103: journal([say("user", w.goals[2]), say("assistant", w.news[2]),
      { kind: "request", requestId: "acp-103-1", requestKind: "approval", toolName: "Bash", title: w.approve, input: JSON.stringify({ command }), state: "pending" }]),
    104: journal([say("user", w.goals[3]), say("assistant", w.news[3])], "completed"),
  };
  if (q.get("open") !== "0") {
    const shown = q.get("task");
    savePanel(CHAT_SESSION_ID, { tabs: [{ key: "tasks", type: "tasks", ...(shown ? { task: shown } : {}) }], active: "tasks", visible: true, expanded: false });
  }
  return (cmd: string, args: unknown): unknown => {
    const sid = (args as { sessionId?: number } | undefined)?.sessionId ?? CHAT_SESSION_ID;
    switch (cmd) {
      case "host_os": return "windows";
      case "agent_chat_ui": return chatUi("claude");
      case "list_agents":
      case "list_all_agents": return descriptors(["claude"]);
      case "delegation_get": return [...all].reverse().find((item) => item.state !== "accepted" && item.state !== "stopped") ?? null;
      case "delegation_tasks": return all.filter((item) => item.state !== "accepted" && item.state !== "stopped");
      case "delegation_history": return [...all].reverse();
      case "awaiting_interaction_sessions": return waiting;
      case "probe_subagent_states": return {};
      case "pending_interaction": return waiting.includes(sid) ? { question: null, approval: {
        sessionId: sid, requestId: "acp-103-1", provider: "claude", toolName: "Bash", description: w.approve,
        input: JSON.stringify({ command }), permissionSuggestions: [], answerable: true,
      } } : { question: null, approval: null };
      case "chat_journal_snapshot":
      case "chat_journal_since": return { sessionId: sid, cursor: 1, from: 0, reset: true, items: logs[sid] ?? [] };
      case "get_chat_history": return {
        ...(chat(cmd) as ChatHistory), sessionId: sid, items: [], todos: [], pendingReview: null, chatSession: true, acp: true, journal: true, chatTaskStop: "all",
        ptyManaged: false, busySubagents: 0, busyShells: 0, lastUserText: null, lastAiText: null, ...(sid === CHAT_SESSION_ID ? {} : { status: sid === 102 || sid === 104 ? "waiting" : "running", title: w.goals[sid - 101] }),
      };
      default: return undefined;
    }
  };
}
