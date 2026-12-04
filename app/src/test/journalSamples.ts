// 对话会话时间线的固定样例：每类日志条目、每种工具状态各摆一条，视觉截图（visual/desktop.tsx 的 journal-* 场景）
// 和行组件单测共用这一份。时间戳从固定时刻排起，截图逐像素可复现。
// 条目形状照后端适配器真实写出的（acp/journal.rs、claude.rs、codex.rs 的单测样本）。

import type { JournalBody } from "../generated/contracts/JournalBody";
import type { JournalItem } from "../generated/contracts/JournalItem";

export const JOURNAL_SAMPLE_T0 = 1_780_000_000_000 - 3_600_000;

export function journalSampleItems(lang: "zh" | "en" = "zh"): JournalItem[] {
  const zh = lang === "zh";
  const out: JournalItem[] = [];
  let ord = 0;
  let clock = JOURNAL_SAMPLE_T0;
  const add = (id: string, body: JournalBody, turnId: string | undefined, spanMs = 2_000) => {
    const createdAt = clock;
    clock += spanMs;
    out.push({ id, ord: ++ord, seq: ord, ...(turnId ? { turnId } : {}), createdAt, updatedAt: clock, body });
  };
  const turn = (turnId: string, state: "running" | "completed" | "interrupted" | "failed", startedAt: number, completedAt?: number) =>
    add(`turn:${turnId}`, { kind: "turn", turnId, state, startedAt, ...(completedAt != null ? { completedAt } : {}) }, turnId, 0);

  // ── 回合 1：读文件、跑命令、改文件，命令失败一次，最后回答（带 Markdown）。
  const t1 = clock;
  turn("t1", "completed", t1, t1 + 60_000);
  add("u1", { kind: "message", role: "user", text: zh ? "登录页的表单校验有问题，帮我看看并修好。" : "The login form validation is broken, please fix it.", state: "completed" }, "t1");
  add("r1", { kind: "message", role: "reasoning", text: zh ? "先读表单组件，找到校验逻辑，再跑一下现有测试确认问题。" : "Read the form component first, find the validation, then run the tests.", state: "completed" }, "t1");
  add("c1", { kind: "tool_call", name: "Read", toolKind: "read", title: "src/LoginForm.tsx", detail: { kind: "read", path: "src/LoginForm.tsx", offset: null, limit: null }, input: "{\"file_path\":\"src/LoginForm.tsx\"}", output: "export function LoginForm() { … }", state: "completed" }, "t1");
  add("c2", { kind: "tool_call", name: "Bash", toolKind: "run", title: "bun test src/LoginForm.test.tsx", detail: { kind: "command", command: "bun test src/LoginForm.test.tsx", description: zh ? "跑表单测试" : "Run form tests" }, output: "1 fail\n  ✗ rejects empty email\n2 pass", state: "failed", exitCode: 1 }, "t1");
  add("d1", { kind: "diff", state: "completed", files: [{ path: "src/LoginForm.tsx", op: "update", hunks: [{ old_start: 12, new_start: 12, lines: [" const rules = {", "-  email: (v) => v.length > 0,", "+  email: (v) => /\\S+@\\S+/.test(v.trim()),", " };"] }], added: 1, removed: 1, truncated: false }] }, "t1");
  add("d2", { kind: "diff", state: "completed", files: [{ path: "src/LoginForm.test.tsx", op: "add", hunks: [{ old_start: 0, new_start: 1, lines: ["+it(\"rejects blank email\", () => {", "+  expect(validate(\"  \")).toBe(false);", "+});"] }], added: 3, removed: 0, truncated: false }] }, "t1");
  add("c3", { kind: "tool_call", name: "Bash", toolKind: "run", title: "bun test src/LoginForm.test.tsx", detail: { kind: "command", command: "bun test src/LoginForm.test.tsx", description: null }, output: "3 pass", state: "completed", exitCode: 0 }, "t1");
  add("a1", { kind: "message", role: "assistant", text: zh
    ? "改好了。问题出在邮箱规则只判断了**非空**，空格也能通过。\n\n- 规则改成去掉首尾空格后匹配 `\\S+@\\S+`\n- 补了一条空白邮箱的测试\n\n| 测试 | 结果 |\n|---|---|\n| rejects blank email | 通过 |"
    : "Fixed. The email rule only checked for **non-empty**, so blanks passed.\n\n- Trim before matching `\\S+@\\S+`\n- Added a blank-email test", state: "completed" }, "t1");

  // ── 回合 2：重试、审批与提问的记录、计划、子代理、被中断的命令，回合以中断收尾。
  const t2 = clock;
  turn("t2", "interrupted", t2, t2 + 90_000);
  add("u2", { kind: "message", role: "user", text: zh ? "再把注册页也按同样的规则改一遍。" : "Apply the same rule to the signup page.", state: "completed" }, "t2");
  add("s1", { kind: "status", presentation: "retry", label: zh ? "正在重试（第 1 次）" : "Retrying (1)", text: "overloaded_error" }, "t2");
  add("q1", { kind: "request", requestId: "req-1", requestKind: "approval", toolName: "Bash", title: "npm run lint -- --fix", input: "{\"command\":\"npm run lint -- --fix\"}", state: "resolved", answer: "allow" }, "t2");
  add("q2", { kind: "request", requestId: "req-2", requestKind: "question", toolName: "AskUserQuestion", title: "AskUserQuestion", input: "{}", state: "resolved", answer: JSON.stringify({ [zh ? "注册页要不要也校验手机号？" : "Validate phone on signup too?"]: zh ? "要" : "Yes" }) }, "t2");
  add("q3", { kind: "request", requestId: "req-3", requestKind: "approval", toolName: "Write", title: "Write", input: "{\"file_path\":\"src/Signup.tsx\"}", state: "cancelled" }, "t2");
  add("p1", { kind: "status", presentation: "plan", text: zh ? "# 注册页校验\n\n1. 抽出共用的 rules\n2. 注册页接上手机号规则\n3. 补测试" : "# Signup validation\n\n1. Extract shared rules\n2. Add phone rule\n3. Tests" }, "t2");
  add("c4", { kind: "tool_call", name: "Task", toolKind: "agent", title: zh ? "检查其他表单有没有同样的问题" : "Check other forms for the same bug", input: "{}", output: zh ? "另外两个表单没有这个问题。" : "The other two forms are fine.", state: "completed" }, "t2", 30_000);
  add("c5", { kind: "tool_call", name: "WebSearch", toolKind: "web", title: "phone number regex", detail: { kind: "web", url: null, query: "phone number regex", more: 0 }, state: "completed", output: "…" }, "t2");
  add("c6", { kind: "tool_call", name: "Bash", toolKind: "run", title: "bun run dev", detail: { kind: "command", command: "bun run dev", description: null }, state: "interrupted" }, "t2");
  add("s2", { kind: "status", presentation: "interrupted", text: "" }, "t2");

  // ── 回合之间的提示行：压缩、出错、普通提示、读不懂的种类、清空。
  add("s3", { kind: "status", presentation: "compaction", text: "" }, undefined);
  const t3 = clock;
  turn("t3", "failed", t3, t3 + 5_000);
  add("u3", { kind: "message", role: "user", text: zh ? "继续" : "Continue", state: "completed" }, "t3");
  add("s4", { kind: "status", presentation: "error", label: zh ? "回合出错" : "Turn failed", text: "API Error: 529 overloaded" }, "t3");
  add("s5", { kind: "status", presentation: "notice", text: zh ? "已切换到 Sonnet 5.5" : "Switched to Sonnet 5.5" }, undefined);
  add("s6", { kind: "status", presentation: "something-new", text: zh ? "Agent 报了一条新种类的提示" : "A new kind of notice" }, undefined);
  add("s7", { kind: "status", presentation: "clear", text: "" }, undefined);

  // ── 回合 4：还在跑（思考在写、命令在跑、回复在写）。
  const t4 = clock;
  turn("t4", "running", t4);
  add("u4", { kind: "message", role: "user", text: zh ? "顺便把密码强度提示加上。" : "Also add a password strength hint.", state: "completed" }, "t4");
  add("r4", { kind: "message", role: "reasoning", text: zh ? "密码强度按长度和字符种类打分……" : "Score by length and character classes…", state: "running" }, "t4");
  add("c7", { kind: "tool_call", name: "Bash", toolKind: "run", title: "bun test --watch", detail: { kind: "command", command: "bun test --watch", description: null }, state: "running" }, "t4");
  add("a4", { kind: "message", role: "assistant", text: zh ? "正在加强度提示，" : "Adding the hint,", state: "running" }, "t4");
  return out;
}
