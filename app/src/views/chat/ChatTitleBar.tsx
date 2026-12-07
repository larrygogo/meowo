/**
 * 对话窗标题栏（从 ChatWindow.tsx 拆出，行为不变）：外壳 + 右侧工具插槽（D9，参照 VS Code 的 editor/title 贡献点）。
 * 左侧的标题菜单绑着十几个会话动作，留在 ChatWindow 拼好后以 `title` 传进来。
 *
 * 右侧照 Kimi：[标记完成] [结束会话] [用编辑器打开 ▾] [分支 ↑领先 +增-删] [PR] [终端] [侧边面板]。
 * 「标记完成」「结束会话」是 Meowo 自己的收尾动作，放在 Kimi 那组前面。
 * 每颗按钮由所属功能贡献（ToolbarItem：group / order / when / collapse / render / menu）：各功能的 hook 产出
 * ToolbarItem[]，ChatWindow 汇总后以 `items` 传进来（D10）。这里不认识任何贡献者，只把它们交给通用插槽
 * 排序、按实测宽度收进 ⋯（features/toolbarSlot），收起的项经 TitleOverflowContext 进标题 ⋯ 菜单。
 * 加一颗按钮只改所属功能和 ChatWindow 的汇总，不动这里。手机形态的差异写在各贡献项的 when / collapse 里。
 *
 * 标题栏刻意不放运行状态徽标（实拍反馈嫌吵）：运行态已有多处冗余信号——
 * 窗口标题的 ▶ 标记、对话区底部的脉冲指示条、侧栏状态点。
 * 也不放任务进度入口（用户要求取消）：待办走底部停靠栏的「当前进度」，子任务在对话流里。
 */
import { useRef, type ReactNode } from "react";
import { measureTitleArea, TITLE_COMPACT_ORDER, TitleOverflowContext } from "../../features/titleBar/titleOverflow";
import { ToolbarSlotItems, useToolbarSlot } from "../../features/toolbarSlot/ToolbarSlot";
import type { ToolbarItem } from "../../features/toolbarSlot/types";
import type { SlotOverflowOptions } from "../../features/toolbarSlot/useSlotOverflow";

const SLOT_OPTIONS: SlotOverflowOptions = {
  compactOrder: TITLE_COMPACT_ORDER,
  // 标题、项目名自己也要看：没省略时改名会改它的宽度，而标题区（flex:1）的宽度不变。
  observe: ".chat-title, .chat-title-project",
  measureTitle: measureTitleArea,
};

export function ChatTitleBar({ leading, title, items }: {
  /** 标题前的侧栏开关（macOS 侧栏收起时 / 手机紧凑形态才有）。 */
  leading: ReactNode;
  /** 标题菜单（或首读回来前的占位）。 */
  title: ReactNode;
  /** 各功能贡献的工具项（含 when=false 的，插槽自己过滤）。 */
  items: readonly ToolbarItem[];
}) {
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
