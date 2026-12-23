// 测试专用：标题栏改成「宿主只收 items」（D10）之前，测试按散装参数写的。这里照 ChatWindow 的汇总方式，
// 把散装参数交给各功能的贡献 hook，再渲染真实的 ChatTitleBar：测试照旧按会话数据逐项给，走的仍是生产的
// 贡献项与插槽。汇总的先后与 ChatWindow 一致。生产代码不引用本文件。
import type { ReactNode } from "react";
import type { GitDiffSummaryDto, PullRequestDto } from "../../api";
import { ChatTitleBar } from "../../views/chat/ChatTitleBar";
import { useGitTitleItems } from "../changes/titleBarItems";
import { useOpenWithTitleItems } from "../openWith/titleBarItems";
import { useSessionActionTitleItems } from "../sessionActions/titleBarItems";
import { usePanelTitleItems } from "../sidePanel/titleBarItems";
import { useTerminalViewTitleItems } from "../terminalView/titleBarItems";

export type TestTitleBarProps = {
  leading: ReactNode;
  title: ReactNode;
  archive: { busy: boolean; onClick: () => void } | null;
  end: { busy: boolean; onClick: () => void } | null;
  cwd: string | null;
  prCwd?: string | null;
  gitSummary: GitDiffSummaryDto | null;
  changesOpen: boolean;
  panelOpen: boolean;
  terminalOn: boolean;
  onToggleChanges: () => void;
  onTogglePanel: () => void;
  onToggleTerminal?: () => void;
  continueInTerminal?: { busy: boolean; run: () => void };
  continueInChat?: { busy: boolean; run: () => void };
  onError: (message: string) => void;
  panelAgentBusy?: boolean;
  panelWaiting?: "browser" | "tasks" | null;
  info?: { open: boolean; onToggle: () => void } | null;
  onPullRequest?: (pr: PullRequestDto | null) => void;
  sessionPrUrl?: string | null;
};

export function TestTitleBar(props: TestTitleBarProps) {
  const items = [
    ...useSessionActionTitleItems({ archive: props.archive, end: props.end }),
    ...useOpenWithTitleItems({ cwd: props.cwd, onError: props.onError }),
    ...useGitTitleItems({
      cwd: props.cwd, prCwd: props.prCwd, gitSummary: props.gitSummary, changesOpen: props.changesOpen, panelOpen: props.panelOpen,
      onToggleChanges: props.onToggleChanges, sessionPrUrl: props.sessionPrUrl, onPullRequest: props.onPullRequest,
    }),
    ...useTerminalViewTitleItems({
      terminalOn: props.terminalOn, onToggleTerminal: props.onToggleTerminal, continueInTerminal: props.continueInTerminal, continueInChat: props.continueInChat,
    }),
    ...usePanelTitleItems({
      cwd: props.cwd, info: props.info, panelOpen: props.panelOpen, onTogglePanel: props.onTogglePanel,
      panelAgentBusy: props.panelAgentBusy, panelWaiting: props.panelWaiting,
    }),
  ];
  return <ChatTitleBar leading={props.leading} title={props.title} items={items} />;
}
