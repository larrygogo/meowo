// ChatWindow 系列测试的共享夹具：原 ChatWindow.test.tsx（6178 行、195 例，单文件跑 88s）
// 拆成 7 个文件后靠 vitest 按文件并行把全量墙钟从 94s 压下来（2026-11-10 实测）。
// vi.mock 写在这里也生效：测试文件先 import 本文件，mock 先注册，再 import ./ChatWindow。
// 所以每个测试文件里 import 本文件必须排在 import ChatWindow 之前。
// vi.hoisted 的变量不能直接 export（vitest 报 Cannot export hoisted variable），统一在文件末尾导出。
import { afterEach, expect, vi } from "vitest";
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { chatUi } from "../test/agents";
import type { QueuedPromptDto, TerminalScreenFrameDto } from "../api";
import { outgoingStore } from "./chat/outgoingPrompts";
import { resetPathLinks } from "./pathLinks";

const invoke = vi.hoisted(() => vi.fn());
const openDialog = vi.hoisted(() => vi.fn());
const saveDialog = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({
  invoke,
  convertFileSrc: (path: string) => `asset://localhost/${encodeURIComponent(path)}`,
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: openDialog, save: saveDialog }));
// 捕获事件回调：审批类用例需要手动投递 pending-approval，验证「别的会话要授权时不切窗」。
const eventListeners = vi.hoisted(() => new Map<string, (event: { payload: unknown }) => void>());
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((name: string, cb: (event: { payload: unknown }) => void) => {
    eventListeners.set(name, cb);
    return Promise.resolve(() => {});
  }),
}));
const setTitleMock = vi.hoisted(() => vi.fn(() => Promise.resolve()));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ close: vi.fn(() => Promise.resolve()), setTitle: setTitleMock, onDragDropEvent: () => Promise.resolve(() => {}) }),
}));
// 记录挂载次数：切 tab 不应重建终端（重建=dispose+new Terminal+全量 backlog 重放）。
const terminalMounts = vi.hoisted(() => ({ count: 0 }));
// 真实组件的屏幕识别在这里跑不动（没有 xterm）。把它的回调与入参暴露出来，测试就能
// 用**真实解析器**产出的 attention 驱动 ChatWindow，验证渲染与按键下发这一段。
const terminalProps = vi.hoisted(() => ({ current: null as null | Record<string, unknown> }));
vi.mock("./ManagedTerminal", async () => {
  const { useEffect } = await import("react");
  return {
    ManagedTerminal: (props: { sessionId: number }) => {
      terminalProps.current = props as unknown as Record<string, unknown>;
      useEffect(() => { terminalMounts.count += 1; }, []);
      return <div>PTY {props.sessionId}</div>;
    },
  };
});

/// UTF-8 → base64。btoa 只吃 latin1,含中文的终端回显必须先转字节,否则直接抛
/// InvalidCharacterError(生产端 decodeBase64 按 UTF-8 字节解码,两头对齐)。
/// 选附件：agent 有命令或支持提及时「+」是菜单（对照 Kimi 的 addMenu），从「文件」一项进；
/// 否则「+」一点就是选文件。
export function pickAttachments() {
  const menu = screen.queryByRole("button", { name: "添加" });
  if (menu) {
    fireEvent.click(menu);
    fireEvent.click(screen.getByRole("menuitem", { name: "文件" }));
  } else {
    fireEvent.click(screen.getByRole("button", { name: "添加图片或文件" }));
  }
}

export function b64utf8(text: string): string {
  return btoa(String.fromCharCode(...new TextEncoder().encode(text)));
}

export function respondWithHistory(history: unknown, approval: unknown = null) {
  invoke.mockImplementation((command: string, args?: Record<string, unknown>) => {
    // 增量语义必须模拟：组件把每次轮询返回的 items **追加**进 transcript，真实后端
    // 只回 offset 之后的新事件。无视 offset 每轮都回整批，慢机上测试跨过 650ms
    // 轮询间隔时同一批会被追加两遍——Windows CI 上「找到多个元素」的抖动即源于此。
    if (command === "browser_pane_open") return Promise.resolve({ id: 1, url: args?.url, title: "" });
    if (command === "get_chat_history") {
      // connected 是 DTO 必填字段(存活校正的数据源):老夹具没写它时补 true,
      // 避免 mock 形状与真实后端分叉、被 `?? false` 静默降级成离线语义。
      const h = { connected: true, ...(history as { offset?: number; items?: unknown[]; connected?: boolean }) };
      const cursor = (args?.offset as number) ?? 0;
      // cursor=0 是首读/全量重读，恒回整批；追平后的轮询才回空。
      if (cursor > 0 && cursor >= (h.offset ?? 0)) {
        return Promise.resolve({ ...h, items: [], hasMore: false });
      }
      return Promise.resolve(h);
    }
    if (command === "pending_interaction") return Promise.resolve({ approval, question: null });
    if (command === "agent_chat_ui") return Promise.resolve(chatUi((history as { provider: string }).provider));
    if (command === "managed_terminal_binding") return Promise.resolve(null);
    if (command === "managed_terminal_snapshot") return Promise.resolve({ sessionId: 1, active: true, managed: true, data: "", startOffset: 0, endOffset: 0, exited: false, exitCode: null });
    return queueFallback(command, args) ?? Promise.resolve();
  });
}

/// 等对话页能力（agent_chat_ui）落进组件再操作。运行中发送的排队键、模型菜单的预设都取自它，
/// 没到就按回车会报「运行中发不出」、点模型菜单是空的。原单文件里这几条排在中段，后半程
/// 整份文件独占机器才侥幸赶上；拆开后各文件并发跑就会抢在它返回前动手（2026-11-10 实测：
/// 「运行中插话显示排队回执…」在原文件里用 -t 单跑也稳定失败）。mock 立即 resolve，
/// 看到调用后再冲一次 act 就一定已提交。
export async function chatUiReady() {
  await waitFor(() => expect(invoke.mock.calls.some(([command]) => command === "agent_chat_ui")).toBe(true));
  await act(async () => {});
}

export async function deliverQueuedNow() {
  const before = invoke.mock.calls.filter(([command]) => command === "prompt_queue_finish").length;
  await act(async () => {});
  if (before > 0 && !document.querySelector(".chat-prompt-queue")) return;
  // 队首发送钮的名字随这家 CLI 的处理方式变（立即插入当前回合 / 现在交给 Agent），按钮本身认类名。
  const sendButton = () => document.querySelector<HTMLButtonElement>(".chat-prompt-queue .chat-queue-row.is-head .chat-queue-send");
  await waitFor(() => expect(Boolean(sendButton() || invoke.mock.calls.filter(([command]) => command === "prompt_queue_finish").length > before)).toBe(true), { timeout: 4_000 });
  const button = sendButton();
  if (button) fireEvent.click(button);
  await waitFor(() => expect(invoke.mock.calls.filter(([command]) => command === "prompt_queue_finish").length).toBeGreaterThan(before), { timeout: 4_000 });
  await act(async () => {});
}

const promptQueues = new Map<number, QueuedPromptDto[]>();
let nextPromptId = 0;

/// 自定义 invoke 的测试也走同一份有状态队列，避免只 mock 出「undefined = 空队列」的假象。
export function queueFallback(command: string, args?: Record<string, unknown>): Promise<unknown> | null {
  if (!command.startsWith("prompt_queue_")) return null;
  const sessionId = Number(args?.sessionId);
  const current = () => promptQueues.get(sessionId) ?? [];
  const put = (next: QueuedPromptDto[]) => promptQueues.set(sessionId, next);
  const id = Number(args?.id);
  if (command === "prompt_queue_list") return Promise.resolve(current().filter((entry) => ["held", "paused", "delivering", "failed"].includes(entry.state)));
  if (command === "prompt_queue_enqueue") {
    nextPromptId += 1;
    const item: QueuedPromptDto = {
      id: nextPromptId,
      sessionId,
      draft: args?.draft as QueuedPromptDto["draft"],
      state: "held",
      createdAt: Date.now(),
      updatedAt: Date.now(),
    };
    put([...current(), item]);
    return Promise.resolve(item);
  }
  const item = current().find((entry) => entry.id === id);
  if (!item) return Promise.resolve(null);
  if (command === "prompt_queue_claim") {
    if (item.state !== "held") return Promise.resolve(null);
    const claimed = { ...item, state: "delivering" };
    put(current().map((entry) => entry.id === id ? claimed : entry));
    return Promise.resolve(claimed);
  }
  if (command === "prompt_queue_finish") {
    put(current().map((entry) => entry.id === id ? { ...entry, state: args?.delivered ? "delivered" : "failed" } : entry));
    return Promise.resolve(item.state === "delivering");
  }
  if (command === "prompt_queue_edit") {
    if (item.state !== "held") return Promise.resolve(false);
    put(current().map((entry) => entry.id === id ? { ...entry, draft: args?.draft as QueuedPromptDto["draft"] } : entry));
    return Promise.resolve(true);
  }
  if (command === "prompt_queue_cancel") {
    if (item.state !== "held" && item.state !== "failed") return Promise.resolve(false);
    put(current().map((entry) => entry.id === id ? { ...entry, state: "cancelled" } : entry));
    return Promise.resolve(true);
  }
  if (command === "prompt_queue_retry") {
    if (item.state !== "failed") return Promise.resolve(false);
    put(current().map((entry) => entry.id === id ? { ...entry, state: "held" } : entry));
    return Promise.resolve(true);
  }
  return null;
}

/** 「加载更早」靠顶部哨兵进视口自动触发（没有按钮可点）。jsdom 没有 IntersectionObserver：
 *  换上一个按需触发的假观察者，revealEarlier() 模拟「滚到顶」，只对哨兵生效，不碰图片懒加载。 */
export function stubEarlierObserver(): { revealEarlier: () => void } {
  const live = new Set<{ callback: IntersectionObserverCallback; targets: Element[] }>();
  class FakeObserver {
    private readonly entry: { callback: IntersectionObserverCallback; targets: Element[] };
    constructor(callback: IntersectionObserverCallback) { this.entry = { callback, targets: [] }; live.add(this.entry); }
    observe(target: Element) { this.entry.targets.push(target); }
    unobserve() {}
    disconnect() { live.delete(this.entry); }
    takeRecords() { return []; }
  }
  vi.stubGlobal("IntersectionObserver", FakeObserver);
  return {
    revealEarlier: () => act(() => {
      for (const { callback, targets } of [...live]) {
        const hits = targets.filter((target) => target.classList.contains("chat-earlier-sentinel"));
        if (hits.length) callback(hits.map((target) => ({ isIntersecting: true, target }) as unknown as IntersectionObserverEntry), {} as IntersectionObserver);
      }
    }),
  };
}

afterEach(() => {
  cleanup();
  // 正文里的路径会延迟合批查询，必须在撤掉 IPC 模拟前清掉计时器。
  resetPathLinks();
  vi.unstubAllGlobals();
  promptQueues.clear();
  invoke.mockReset();
  openDialog.mockReset();
  eventListeners.clear();
  // 发出消息的仓库是模块级、按会话分仓的：几个用例共用会话号，不清会串。
  outgoingStore.reset();
  window.history.replaceState({}, "", "/");
  // 侧栏折叠状态持久化在 localStorage，不清会串到下一个用例。
  localStorage.clear();
  delete (globalThis as Record<string, unknown>).__MEOWO_REMOTE__;
  document.body.classList.remove("remote-ui");
});

// 「ChatWindow 适配回归」两份文件共用的会话夹具（原 describe 头部的五个辅助，原样搬出）。
const adapterHelpers = () => {
  const history = (sessionId: number, provider = "claude", status = "waiting", screenState: string | null = null) => ({
    sessionId, provider, status, screenState, title: `适配-${sessionId}`, cwd: "C:/repo", connected: true,
    supported: true, offset: 0, reset: false, pendingReview: null, items: [], model: "当前模型",
  });
  const snapshot = (sessionId: number, text = "") => ({
    sessionId, active: true, managed: true, data: b64utf8(text), startOffset: 0,
    endOffset: text.length, exited: false, exitCode: null,
  });
  const setup = (sessionId: number, provider = "claude", status = "waiting", screenState: string | null = null) => {
    window.history.replaceState({}, "", `/?sessionId=${sessionId}`);
    invoke.mockImplementation((command: string, args?: Record<string, unknown>) => {
      if (command === "get_chat_history") return Promise.resolve(history(Number(args?.sessionId), provider, status, screenState));
      if (command === "agent_chat_ui") return Promise.resolve(chatUi(provider));
      if (command === "pending_interaction") return Promise.resolve({ approval: null, question: null });
      if (command === "managed_terminal_snapshot") return Promise.resolve(snapshot(Number(args?.sessionId)));
      return queueFallback(command, args) ?? Promise.resolve();
    });
    return invoke.getMockImplementation()!;
  };
  const box = () => screen.getByRole("combobox", { name: "发送消息给 Agent" }) as HTMLTextAreaElement;
  const writes = (sessionId: number) => invoke.mock.calls
    .filter(([command, args]) => command === "write_managed_terminal" && args.sessionId === sessionId)
    .map(([, args]) => args.data);
  return { history, snapshot, setup, box, writes };
};
export const adapter = adapterHelpers();

export { invoke, openDialog, saveDialog, eventListeners, setTitleMock, terminalMounts, terminalProps };

// 2026-11-12 真实空框裁图，光标坐标随裁图平移；不替未知 API 默认返回“安全空框”。
const NATIVE_EMPTY_FRAMES: Record<string, TerminalScreenFrameDto> = {
  "kimi": {
    "lines": [
      " ╭────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╮",
      " │ >                                                                                                                  │",
      " ╰────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯"
    ],
    "cursorRow": 1,
    "cursorCol": 5,
    "cursorVisible": true
  },
  "opencode": {
    "lines": [
      "                       ┃                                                                                                ",
      "                       ┃  Ask anything… \"Fix a TODO in the codebase\"                                                    ",
      "                       ┃                                                                                                ",
      "                       ┃  Build · Claude Sonnet 4.6 GitHub Copilot                                                      ",
      "                       ╹▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀                      "
    ],
    "cursorRow": 1,
    "cursorCol": 26,
    "cursorVisible": true
  },
  "codex": {
    "lines": [
      "› Ask Codex to do anything",
      "",
      "  GPT-6.1-Sol default · ~\\Desktop\\workspace\\meowo\\target\\provider-compat-lead\\target\\lead-provider-probes\\composer\\runs…",
      "  ← for agents · ? for shortcuts"
    ],
    "cursorRow": 0,
    "cursorCol": 2,
    "cursorVisible": true
  },
  // antigravity 1.5.18 空闲的空输入框（2026-11-26 屏幕取证 run2/27_idle_after_intro.txt，default 档没有占位；
  // 终端行按 120 列补齐空格，光标停在 `> ` 之后）。
  "antigravity": {
    "lines": [
      "────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────",
      ">                                                                                                                       ",
      "────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────"
    ],
    "cursorRow": 1,
    "cursorCol": 2,
    "cursorVisible": true
  }

};
export function emptyComposerFrame(provider: string): TerminalScreenFrameDto | null {
  const frame = NATIVE_EMPTY_FRAMES[provider];
  return frame ? { ...frame, lines: [...frame.lines] } : null;
}
