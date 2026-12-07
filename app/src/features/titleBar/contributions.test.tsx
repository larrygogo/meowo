// 标题栏插槽实例的贡献清单（D9）：顺序、收起先后、手机差异写在 when / collapse 里。
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(() => Promise.resolve(null)) }));
import { zh } from "../../i18n/zh";
import { ChatTitleBar } from "../../views/chat/ChatTitleBar";
import { finishTitleItems } from "../sessionActions/titleBarItems";
import { panelToggleTitleItem, sessionInfoTitleItem } from "../sidePanel/titleBarItems";
import { arrangeSlot } from "../toolbarSlot/fit";
import { terminalTitleItem } from "./contributions/terminalView";
import { TITLE_OVERFLOW_ORDER, titleCollapse } from "./titleOverflow";

const t = zh as never;
const FLAG = "__MEOWO_REMOTE__";
const setRemote = (on: boolean) => { (globalThis as Record<string, unknown>)[FLAG] = on || undefined; };

afterEach(() => { cleanup(); setRemote(false); });

describe("标题栏贡献", () => {
  it("collapse 取自 TITLE_OVERFLOW_ORDER：pr, open, info, terminal, archive, git 依次收；结束会话、面板开关永不收", () => {
    expect(TITLE_OVERFLOW_ORDER).toEqual(["pr", "open", "info", "terminal", "archive", "git"]);
    expect(TITLE_OVERFLOW_ORDER.map(titleCollapse)).toEqual([1, 2, 3, 4, 5, 6]);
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
});
