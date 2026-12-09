// 视觉回归 harness 共用的假数据：在演示用的那段假会话（src/demo/chatData.ts）上加长内容、
// 补「更改」面板要的 git 接口。只给 app/visual/ 下的截图页用，不进产品构建。
import { CHAT_SESSION_ID } from "../src/demo/chatData";
import { makeSession } from "../src/demo/data";
import multiForgeDecisions from "../src/views/chat/__fixtures__/lead/multi-forge.decisions.md?raw";
import multiForgeProgress from "../src/views/chat/__fixtures__/lead/multi-forge.progress.tail.md?raw";

/// 与 src/demo/*Embed.tsx 同一个冻结时刻，时间戳在两次拍摄间不漂。
export const FIXED_NOW = 1_780_000_000_000;

const fence = "```";

/// 长内容：超长路径/链接、宽表格、代码块、长单词、引用、列表，外加一条长输出工具卡和一条报错工具卡。
/// 插在演示会话最后一条 git push（审批卡对应的那条）之前，审批卡仍在最底下。
export function longItems(lang: "zh" | "en", ts: string): unknown[] {
  const zh = lang === "zh";
  const user = zh
    ? "请看一下 C:\\Users\\someone\\Desktop\\workspace\\very-long-project-name\\packages\\frontend\\src\\components\\authentication\\forms\\LoginFormWithValidation.tsx 这个文件，还有这个链接 https://github.com/example-org/example-repository/blob/main/packages/frontend/src/components/LoginForm.tsx#L120-L180 里的写法。"
    : "Please look at C:\\Users\\someone\\Desktop\\workspace\\very-long-project-name\\packages\\frontend\\src\\components\\authentication\\forms\\LoginFormWithValidation.tsx and the approach in https://github.com/example-org/example-repository/blob/main/packages/frontend/src/components/LoginForm.tsx#L120-L180.";
  const para = zh
    ? "这是一段很长的段落，用来检查消息列宽在超宽窗口下是否限制在可读宽度内，而不是把一行拉得很长导致阅读困难。".repeat(4)
    : "This is a long paragraph used to check that the message column keeps a readable width on very wide windows instead of stretching a line across the whole screen. ".repeat(3);
  const md = [
    zh ? "下面是改动说明：" : "Here is a summary of the changes:",
    "",
    zh ? "| 文件 | 改动前 | 改动后 | 说明 |" : "| File | Before | After | Notes |",
    "|---|---|---|---|",
    zh ? "| src/components/authentication/forms/LoginForm.tsx | 182 行 | 120 行 | 删掉重复校验 |" : "| src/components/authentication/forms/LoginForm.tsx | 182 lines | 120 lines | Removed duplicate checks |",
    zh ? "| src/schemas/login.ts | 0 | 64 | 新增 |" : "| src/schemas/login.ts | 0 | 64 | New |",
    "",
    fence + "ts",
    "export const loginSchema = z.object({ email: z.string().email({ message: 'Please enter a valid email address' }), password: z.string().min(8).max(128) });",
    "export type LoginInput = z.infer<typeof loginSchema>;",
    fence,
    "",
    (zh ? "长 inline code：" : "Long inline code: ") + "`C:/Users/someone/Desktop/workspace/very-long-project-name/packages/frontend/src/components/LoginForm.tsx`",
    "",
    "Pneumonoultramicroscopicsilicovolcanoconiosis_Pneumonoultramicroscopicsilicovolcanoconiosis_Pneumonoultramicroscopicsilicovolcanoconiosis",
    "",
    zh ? "> 引用一段比较长的话，看看引用块在窄窗下如何换行，以及左边框是否和正文对齐。" : "> A fairly long quote to see how the blockquote wraps in a narrow window and whether its left border lines up with the text.",
    "",
    zh ? "1. 第一项\n2. 第二项，带嵌套列表：\n   - 嵌套 A\n   - 嵌套 B" : "1. First item\n2. Second item, with a nested list:\n   - Nested A\n   - Nested B",
  ].join("\n");
  const testOut = Array.from({ length: 40 }, (_, i) => ` ✓ src/components/LoginForm.test.tsx > case ${i} validates the login form input correctly`).join("\n");
  return [
    { type: "user_text", id: "vx-u1", timestamp: ts, text: user },
    { type: "assistant_text", id: "vx-a1", timestamp: ts, text: md },
    { type: "tool_use", id: "vx-t1", timestamp: ts, name: "Bash", kind: "run", summary: "cd packages/frontend && npx vitest run src/components/LoginForm.test.tsx --reporter=verbose" },
    { type: "tool_result", id: "vx-r1", timestamp: ts, tool_use_id: "vx-t1", text: testOut, is_error: false },
    { type: "tool_use", id: "vx-t2", timestamp: ts, name: "Read", kind: "read", summary: "packages/frontend/src/components/authentication/forms/LoginFormWithValidation.tsx" },
    { type: "tool_result", id: "vx-r2", timestamp: ts, tool_use_id: "vx-t2", text: "error: ENOENT no such file or directory", is_error: true },
    { type: "assistant_text", id: "vx-a2", timestamp: ts, text: para },
  ];
}

/// 把长内容插进 get_chat_history 的结果（插在最后一条 tool_use 之前）。
export function withLongItems(history: unknown, lang: "zh" | "en"): unknown {
  const h = history as { items: unknown[] };
  const ts = new Date(FIXED_NOW).toISOString();
  const items = [...h.items];
  items.splice(items.length - 1, 0, ...longItems(lang, ts));
  return { ...h, items };
}

/// 「新消息」分隔线（chat/newRows.tsx）的补看场景：截图步骤先让窗口失焦、把 window.__visualAway 置真，
/// 之后的轮询多带回几条「离开期间」写的消息（含一段长思考，拍展开后的限高），再让窗口回到前台。
export function withAwayItems(history: unknown, lang: "zh" | "en"): unknown {
  if (!(window as { __visualAway?: boolean }).__visualAway) return history;
  const h = history as { items: unknown[] };
  const ts = new Date(FIXED_NOW).toISOString();
  const zh = lang === "zh";
  const thought = Array.from({ length: 40 }, (_, i) => zh
    ? `${i + 1}. 检查校验规则的第 ${i + 1} 个分支：邮箱与手机号两套正则要分开处理，空值先拦下。`
    : `${i + 1}. Check branch ${i + 1} of the validation rules: email and phone patterns are handled separately, empty values first.`).join("\n");
  return { ...h, items: [...h.items,
    { type: "assistant_text", id: "away-a1", timestamp: ts, text: zh ? "测试全部通过。我再看一遍边界情况。" : "All tests pass. Let me look at the edge cases once more." },
    { type: "reasoning", id: "away-r1", timestamp: ts, text: thought },
    { type: "assistant_text", id: "away-a2", timestamp: ts, text: zh ? "边界情况也覆盖到了，可以合并。" : "Edge cases are covered too. Ready to merge." },
  ] };
}

/// 「更改」面板：一个仓库、三个工作区改动 + 一个「本分支已提交」文件，带 PR 状态（git_forge_status）。
export function scmMock(cmd: string): unknown {
  if (cmd === "git_changes_overview") {
    return [{
      root: "C:/dev/web-app", name: "web-app", isCwdRepo: true,
      summary: {
        gitAvailable: true, isRepo: true, branch: "refactor/login-schema", ahead: 2, behind: 0,
        files: [
          { path: "src/schemas/login.ts", status: "U", additions: 18, deletions: 0 },
          { path: "src/components/LoginForm.tsx", status: "M", additions: 6, deletions: 21 },
          { path: "src/components/LoginForm.test.tsx", status: "M", additions: 9, deletions: 2 },
        ],
        upstream: "origin/refactor/login-schema", unpushed: 2, pushTarget: "origin/refactor/login-schema",
      },
      base: "abc123", baseLabel: "main",
      committed: [{ path: "README.md", status: "M", additions: 3, deletions: 1 }],
      detailed: true,
    }];
  }
  if (cmd === "git_forge_status") {
    return {
      gh: "ok", ghTooOld: false, repoUrl: "https://github.com/example/web-app", compareUrl: null,
      mergeMethods: ["squash", "merge"], lastMergeMethod: "squash",
      pr: {
        number: 162, state: "open", url: "https://github.com/example/web-app/pull/162", title: "重构登录页表单校验",
        baseRef: "main", headRef: "refactor/login-schema", headOid: "deadbeef", mergeable: "MERGEABLE", mergeState: "CLEAN",
        checks: [{ name: "CI / test (windows)", state: "pass", url: null }, { name: "CI / clippy", state: "pending", url: null }],
        checksSummary: "pending",
      },
      prDefaults: { title: "重构登录页表单校验", body: "", base: "main", draft: false },
      repoChoices: [], repoRemote: "origin", repoNeedsChoice: false,
    };
  }
  return undefined;
}

export { CHAT_SESSION_ID };

/// 截图页就绪信号：shoot.mjs 在推进假时钟时轮询它。
export function markReady(): void {
  (window as unknown as { __visualReady: boolean }).__visualReady = true;
}

/// ── 对话流各种状态（重设计时补的场景，scene=flow-*）────────────────────────────
/// 一段会话里把 harness 原先拍不到的条目都摆出来：长用户消息（渐隐）、跨会话消息、思考、
/// 带 diff 的编辑卡、带输出的命令卡、子任务、Markdown 全家桶、回合报错、压缩分隔条、排队消息。
export function flowStateItems(lang: "zh" | "en", ts: string): unknown[] {
  const zh = lang === "zh";
  const longAsk = (zh
    ? "把登录页的校验规则全部收进一个 schema。下面是我现在的想法，逐条看一下有没有问题：\n"
    : "Move every login validation rule into one schema. My current thinking, check each point:\n")
    + Array.from({ length: 14 }, (_, i) => (zh ? `${i + 1}. 第 ${i + 1} 条规则要保留原来的报错文案，并且补一条单测。` : `${i + 1}. Rule ${i + 1} keeps its original error copy and gets a unit test.`)).join("\n");
  const cross = "Another Claude session sent a message:\n<cross-session-message from=\"uds:pipe\" from-name=\"" + (zh ? "复核会话" : "Review session") + "\" from-mode=\"bypass\">"
    + (zh ? "复核完了：`login.ts` 第 12 行的正则漏了加号别名，其余没问题。" : "Review done: the regex on line 12 of `login.ts` misses plus aliases, the rest is fine.")
    + "</cross-session-message>";
  // 本会话子代理发回来的话（<agent-message>，尾部带写给模型的须知）：改前整段当用户气泡摊开。
  const agentMsg = "Another Claude session sent a message:\n<agent-message from=\"abe934070ffd91bcb\">\n"
    + (zh ? "两个 worktree 的 git stash 互相取错了，我这边已恢复干净。\n建议所有并行任务改用补丁文件，不再用 stash。" : "Two worktrees popped each other's git stash. Mine is clean again.\nSuggest every parallel task switches to patch files instead of stash.")
    + "\n</agent-message>\n\nThat \"other Claude session\" is an agent working inside this same session — a subagent or teammate spawned on your user's behalf.";
  const md = [
    zh ? "## 改动小结" : "## Summary",
    "",
    zh ? "规则收进了 `src/schemas/login.ts`，细节见 [PR #162](https://github.com/example/web-app/pull/162)。" : "Rules now live in `src/schemas/login.ts`, see [PR #162](https://github.com/example/web-app/pull/162).",
    "",
    zh ? "### 还要注意" : "### Watch out",
    "",
    zh ? "- **密码长度**下限从 6 提到 8\n- 邮箱校验改用 `z.string().email()`\n- [ ] 文档还没更新\n- [x] 单测已补" : "- **Password length** minimum raised from 6 to 8\n- Email check now uses `z.string().email()`\n- [ ] Docs not updated yet\n- [x] Unit tests added",
    "",
    fence + "ts",
    "// 登录表单的唯一校验来源",
    "export const loginSchema = z.object({",
    "  email: z.string().email(),",
    "  password: z.string().min(8).max(128),",
    "  remember: z.boolean().default(false),",
    "});",
    "export type LoginInput = z.infer<typeof loginSchema>;",
    fence,
    "",
    zh ? "> 旧的 `isEmail` 工具函数可以删，没有别处引用。" : "> The old `isEmail` helper can go, nothing else imports it.",
    "",
    "---",
    "",
    zh ? "| 文件 | 增 | 删 |\n|---|---:|---:|\n| login.ts | 18 | 0 |\n| LoginForm.tsx | 6 | 21 |" : "| File | Added | Removed |\n|---|---:|---:|\n| login.ts | 18 | 0 |\n| LoginForm.tsx | 6 | 21 |",
  ].join("\n");
  return [
    { type: "user_text", id: "fs-u1", timestamp: ts, text: longAsk },
    { type: "reasoning", id: "fs-th", timestamp: ts, text: zh ? "先确认三个组件里各自的规则有没有冲突，再决定 schema 的字段。" : "First check whether the three components disagree, then decide the schema fields." },
    { type: "assistant_text", id: "fs-a1", timestamp: ts, text: zh ? "我先改 `LoginForm.tsx`，再跑一遍测试。" : "I'll edit `LoginForm.tsx` first, then run the tests." },
    { type: "tool_use", id: "fs-t1", timestamp: ts, name: "Edit", kind: "edit", summary: "src/components/LoginForm.tsx",
      detail: { kind: "edit", path: "src/components/LoginForm.tsx", old: "const next: Errors = {};", new: "const result = validateLogin(values);", replace_all: false, truncated: false } },
    { type: "tool_result", id: "fs-r1", timestamp: ts, tool_use_id: "fs-t1", text: "ok", is_error: false,
      patch: [{ old_start: 5, new_start: 5, lines: [
        " const submit = (values: FormValues) => {",
        "-  const next: Errors = {};",
        "-  if (!values.email.trim()) next.email = \"required\";",
        "+  const result = validateLogin(values);",
        "+  if (!result.ok) return setErrors(result.errors);",
        "   onSubmit(result.data);",
        " };",
      ] }] },
    { type: "tool_use", id: "fs-t2", timestamp: ts, name: "Bash", kind: "run", summary: "FORCE_COLOR=0 npx vitest run src/components --reporter=dot | tee \"out.log\"",
      detail: { kind: "command", command: "FORCE_COLOR=0 npx vitest run src/components --reporter=dot | tee \"out.log\"", description: zh ? "跑组件测试" : "Run component tests" } },
    { type: "tool_result", id: "fs-r2", timestamp: ts, tool_use_id: "fs-t2", text: " ✓ LoginForm.test.tsx (12)\n ✓ schema.test.ts (8)\n\n Test Files  2 passed (2)\n      Tests  20 passed (20)\nwarning: 1 deprecated API", is_error: false },
    { type: "tool_use", id: "fs-t3", timestamp: ts, name: "Agent", kind: "agent", summary: zh ? "复核 schema 的边界情况" : "Review schema edge cases",
      subagent: { description: zh ? "复核 schema 的边界情况" : "Review schema edge cases", agent_type: "Explore", count: 1 } },
    { type: "tool_result", id: "fs-r3", timestamp: ts, tool_use_id: "fs-t3", text: "done", is_error: false, subagent: { running: 0, completed: 1, failed: 0 } },
    // 失败的子任务、结论已交但它派出的后台活儿还在跑的子任务（次行「后台仍在运行」）。
    { type: "tool_use", id: "fs-t3b", timestamp: ts, name: "Agent", kind: "agent", summary: zh ? "迁移旧版校验函数" : "Migrate legacy validators",
      subagent: { description: zh ? "迁移旧版校验函数" : "Migrate legacy validators", agent_type: "general-purpose", count: 1 } },
    { type: "tool_result", id: "fs-r3b", timestamp: ts, tool_use_id: "fs-t3b", text: "API Error: 500", is_error: true, subagent: { running: 0, completed: 0, failed: 1 } },
    { type: "tool_use", id: "fs-t3c", timestamp: ts, name: "Agent", kind: "agent", summary: zh ? "跑一遍截图回归" : "Run the screenshot regression",
      subagent: { description: zh ? "跑一遍截图回归" : "Run the screenshot regression", agent_type: "general-purpose", count: 1 } },
    { type: "tool_result", id: "fs-r3c", timestamp: ts, tool_use_id: "fs-t3c", text: zh ? "截图回归已在后台启动，跑完会通知。" : "The screenshot regression is running in the background.", is_error: false, subagent: { running: 0, completed: 1, failed: 0, background_running: true } },
    { type: "assistant_text", id: "fs-a2", timestamp: ts, text: md },
    { type: "user_text", id: "fs-u2", timestamp: ts, text: cross },
    { type: "user_text", id: "fs-u2b", timestamp: ts, text: agentMsg },
    { type: "meta", id: "fs-m1", timestamp: ts, kind: "compact", compaction: { trigger: "auto", pre_tokens: 182000, summary: null } },
    { type: "user_text", id: "fs-u3", timestamp: ts, text: zh ? "顺手把文档也更新了。" : "Update the docs while you're at it." },
    { type: "tool_use", id: "fs-t4", timestamp: ts, name: "Agent", kind: "agent", summary: zh ? "更新 README 与迁移说明" : "Update README and migration notes",
      subagent: { description: zh ? "更新 README 与迁移说明" : "Update README and migration notes", agent_type: "general-purpose", count: 2 } },
    { type: "turn_error", id: "fs-e1", timestamp: ts, label: zh ? "服务过载" : "Overloaded", text: "API Error: 529 {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}" },
    { type: "prompt_queued", id: "fs-q1", timestamp: ts, text: zh ? "跑完之后再开一个 PR。" : "Open a PR after that finishes." },
  ];
}

/// AskUserQuestion 题面（scene=flow-question）：一道单选带说明、一道多选。
export function questionInput(lang: "zh" | "en"): string {
  const zh = lang === "zh";
  return JSON.stringify({ questions: [
    { header: zh ? "校验库" : "Library", question: zh ? "schema 用哪个校验库？" : "Which validation library for the schema?", multiSelect: false, options: [
      // preview：Claude 的选项预览（代码片段），提问卡里聚焦或选中哪个就显示哪个。
      { label: "Zod", description: zh ? "项目里已经在用，类型推导最好" : "Already in the project, best type inference", preview: "```ts\nconst Login = z.object({\n  email: z.string().email(),\n  password: z.string().min(8),\n});\n```" },
      { label: "Valibot", description: zh ? "体积更小，但要新增依赖" : "Smaller, but a new dependency", preview: "```ts\nconst Login = v.object({\n  email: v.pipe(v.string(), v.email()),\n  password: v.pipe(v.string(), v.minLength(8)),\n});\n```" },
      { label: "Yup", description: null },
    ] },
    { header: zh ? "范围" : "Scope", question: zh ? "哪些表单一起迁移？" : "Which forms should migrate too?", multiSelect: true, options: [
      { label: zh ? "注册" : "Sign-up", description: null },
      { label: zh ? "找回密码" : "Password reset", description: null },
    ] },
  ] });
}

/// ── 补看场景共用的假数据（qa-scenes.mjs 里的场景，桌面与手机 harness 都用）──────────────
/// @ 补全的候选（file_mention_candidates）：目录以 / 结尾，带一条超长路径看省略。
export const MENTION_CANDIDATES = [
  "src/", "src/schemas/login.ts", "src/components/LoginForm.tsx", "src/components/LoginForm.test.tsx",
  "packages/frontend/src/components/authentication/forms/LoginFormWithValidation.tsx", "README.md",
];

/// Lead 任务快照（lead_task_snapshot）：默认一张待作答的 B 类关卡，摘要够长（会出「展开」），三个选项带推荐；
/// kind=C 换成验收关卡（固定的「驳回 / 验收通过」两颗按钮）；long 用真实长路径压力测试窄屏换行。
/// SPEC 标题和进度给面板的任务名、最新进展用。
export function leadTask(lang: "zh" | "en", kind: "B" | "C" | "rich" | "long" = "B"): unknown {
  const zh = lang === "zh";
  if (kind === "rich" || kind === "long") return leadRichTask(zh, kind === "long");
  const verify = kind === "C";
  return {
    slug: "login-schema", phase: verify ? "verify" : "design", decisions: "",
    spec: zh ? "# 统一登录表单校验（login-schema）\n\n## 目的\n三个表单的校验规则对不上。" : "# Unify sign-in form validation (login-schema)\n\n## Goal\nThree forms drifted apart.",
    progress: zh
      ? `phase: ${verify ? "verify" : "design"}\n- 对比了三个表单的校验规则，差异记进 decisions.md\n- ${verify ? "做空第 2 轮：可以交付，两条低危已修" : "出了三个方案，做空在挑刺"}`
      : `phase: ${verify ? "verify" : "design"}\n- Compared the three forms' rules; diffs are in decisions.md\n- ${verify ? "Red team round 2: ready to ship, two low findings fixed" : "Three options drafted; the red team is poking holes"}`,
    checks: [
      { id: "c1", check: zh ? "12 个测试全部通过" : "All 12 tests pass", passes: true, waived: null, leader: false },
      { id: "c2", check: zh ? "PR 已开并通过 CI" : "PR opened and CI green", passes: false, waived: null, leader: true },
      // 验收场景多一条只差实测的（blocked），看「待实测」的显示。
      ...(verify ? [{ id: "c3", check: zh ? "beta 上用英文账户实发一条通知" : "Send a real notice to an English account on beta", passes: false, waived: null, leader: false,
        blocked: zh ? "要 beta 开机实测" : "Needs a beta host" }] : []),
    ],
    gate: verify ? {
      id: "g2", kind: "C", status: "pending", answer: null, options: [],
      // c1 的证据停在审查时的版本，交付版本之后又改过代码：卡片上会列出「证据版本与交付版本不一致」。
      review: { revision: "1a2b3c4", checks: [
        { id: "c1", check: zh ? "12 个测试全部通过" : "All 12 tests pass", passes: true, waived: null, leader: false, blocked: null,
          evidence: [{ command: zh ? "lead-redteam 审查" : "lead-redteam review", result: zh ? "通过" : "Pass", revision: "9f8e7d6", reference: "agents/redteam-1.md", limitations: "" }] },
        { id: "c2", check: zh ? "PR 已开并通过 CI" : "PR opened and CI green", passes: false, waived: null, leader: true, blocked: null },
        { id: "c3", check: zh ? "beta 上用英文账户实发一条通知" : "Send a real notice to an English account on beta", passes: false, waived: null, leader: false, blocked: zh ? "要 beta 开机实测" : "Needs a beta host" },
      ] },
      title: zh ? "登录校验统一完成" : "Sign-in validation unified",
      summary: zh
        ? "**怎么上手试**\n- 构建：分支 `refactor/login-schema`，重启 dev 实例\n- 打开登录页，邮箱填 `a@`，点登录\n- 应该看到：输入框下方提示「邮箱格式不对」，三个页面文案一致\n\n**结果**：12 个测试全过，三个表单共用 `src/schemas/login.ts`。"
        : "**How to try it**\n- Build: branch `refactor/login-schema`, restart the dev instance\n- Open sign-in, enter `a@`, press Sign in\n- Expect: \"Invalid email\" under the field, same copy on all three pages\n\n**Result**: all 12 tests pass; the three forms share `src/schemas/login.ts`.",
    } : {
      id: "g1", kind: "B", status: "pending", answer: null,
      title: zh ? "校验规则放前端还是后端" : "Validate on the client or the server",
      summary: zh
        ? "三个表单各写了一份校验，规则已经对不上。两种收法：\n\n- **前端 schema 复用**：规则收进 `src/schemas/login.ts`，三个表单共用，改动小、今天能完\n- **后端统一校验**：前端只做格式提示，以接口返回为准，更稳但要改接口\n- **两边都做**：前端先拦一遍，后端兜底\n\n我的建议是先做前端复用，后端兜底另开一个任务。\n\n影响面：登录、注册、找回密码三个页面；不动接口契约。"
        : "Three forms each carry their own validation and the rules have drifted. Options:\n\n- **Shared client schema**: move the rules into `src/schemas/login.ts`, small change, done today\n- **Server-side validation**: the client only hints, the API decides; sturdier but changes the API\n- **Both**: client first, server as the backstop\n\nI suggest the shared client schema now and a follow-up for the server.\n\nScope: sign-in, sign-up and password reset; the API contract stays.",
      options: [
        { id: "a", label: zh ? "前端 schema 复用" : "Shared client schema", detail: zh ? "改动小，今天能完" : "Small change, done today", recommended: true },
        { id: "b", label: zh ? "后端统一校验" : "Server-side validation", detail: zh ? "更稳，但要改接口" : "Sturdier, but changes the API", recommended: false },
        { id: "c", label: zh ? "两边都做" : "Both", detail: null, recommended: false },
      ],
    },
  };
}

/// Lead 面板三个页签的「真实内容」场景（kind=rich）：中文用真实任务目录的 decisions.md 与后端尾部截断后的
/// progress.md（样例在 src/views/chat/__fixtures__/lead/，测试共用同一份）；英文是同样结构的手写样本。
/// 验收清单覆盖：有证据 / 无证据、长文本、待实测、待 leader、已豁免，看「只有有内容的才可展开」。
function leadRichTask(zh: boolean, longPath = false): unknown {
  const evidence = (command: string, result: string) => ({ revision: "1315887c", command, result, reference: zh ? "progress.md「验证」一节" : "progress.md, Verification", limitations: zh ? "macOS 未实测" : "Not run on macOS" });
  const check = (id: string, text: string, over: Record<string, unknown> = {}) => ({ id, check: text, passes: false, waived: null, leader: false, blocked: null, ...over });
  return {
    slug: "20261118-multi-forge", phase: "verify", gate: null,
    // 后端从 progress.md 开头另取的「接续摘要」：中文样例是尾部截断后的 progress，里面已经没有这一节了，正好是长任务的样子。
    resumeSummary: (zh ? [
      "- 正在做：M6 CI 全绿（Windows detect 计时测试偶发失败，重跑通过）",
      "- 最近验证的版本：1315887c",
      "- 下一步：等 leader 决定是否合并 #197、#198",
      "- 阻塞：M5 要 leader 提供 gitlab.com 测试账号",
    ] : [
      "- Working on: M6 CI green (Windows detect timing test flaked once, passed on rerun)",
      "- Last verified build: 1315887c",
      "- Next: wait for the leader to decide on merging #197 and #198",
      "- Blocked: M5 needs a gitlab.com test account from the leader",
    ]).join("\n"),
    spec: zh ? "# 代码托管：多平台 PR（20261118-multi-forge）\n\n## 目的\n不只 GitHub。" : "# Code hosting: PRs beyond GitHub (20261118-multi-forge)\n\n## Goal\nNot only GitHub.",
    checks: [
      check("M1", zh ? "GitLab、Gitea、Bitbucket、Gitee 的 PR 列表、检查、合并、评论走统一接口" : "GitLab, Gitea, Bitbucket and Gitee PRs, checks, merge and comments go through one interface",
        { passes: true, evidence: [evidence("cargo test -p meowo-app --lib forge", zh ? "135 passed" : "135 passed")] }),
      check("M2", zh ? "设置里的「代码托管」分区" : "\"Code hosting\" section in Settings", { passes: true }),
      check("M3", longPath
        ? "C:/Users/a-very-long-user-name/.gemini/antigravity-cli/brain/a-very-long-session-identifier/scratch/a-very-long-output-directory/screen-shot-with-a-very-long-file-name.png"
        : zh ? "没账号时引导去设置添加" : "Without an account, point to Settings"),
      check("M4", zh ? "Gitee 与 Bitbucket 合并前再读一次头提交核对，核对与合并之间的窗口内被人推了新提交时，合并请求要被拒绝并给出可读的原因，不能静默合并旧的头提交" : "Before merging on Gitee and Bitbucket, re-read the head commit; if someone pushes in the window between the check and the merge, refuse with a readable reason instead of silently merging the old head"),
      check("M5", zh ? "gitlab.com 用个人访问令牌实测登录" : "Sign in to gitlab.com with a personal access token", { blocked: zh ? "要 leader 提供一个测试账号" : "Needs a test account from the leader" }),
      check("M6", zh ? "CI 全部通过" : "CI is green", { evidence: [evidence("gh pr checks 197", zh ? "Windows detect 计时测试失败一次，重跑通过" : "Windows detect timing test failed once, passed on rerun")] }),
      check("M8", zh ? "leader 在安装包里添加一个非 GitHub 账号试用" : "The leader adds a non-GitHub account in the installed build", { leader: true }),
      check("M9", zh ? "Azure DevOps" : "Azure DevOps", { waived: zh ? "D1 定了不做" : "Out of scope per D1" }),
    ],
    decisions: zh ? multiForgeDecisions : [
      "# Decisions", "",
      "## D1 Scope (2026-11-18, leader: \"go with your suggestion\")", "",
      "- Platforms: GitHub (.com + Enterprise), GitLab (.com + self-managed), Gitea/Forgejo (incl. Codeberg), Bitbucket Cloud; no Azure DevOps.",
      "- Sign-in: device code for github.com; personal access tokens elsewhere, stored in the system keychain.", "",
      "## D2 Drop the local gh (2026-11-18, leader: \"drop gh\")", "",
      "- Meowo no longer runs the local gh CLI; github.com uses an account plus the built-in client like every other host.",
      "- Without an account, point to Settings instead of erroring.", "",
      "## D3 Settings section (agent decision)", "",
      "One list for every host; no separate off switch.", "",
      "## D4 Accepted (2026-11-18, leader picked accept at gate C-20261118-multi-forge-1, no note)", "",
      "- Scope: the 9 frozen checks (M1–M9), build 032d0505.",
      "- Merging #197 and #198 still needs the leader's go-ahead.",
    ].join("\n"),
    progress: zh ? multiForgeProgress : [
      "phase: verify", "",
      "## 2026-11-18", "- Leader agreed to the scope (D1). Started on top of a56ea18d.", "",
      "## 2026-11-18 Implementation (branch feat/multi-forge)", "",
      "### Architecture", "- One PR/MR interface; the two GitHub paths moved behind it.", "",
      "### Coverage", "| Host | Sign-in | Merge |", "|---|---|---|", "| GitLab | Token | Yes |", "| Gitee | Token | Yes (head re-read) |", "",
      "## 2026-11-18 Review fixes", "- A 8abcee2c: GitLab refresh only flags re-login on 400/401 invalid_grant.", "- B 1ed437be: Gitea 405 now reads \"can't merge yet\".", "",
      "```", "cargo test -p meowo-app --lib forge  # 135 passed", "```", "",
      "## 2026-11-18 Verification (lead)", "- Three independent review rounds; all findings fixed (1315887c).", "- Published gate C-20261118-multi-forge-1 with 9 frozen checks.",
      "- Leader accepted; waiting for the merge decision.",
    ].join("\n"),
  };
}

/// 权限模式有可选项时（agent_chat_ui.mode_controls 带屏幕标记），点权限按钮才出菜单而不是直接轮换。
export const MODE_MARKERS = [
  { marker: "accept edits on", value: "acceptEdits" },
  { marker: "plan mode on", value: "plan" },
  { marker: "bypass permissions on", value: "bypassPermissions" },
];

/// 目录已删除的会话打开后的历史（只读回看）：已结束、进程不在、推得出原项目（门卡给「在 web-app 新开会话」）。
export const DIR_GONE_HISTORY = { status: "ended", connected: false, ptyManaged: false, endable: false, pendingReview: null, archived: true, cwdMissing: true, originRoot: "C:/dev/web-app" };

/// 「已完成」列表里混着目录已删除的会话（worktree 合并后被清理）：卡片第三行多一枚虚线标签。
/// 条数要多过一屏——列表是定高的 flex 列，卡片被压缩时标签会溢出到下一张卡上（2026-11-18 手机实拍）。
export function goneSessions(lang: "zh" | "en"): unknown[] {
  const zh = lang === "zh";
  const rows = zh
    ? [["重构登录页表单校验", "web-app", false], ["worktree 里修好的支付回调重复扣款，PR 已合并", "billing-fix-callback", true], ["补齐导出接口的单测", "api", false],
      ["升级依赖", "web-app", false], ["把夜间构建的缓存目录挪到工作区外", "infra-nightly", true], ["排查夜间构建失败", "infra", false],
      ["写发布说明", "docs", false], ["清理旧的特性开关", "web-app", false], ["统一错误码", "api", false]]
    : [["Refactor login form validation", "web-app", false], ["Fix the duplicate charge in the payment callback (worktree, PR merged)", "billing-fix-callback", true], ["Add tests for the export API", "api", false],
      ["Upgrade dependencies", "web-app", false], ["Move the nightly build cache out of the workspace", "infra-nightly", true], ["Investigate the nightly build failure", "infra", false],
      ["Write the release notes", "docs", false], ["Remove old feature flags", "web-app", false], ["Unify error codes", "api", false]];
  return rows.map(([title, project, gone], i) => {
    const one = makeSession({ title: title as string, project: project as string, status: "ended", connected: false, archived: true, agoMin: 30 + i * 90, provider: (["claude", "codex", "kimi"] as const)[i % 3] });
    one.session.id = 300 + i;
    one.archived_at = FIXED_NOW - i * 3_600_000;
    return gone ? { ...one, cwd_missing: true } : one;
  });
}

/// 手机列表卡的「最后一句回复」：长文本两行省略、中文、带 Markdown 符号（加粗、行内代码、列表、
/// 代码围栏、链接）的原文都要清成干净的一段；没有回复的会话不出这一行。
export function replySessions(lang: "zh" | "en"): unknown[] {
  const zh = lang === "zh";
  const rows: [string, string, "running" | "waiting" | "ended", string | null, boolean?][] = zh
    ? [
      ["重构登录页表单校验", "web-app", "running", "改完了，**12 个测试全部通过**。规则都收进了 `src/schemas/login.ts`，`LoginForm` 里的重复判断删掉了。接下来推到远端分支，再开 PR 给你看。"],
      ["修支付回调的重复扣款", "billing", "waiting", "## 结论\n\n- 重复扣款来自回调**重试**没有幂等键\n- 已在 `payment_callback` 加唯一约束\n\n要我顺手补一条回归测试吗？"],
      ["排查夜间构建失败", "infra", "waiting", "```bash\nnpm ci\n```\n缓存目录权限不对，详见 [构建日志](https://ci.example/run/42)。", true],
      ["补齐导出接口的单测", "api", "ended", "Done."],
      ["新会话", "docs", "ended", null],
    ]
    : [
      ["Refactor login form validation", "web-app", "running", "Done, **all 12 tests pass**. The rules now live in `src/schemas/login.ts` and the duplicate checks in `LoginForm` are gone. Next I'll push to the remote branch and open a PR for you to review."],
      ["Fix duplicate charge in payment callback", "billing", "waiting", "## Findings\n\n- The duplicate charge comes from callback **retries** without an idempotency key\n- Added a unique constraint on `payment_callback`\n\nWant me to add a regression test too?"],
      ["Investigate the nightly build failure", "infra", "waiting", "```bash\nnpm ci\n```\nThe cache directory has the wrong permissions, see [the build log](https://ci.example/run/42).", true],
      ["Add tests for the export API", "api", "ended", "Done."],
      ["New session", "docs", "ended", null],
    ];
  return rows.map(([title, project, status, lastAi, errored], i) => {
    const one = makeSession({ title, project, status, lastAi, agoMin: 1 + i * 7, provider: (["claude", "kimi", "codex"] as const)[i % 3] });
    one.session.id = 400 + i;
    return errored ? { ...one, errored: true } : one;
  });
}

/// 侧栏「在外部终端运行」分组（2026-12-05）：三条 Meowo 里的会话（在跑、等待输入、已结束）+ 三条在外部终端里跑的会话
/// （一条在跑、一条等待输入、一条是 Claude Code 自己的后台会话——后者不给「继续」）。第一条是对话区打开的那条。
export function externalSessions(lang: "zh" | "en"): unknown[] {
  const zh = lang === "zh";
  const rows: [string, string, "running" | "waiting" | "ended", boolean, boolean, "claude" | "codex" | "kimi"][] = zh
    ? [
      ["重构登录页表单校验", "web-app", "running", false, false, "claude"],
      ["修支付回调的重复扣款", "billing", "waiting", false, false, "codex"],
      ["补齐导出接口的单测", "api", "ended", false, false, "kimi"],
      ["排查夜间构建失败", "infra", "running", true, false, "claude"],
      ["给发布脚本加回滚", "deploy", "waiting", true, false, "codex"],
      ["整理依赖升级清单", "web-app", "running", true, true, "claude"],
    ]
    : [
      ["Refactor login form validation", "web-app", "running", false, false, "claude"],
      ["Fix duplicate charge in payment callback", "billing", "waiting", false, false, "codex"],
      ["Add tests for the export API", "api", "ended", false, false, "kimi"],
      ["Investigate the nightly build failure", "infra", "running", true, false, "claude"],
      ["Add rollback to the release script", "deploy", "waiting", true, false, "codex"],
      ["Collect the dependency upgrade list", "web-app", "running", true, true, "claude"],
    ];
  return rows.map(([title, project, status, external, background, provider], i) => {
    const one = makeSession({ title, project, status, connected: status !== "ended", agoMin: 2 + i * 11, provider });
    one.session.id = i === 0 ? CHAT_SESSION_ID : 400 + i;
    return { ...one, external, background };
  });
}

/** 手机列表按工作区分组（2026-12-05 用户截图的样子）：一个工作区两条在跑 + 五条没在跑（收进「显示 N 个未运行会话」），
 *  另一个工作区三条都没在跑；带改动数与最后一句回复。配 sidebar_git_badges 的假数据（groupedGitBadges）。 */
export function groupedSessions(lang: "zh" | "en"): unknown[] {
  const zh = lang === "zh";
  const rows: [string, string, "running" | "waiting" | "ended", boolean, string | null, number][] = zh
    ? [
      ["手机的设置页面还需要进一步优化", "meowo", "running", true, "正在拍设置页的改前截图，接着把账号与用量拆成子页。", 0],
      ["手机上新建会话的界面还要再打磨", "meowo", "waiting", true, "还没合并：Windows 上挂了一条测试，我已经重跑，等它转绿就合并 #264。", 1],
      ["对话页不再显示别的会话的内容", "meowo", "ended", false, "已合并 #241。", 60],
      ["点长链接不再打开「文档」文件夹", "meowo", "ended", false, "已合并 #240。", 90],
      ["团队设置子页", "meowo", "ended", false, "已合并 #238。", 120],
      ["Lead 停止钩子", "meowo", "ended", false, "已合并 #236。", 200],
      ["一键装团队", "meowo", "ended", false, "已合并 #237。", 260],
      ["找一下我们之前有一个优化是关于登录失败的", "reverse-bot-gui", "ended", false, "v0.3.893 的更新日志已经发出去了，推送到了 Discord 的 update-log 频道。后台记录也补上了。", 1200],
      ["PR #2205 的本地 internal 版", "reverse-bot-gui", "ended", false, "PR #2205 的本地 internal 版编好了。GUI 安装包和配套的 dev 引擎都编译通过，还差一次冒烟测试。", 1380],
      ["两件都做完了", "reverse-bot-gui", "ended", false, "两件都做完了。风险表的两格已经填上，#30 也关了。", 1500],
    ]
    : [
      ["Polish the phone settings page", "meowo", "running", true, "Taking before shots of the settings page, then moving accounts and usage into subpages.", 0],
      ["The new-session screen on the phone needs more polish", "meowo", "waiting", true, "Not merged yet: one test failed on Windows. I reran it and will merge #264 once it's green.", 1],
      ["Chat no longer shows another session's content", "meowo", "ended", false, "Merged #241.", 60],
      ["Long links no longer open the Documents folder", "meowo", "ended", false, "Merged #240.", 90],
      ["Team settings page", "meowo", "ended", false, "Merged #238.", 120],
      ["Lead stop hook", "meowo", "ended", false, "Merged #236.", 200],
      ["Install the team in one click", "meowo", "ended", false, "Merged #237.", 260],
      ["Find the earlier fix for failed logins", "reverse-bot-gui", "ended", false, "The v0.3.893 changelog is out and posted to the Discord update-log channel.", 1200],
      ["Local internal build for PR #2205", "reverse-bot-gui", "ended", false, "The internal build for PR #2205 is ready. The GUI installer and the dev engine both compiled; a smoke test is still pending.", 1380],
      ["Both are done", "reverse-bot-gui", "ended", false, "Both are done. The two cells in the risk table are filled in and #30 is closed.", 1500],
    ];
  return rows.map(([title, project, status, connected, lastAi, agoMin], i) => {
    const one = makeSession({ title, project, status, connected, lastAi, agoMin, provider: (["claude", "claude", "codex"] as const)[i % 3] });
    one.session.id = 500 + i;
    return one;
  });
}

export const groupedGitBadges = [
  { cwd: "C:/dev/meowo", additions: 0, deletions: 0, files: 1 },
  { cwd: "C:/dev/reverse-bot-gui", additions: 5459, deletions: 154, files: 37 },
];

/// ?ws=dup：一个与文件夹 web-app 同名的工作区（新建工作区默认取第一个文件夹的名字，同名是常态）。
/// 新建会话页（桌面下拉、手机快捷项 / 全部面板）靠图标和灰色小字把两者分开，拍图验证用。
export const DUP_WS_HUB = "C:\\Users\\demo\\.meowo\\workspaces\\web-app-1a2b3c";
export const DUP_WORKSPACES = [{
  hub: DUP_WS_HUB,
  name: "web-app",
  dirs: [
    { path: "C:\\Users\\demo\\workspace\\web-app", exists: true, isGit: true },
    { path: "C:\\Users\\demo\\workspace\\billing-service", exists: true, isGit: true },
  ],
  createdAt: FIXED_NOW,
  hidden: false,
}];
/** ?ws=dup 时的工作区名册与最近目录（工作区排最前，后面接原有的最近目录）。 */
export function dupWsMock(cmd: string, recent: readonly string[]): unknown {
  if (new URLSearchParams(location.search).get("ws") !== "dup") return undefined;
  if (cmd === "workspace_list") return DUP_WORKSPACES;
  if (cmd === "recent_cwds") return [DUP_WS_HUB, ...recent];
  return undefined;
}
