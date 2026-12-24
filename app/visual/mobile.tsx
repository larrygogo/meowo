// 视觉回归 harness（手机远程页）：复刻 src/mobile/main.tsx 的接线（远程门控、mobile.css、
// visualViewport → --app-height、RemoteApp 结构），桥换成 src/demo/mock 的内存假数据，跳过配对闸门。
// 场景：mobile-list（会话列表）/ mobile-chat（对话 + 审批卡）/ mobile-changes（「更改」页），
// 以及 mobile-settings（底栏切到设置屏）/ mobile-new（新建会话浮层）/ mobile-gate*（配对门各态）/
// mobile-boot（加载占位）/ mobile-keys（终端画面兜底）/ mobile-list-empty、mobile-list-error（列表空态与首载失败）。横屏、iPad、键盘弹出复用 list/chat，只换视口（见 shoot.mjs）。
import "../src/demo/isolatedStorage"; // 必须第一个
import React from "react";
import ReactDOM from "react-dom/client";
import { markRemoteUi } from "../src/remoteMode";
import { setHostOsUnknown } from "../src/platform";
import { bootAppearance } from "../src/appearance";
import { I18nProvider } from "../src/i18n";
import { TooltipLayer } from "../src/Tooltip";
import { installInputModality } from "../src/input-modality";
import { DEMO_INSTALLED_AGENTS, demoChatUi, installMocks, setExtraMock, store } from "../src/demo/mock";
import { patchChatUi, promptQueueScene } from "./qaFlow";
import { checkpointSceneMock } from "./checkpointScene";
import { taskSceneMock } from "./taskScene";
import { reviewSceneMock } from "./reviewScene";
import { cardSceneMock } from "./cardScenes";
import { toolSceneMock } from "./toolScenes";
import { imageSceneBoot, imageSceneMock } from "./imageScenes";
import { tmsChatMock, tmsCommonMock, tmsProviderOf } from "./tmsFixtures";
import { chatMock } from "../src/demo/chatData";
import { panelMock } from "../src/demo/panelData";
import { savePanel } from "../src/views/chat/panelTabs";
import { NEW_SESSION_EVENT } from "../src/remoteMode";
import { CHAT_SESSION_ID, DIR_GONE_HISTORY, dupWsMock, externalSessions, FIXED_NOW, goneSessions, groupedGitBadges, groupedSessions, leadTask, markReady, MENTION_CANDIDATES, questionInput, replySessions, scmMock } from "./fixtures";
import "../src/fonts";
import "../src/styles.css";
import "../src/mobile/mobile.css";
import { keepFormFieldInView } from "../src/mobile/formFieldInView";
import { remoteChatText } from "../src/chatTextSize";
import { enableLegacyTerminalChatPage } from "../src/views/legacyTerminalPage";

const q = new URLSearchParams(location.search);
const lang: "zh" | "en" = q.get("lang") === "en" ? "en" : "zh";
const theme = q.get("theme") === "light" ? "light" : "dark";
const scene = q.get("scene") ?? "mobile-chat";
// mobile-delegation：主会话派出的子任务，数据和桌面 tasks 场景同一份。
const delegationMock = scene === "mobile-delegation" ? taskSceneMock(lang, q, chatMock(lang)) : null;

// 默认把 Date.now 冻结在 FIXED_NOW。?clock=live：不冻结，时间跟着截图脚本的假时钟走（它同样从 FIXED_NOW 起步，
// 只在脚本推进时前进），用来拍要等时间过去才出现的状态（审批卡倒计时归零后的「已过期」）。
if (q.get("clock") !== "live") Date.now = () => FIXED_NOW;

markRemoteUi();
remoteChatText.boot();
// 截图场景的假会话是终端会话，迁到对话会话页之前仍拍旧对话页；mobile-cli 拍的就是新的终端画面（见 legacyTerminalPage）。
if (scene !== "mobile-cli") enableLegacyTerminalChatPage();
setHostOsUnknown();
installInputModality();
if (scene === "mobile-changes" || scene === "mobile-checkpoints" || scene === "mobile-pr-review") {
  savePanel(CHAT_SESSION_ID, { tabs: [{ key: "diff", type: "diff" }], active: "diff", visible: true, expanded: false });
}
// mobile-idle：对话页但没有待批准的请求（拍补全、菜单用）；mobile-lead：再加一张 Lead 关卡卡。
// mobile-question：审批卡换成 AskUserQuestion 问答卡（矮屏下选项可见性，与桌面 flow-question 同一份题面）。
// mobile-tasks：派过后台 Bash（一条在跑、三条跑完）和一个在跑的子代理，拍底栏胶囊与后台任务面板。
const tmsChat = scene.startsWith("mobile-tms-") && !scene.startsWith("mobile-tms-new-");
const tmsNew = scene.startsWith("mobile-tms-new-");
// mobile-card-<名字>：五家的审批卡、提问卡、提示卡（数据在 cardScenes.ts，与桌面 flow-card-* 同一份）。
const cardScene = scene.startsWith("mobile-card-") ? scene.slice("mobile-card-".length) : null;
// mobile-tools-<家>-<状态>：五家的工具行与运行状态（数据在 toolScenes.ts，与桌面 flow-tools-* 同一份）。
const toolScene = scene.startsWith("mobile-tools-") ? scene.slice("mobile-tools-".length) : null;
// mobile-images-<段>：图片消息与缩略图（数据在 imageScenes.ts，与桌面 flow-images-* 同一份）。
const imageScene = scene.startsWith("mobile-images-") ? scene.slice("mobile-images-".length) : null;
const inChat = tmsChat || cardScene !== null || toolScene !== null || imageScene !== null || scene === "mobile-chat" || scene === "mobile-cli" || scene === "mobile-dir-gone" || scene === "mobile-dir-gone-continue" || scene === "mobile-changes" || scene === "mobile-idle" || scene === "mobile-lead" || scene === "mobile-lead-c" || scene === "mobile-lead-rich" || scene === "mobile-lead-long" || scene === "mobile-question" || scene === "mobile-tasks" || scene === "mobile-delegation" || scene === "mobile-queued" || scene === "mobile-checkpoints" || scene === "mobile-pr-review";
/// 后台任务的假数据：判据是「回执带子任务结局」（与 TasksPanel 同口径），一条调用配一条回执。
function taskItems(zh: boolean): unknown[] {
  const at = (minutes: number) => new Date(FIXED_NOW - minutes * 60_000).toISOString();
  const bash = (id: string, command: string, description: string, start: number, end: number | null) => [
    { type: "tool_use", id, timestamp: at(start), name: "Bash", kind: "run", summary: command, detail: { kind: "command", command, description } },
    { type: "tool_result", id: `r-${id}`, timestamp: at(end ?? start), tool_use_id: id, text: end === null ? "started" : "done", is_error: false,
      subagent: end === null ? { running: 1, completed: 0, failed: 0, task_id: `task-${id}` } : { running: 0, completed: 1, failed: 0, task_id: `task-${id}` } },
  ];
  return [
    { type: "user_text", id: "mt-u1", timestamp: at(30), text: zh ? "起开发服务，顺手把测试和类型检查跑一遍。" : "Start the dev server and run the tests and type check." },
    ...bash("mt-b1", "bunx tsc --noEmit", zh ? "类型检查" : "Type check", 28, 27),
    ...bash("mt-b2", "bun run test", zh ? "跑全量测试" : "Run all tests", 26, 22),
    ...bash("mt-b3", "bun run lint", zh ? "跑 lint" : "Run lint", 21, 20),
    ...bash("mt-b4", "bun run dev --host 127.0.0.1", zh ? "起开发服务" : "Start the dev server", 19, null),
    { type: "tool_use", id: "mt-a1", timestamp: at(10), name: "Agent", kind: "agent", summary: zh ? "复核 schema 的边界情况" : "Review schema edge cases",
      subagent: { description: zh ? "复核 schema 的边界情况" : "Review schema edge cases", agent_type: "Explore", count: 1 } },
    { type: "assistant_text", id: "mt-t1", timestamp: at(9), text: zh ? "开发服务已经起来了，子代理在复核边界情况。" : "The dev server is up; a subagent is reviewing the edge cases." },
  ];
}
const sid = inChat ? `&sessionId=${CHAT_SESSION_ID}` : "";
window.history.replaceState({}, "", `${location.pathname}?${q.toString()}${sid}`);
const chat = chatMock(lang);
const panel = panelMock();
let cliGrid = { cols: 40, rows: 24 };
/** 仿一屏 Claude Code（审批框 + 底部输入框），配色取它的真实配色：橙色标题、灰色提示、蓝色选中项。 */
function paintedCli(cols: number, rows: number) {
  const E = "\x1b[";
  const rule = "─".repeat(cols);
  const body = [
    `${E}38;5;208m✻${E}m ${E}1mWelcome to Claude Code${E}m`,
    `${E}2m  /help for help, /status for setup${E}m`,
    "",
    `${E}38;5;208m⏺${E}m Bash(git push origin main)`,
    `${E}2m  ⎿  Running…${E}m`,
    "",
    `${E}38;5;117m${rule}${E}m`,
    ` ${E}1mBash command${E}m`,
    "",
    `   git push origin main`,
    `${E}2m   Push the branch to origin${E}m`,
    "",
    ` Do you want to proceed?`,
    ` ${E}38;5;117m❯ 1. Yes${E}m`,
    `   2. Yes, and don't ask again`,
    `   3. No ${E}2m(esc)${E}m`,
    `${E}38;5;117m${rule}${E}m`,
  ];
  const lines = [...Array(Math.max(0, rows - body.length - 3)).fill(""), ...body, `${E}2m${rule}${E}m`, `${E}2m❯${E}m `, `${E}2m  ⏵⏵ accept edits on (shift+tab to cycle)${E}m`];
  return { cols, rows, end: 0, data: `${E}H${E}J` + lines.slice(-rows).map((line, i) => `${E}${i + 1};1H${line}`).join("") };
}

const SCREEN = [
  "Do you want to proceed?",
  "❯ 1. Yes",
  "  2. Yes, and always allow git push commands",
  "  3. No, and tell Claude what to do differently (esc)",
];
const tmsMock = tmsChat ? tmsChatMock(tmsProviderOf(scene), q.get("state") ?? "idle", chat, q.get("modes")) : tmsNew ? tmsCommonMock(tmsProviderOf(scene), q.get("cfg")) : null;
const cardMock = cardScene !== null ? cardSceneMock(cardScene, lang, chat) : toolScene !== null ? toolSceneMock(toolScene, lang, chat)
  : imageScene !== null ? imageSceneMock(imageScene, lang, chat) : null;
setExtraMock((cmd, args) => {
  // 分组列表 + ?ws=dup：工作区「meowo」与文件夹「meowo」两组并排（工作区组头用叠起的文件夹图标区分）。
  if (scene === "mobile-list-grouped" && q.get("ws") === "dup") {
    const hub = "C:/Users/demo/.meowo/workspaces/meowo-c0b79e";
    if (cmd === "workspace_list") return [{ hub, name: "meowo", dirs: [{ path: "C:/dev/meowo", exists: true, isGit: true }], createdAt: FIXED_NOW, hidden: false }];
    if (cmd === "get_live_sessions_page") {
      const page = groupedSessions(lang) as { cwd: string }[];
      page.slice(0, 2).forEach((one) => { one.cwd = hub; });
      return page;
    }
  }
  const dup = dupWsMock(cmd,["C:\\Users\\demo\\workspace\\web-app", "C:\\Users\\demo\\workspace\\billing-service"]);
  if (dup !== undefined) return dup;
  const cardHit = cardMock?.(cmd, args);
  if (cardHit !== undefined) return cardHit;
  if (tmsMock && cmd !== "open_new_session_window") {
    const hit = tmsMock(cmd, args);
    if (hit !== undefined) return hit;
  }
  // 远程桥把 open_new_session_window 转成页内事件（transport.ts）；这里没有桥，照样转一次。
  if (cmd === "open_new_session_window") {
    window.dispatchEvent(new CustomEvent(NEW_SESSION_EVENT, { detail: args ?? {} }));
    return null;
  }
  if (cmd === "managed_terminal_screen" && (scene === "mobile-keys" || scene === "mobile-cli")) return SCREEN;
  // 手机 CLI 整页：带颜色的整屏，按手机量出的尺寸排（fit_remote_terminal 记下的列数、行数）。
  if (scene === "mobile-cli" && cmd === "fit_remote_terminal") {
    const a = args as { cols: number; rows: number };
    if (a.cols && a.rows) cliGrid = { cols: a.cols, rows: a.rows };
    return null;
  }
  if (scene === "mobile-cli" && cmd === "managed_terminal_painted") return paintedCli(cliGrid.cols, cliGrid.rows);
  // 全屏 TUI（备用屏 + SGR 鼠标上报）：手指拖动应转成滚轮事件写给 CLI。写入记在 __cliWrites，探针脚本读它。
  if (scene === "mobile-cli" && cmd === "managed_terminal_snapshot") {
    return { sessionId: 0, active: true, managed: true, data: "", startOffset: 0, endOffset: 0, exited: false, exitCode: null,
      exitTail: null, cols: cliGrid.cols, rows: cliGrid.rows, modes: [1049, 1000, 1006], externalViewers: false, exitUnexpected: false };
  }
  if (scene === "mobile-cli" && cmd === "write_managed_terminal") {
    const w = window as unknown as { __cliWrites?: string[] };
    (w.__cliWrites ??= []).push((args as { data: string }).data);
    return null;
  }
  // mobile-cli：用 CLI 打开的会话在手机上是终端画面加按键（2026-12-04 取消「终端会话套对话页」）。
  // ended=1：这个 CLI 会话没在跑，拍「在终端里恢复 / 在对话中继续」两个按钮。
  if (scene === "mobile-cli" && cmd === "get_chat_history") return { ...(chat(cmd) as object), chatSession: false, pendingReview: null, ...(q.get("ended") === "1" ? { ptyManaged: false, connected: false, status: "ended" } : {}) };
  if (scene === "mobile-cli" && cmd === "pending_interaction") return { approval: null, question: null };
  // Claude 有对话界面：CLI 画面顶上才有「在对话中继续」。
  if (scene === "mobile-cli" && cmd === "list_agents") return DEMO_INSTALLED_AGENTS.map((agent) => agent.id === "claude" ? { ...agent, supports_chat_ui: true } : agent);
  if (cmd === "file_mention_candidates") return MENTION_CANDIDATES;
  if (scene === "mobile-queued" && cmd === "prompt_queue_list") return promptQueueScene(lang);
  // 与桌面排队场景同一份声明（真实 Claude：回车排队、下一步就读到），队首钮才会出现。
  if (scene === "mobile-queued" && cmd === "agent_chat_ui") return { ...(patchChatUi(demoChatUi()) as Record<string, unknown>), queue_input: "\r", queue_delivery: "next_step" };
  if (scene === "mobile-queued" && cmd === "pending_interaction") return { approval: null, question: null };
  if (scene === "mobile-queued" && cmd === "get_chat_history") return { ...(chat(cmd) as object), pendingReview: null };
  // 模型菜单要有切换命令才点得开；权限模式要有可选项才出菜单（与桌面补看场景同一份补丁）。
  if (cmd === "agent_chat_ui" && (scene === "mobile-idle" || scene === "mobile-lead" || scene === "mobile-lead-c" || scene === "mobile-lead-rich" || scene === "mobile-lead-long")) return patchChatUi(demoChatUi());
  if (cmd === "lead_task_snapshot" && scene === "mobile-lead") return leadTask(lang);
  if (cmd === "lead_task_snapshot" && scene === "mobile-lead-c") return leadTask(lang, "C");
  if (cmd === "lead_task_snapshot" && scene === "mobile-lead-rich") return leadTask(lang, "rich");
  if (cmd === "lead_task_snapshot" && scene === "mobile-lead-long") return leadTask(lang, "long");
  const delegated = delegationMock?.(cmd, args);
  if (delegated !== undefined) return delegated;
  if (scene === "mobile-tasks") {
    // 模型按钮带档位（「Fable 5.2 · Medium」）：要 effort 能力 + 历史里有模型与档位。
    if (cmd === "agent_chat_ui") return patchChatUi(demoChatUi());
    if (cmd === "probe_subagent_states") return {};
    if (cmd === "pending_interaction") return { approval: null, question: null };
    if (cmd === "get_chat_history") return { ...(chat(cmd) as object), items: taskItems(lang === "zh"), todos: [], pendingReview: null, status: "running", model: "Fable 5.2", effort: "medium" };
  }
  if (scene === "mobile-question" && cmd === "pending_interaction") {
    const base = (chat(cmd) as { approval: Record<string, unknown> }).approval;
    return { approval: null, question: { ...base, requestId: "visual-question", toolName: "AskUserQuestion", description: null, input: questionInput(lang), answerable: true } };
  }
  if (scene === "mobile-question" && cmd === "get_chat_history") return { ...(chat(cmd) as object), pendingReview: "question" };
  if ((scene === "mobile-idle" || scene === "mobile-lead" || scene === "mobile-lead-c" || scene === "mobile-lead-rich" || scene === "mobile-lead-long") && cmd === "pending_interaction") return { approval: null, question: null };
  if ((scene === "mobile-idle" || scene === "mobile-lead" || scene === "mobile-lead-c" || scene === "mobile-lead-rich" || scene === "mobile-lead-long") && cmd === "get_chat_history") return { ...(chat(cmd) as object), pendingReview: null, status: "waiting" };
  // 列表的空态与首载失败。
  if (cmd === "get_live_sessions_page" && scene === "mobile-list-empty") return [];
  if (cmd === "get_live_sessions_page" && scene === "mobile-list-error") throw new Error("offline");
  // 「已完成」列表混着目录已删除的会话，条数多过一屏（卡片不许被压扁、标签不许溢出到下一张卡）。
  if (cmd === "get_live_sessions_page" && scene === "mobile-list-gone") return goneSessions(lang);
  // 「在外部终端运行」分组（展开态由场景步骤点开）。
  if (cmd === "get_live_sessions_page" && scene === "mobile-list-external") return externalSessions(lang);
  // 列表卡的「最后一句回复」：长文本、中文、Markdown 原文、没有回复各一条。
  if (cmd === "get_live_sessions_page" && scene === "mobile-list-reply") return replySessions(lang);
  // 「工作区」页签：几条常见长短的目录，第一条是固定的（mock 设置里 pinned_workspaces 就是 web-app），
  // 看图钉与常显的「⋯」在触屏上怎么排。
  // 0.9.0 起「工作区」页签只列虚拟工作区（workspace_list），不再列最近目录；没有这份 mock 页签是空的，场景一直失败。
  if (cmd === "workspace_list" && scene === "mobile-list-ws") {
    const hub = (id: string) => `C:/Users/demo/.meowo/workspaces/${id}`;
    return [
      { hub: hub("web-app-1a2b3c"), name: "web-app", dirs: [{ path: "C:/Users/demo/workspace/web-app", exists: true, isGit: true }], createdAt: FIXED_NOW, hidden: false },
      { hub: hub("billing-4d5e6f"), name: "billing", dirs: [{ path: "C:/Users/demo/workspace/billing", exists: true, isGit: true }, { path: "C:/Users/demo/workspace/billing-api", exists: true, isGit: true }], createdAt: FIXED_NOW, hidden: false },
      { hub: hub("login-refactor-7a8b9c"), name: "login-form-validation-refactor", dirs: [{ path: "C:/Users/demo/.meowo/worktrees/web-app/login-form-validation-refactor", exists: true, isGit: true }], createdAt: FIXED_NOW, hidden: false },
    ];
  }
  if (cmd === "recent_cwds" && scene === "mobile-list-ws") {
    return ["C:\\Users\\demo\\workspace\\web-app", "C:\\Users\\demo\\workspace\\billing", "C:\\Users\\demo\\.meowo\\worktrees\\web-app\\login-form-validation-refactor", "C:\\Users\\demo\\Desktop"];
  }
  // 按工作区分组的列表（2026-12-05 用户截图）：组内在跑的在前，没在跑的收进「显示 N 个未运行会话」。
  if (cmd === "get_live_sessions_page" && scene === "mobile-list-grouped") return groupedSessions(lang);
  if (cmd === "sidebar_git_badges" && scene === "mobile-list-grouped") return groupedGitBadges;
  // 不分组的长列表（2026-12-05 实拍滚不动）：全是没在跑的会话、超过一屏，看能不能滚、左边是否空出圆点列。
  if (cmd === "get_live_sessions_page" && scene === "mobile-list-flat-long") {
    const idle = (groupedSessions(lang) as { session: { id: number; status: string }; connected: boolean }[]).map((one) => ({ ...one, connected: false, session: { ...one.session, status: "ended" } }));
    return [...idle, ...idle.map((one) => ({ ...one, session: { ...one.session, id: one.session.id + 100 } }))];
  }
  // 目录已删除的会话点开：只读回看，输入区换成说明与「在原项目新开会话」。
  if (scene === "mobile-dir-gone" && cmd === "pending_interaction") return { approval: null, question: null };
  if (scene === "mobile-dir-gone" && cmd === "get_chat_history") return { ...(chat(cmd) as object), ...DIR_GONE_HISTORY };
  if (scene === "mobile-dir-gone-continue" && cmd === "pending_interaction") return { approval: null, question: null };
  if (scene === "mobile-dir-gone-continue" && cmd === "get_chat_history") return { ...(chat(cmd) as object), ...DIR_GONE_HISTORY, originContinue: true };
  return checkpointSceneMock(cmd) ?? reviewSceneMock(cmd) ?? scmMock(cmd) ?? panel(cmd, args) ?? chat(cmd);
});
installMocks("chat");
if (imageScene !== null || scene === "mobile-queued") imageSceneBoot();
// 真手机页（transport.ts）把 convertFileSrc 改指 /file?path=&token=，交文件卡的「下载」由它换成 /download。
// 这里没有远程桥，只对交付目录里的文件照样改一次，让手机截图里看得到「下载」。
{
  const internals = (window as unknown as { __TAURI_INTERNALS__?: { convertFileSrc?: (path: string, protocol?: string) => string } }).__TAURI_INTERNALS__;
  const original = internals?.convertFileSrc;
  if (internals && original) {
    internals.convertFileSrc = (path: string, protocol?: string) =>
      /[\\/]files[\\/]sent[\\/]/.test(path) ? `/file?path=${encodeURIComponent(path)}&token=demo` : original(path, protocol);
  }
}
if (scene === "mobile-list-grouped") localStorage.setItem("meowo-chat-sidebar-group-mode", "dir");
store.settings.language = lang;
store.settings.theme = theme;
// ?on=1：设置屏的开关全拍成「开」（防休眠、手机推送）。
if (q.get("on")) {
  store.settings.bark_url = "https://api.day.app/visual";
}
bootAppearance({ scale: false });

const viewport = window.visualViewport;
if (viewport) {
  const sync = () => {
    if (viewport.scale > 1.01) return;
    document.documentElement.style.setProperty("--app-height", `${Math.round(viewport.height)}px`);
    window.scrollTo(0, 0);
    keepFormFieldInView();
  };
  viewport.addEventListener("resize", sync);
  sync();
}

/// 等某个元素出现后点它（假时钟下 setInterval 由截图脚本按步推进）。
function when(fn: () => boolean): void {
  const timer = window.setInterval(() => { if (fn()) window.clearInterval(timer); }, 50);
}
function clickWhenReady(find: () => HTMLElement | null | undefined): void {
  when(() => {
    const el = find();
    el?.click();
    return !!el;
  });
}
function typeInto(input: HTMLInputElement, value: string): void {
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
  input.dispatchEvent(new Event("input", { bubbles: true }));
}

/// 配对门：未配对时的几种样子。令牌错走「像地址却没带令牌」的同步分支；连不上把 fetch 换成必败；
/// 失效用 transport 的广播事件名（与 transport.ts 的 AUTH_LOST_EVENT 同值）。
async function renderGate(root: ReactDOM.Root): Promise<void> {
  const { TokenGate } = await import("../src/mobile/TokenGate");
  root.render(
    <I18nProvider initial={lang}>
      <TokenGate><div /></TokenGate>
    </I18nProvider>,
  );
  const input = () => document.querySelector<HTMLInputElement>(".remote-gate-card input");
  const submit = (value: string) => when(() => {
    const el = input();
    if (!el) return false;
    typeInto(el, value);
    window.setTimeout(() => document.querySelector<HTMLButtonElement>(".remote-gate-card button")?.click(), 50);
    return true;
  });
  if (scene === "mobile-gate-invalid") submit("http://192.168.1.8:18620/");
  if (scene === "mobile-gate-unreachable") {
    window.fetch = () => Promise.reject(new TypeError("offline"));
    submit("AbC123-xyz_789");
  }
  if (scene === "mobile-gate-expired") when(() => {
    if (!input()) return false;
    window.dispatchEvent(new CustomEvent("meowo:remote-auth-lost"));
    return true;
  });
  if (scene === "mobile-gate-filled") when(() => {
    const el = input();
    if (el) typeInto(el, "AbC123-xyz_789");
    return !!el;
  });
}

void (async () => {
  const root = ReactDOM.createRoot(document.getElementById("root")!);
  if (scene.startsWith("mobile-gate")) {
    await renderGate(root);
    markReady();
    return;
  }
  const dict = lang === "en" ? (await import("../src/i18n/en")).en : (await import("../src/i18n/zh")).zh;
  if (scene === "mobile-boot") {
    // 与 main.tsx 的 RemoteBoot 同一段标记（那边没导出，只有一行）。
    root.render(<div className="remote-boot" role="status">{dict.remote.gateLoading}</div>);
    markReady();
    return;
  }
  if (scene === "mobile-keys") {
    // 终端画面兜底：真实入口要一张屏幕识别不出来的交互卡，mock 造不出来，直接把组件摆进审批卡的壳里看样式。
    const { RemoteTerminalKeys } = await import("../src/views/chat/RemoteTerminalKeys");
    root.render(
      <I18nProvider initial={lang}>
        <div className="chat-window is-remote-compact">
          <div className="chat-main" style={{ justifyContent: "flex-end" }}>
            <div className="chat-approval is-waiting" style={{ marginBottom: 24 }}>
              <div className="chat-approval-copy"><span>{dict.chat.remoteKeysHint}</span><RemoteTerminalKeys sessionId={CHAT_SESSION_ID} /></div>
            </div>
          </div>
        </div>
      </I18nProvider>,
    );
    markReady();
    return;
  }
  const { RemoteApp } = await import("../src/mobile/RemoteApp");
  root.render(
    <I18nProvider initial={lang}>
      <React.Suspense fallback={null}>
        <RemoteApp />
      </React.Suspense>
      <TooltipLayer />
    </I18nProvider>,
  );
  if (scene === "mobile-settings") clickWhenReady(() => document.querySelectorAll<HTMLElement>(".remote-tabbar-item")[2]);
  if (tmsNew) when(() => {
    if (!document.querySelector(".remote-tabbar-item")) return false;
    window.dispatchEvent(new CustomEvent(NEW_SESSION_EVENT, { detail: { cwd: "C:/Users/demo/workspace/web-app".replace(/\//g, "\\"), provider: tmsProviderOf(scene) } }));
    return true;
  });
  if (scene === "mobile-new") clickWhenReady(() => document.querySelectorAll<HTMLElement>(".remote-tabbar-item")[1]);
  markReady();
})();
