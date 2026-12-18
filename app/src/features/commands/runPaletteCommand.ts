import type { RefObject } from "react";
import { openLink, openNewSessionWindow, type PullRequestDto } from "../../api";
import { OPEN_WITH_PREFIX } from "../../views/chat/paletteCommands";
import { openFolderWith } from "../../views/chat/TitleBarTools";
import { rememberViewPref } from "../../views/chat/viewPref";

export type PaletteCommandDeps = {
  /** 面板类命令（features/sidePanel/useSidePanelHost）：认得的返回 true。 */
  runPanelCommand: (id: string) => boolean;
  setView: (view: "chat" | "terminal") => void;
  toggleSidebar: () => void;
  focusSidebarSearch: () => void;
  openTranscriptSearch: () => void;
  jumpToLatest: () => void;
  showShortcuts: () => void;
  openSettings: () => void;
  /** 底栏模型 / 权限按钮：命令等于点一下它们。 */
  modelButtonRef: RefObject<HTMLButtonElement | null>;
  permissionButtonRef: RefObject<HTMLButtonElement | null>;
  /** 标题栏查到的 PR。 */
  pullRequest: PullRequestDto | null;
  cwd: string | null;
  setSendError: (message: string) => void;
  locale: string;
};

/**
 * Ctrl+K 命令面板选中一条命令后的分发：每条都映射到窗口已有动作（清单见 views/chat/paletteCommands）。
 * 面板类先交给面板宿主，与快捷键监听调同一组动作。
 */
export function runPaletteCommand(id: string, deps: PaletteCommandDeps): void {
  // 面板类与快捷键监听调同一组动作（features/sidePanel/useSidePanelHost）。
  if (deps.runPanelCommand(id)) return;
  switch (id) {
    case "new-session": void openNewSessionWindow().catch(() => {}); break;
    case "view-chat": rememberViewPref("chat"); deps.setView("chat"); break;
    case "view-terminal": rememberViewPref("terminal"); deps.setView("terminal"); break;
    case "toggle-sidebar": deps.toggleSidebar(); break;
    case "focus-search": deps.focusSidebarSearch(); break;
    case "search-transcript": deps.openTranscriptSearch(); break;
    // 终端视图下对话滚动区只是 hidden 未卸载，跳底仍是有效动作。
    case "jump-latest": deps.jumpToLatest(); break;
    case "show-shortcuts": deps.showShortcuts(); break;
    case "open-settings": deps.openSettings(); break;
    // 模型与权限：等于点一下底栏那颗按钮（开菜单、或无菜单时按一次轮换），语义与禁用态全随按钮走。
    // 按钮在弹层关掉之后才点：AppModal 卸载时焦点已归还，菜单的焦点管理不被打断。
    case "switch-model": deps.modelButtonRef.current?.click(); break;
    case "switch-permission": deps.permissionButtonRef.current?.click(); break;
    case "open-pr": if (deps.pullRequest) void openLink(deps.pullRequest.url).catch(() => {}); break;
    default:
      if (id.startsWith(OPEN_WITH_PREFIX) && deps.cwd) openFolderWith(deps.cwd, id.slice(OPEN_WITH_PREFIX.length), deps.setSendError, deps.locale);
  }
}
