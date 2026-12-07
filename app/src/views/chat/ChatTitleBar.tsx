/**
 * 对话窗标题栏（从 ChatWindow.tsx 拆出，行为不变）：外壳 + 右侧工具插槽（D9，参照 VS Code 的 editor/title 贡献点）。
 * 左侧的标题菜单绑着十几个会话动作，留在 ChatWindow 拼好后以 `title` 传进来。
 *
 * 右侧照 Kimi：[标记完成] [结束会话] [用编辑器打开 ▾] [分支 ↑领先 +增-删] [PR] [终端] [侧边面板]。
 * 「标记完成」「结束会话」是 Meowo 自己的收尾动作，放在 Kimi 那组前面。
 * 每颗按钮由所属功能贡献（ToolbarItem：group / order / when / collapse / render / menu），这里只收集贡献、
 * 交给通用插槽排序、按实测宽度收进 ⋯（features/toolbarSlot），收起的项经 TitleOverflowContext 进标题 ⋯ 菜单。
 * 手机形态的差异写在各贡献项的 when / collapse 里，这里不分形态。
 *
 * 标题栏刻意不放运行状态徽标（实拍反馈嫌吵）：运行态已有多处冗余信号——
 * 窗口标题的 ▶ 标记、对话区底部的脉冲指示条、侧栏状态点。
 * 也不放任务进度入口（用户要求取消）：待办走底部停靠栏的「当前进度」，子任务在对话流里。
 */
import { useRef, type ReactNode } from "react";
import type { GitDiffSummaryDto, PullRequestDto } from "../../api";
import { useT } from "../../i18n";
import { useGitTitleItems } from "../../features/changes/titleBarItems";
import { finishTitleItems } from "../../features/sessionActions/titleBarItems";
import { panelToggleTitleItem, sessionInfoTitleItem } from "../../features/sidePanel/titleBarItems";
import { useOpenWithTitleItem } from "../../features/titleBar/contributions/openWith";
import { terminalTitleItem } from "../../features/titleBar/contributions/terminalView";
import { measureTitleArea, TITLE_COMPACT_ORDER, TitleOverflowContext } from "../../features/titleBar/titleOverflow";
import { ToolbarSlotItems, useToolbarSlot } from "../../features/toolbarSlot/ToolbarSlot";
import type { SlotOverflowOptions } from "../../features/toolbarSlot/useSlotOverflow";

const SLOT_OPTIONS: SlotOverflowOptions = {
  compactOrder: TITLE_COMPACT_ORDER,
  // 标题、项目名自己也要看：没省略时改名会改它的宽度，而标题区（flex:1）的宽度不变。
  observe: ".chat-title, .chat-title-project",
  measureTitle: measureTitleArea,
};

export function ChatTitleBar({
  leading, title, archive, end, cwd, prCwd, gitSummary, changesOpen, panelOpen, terminalOn,
  onToggleChanges, onTogglePanel, onToggleTerminal, continueInTerminal, continueInChat, onError, panelAgentBusy = false, panelWaiting = false, info = null,
  onPullRequest, sessionPrUrl = null,
}: {
  /** 标题前的侧栏开关（macOS 侧栏收起时 / 手机紧凑形态才有）。 */
  leading: ReactNode;
  /** 标题菜单（或首读回来前的占位）。 */
  title: ReactNode;
  /** 「标记完成」直达钮；已完成 / 临时会话不给。 */
  archive: { busy: boolean; onClick: () => void } | null;
  /** 「结束会话」；不可结束时不给。 */
  end: { busy: boolean; onClick: () => void } | null;
  cwd: string | null;
  /** 查 PR 的目录：工作目录不是仓库时是第一个仓库（与标题栏分支同一个），见 ChatWindow。 */
  prCwd?: string | null;
  gitSummary: GitDiffSummaryDto | null;
  /** 停靠面板开着且在改动页签 / 开着（任意页签）。 */
  changesOpen: boolean;
  panelOpen: boolean;
  terminalOn: boolean;
  onToggleChanges: () => void;
  onTogglePanel: () => void;
  /** 对话 / 终端视图切换；对话会话没有终端画面，不给（undefined）。 */
  onToggleTerminal?: () => void;
  /** 对话会话的「在终端中继续」：分叉出一条新的终端会话，原对话不变。这家不能分叉时不给。 */
  continueInTerminal?: { busy: boolean; run: () => void };
  /** CLI 会话的「在对话中继续」：收掉终端，用同一段对话接成对话会话（做法取自 Orca 的 Continue in chat）。
   *  这家没有对话界面时不给。 */
  continueInChat?: { busy: boolean; run: () => void };
  onError: (message: string) => void;
  /** 面板收起着，但 agent 正在操作这个会话的面板浏览器：开关上亮一个点（同 Kimi Code）。 */
  panelAgentBusy?: boolean;
  /** 面板收起时，里面的网页在等用户答复权限请求。 */
  panelWaiting?: boolean;
  /** 会话信息栏开关（面板收起时才有，同 Kimi Code 的「显示 / 隐藏会话信息」）。 */
  info?: { open: boolean; onToggle: () => void } | null;
  /** 查到的 PR 报给对话窗：Ctrl+K 的「打开 PR」用同一份，不再多查一次（UI 优化 #53）。 */
  onPullRequest?: (pr: PullRequestDto | null) => void;
  /** 会话里 agent 最近建过、动过的 PR 链接（见 sessionPrs）。有它就先看它，不看目录分支。 */
  sessionPrUrl?: string | null;
}) {

  const t = useT();
  const items = [
    ...finishTitleItems({ archive, end, t }),
    useOpenWithTitleItem({ cwd, onError, t }),
    ...useGitTitleItems({ cwd, prCwd, gitSummary, changesOpen, panelOpen, onToggleChanges, sessionPrUrl, onPullRequest, t }),
    terminalTitleItem({ terminalOn, onToggleTerminal, continueInTerminal, continueInChat, t }),
    sessionInfoTitleItem({ info, t }),
    panelToggleTitleItem({ cwd, panelOpen, onTogglePanel, panelAgentBusy, panelWaiting, t }),
  ];
  const barRef = useRef<HTMLElement>(null);
  const slot = useToolbarSlot(barRef, items, SLOT_OPTIONS);
  return (
    <TitleOverflowContext.Provider value={slot.menu}>
    <header className="chat-bar" data-tauri-drag-region ref={barRef} data-compact={slot.compact.size ? [...slot.compact].join(" ") : undefined}>
      {leading}
      {title}
      <ToolbarSlotItems items={slot.items} hidden={slot.hidden} wrapperClassName="chat-bar-slot" />
    </header>
    </TitleOverflowContext.Provider>
  );
}
