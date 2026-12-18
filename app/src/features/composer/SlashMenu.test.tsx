// 斜杠 / @ 补全菜单（features/composer：useComposerCompletion + SlashMenu + AtMenu）：
// 桌面下拉与手机底部面板两种形态、输入框里归菜单的按键（↑↓ 移动、Enter/Tab 选中、Esc 收起）、置灰项、@ 文件菜单。
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useRef, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

const { invoke } = vi.hoisted(() => ({
  invoke: vi.fn((command: string, _args?: unknown): Promise<unknown> => Promise.resolve(command === "list_dir_entries"
    ? [{ name: "src", relPath: "src", isDir: true }, { name: "main.rs", relPath: "main.rs", isDir: false }]
    : null)),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import type { ChatUi } from "../../api";
import { hasEscLayers } from "../../escLayers";
import { zh } from "../../i18n/zh";
import { useSessionScope } from "../../views/chat/sessionScope";
import { chatSlashMatches, type ChatSlashRow } from "../../views/chat/chatSlashCommands";
import { AtMenu } from "./AtMenu";
import { SlashMenu } from "./SlashMenu";
import { useComposerCompletion, usePromptCompletion } from "./useComposerCompletion";

const COMMANDS = [
  { name: "/model", description: "切换模型" },
  { name: "/mcp", description: null },
  { name: "/memory", description: "编辑记忆" },
  { name: "/config", description: "打开设置" },
];

/** 装配层的最小复刻：同一份 prompt 接输入框、斜杠菜单与 @ 菜单；onKeyDown 先给补全，没处理的记下来（代表落到发送）。 */
function Harness({ compact = false, tone = null, cwd = null, initial = "", onFallthrough = () => {} }: {
  compact?: boolean; tone?: string | null; cwd?: string | null; initial?: string; onFallthrough?: (key: string) => void;
}) {
  const [prompt, setPrompt] = useState(initial);
  const promptInputRef = useRef<HTMLTextAreaElement>(null);
  const scope = useSessionScope();
  const chatUi = { slash_commands: COMMANDS, menu_slash_commands: ["/config"], model_select_command: null } as unknown as ChatUi;
  const completion = useComposerCompletion({ cwd, prompt, setPrompt, promptInputRef, scope, chatUi, t: zh, tone });
  return <>
    <SlashMenu completion={completion} compactChrome={compact} prompt={prompt} setPrompt={setPrompt} promptInputRef={promptInputRef} t={zh} />
    <AtMenu completion={completion} />
    <textarea
      ref={promptInputRef}
      aria-label="输入"
      value={prompt}
      role="combobox"
      {...completion.comboboxAria}
      onChange={(event) => {
        setPrompt(event.target.value);
        completion.restartSlash();
        completion.trackAtToken(event.target);
      }}
      onKeyDown={(event) => {
        if (completion.completionKeyDown(event)) return;
        onFallthrough(event.key);
      }}
    />
  </>;
}

const input = () => screen.getByLabelText("输入") as HTMLTextAreaElement;
const type = (value: string) => fireEvent.change(input(), { target: { value, selectionStart: value.length } });
const selected = () => document.querySelector('[role="option"][aria-selected="true"] code')?.textContent;

afterEach(() => {
  cleanup();
  invoke.mockClear();
});

describe("桌面：输入框上方的下拉", () => {
  it("输入 /m 列出前缀命中的命令，输入框作为 combobox 指向菜单与高亮项", () => {
    render(<Harness />);
    type("/m");
    const menu = document.getElementById("chat-slash-listbox")!;
    expect(menu.className).toBe("dd-menu chat-slash-menu");
    expect([...menu.querySelectorAll("code")].map((node) => node.textContent)).toEqual(["/model", "/mcp", "/memory"]);
    expect(input().getAttribute("aria-expanded")).toBe("true");
    expect(input().getAttribute("aria-controls")).toBe("chat-slash-listbox");
    expect(input().getAttribute("aria-activedescendant")).toBe("chat-slash-option-0");
    // 不是手机：没有底部面板。
    expect(screen.queryByRole("dialog")).toBeNull();
    // 菜单开着占一层 Esc。
    expect(hasEscLayers()).toBe(true);
  });

  it("↑↓ 循环移动高亮，Enter 把高亮项写进输入框（不落到发送）", () => {
    const fallthrough = vi.fn();
    render(<Harness onFallthrough={fallthrough} />);
    type("/m");
    fireEvent.keyDown(input(), { key: "ArrowDown" });
    expect(selected()).toBe("/mcp");
    fireEvent.keyDown(input(), { key: "ArrowUp" });
    fireEvent.keyDown(input(), { key: "ArrowUp" });
    expect(selected()).toBe("/memory");
    expect(input().getAttribute("aria-activedescendant")).toBe("chat-slash-option-2");
    fireEvent.keyDown(input(), { key: "Enter" });
    expect(input().value).toBe("/memory ");
    expect(fallthrough).not.toHaveBeenCalled();
    expect(document.getElementById("chat-slash-listbox")).toBeNull();
  });

  it("Tab 同 Enter；Shift+Enter 与普通字母不归菜单", () => {
    const fallthrough = vi.fn();
    render(<Harness onFallthrough={fallthrough} />);
    type("/m");
    fireEvent.keyDown(input(), { key: "Enter", shiftKey: true });
    fireEvent.keyDown(input(), { key: "a" });
    expect(fallthrough.mock.calls.map((call) => call[0])).toEqual(["Enter", "a"]);
    fireEvent.keyDown(input(), { key: "Tab" });
    expect(input().value).toBe("/model ");
  });

  it("Esc 收起本次，继续输入即恢复", () => {
    render(<Harness />);
    type("/m");
    fireEvent.keyDown(input(), { key: "Escape" });
    expect(document.getElementById("chat-slash-listbox")).toBeNull();
    expect(input().getAttribute("aria-expanded")).toBe("false");
    type("/me");
    expect(document.getElementById("chat-slash-listbox")).not.toBeNull();
    expect(selected()).toBe("/memory");
  });

  it("回合在跑时菜单型命令置灰并写原因：回车不写入，点了也不动", () => {
    render(<Harness tone="running" />);
    type("/con");
    const item = document.getElementById("chat-slash-option-0")!;
    expect(item.getAttribute("aria-disabled")).toBe("true");
    expect(item.querySelector("span")?.textContent).not.toBe("打开设置");
    fireEvent.keyDown(input(), { key: "Enter" });
    expect(input().value).toBe("/con");
    fireEvent.click(item);
    expect(input().value).toBe("/con");
  });

  it("点选写入命令并把焦点与光标留在输入框；带参数后收成参数提示行", async () => {
    render(<Harness />);
    type("/mem");
    fireEvent.click(document.getElementById("chat-slash-option-0")!);
    expect(input().value).toBe("/memory ");
    await act(() => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())));
    expect(document.activeElement).toBe(input());
    expect(input().selectionStart).toBe("/memory ".length);
    const hint = document.querySelector(".chat-slash-arg-hint")!;
    expect(hint.getAttribute("role")).toBe("note");
    expect(hint.textContent).toBe("/memory编辑记忆");
  });
});

describe("手机：底部面板", () => {
  it("输入 / 弹出带搜索框的面板，没有桌面下拉；搜索框绑同一份 prompt", () => {
    render(<Harness compact />);
    type("/");
    const sheet = screen.getByRole("dialog", { name: zh.chat.slashSheetTitle });
    expect(document.getElementById("chat-slash-listbox")).toBeNull();
    const search = sheet.querySelector(".chat-sheet-search") as HTMLInputElement;
    expect(search.value).toBe("/");
    fireEvent.change(search, { target: { value: "/me" } });
    expect(input().value).toBe("/me");
    expect([...sheet.querySelectorAll("#chat-slash-sheet-list code")].map((node) => node.textContent)).toEqual(["/memory"]);
  });

  it("搜索框里 ↑↓ 移动、Enter 选中写回输入框并收起面板、焦点回输入框", async () => {
    render(<Harness compact />);
    type("/m");
    const search = document.querySelector(".chat-sheet-search") as HTMLInputElement;
    fireEvent.keyDown(search, { key: "ArrowDown" });
    expect(selected()).toBe("/mcp");
    fireEvent.keyDown(search, { key: "ArrowUp" });
    fireEvent.keyDown(search, { key: "ArrowUp" });
    expect(selected()).toBe("/memory");
    fireEvent.keyDown(search, { key: "Enter" });
    expect(input().value).toBe("/memory ");
    expect(screen.queryByRole("dialog")).toBeNull();
    await act(() => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())));
    expect(document.activeElement).toBe(input());
  });

  it("一条都没命中也不收面板，显示空态；关闭后不再弹，直到重新输入", () => {
    render(<Harness compact />);
    type("/zzz");
    expect(screen.getByText(zh.chat.slashSheetEmpty)).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    type("/zz");
    expect(screen.getByRole("dialog")).toBeTruthy();
  });

  it("置灰项点了不动；`$` 起头与带参数时不弹面板", () => {
    const { unmount } = render(<Harness compact tone="running" />);
    type("/con");
    const item = screen.getByRole("option");
    expect(item.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(item);
    expect(input().value).toBe("/con");
    unmount();
    render(<Harness compact initial="$sk" />);
    expect(screen.queryByRole("dialog")).toBeNull();
    type("/model x");
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});

describe("@ 文件补全菜单", () => {
  it("@ 列出目录候选：↓ 移动，Enter 选文件写入 @路径，Esc 收起", async () => {
    const fallthrough = vi.fn();
    render(<Harness cwd="C:/repo" onFallthrough={fallthrough} />);
    type("看看 @");
    await waitFor(() => expect(document.getElementById("chat-at-listbox")).not.toBeNull());
    expect(input().getAttribute("aria-controls")).toBe("chat-at-listbox");
    expect([...document.querySelectorAll("#chat-at-listbox code")].map((node) => node.textContent)).toEqual(["@src/", "@main.rs"]);
    fireEvent.keyDown(input(), { key: "ArrowDown" });
    expect(input().getAttribute("aria-activedescendant")).toBe("chat-at-option-1");
    fireEvent.keyDown(input(), { key: "Enter" });
    expect(input().value).toBe("看看 @main.rs ");
    expect(document.getElementById("chat-at-listbox")).toBeNull();
    type("再看 @");
    await waitFor(() => expect(document.getElementById("chat-at-listbox")).not.toBeNull());
    fireEvent.keyDown(input(), { key: "Escape" });
    expect(document.getElementById("chat-at-listbox")).toBeNull();
    expect(fallthrough).not.toHaveBeenCalled();
  });
});

// 对话页走同一套（usePromptCompletion）：换成自己的命令表、按名字 + 说明搜。
const CHAT_ROWS: ChatSlashRow[] = [
  { name: "/plan", description: "进入计划模式", kind: "command" as const },
  { name: "/planner", description: "方案助理", kind: "skill" as const },
  { name: "/review", description: "审查改动", kind: "command" as const },
];
function ChatHarness({ onFallthrough = () => {} }: { onFallthrough?: (key: string) => void }) {
  const [prompt, setPrompt] = useState("");
  const promptInputRef = useRef<HTMLTextAreaElement>(null);
  const completion = usePromptCompletion({
    cwd: null, prompt, setPrompt, promptInputRef, commands: CHAT_ROWS,
    match: (text) => chatSlashMatches(CHAT_ROWS, text.charAt(0), text.slice(1)),
  });
  return <>
    <SlashMenu completion={completion} compactChrome={false} prompt={prompt} setPrompt={setPrompt} promptInputRef={promptInputRef} t={zh} />
    <textarea ref={promptInputRef} aria-label="输入" value={prompt} role="combobox" {...completion.comboboxAria}
      onChange={(event) => { setPrompt(event.target.value); completion.restartSlash(); }}
      onKeyDown={(event) => { if (completion.completionKeyDown(event)) return; onFallthrough(event.key); }} />
  </>;
}

describe("对话页：按名字和说明搜的命令表", () => {
  it("完整敲出的命令名回车直接发，不补成更长的那条；方向键挪过的高亮回车才补全", () => {
    const fallthrough = vi.fn();
    render(<ChatHarness onFallthrough={fallthrough} />);
    type("/plan");
    fireEvent.keyDown(input(), { key: "Enter" });
    expect(fallthrough).toHaveBeenCalledWith("Enter");
    expect(input().value).toBe("/plan");

    fireEvent.keyDown(input(), { key: "ArrowDown" });
    fireEvent.keyDown(input(), { key: "Enter" });
    expect(input().value).toBe("/planner ");
  });

  it("命令和技能都有时分两组，组头不占高亮", () => {
    render(<ChatHarness />);
    type("/");
    const groups = [...document.querySelectorAll(".chat-slash-group")].map((node) => node.textContent);
    expect(groups).toEqual([zh.chat.chatSlashCommands, zh.chat.chatSlashSkills]);
    expect(selected()).toBe("/plan");
  });
});
