import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
// 目录已删的 CLI 会话恢复不了，取消「终端会话套对话页」后照旧给只读回看（cliTerminalOnly）。这里走产品路径，不打开旧页开关。
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

// 目录已删除的会话（worktree 合并后被清理、目录被手动删了；2026-11-18 手机实拍）：打开照常看历史，
// 输入区换成「目录已删掉，不能继续」与「在原项目新开会话」，不给「恢复会话」——agent 按目录找会话记录，
// 换个目录续不上，原目录又没了。修复前这里是「会话已结束」+「恢复会话」，点了只得到一句启动失败。
const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, convertFileSrc: (path: string) => path, Channel: class { onmessage = () => {}; } }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn(), save: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    close: () => Promise.resolve(),
    setTitle: () => Promise.resolve(),
    onDragDropEvent: () => Promise.resolve(() => {}),
    onResized: () => Promise.resolve(() => {}),
    isMaximized: () => Promise.resolve(false),
    onCloseRequested: () => Promise.resolve(() => {}),
  }),
}));
vi.mock("./ManagedTerminal", () => ({ ManagedTerminal: () => <div>PTY</div> }));
vi.mock("./chat/SidePanel", () => ({ SidePanel: () => null }));

import { ChatWindow } from "./ChatWindow";
import { savePanel } from "./chat/panelTabs";
import { zh } from "../i18n/zh";

const SESSION = 94;
let history: Record<string, unknown> = {};
// 「在原项目里继续」的后端：默认搬家成功（库里目录换成原项目，之后的 history 不再标目录已删）。
let continueInOrigin: () => Promise<unknown> = () => {
  history = { ...history, cwd: "C:/w/billing", cwdMissing: false, originRoot: undefined, originContinue: false, archived: false };
  return Promise.resolve("C:/w/billing");
};
const defaultContinue = continueInOrigin;

beforeEach(() => {
  Object.defineProperty(window, "matchMedia", {
    configurable: true,
    value: (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }),
  });
  window.history.replaceState({}, "", `/?sessionId=${SESSION}`);
  invoke.mockImplementation((command: string) => {
    if (command === "get_chat_history") return Promise.resolve({
      sessionId: SESSION, provider: "codex", status: "ended", title: "修好的支付回调", cwd: "C:/w/billing-fix", connected: false,
      supported: true, offset: 0, reset: false, pendingReview: null, ptyManaged: false, items: [], ...history,
    });
    if (command === "managed_terminal_snapshot") return Promise.resolve({
      sessionId: SESSION, active: false, managed: false, data: "", startOffset: 0, endOffset: 0,
      exited: false, exitCode: null, exitTail: null, cols: 0, rows: 0, modes: [], externalViewers: false, exitUnexpected: false,
    });
    if (command === "pending_interaction") return Promise.resolve({ approval: null, question: null });
    if (command === "shell_terminal_list" || command === "browser_pane_list") return Promise.resolve([]);
    if (command === "start_managed_terminal") return Promise.reject(new Error("stop here"));
    if (command === "open_new_session_window") return Promise.resolve();
    if (command === "continue_in_origin") return continueInOrigin();
    // 目录还在时这几条会把改动数胶囊、「更改」入口、会话信息栏点亮；目录已删的会话一条都不该发。
    if (command === "git_diff_summary") return Promise.resolve({ isRepo: true, branch: "feat/x", files: [] });
    return Promise.resolve();
  });
});
afterEach(() => {
  cleanup();
  localStorage.clear();
  invoke.mockReset();
  history = {};
  continueInOrigin = defaultContinue;
});

describe("目录已删除的会话", () => {
  it("推得出原项目：只读说明 + 「在原项目新开会话」，没有恢复入口，也没有输入框", async () => {
    history = { cwdMissing: true, originRoot: "C:/w/billing", archived: true };
    render(<ChatWindow />);
    expect(await screen.findByText(zh.chat.dirGoneBanner)).toBeTruthy();
    expect(screen.queryByText(zh.chat.composerGateEnded)).toBeNull();
    expect(screen.queryByRole("button", { name: zh.chat.resumeSession })).toBeNull();
    expect(document.querySelector(".chat-compose textarea")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: zh.chat.dirGoneNewIn("billing") }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("open_new_session_window", { cwd: "C:/w/billing", provider: "codex" }));
    // 不在别的目录偷偷恢复：整个过程没有发起过任何启动。
    expect(invoke.mock.calls.some(([command]) => command === "start_managed_terminal" || command === "takeover_managed_terminal")).toBe(false);
  });

  it("这家 Agent 能在原项目续接：主按钮「在原项目里继续」，点了先搬家再在原项目恢复终端", async () => {
    history = { cwdMissing: true, originRoot: "C:/w/billing", originContinue: true, archived: true };
    render(<ChatWindow />);
    const gate = await screen.findByTestId("compose-dir-gone");
    expect(within(gate).getByText(zh.chat.dirGoneContinueBanner("billing"))).toBeTruthy();
    // 「新开会话」还在，降为次按钮。
    expect(within(gate).getByRole("button", { name: zh.chat.dirGoneNew })).toBeTruthy();
    const primary = within(gate).getByRole("button", { name: zh.chat.dirGoneContinueIn("billing") });
    expect(primary.className).toContain("btn-primary");
    fireEvent.click(primary);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("continue_in_origin", { sessionId: SESSION }));
    // 搬完走现有恢复入口：托管终端在库里的新目录（原项目）里用原会话 id 续接。
    await waitFor(() => expect(invoke.mock.calls.some(([command]) => command === "start_managed_terminal")).toBe(true));
    const order = invoke.mock.calls.map(([command]) => command);
    expect(order.indexOf("continue_in_origin")).toBeLessThan(order.indexOf("start_managed_terminal"));
  });

  it("对话界面的会话：只搬家，不拉终端（发第一句话时照常重新打开）", async () => {
    history = { cwdMissing: true, originRoot: "C:/w/billing", originContinue: true, chatSession: true };
    render(<ChatWindow />);
    const gate = await screen.findByTestId("compose-dir-gone");
    fireEvent.click(within(gate).getByRole("button", { name: zh.chat.dirGoneContinueIn("billing") }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("continue_in_origin", { sessionId: SESSION }));
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(invoke.mock.calls.some(([command]) => command === "start_managed_terminal")).toBe(false);
  });

  it("搬家失败：门卡里说清结果，会话保持只读，不起终端", async () => {
    continueInOrigin = () => Promise.reject("relocate/copy_failed");
    history = { cwdMissing: true, originRoot: "C:/w/billing", originContinue: true };
    render(<ChatWindow />);
    const gate = await screen.findByTestId("compose-dir-gone");
    fireEvent.click(within(gate).getByRole("button", { name: zh.chat.dirGoneContinueIn("billing") }));
    expect(await within(gate).findByRole("alert")).toBeTruthy();
    expect(within(gate).getByRole("alert").textContent).toContain("没能把对话记录带到原项目");
    expect(invoke.mock.calls.some(([command]) => command === "start_managed_terminal")).toBe(false);
  });

  it("续不上的家（没声明能力）：不出继续按钮，只给「在原项目新开会话」", async () => {
    history = { cwdMissing: true, originRoot: "C:/w/billing", originContinue: false };
    render(<ChatWindow />);
    const gate = await screen.findByTestId("compose-dir-gone");
    expect(within(gate).queryByRole("button", { name: zh.chat.dirGoneContinueIn("billing") })).toBeNull();
    expect(within(gate).getByRole("button", { name: zh.chat.dirGoneNewIn("billing") })).toBeTruthy();
    expect(within(gate).getByText(zh.chat.dirGoneBanner)).toBeTruthy();
  });

  it("原项目也不在：就算这家能续也不出继续按钮", async () => {
    history = { cwdMissing: true, originContinue: true };
    render(<ChatWindow />);
    const gate = await screen.findByTestId("compose-dir-gone");
    expect(gate.querySelectorAll("button").length).toBe(1);
    expect(within(gate).getByRole("button", { name: zh.chat.dirGoneNew })).toBeTruthy();
  });

  it("门卡就是整块输入区：不留输入框、+、权限、模型、上下文圈和发送键", async () => {
    history = { cwdMissing: true, originRoot: "C:/w/billing", contextPct: 18, model: "Opus 5" };
    render(<ChatWindow />);
    await screen.findByTestId("compose-dir-gone");
    const compose = document.querySelector(".chat-compose") as HTMLElement;
    expect(compose.classList.contains("is-dir-gone")).toBe(true);
    for (const sel of ["textarea", ".chat-attach-button", ".chat-send-button", ".chat-mode-button", ".chat-model-select"]) {
      expect(compose.querySelector(sel), sel).toBeNull();
    }
    // 门卡里只有说明和那一颗按钮。
    expect(compose.querySelectorAll("button").length).toBe(1);
  });

  it("不读已经不在的目录：不查改动数、标题栏没有改动胶囊和面板开关", async () => {
    history = { cwdMissing: true };
    render(<ChatWindow />);
    await screen.findByTestId("compose-dir-gone");
    await new Promise((resolve) => setTimeout(resolve, 50));
    for (const command of ["git_diff_summary", "git_changes_overview", "list_folder_editors"]) {
      expect(invoke.mock.calls.some(([c, args]) => c === command && JSON.stringify(args ?? {}).includes("billing-fix")), command).toBe(false);
    }
    // 交互能力表、动态模式清单、面板终端：都要带着已删的目录去问后端，一条都不该发。
    for (const command of ["agent_chat_ui", "agent_dynamic_mode_choices", "shell_terminal_open"]) {
      expect(invoke.mock.calls.some(([c]) => c === command), command).toBe(false);
    }
    expect(document.querySelector(".chat-panel-toggle")).toBeNull();
  });

  it("上次开着的面板终端页签不在已删的目录里补开 shell", async () => {
    savePanel(SESSION, { tabs: [{ key: "term-1", type: "term", shellId: null, cwd: "C:/w/billing-fix" }], active: "term-1", visible: true, expanded: false });
    history = { cwdMissing: true };
    render(<ChatWindow />);
    await screen.findByTestId("compose-dir-gone");
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(invoke.mock.calls.some(([c]) => c === "shell_terminal_open")).toBe(false);
  });

  it("不当成在跑：库里残留 running、transcript 说有后台子任务，也没有运行条", async () => {
    history = { cwdMissing: true, status: "running", busySubagents: 2 };
    render(<ChatWindow />);
    await screen.findByTestId("compose-dir-gone");
    expect(document.querySelector(".chat-running")).toBeNull();
  });

  it("推不出原项目：给普通的「新建会话」，不拿已经没了的目录去预填", async () => {
    history = { cwdMissing: true };
    render(<ChatWindow />);
    // 侧栏头也有一颗同名的「新建会话」，限定在门卡里找。
    const gate = await screen.findByTestId("compose-dir-gone");
    fireEvent.click(within(gate).getByRole("button", { name: zh.chat.dirGoneNew }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("open_new_session_window", { cwd: null, provider: "codex" }));
  });

  it("标题菜单：已完成的这种会话「恢复进行中」置灰并说明原因", async () => {
    history = { cwdMissing: true, archived: true };
    render(<ChatWindow />);
    await screen.findByText(zh.chat.dirGoneBanner);
    fireEvent.click(document.querySelector(".chat-title-menu button") as HTMLButtonElement);
    const reopen = await screen.findByRole("menuitem", { name: new RegExp(zh.sticker.unarchive) });
    expect((reopen as HTMLButtonElement).disabled).toBe(true);
    expect(reopen.getAttribute("title")).toBe(zh.chat.dirGoneNoReopen);
  });

  it("进程还连着（Meowo 托管着终端，目录被删时进程仍在）：就是终端画面，不显示只读说明", async () => {
    history = { cwdMissing: true, status: "running", connected: true, ptyManaged: true };
    render(<ChatWindow />);
    await waitFor(() => expect(document.querySelector(".chat-window")!.className).toContain("is-terminal"));
    expect(screen.queryByText(zh.chat.dirGoneBanner)).toBeNull();
    expect(screen.queryByTestId("compose-dir-gone")).toBeNull();
  });
});
