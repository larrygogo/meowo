// 桌面上用 CLI 打开的会话只有终端画面（2026-12-04 取消「终端会话套对话页」，做法取自 Orca）。
// 旧对话页的行为测试仍在各 ChatWindow.*.test.tsx 里（它们显式打开 legacyTerminalPage，手机页还在用）。
import { afterEach, describe, expect, it } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { invoke, respondWithHistory } from "./chatWindow.harness";
import { ChatWindow } from "./ChatWindow";
import { descriptors } from "../test/agents";
import { markRemoteUi } from "../remoteMode";

const cliSession = {
  sessionId: 52, title: "CLI 会话", status: "running", provider: "claude", cwd: "C:/repo",
  supported: true, offset: 1, reset: false, pendingReview: null, ptyManaged: true,
  items: [{ type: "assistant_text", id: "a1", timestamp: null, text: "对话记录里的一句话" }],
};

describe("桌面：CLI 会话只有终端画面", () => {
  it("打开就是终端，没有对话页、没有「对话 / 终端」切换，对话记录不上屏", async () => {
    window.history.replaceState({}, "", "/?sessionId=52");
    respondWithHistory(cliSession, null);
    const { container } = render(<ChatWindow />);
    const pane = await waitFor(() => {
      const el = container.querySelector(".chat-terminal-pane");
      expect(el).toBeTruthy();
      return el!;
    });
    await waitFor(() => expect(pane.className).not.toContain("is-background"));
    expect(pane.hasAttribute("inert")).toBe(false);
    expect(container.querySelector(".chat-window")!.className).toContain("is-terminal");
    // 标题栏没有切到对话页的开关，对话页的消息列表与输入框都不显示。
    expect(screen.queryByRole("button", { name: "终端" })).toBeNull();
    expect((container.querySelector("main.chat-scroll") as HTMLElement).hidden).toBe(true);
    const line = screen.queryByText("对话记录里的一句话");
    expect(line === null || line.closest("[hidden]") !== null).toBe(true);
  });

  it("主回合停了、只剩后台命令：终端下方一条状态行交代后台还在跑；没有后台活时不出", async () => {
    window.history.replaceState({}, "", "/?sessionId=57");
    let history: Record<string, unknown> = { ...cliSession, sessionId: 57, status: "waiting", connected: true, busyShells: 1 };
    invoke.mockImplementation((command: string) => command === "get_chat_history" ? Promise.resolve(history) : Promise.resolve());
    const { container } = render(<ChatWindow />);
    const status = await waitFor(() => {
      const el = container.querySelector(".chat-terminal-status");
      expect(el).toBeTruthy();
      return el!;
    });
    expect(status.textContent).toBe("后台命令还在运行，发消息不受影响");
    history = { ...history, busyShells: 0 };
    await waitFor(() => expect(container.querySelector(".chat-terminal-status")).toBeNull(), { timeout: 6000 });
  });

  it("对话会话照旧是对话页，不挂终端", async () => {
    window.history.replaceState({}, "", "/?sessionId=53");
    respondWithHistory({ ...cliSession, sessionId: 53, chatSession: true, ptyManaged: false }, null);
    const { container } = render(<ChatWindow />);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("get_chat_history", expect.objectContaining({ sessionId: 53 })));
    // 等 history 落进组件、路由到对话页再看。
    await waitFor(() => expect(container.querySelector(".chat-scroll")).toBeTruthy());
    expect(container.querySelector(".chat-window")!.className).not.toContain("is-terminal");
    expect(container.querySelector(".chat-terminal-pane")).toBeNull();
  });

  it("标题栏有「在对话中继续」，点了交给后端收掉终端、接成对话", async () => {
    window.history.replaceState({}, "", "/?sessionId=54");
    respondWithHistory({ ...cliSession, sessionId: 54 }, null);
    const base = invoke.getMockImplementation()!;
    invoke.mockImplementation((command: string, args?: Record<string, unknown>) => {
      if (command === "list_agents") return Promise.resolve(descriptors(["claude"]).map((d) => ({ ...d, supports_chat_ui: true })));
      if (command === "continue_in_chat") return Promise.resolve();
      return base(command, args);
    });
    render(<ChatWindow />);
    fireEvent.click(await screen.findByRole("button", { name: "在对话中继续" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("continue_in_chat", { sessionId: 54 }));
  });

  it("审批在终端里答掉：不提示「已在别处处理」（2026-12-04 真机：转成对话后输入框下还挂着这一句）", async () => {
    window.history.replaceState({}, "", "/?sessionId=56");
    let history: Record<string, unknown> = { ...cliSession, sessionId: 56, pendingReview: "approval" };
    let pending: unknown = {
      sessionId: 56, requestId: "hook-1", provider: "claude", toolName: "Write",
      description: "写 hello.txt", input: "{\"file_path\":\"hello.txt\"}",
    };
    invoke.mockImplementation((command: string) => {
      if (command === "get_chat_history") return Promise.resolve(history);
      if (command === "pending_interaction") return Promise.resolve({ approval: pending, question: null });
      return Promise.resolve();
    });
    render(<ChatWindow />);
    expect(await screen.findByText("写 hello.txt")).toBeTruthy();
    pending = null;
    await waitFor(() => expect(screen.queryByText("写 hello.txt")).toBeNull(), { timeout: 4000 });
    // 点了「在对话中继续」：同一个会话变成对话会话，对话页的输入框露出来。
    history = { ...history, chatSession: true, ptyManaged: false, pendingReview: null };
    await waitFor(() => expect(document.querySelector(".chat-window")!.className).not.toContain("is-terminal"), { timeout: 6000 });
    expect(screen.queryByText("该审批已在别处处理或已过期")).toBeNull();
  });

  it("这家没有对话界面：不给「在对话中继续」", async () => {
    window.history.replaceState({}, "", "/?sessionId=55");
    respondWithHistory({ ...cliSession, sessionId: 55 }, null);
    const base = invoke.getMockImplementation()!;
    invoke.mockImplementation((command: string, args?: Record<string, unknown>) => {
      if (command === "list_agents") return Promise.resolve(descriptors(["claude"]).map((d) => ({ ...d, supports_chat_ui: false })));
      return base(command, args);
    });
    const { container } = render(<ChatWindow />);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("list_agents"));
    await waitFor(() => expect(container.querySelector(".chat-terminal-pane")).toBeTruthy());
    expect(screen.queryByRole("button", { name: "在对话中继续" })).toBeNull();
  });
});

describe("手机：CLI 会话是终端画面 + 按键", () => {
  afterEach(() => {
    (globalThis as Record<string, unknown>).__MEOWO_REMOTE__ = undefined;
    document.body.classList.remove("remote-ui");
  });

  const withAgents = (supportsChat: boolean, screenLines: string[] = ["", " ❯ 输入框", ""]) => {
    const base = invoke.getMockImplementation()!;
    invoke.mockImplementation((command: string, args?: Record<string, unknown>) => {
      if (command === "list_agents") return Promise.resolve(descriptors(["claude"]).map((d) => ({ ...d, supports_chat_ui: supportsChat })));
      if (command === "managed_terminal_screen") return Promise.resolve(screenLines);
      if (command === "continue_in_chat" || command === "start_managed_terminal") return Promise.resolve();
      return base(command, args);
    });
  };

  it("在跑的 CLI 会话：画面、按键，「在对话中继续」在标题栏、不在画面上方占一行，不画对话记录", async () => {
    markRemoteUi();
    window.history.replaceState({}, "", "/?sessionId=61");
    respondWithHistory({ ...cliSession, sessionId: 61 }, null);
    withAgents(true, ["", " 终端里的一行字", ""]);
    render(<ChatWindow />);
    expect(await screen.findByText(/终端里的一行字/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "回车" })).toBeTruthy();
    const line = screen.queryByText("对话记录里的一句话");
    expect(line === null || line.closest("[hidden]") !== null).toBe(true);
    // 2026-12-04 用户：「这个很占空间」。
    expect(screen.queryByTestId("remote-continue-in-chat")).toBeNull();
    fireEvent.click(await screen.findByRole("button", { name: "在对话中继续" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("continue_in_chat", { sessionId: 61 }));
  });

  it("发文件：先传到电脑，发送时把路径包成一段粘贴写进终端，再单独回车；离开页面放开终端尺寸", async () => {
    markRemoteUi();
    window.history.replaceState({}, "", "/?sessionId=64");
    respondWithHistory({ ...cliSession, sessionId: 64 }, null);
    withAgents(true, ["", " ❯ 输入框", ""]);
    const base = invoke.getMockImplementation()!;
    invoke.mockImplementation((command: string, args?: Record<string, unknown>) => {
      if (command === "save_pasted_attachment") return Promise.resolve("C:/Users/me/.meowo/uploads/notes.txt");
      return base(command, args);
    });
    const view = render(<ChatWindow />);
    await screen.findByText(/输入框/);
    const input = screen.getByTestId("remote-file-input") as HTMLInputElement;
    fireEvent.change(input, { target: { files: [new File(["hi"], "notes.txt", { type: "text/plain" })] } });
    expect(await screen.findByText("notes.txt")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "发到终端" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("write_managed_terminal",
      expect.objectContaining({ sessionId: 64, data: expect.stringMatching(/^\x1b\[200~[\s\S]*notes\.txt[\s\S]*\x1b\[201~$/) })));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("write_managed_terminal", expect.objectContaining({ sessionId: 64, data: "\r" })));
    view.unmount();
    expect(invoke).toHaveBeenCalledWith("fit_remote_terminal", { sessionId: 64, cols: 0, rows: 0 });
  });

  it("没在运行的 CLI 会话：给「在终端里恢复」，点了在电脑上把它恢复起来", async () => {
    markRemoteUi();
    window.history.replaceState({}, "", "/?sessionId=62");
    respondWithHistory({ ...cliSession, sessionId: 62, status: "ended", ptyManaged: false }, null);
    withAgents(false);
    render(<ChatWindow />);
    fireEvent.click(await screen.findByRole("button", { name: "在终端里恢复" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("start_managed_terminal", expect.objectContaining({ sessionId: 62 })));
    // 这家没有对话界面：不给「在对话中继续」。
    expect(screen.queryByTestId("remote-continue-in-chat")).toBeNull();
  });
});

// 没托管终端、又恢复不了的 CLI 会话：照旧只读回看和原来的出口（redteam-1：一律给终端画面时，这几类在桌面和
// 手机上都成了死路）。走产品路径，不打开旧页开关。判定见 cliSurface.ts 的 cliTerminalOnly。
describe("恢复不了的 CLI 会话照旧只读回看", () => {
  afterEach(() => {
    (globalThis as Record<string, unknown>).__MEOWO_REMOTE__ = undefined;
    document.body.classList.remove("remote-ui");
  });
  const old = { ...cliSession, status: "ended", ptyManaged: false, connected: false, items: [{ type: "user_text", id: "u1", timestamp: null, text: "历史里的一句话" }] };

  it("桌面：已被接替的会话还有「前往新会话」，不给终端画面", async () => {
    window.history.replaceState({}, "", "/?sessionId=71");
    respondWithHistory({ ...old, sessionId: 71, supersededBy: 199 }, null);
    const { container } = render(<ChatWindow />);
    expect(await screen.findByRole("button", { name: "前往新会话" })).toBeTruthy();
    expect(container.querySelector(".chat-window")!.className).not.toContain("is-terminal");
  });

  it("桌面：Agent 派出的后台会话还能经守护进程发消息", async () => {
    window.history.replaceState({}, "", "/?sessionId=72");
    respondWithHistory({ ...old, sessionId: 72, status: "waiting", connected: true, background: true }, null);
    render(<ChatWindow />);
    const input = await screen.findByRole("combobox", { name: "发送消息给 Agent" }) as HTMLTextAreaElement;
    fireEvent.change(input, { target: { value: "继续干活" } });
    fireEvent.click(screen.getByRole("button", { name: "发送" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("send_background_prompt", { sessionId: 72, text: "继续干活" }));
  });

  it("桌面：托管终端刚退出、库里还没记结束时，画面不翻成只读页（redteam-2）", async () => {
    window.history.replaceState({}, "", "/?sessionId=75");
    respondWithHistory({ ...old, sessionId: 75, status: "running", connected: true, ptyManaged: true }, null);
    const { container } = render(<ChatWindow />);
    await waitFor(() => expect(container.querySelector(".chat-window")!.className).toContain("is-terminal"));
    respondWithHistory({ ...old, sessionId: 75, status: "running", connected: true, ptyManaged: false, offset: 2 }, null);
    await new Promise((r) => setTimeout(r, 1500));
    expect(container.querySelector(".chat-window")!.className).toContain("is-terminal");
    expect(screen.queryByRole("button", { name: "终端" })).toBeNull();
  });

  it("手机：外部终端里在跑的会话能看到记录，不说「没在运行」、不给恢复", async () => {
    markRemoteUi();
    window.history.replaceState({}, "", "/?sessionId=73");
    respondWithHistory({ ...old, sessionId: 73, status: "running", connected: true }, null);
    render(<ChatWindow />);
    expect(await screen.findByText("历史里的一句话")).toBeTruthy();
    expect(screen.queryByTestId("remote-cli-view")).toBeNull();
    expect(screen.queryByRole("button", { name: "在终端里恢复" })).toBeNull();
  });

  it("手机：目录已删的老会话能看到记录，有「在原项目新开会话」", async () => {
    markRemoteUi();
    window.history.replaceState({}, "", "/?sessionId=74");
    respondWithHistory({ ...old, sessionId: 74, cwdMissing: true, originRoot: "C:/w/billing" }, null);
    render(<ChatWindow />);
    expect(await screen.findByText("历史里的一句话")).toBeTruthy();
    expect(screen.queryByTestId("remote-cli-view")).toBeNull();
    expect(screen.queryByRole("button", { name: "在终端里恢复" })).toBeNull();
    expect(await screen.findByRole("button", { name: /billing/ })).toBeTruthy();
  });
});
