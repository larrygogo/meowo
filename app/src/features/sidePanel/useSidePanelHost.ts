import { useCallback, useEffect, useMemo, useRef } from "react";
import { revealTerminalPath, type ChatItem } from "../../api";
import { imeComposing } from "../../ime";
import { remoteUi } from "../../remoteMode";
import type { JournalItem } from "../../generated/contracts/JournalItem";
import type { journalCalls } from "../../views/chatsession/journalFacts";
import { usePanel } from "../../views/chat/usePanel";
import { useDiffPanelWidth } from "../../views/chat/useDiffPanelWidth";
import { setPanelLinkHandler } from "../../views/chat/panelLinks";
import { setPreviewSession } from "../../views/chat/phonePreview";
import { absolutePath, filesTarget, type RevealFile } from "../../views/chat/panelReveal";
import { useChangesHost } from "../changes/useChangesHost";
import { useSessionLead } from "../lead/useSessionLead";
import { useSessionPanelModel, type SessionItemPanelData } from "./model";
import { useSessionInfoToggle } from "./useSessionInfoToggle";

export type SidePanelHostDeps = {
  sessionId: number;
  /** 会话目录（目录已删时仍是原路径）：reveal、Lead、会话活动按它认。 */
  cwd: string | null;
  /** 目录还在时的会话目录；目录已删时为 null：面板不给目录、更改什么都不拉。 */
  liveCwd: string | null;
  /** 会话已结束（库里 ended 且进程不在了）：面板不再补开它旧的终端和浏览器。 */
  sessionEnded: boolean;
  /** 会话目录已删：不补开终端、浏览器进程。 */
  dirGone: boolean;
  setSendError: (message: string) => void;
  journalSteps: ReturnType<typeof journalCalls> | null;
  journalList: readonly JournalItem[] | null;
  items: readonly ChatItem[];
  /** 对话视图正显示（Lead 任务只在用得着时取）。 */
  chatShown: boolean;
  /** 会话的 agent 会话号；undefined = history 还没回。 */
  ccSessionId: string | null | undefined;
  /** 应用内设置页开着：面板快捷键不响应。 */
  settingsOpen: boolean;
  /** 新建会话页 / 会话管理页 / 设置页盖住主区：面板只压成收起、不卸载。 */
  pageCovered: boolean;
  /** 手机紧凑态（面板恒铺满）。 */
  compact: boolean;
  /** 面板路径菜单「添加到对话」（桌面）。 */
  onMention: (rel: string) => void;
  /** 「更改」失败提示里的「交给 agent」（桌面）。 */
  onInsertPrompt: (text: string) => void;
  /** 当前会话归属的事项数据（进展页签用）；null = 普通会话。 */
  itemData?: SessionItemPanelData | null;
};

export type SidePanelHostState = ReturnType<typeof useSidePanelHost>;

/** 标题栏要的面板属性（ChatTitleBar 的同名 props）。 */
export type PanelTitleBarProps = {
  changesOpen: boolean;
  panelOpen: boolean;
  itemOpen: boolean;
  onToggleChanges: () => void;
  onTogglePanel: () => void;
  onToggleItem: () => void;
  panelAgentBusy: boolean;
  panelWaiting: boolean;
  info: { open: boolean; onToggle: () => void } | null;
};

/**
 * 对话窗右侧面板整块的状态与装配：页签状态（usePanel）、宽度、会话信息栏开关、本机链接进面板、
 * 对话里点文件/改动跳面板（reveal）、面板快捷键、页面盖住时收起、Lead 任务、「更改」数据和
 * 两种外壳共用的面板模型。ChatWindow 调一次，把结果分给标题栏、命令面板、ReviewBar、停靠区，
 * 再交给 <SidePanelHost> 渲染。
 */
export function useSidePanelHost(deps: SidePanelHostDeps) {
  const {
    sessionId, cwd, liveCwd, sessionEnded, dirGone, setSendError, journalSteps, journalList, items,
    chatShown, ccSessionId, settingsOpen, pageCovered, compact, onMention, onInsertPrompt, itemData = null,
  } = deps;
  // 右侧面板：改动、文件、终端、浏览器同一排页签，按会话各存一份（照 Kimi Code，
  // 模型见 chat/panelTabs.ts，状态与动作见 chat/usePanel.ts）。
  // 目录已删时不给面板目录、也不补开终端：不会在一个不存在的目录里起 shell（shell_terminal_open）。
  const panel = usePanel(sessionId, liveCwd, setSendError, sessionEnded, dirGone);
  const panelActions = panel.actions;
  const panelState = panel.state;
  // 会话信息栏开关（见 useSessionInfoToggle）。
  const info = useSessionInfoToggle();
  // 面板宽度：拖拽 / 键盘调宽与持久化见 chat/useDiffPanelWidth（全局一份，不分会话）。
  const diffResize = useDiffPanelWidth();
  // 对话里点本机地址（dev server）在面板浏览器里开（见 panelLinks）。
  useEffect(() => {
    if (remoteUi()) return;
    setPanelLinkHandler(panelActions.openUrl);
    return () => setPanelLinkHandler(null);
  }, [panelActions]);
  // 手机上点本机地址经电脑上的预览代理打开（phonePreview.ts），后端要凭会话认端口归属。
  useEffect(() => {
    if (!remoteUi()) return;
    setPreviewSession(sessionId);
    return () => setPreviewSession(null);
  }, [sessionId]);
  // 对话里点改过的文件 → 面板「更改」里它的 diff（panelReveal.ts）。手机远程页没有右侧面板，不提供，
  // 工具行和改动卡也就不出这个入口。
  const revealChange = useMemo(
    () => (remoteUi() || !cwd ? null : (path: string) => panelActions.revealDiff(absolutePath(path, cwd))),
    [panelActions, cwd],
  );
  // 「更改」背后的会话数据：行评论、会话活动、浏览器建议、git 摘要与多仓库清单（features/changes）。
  const changesHost = useChangesHost({ sessionId, cwd, liveCwd, journalSteps, journalList, items, panelState });
  const { changes, reviewComments, isRepoRef } = changesHost;
  const { effectiveSummary, repos: repoChanges } = changes;
  // 面板快捷键（照 Kimi Code）：Ctrl+Shift+B 开合面板，Ctrl+Shift+G 改动，Ctrl+Shift+E 文件
  // （正在看就收起），Ctrl+T 新浏览器，Ctrl+` 面板终端，Ctrl+W 关当前页签，Ctrl+(Shift+)Tab 切换。
  // 焦点在终端里时这些键 xterm 自己吃掉（Ctrl+W 是删词、Ctrl+T 是换字），只有 Ctrl+` 被放行。
  // 设置页开着、页签状态、是否仓库都在按下那一刻经 ref 读最新值。
  const settingsOpenRef = useRef(settingsOpen);
  settingsOpenRef.current = settingsOpen;
  const panelStateRef = useRef(panelState);
  panelStateRef.current = panelState;
  useEffect(() => {
    if (remoteUi()) return;
    const onKey = (e: KeyboardEvent) => {
      if (settingsOpenRef.current) return;
      if (!(e.ctrlKey || e.metaKey) || e.altKey || imeComposing(e)) return;
      const visible = panelStateRef.current.visible;
      const hasActive = panelStateRef.current.active !== null;
      let handled = true;
      if (e.shiftKey && e.code === "KeyB") panelActions.toggle();
      else if (e.shiftKey && e.code === "KeyG") { if (isRepoRef.current) panelActions.openDiff(); }
      else if (e.shiftKey && e.code === "KeyE") panelActions.toggleFiles();
      else if (!e.shiftKey && e.code === "KeyT") panelActions.newBrowser();
      else if (!e.shiftKey && e.code === "Backquote") panelActions.toggleTerminal();
      else if (!e.shiftKey && e.code === "KeyW" && visible && hasActive) panelActions.close(panelStateRef.current.active as string);
      else if (e.code === "Tab" && visible) panelActions.cycle(e.shiftKey ? -1 : 1);
      else handled = false;
      if (handled) e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [panelActions, isRepoRef]);
  // 对话里点了回复、读取/搜索行上的文件路径（panelReveal.ts 的 RevealFileContext）：在面板「文件」里打开，
  // 有行号就定位。面板浏览不到的位置（会话目录和「更改」列出的仓库之外）退回在文件夹中选中，同行内代码路径。
  // 手机远程页没有右侧面板，不提供，路径保持纯文字。
  const revealFile = useMemo<RevealFile | null>(() => {
    if (remoteUi() || !cwd) return null;
    const inPanel = (path: string) => filesTarget(absolutePath(path, cwd), cwd, repoChanges ?? []) !== null;
    return {
      inPanel,
      open: (path, line) => {
        if (inPanel(path)) panelActions.revealFile(absolutePath(path, cwd), line);
        else void revealTerminalPath(cwd, path).catch(() => {});
      },
    };
  }, [panelActions, cwd, repoChanges]);
  // 新建会话页 / 会话管理页 / 应用内设置页盖住主区时，右侧面板跟着让位（用户实拍 2026-11-09：新建页还挂着上一个
  // 会话的「更改」）。只把可见性压成收起、不卸载：回到会话时终端、浏览器、打开的文件原样还在；
  // 走 visible=false 而不是藏 DOM，面板里的浏览器是原生 webview，只有收起态才会把它藏掉。
  const shownPanelState = useMemo(() => (pageCovered ? { ...panelState, visible: false } : panelState), [pageCovered, panelState]);
  // Lead 任务取一次，停靠区、对话会话页与面板 Lead 页签共用（features/lead）。
  const lead = useSessionLead({
    sessionId,
    cwd,
    ccSessionId,
    chatShown,
    panelState,
    panelVisible: shownPanelState.visible,
    openLeadTab: panelActions.openLead,
  });
  // 右侧面板（桌面 SidePanel、手机 RemotePanel）共用的会话数据，见 model.ts。
  // 手机没有路径菜单「添加到对话」、「交给 agent」和 Lead 页签，模型里不给。
  const panelModel = useSessionPanelModel({
    sessionId,
    cwd: liveCwd ?? "",
    summary: changes.summary,
    repos: repoChanges,
    selectedRoot: changes.selectedRoot,
    onSelectRoot: changes.selectRoot,
    onChanged: changes.refresh,
    comments: reviewComments.list,
    onAddComment: reviewComments.add,
    onRemoveComment: reviewComments.remove,
    touchedPaths: changesHost.touchedPaths,
    turnTouchedPaths: changesHost.turnTouchedPaths,
    browserSuggestions: changesHost.browserSuggestions,
    onMention: remoteUi() ? null : onMention,
    onInsertPrompt: remoteUi() ? null : onInsertPrompt,
    lead: remoteUi() ? null : lead.leadState,
    itemData,
  });

  // 手机面板切页（RemotePanel 的 onTabChange）。RemotePanel 是 memo 的，这里给内联函数的话每次击键都是
  // 新引用，memo 失效、整棵文件树跟着重新比对；panelActions 本身由 usePanel 的 useMemo 稳住。
  const onRemoteTabChange = useCallback(
    (tab: "changes" | "files" | "item") => (
      tab === "item" ? panelActions.openItem() : tab === "files" ? panelActions.openFiles() : panelActions.openDiff()
    ),
    [panelActions],
  );

  // 标题栏的面板属性。
  const titleBar: PanelTitleBarProps = {
    changesOpen: panelState.visible && panel.active?.type === "diff",
    panelOpen: panelState.visible,
    // 改动胶囊：打开或切到改动页签（同 Kimi 的 Ctrl+Shift+G）。它是带按下态的开关，
    // 正在看改动时再点就收起面板。
    onToggleChanges: () => {
      if (panelState.visible && (remoteUi() || panel.active?.type === "diff")) panelActions.hide();
      else if (remoteUi() && !effectiveSummary?.isRepo) panelActions.openFiles();
      else panelActions.openDiff();
    },
    onTogglePanel: panelActions.toggle,
    itemOpen: panelState.visible && panel.active?.type === "item",
    onToggleItem: () => {
      if (panelState.visible && panel.active?.type === "item") panelActions.hide();
      else panelActions.openItem();
    },
    panelAgentBusy: !panelState.visible && panel.agentBusy,
    panelWaiting: !panelState.visible && panel.permissionWaiting,
    info: !remoteUi() && liveCwd && !panelState.visible ? { open: info.open, onToggle: info.toggleInfo } : null,
  };
  // 命令面板里的面板类命令：与快捷键监听调同一组动作。认得的返回 true。
  const runPanelCommand = (id: string): boolean => {
    switch (id) {
      case "panel-toggle": panelActions.toggle(); return true;
      case "panel-changes": panelActions.openDiff(); return true;
      case "panel-files": panelActions.toggleFiles(); return true;
      case "panel-browser": panelActions.newBrowser(); return true;
      case "panel-terminal": panelActions.toggleTerminal(); return true;
      case "panel-next-tab": panelActions.cycle(1); return true;
      default: return false;
    }
  };
  // 三栏宽度钳制（chat/paneLayout.fitPanes）要的：面板停靠着时的宽度；收起、最大化、手机都不占列。
  const dockedPanelWidth = !!cwd && !remoteUi() && shownPanelState.visible && !panelState.expanded ? diffResize.width : null;
  // .chat-body 的 is-diff-max：面板显示且最大化（手机紧凑态恒铺满）。
  const diffMax = shownPanelState.visible && (panelState.expanded || compact);

  return {
    panel,
    panelState,
    shownPanelState,
    panelActions,
    info,
    diffResize,
    liveCwd,
    pageCovered,
    compact,
    changes,
    effectiveSummary,
    prCwd: changes.prCwd,
    reviewComments,
    lead,
    revealChange,
    revealFile,
    panelModel,
    onRemoteTabChange,
    titleBar,
    runPanelCommand,
    dockedPanelWidth,
    diffMax,
  };
}
