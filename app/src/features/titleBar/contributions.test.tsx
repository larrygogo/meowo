// 标题栏插槽实例的贡献清单（D9）：顺序、收起先后、手机差异写在 when / collapse 里。
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, renderHook, screen } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(() => Promise.resolve(null)) }));
import { invoke } from "@tauri-apps/api/core";
import { useGitTitleItems } from "../changes/titleBarItems";
import { zh } from "../../i18n/zh";
import { TestTitleBar as ChatTitleBar } from "./testing";
import { finishTitleItems } from "../sessionActions/titleBarItems";
import { panelToggleTitleItem, sessionInfoTitleItem } from "../sidePanel/titleBarItems";
import { arrangeSlot } from "../toolbarSlot/fit";
import { terminalTitleItem } from "../terminalView/titleBarItems";
import { TITLE_OVERFLOW_ORDER, titleCollapse } from "./titleOverflow";

const t = zh as never;
const FLAG = "__MEOWO_REMOTE__";
const setRemote = (on: boolean) => { (globalThis as Record<string, unknown>)[FLAG] = on || undefined; };

afterEach(() => { cleanup(); setRemote(false); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

// jsdom 没有布局：按类名 / 外壳 id 报假宽度（栏宽由用例给），间距、内边距、标题保底宽都按 0。
function fakeWidths(bar: number, sizes: Record<string, number>) {
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const key = this.dataset.overflowKey;
    const cls = [...this.classList].find((c) => sizes[c] != null);
    const w = this.classList.contains("chat-bar") ? bar : key ? sizes[key] ?? 0 : cls ? sizes[cls] : 0;
    return { width: w, height: 28, top: 0, left: 0, right: w, bottom: 28, x: 0, y: 0, toJSON: () => ({}) } as DOMRect;
  });
}
const REPO = { gitAvailable: true, isRepo: true, branch: "main", ahead: 0, behind: 0, files: [] } as never;

describe("标题栏贡献", () => {
  it("collapse 取自 TITLE_OVERFLOW_ORDER：pr, memory, open, info, terminal, archive, git 依次收；结束会话、面板开关永不收", () => {
    expect(TITLE_OVERFLOW_ORDER).toEqual(["pr", "memory", "open", "info", "terminal", "archive", "git"]);
    expect(TITLE_OVERFLOW_ORDER.map(titleCollapse)).toEqual([1, 2, 3, 4, 5, 6, 7]);
    const [archive, end] = finishTitleItems({ archive: { busy: false, onClick: () => {} }, end: { busy: false, onClick: () => {} }, t });
    expect(archive.collapse).toBe(titleCollapse("archive"));
    expect(end.collapse).toBeNull();
    expect(panelToggleTitleItem({ cwd: "C:\\repo", panelOpen: false, onTogglePanel: () => {}, panelAgentBusy: false, panelWaiting: false, t }).collapse).toBeNull();
  });

  it("各贡献的 group / order 排出的栏上顺序与改前一致", () => {
    const items = arrangeSlot([
      panelToggleTitleItem({ cwd: "C:\\repo", panelOpen: false, onTogglePanel: () => {}, panelAgentBusy: false, panelWaiting: false, t }),
      sessionInfoTitleItem({ info: { open: false, onToggle: () => {} }, t }),
      terminalTitleItem({ terminalOn: false, onToggleTerminal: () => {}, t }),
      ...finishTitleItems({ archive: { busy: false, onClick: () => {} }, end: { busy: false, onClick: () => {} }, t }),
    ]);
    expect(items.map((x) => x.id)).toEqual(["archive", "end", "terminal", "info", "panel"]);
  });

  it("整条标题栏：DOM 顺序为 标记完成、结束会话、打开方式、改动、终端、会话信息、面板开关", () => {
    render(<ChatTitleBar
      leading={null} title={<span className="chat-title-menu">标题</span>} cwd="C:\\repo"
      archive={{ busy: false, onClick: () => {} }} end={{ busy: false, onClick: () => {} }}
      gitSummary={{ gitAvailable: true, isRepo: true, branch: "main", ahead: 0, behind: 0, files: [] } as never}
      changesOpen={false} panelOpen={false} terminalOn={false} info={{ open: false, onToggle: () => {} }}
      onToggleChanges={() => {}} onTogglePanel={() => {}} onToggleTerminal={() => {}} onError={() => {}}
    />);
    const bar = document.querySelector(".chat-bar")!;
    const order = [...bar.children].map((el) => (el as HTMLElement).dataset.overflowKey ?? el.className.split(" ").pop());
    expect(order).toEqual(["chat-title-menu", "archive", "chat-end", "open", "git", "terminal", "info", "chat-panel-toggle"]);
  });

  it("手机：改动胶囊不收（collapse=null，仍包量宽外壳）、标记完成与面板开关不出现、终端视图切换不出现", () => {
    setRemote(true);
    render(<ChatTitleBar
      leading={null} title={<span>标题</span>} cwd="C:\\repo"
      archive={{ busy: false, onClick: () => {} }} end={{ busy: false, onClick: () => {} }}
      gitSummary={{ gitAvailable: true, isRepo: true, branch: "main", ahead: 0, behind: 0, files: [] } as never}
      changesOpen={false} panelOpen={false} terminalOn={false}
      onToggleChanges={() => {}} onTogglePanel={() => {}} onToggleTerminal={() => {}} onError={() => {}}
    />);
    // 改动胶囊照旧包着量宽外壳（分支名等信息档要在里面量），与改前 DOM 一致；只是 collapse=null，永远不进 ⋯
    expect(document.querySelector('[data-overflow-key="git"] .tb-git')).not.toBeNull();
    expect(document.querySelector(".chat-archive-btn")).toBeNull();
    expect(document.querySelector(".chat-panel-toggle")).toBeNull();
    expect(document.querySelector(".chat-terminal-toggle")).toBeNull();
    expect(document.querySelector('[data-overflow-key="open"]')).toBeNull();
  });

  it("终端位三种形态互斥，收起时菜单行跟着形态走；手机上有视图切换回调也不给", () => {
    const chat = terminalTitleItem({ terminalOn: false, continueInTerminal: { busy: false, run: () => {} }, continueInChat: { busy: false, run: () => {} }, t });
    expect(chat.menu!().map((m) => m.label)).toEqual([zh.chat.continueInTerminal]);
    const cli = terminalTitleItem({ terminalOn: false, continueInChat: { busy: false, run: () => {} }, t });
    expect(cli.menu!().map((m) => m.label)).toEqual([zh.chat.continueInChat]);
    const toggle = terminalTitleItem({ terminalOn: true, onToggleTerminal: () => {}, continueInTerminal: { busy: false, run: () => {} }, t });
    expect(toggle.menu!()).toEqual([expect.objectContaining({ label: zh.chat.terminal, checked: true })]);
    setRemote(true);
    expect(terminalTitleItem({ terminalOn: false, onToggleTerminal: () => {}, continueInTerminal: { busy: false, run: () => {} }, t }).when).toBe(false);
  });

  it("手机上 Git 贡献项（生产 hook）collapse===null；桌面取收起表的名次", () => {
    const git = () => renderHook(() => useGitTitleItems({ cwd: "C:\repo", gitSummary: REPO, changesOpen: false, panelOpen: false, onToggleChanges: () => {} }))
      .result.current.find((item) => item.id === "git")!;
    expect(git().collapse).toBe(titleCollapse("git"));
    setRemote(true);
    expect(git().collapse).toBeNull();
  });

  it("手机窄宽度渲染整条标题栏：能收的都收了，改动胶囊外壳仍在栏上（无 aria-hidden / inert）", () => {
    setRemote(true);
    // 栏宽 40：连结束会话都放不下，凡是能收的项都该进 ⋯。
    fakeWidths(40, { git: 70, terminal: 40, "chat-end": 72, "chat-end-label": 44 });
    render(<ChatTitleBar
      leading={null} title={<span>标题</span>} cwd="C:\repo"
      archive={null} end={{ busy: false, onClick: () => {} }}
      gitSummary={REPO}
      changesOpen={false} panelOpen={false} terminalOn={false}
      continueInChat={{ busy: false, run: () => {} }}
      onToggleChanges={() => {}} onTogglePanel={() => {}} onError={() => {}}
    />);
    // 宽度确实生效：手机上可收的终端位已收起。
    expect(document.querySelector('[data-overflow-key="terminal"]')?.getAttribute("aria-hidden")).toBe("true");
    const git = document.querySelector('[data-overflow-key="git"]')!;
    expect(git.querySelector(".tb-git")).not.toBeNull();
    expect(git.hasAttribute("aria-hidden")).toBe(false);
    expect(git.hasAttribute("inert")).toBe(false);
  });

  it("PR 项带 prState 信息档：窄到要收 PR 状态字时，PR 状态字省下的宽度算数，PR 本身留在栏上", async () => {
    // 用 ResizeObserver 占位接上 MutationObserver：PR 异步查到、插进栏里后重算一次（生产同路径）。
    vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
    vi.mocked(invoke).mockImplementation((command: string) => Promise.resolve(command === "git_pull_request"
      ? { number: 12, state: "open", url: "https://github.com/o/r/pull/12", title: "PR 12" } : null));
    // 自然宽：打开方式 40 + 改动 70（分支名 30）+ PR 60（状态字 20）+ 面板开关 28 = 198。
    // 栏宽 150：收状态字（-20）、分支名（-30）后 148 放得下，PR 不收；
    // PR 若不声明 prState 档，它的状态字不算省下的宽度，168 放不下，PR 就会被收进 ⋯。
    fakeWidths(150, { open: 40, git: 70, pr: 60, "tb-git-branch": 30, "tb-pr-state": 20, "chat-panel-toggle": 28 });
    render(<ChatTitleBar
      leading={null} title={<span>标题</span>} cwd="C:\repo" archive={null} end={null}
      gitSummary={REPO} changesOpen={false} panelOpen={false} terminalOn={false}
      onToggleChanges={() => {}} onTogglePanel={() => {}} onError={() => {}}
    />);
    await screen.findByText("#12", { exact: false });
    const bar = document.querySelector(".chat-bar")!;
    expect(bar.getAttribute("data-compact")).toBe("endLabel prState branch");
    expect(document.querySelector('[data-overflow-key="pr"]')?.hasAttribute("aria-hidden")).toBe(false);
  });
});
