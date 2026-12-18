// UI 优化 #53：Ctrl+K 里的「切换模型」「切换权限模式」等于点底栏那颗按钮，面板命令走面板快捷键同一组动作。
// 夹具与 mock 见 chatWindow.harness.tsx（必须先于 ./ChatWindow 导入）。
import { vi, describe, expect, it } from "vitest";
// 这里测的是 CLI 会话的旧对话页（桌面上已取消，只剩手机页在用，见 legacyTerminalPage.ts）。
vi.mock("./legacyTerminalPage", () => ({ legacyTerminalChatPage: () => true }));
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { adapter, chatUiReady, invoke } from "./chatWindow.harness";
import { ChatWindow } from "./ChatWindow";
import { zh } from "../i18n/zh";

async function openPalette() {
  fireEvent.keyDown(window, { key: "k", code: "KeyK", ctrlKey: true });
  await screen.findByPlaceholderText(zh.chat.switcherPlaceholder);
}

describe("ChatWindow 命令面板", () => {
  it("「切换模型」打开底栏模型菜单", async () => {
    adapter.setup(531);
    render(<ChatWindow />);
    await screen.findByText("适配-531");
    await chatUiReady();
    await openPalette();
    fireEvent.click(await screen.findByRole("option", { name: zh.chat.switchModel }));
    expect(await screen.findByRole("menuitem", { name: /^Sonnet/ })).toBeTruthy();
  });

  it("「切换权限模式」打开权限菜单，面板命令带快捷键", async () => {
    adapter.setup(532);
    render(<ChatWindow />);
    await screen.findByText("适配-532");
    await chatUiReady();
    await openPalette();
    // 有工作目录：面板页签命令都在，右侧标着与面板快捷键一致的键位。
    expect((await screen.findByRole("option", { name: new RegExp(zh.chat.shortcutPanel) })).querySelector("kbd")?.textContent).toBe("Ctrl+Shift+B");
    expect(screen.getByRole("option", { name: new RegExp(zh.chat.shortcutShell) }).querySelector("kbd")?.textContent).toBe("Ctrl+`");
    fireEvent.click(screen.getByRole("option", { name: zh.chat.cmdSwitchPermission }));
    await waitFor(() => expect(document.querySelector(".chat-mode-button[aria-expanded='true']")).not.toBeNull());
  });

  it("标题栏查到的 PR 报给命令面板：出现「打开 PR」", async () => {
    // 标题栏的 Git 贡献项查 PR，经 ChatWindow 汇总时传的 onPullRequest 报给命令面板（同一份，不再多查一次）。
    const base = adapter.setup(533);
    invoke.mockImplementation((command: string, args?: Record<string, unknown>) => {
      if (command === "git_diff_summary") return Promise.resolve({ isRepo: true, branch: "feat/x", files: [] });
      if (command === "git_pull_request") return Promise.resolve({ number: 77, state: "open", url: "https://github.com/o/r/pull/77", title: "PR 77" });
      return base(command, args);
    });
    render(<ChatWindow />);
    await screen.findByText("适配-533");
    await chatUiReady();
    await waitFor(() => expect(invoke.mock.calls.some(([command]) => command === "git_pull_request")).toBe(true));
    await openPalette();
    expect(await screen.findByRole("option", { name: new RegExp(zh.chat.cmdOpenPr(77)) })).toBeTruthy();
  });
});
