import { useEffect, useMemo, useState, type Dispatch, type MutableRefObject, type SetStateAction } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  confirmStopSession, copySessionToProvider, forkChatSession, forkSession, getLiveSessionsPage, historyTone,
  renameSession as renameSessionCmd, setArchived as setArchivedCmd,
  type AgentDescriptor, type AgentId, type ChatHistory, type ChatItem, type ChatUi, type PullRequestDto, type SessionTone,
} from "../../api";
import { confirmMarkDone, markDoneEndsWork, useSessionActions } from "../../hooks/useSessionActions";
import type { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { remoteUi } from "../../remoteMode";
import type { JournalItem } from "../../generated/contracts/JournalItem";
import { journalConversationLines, journalShowsAnything } from "../../views/chatsession/journalFacts";
import { copyPlainText } from "../../views/chat/clipboard";
import type { Attachment } from "../../views/chat/drafts";
import { launchGrid, type TerminalGrid } from "../../views/chat/terminalGrid";
import { useConversationExport } from "../../views/chat/useConversationExport";
import { useStarred } from "../../views/sticker/helpers";

type T = ReturnType<typeof useT>;

/** 交接注入的待发记账（新建会话的第一句话、复制到其他引擎的「请读交接文件」），只有一个槽。 */
export type Handoff = {
  prompt: string;
  failMessage: string;
  expectProvider: AgentId;
  at: number;
  tempId: number;
  realId: number | null;
  attachments?: Attachment[];
  echoId?: number;
};

export type SessionTitleActionsDeps = {
  sessionId: number;
  history: ChatHistory | null;
  setHistory: Dispatch<SetStateAction<ChatHistory | null>>;
  t: T;
  /** 整个会话的状态（含后台任务），窗口标题的 ▶ 用。 */
  sessionWideTone: SessionTone;
  /** 主回合的状态，窗口标题的 ● 与分叉置灰用。 */
  tone: SessionTone;
  chatUi: ChatUi | null | undefined;
  /** 对话会话（不是终端会话）：分叉走对话会话的原生分叉。 */
  chatPage: boolean;
  /** agent 声明了原生分叉。 */
  canFork: boolean;
  /** 会话目录已删：分叉与恢复命令注定失败，不给入口。 */
  dirGone: boolean;
  /** 输入框正在发送：分叉置灰。 */
  sending: boolean;
  setSending: (sending: boolean) => void;
  setSendError: (message: string) => void;
  setCopyNotice: Dispatch<SetStateAction<{ text: string; long?: boolean } | null>>;
  /** 切到另一条会话（装配层的 resetTo）。 */
  resetTo: (id: number) => void;
  /** 正在看的会话（按回调执行那一刻读）。 */
  activeSessionRef: MutableRefObject<number>;
  /** 侧栏当前显示顺序的镜像：归档后跳「用户看到的下一条」。 */
  sidebarOrderRef: MutableRefObject<number[]>;
  handoffRef: MutableRefObject<Handoff | null>;
  /** 新会话第一句话的回执让位（复制到其他引擎时顶掉它）。 */
  abandonFirstPrompt: () => void;
  /** 收起模型菜单与模型市场。 */
  closeModelMenus: () => void;
  /** 终端当前行列（分叉出来的终端同尺寸）。 */
  terminalGridRef: MutableRefObject<(() => TerminalGrid | null) | null>;
  /** 导出用：终端会话的时间线、对话会话的日志条目。 */
  timelineItems: readonly ChatItem[];
  journalList: readonly JournalItem[] | null;
  provider: string | null | undefined;
  agents: readonly AgentDescriptor[] | null;
};

export type SessionTitleActions = ReturnType<typeof useSessionTitleActions>;

/**
 * 标题栏与标题菜单的会话操作：窗口标题、结束会话、归档（标记完成）、置顶、重命名、
 * 标题栏查到的 PR、复制到其他引擎、复制恢复命令、导出、分叉。状态在这里，切会话、
 * 写历史、报错、提示条由装配层注入。返回给 ChatTitleBar（titleBar）、ChatTitleMenu（titleMenu）、
 * RenameModal（renaming / renameSession / closeRename）和命令面板（titlePullRequest）用。
 */
export function useSessionTitleActions(deps: SessionTitleActionsDeps) {
  const {
    sessionId, history, setHistory, t, sessionWideTone, tone, chatUi, chatPage, canFork, dirGone, sending,
    setSending, setSendError, setCopyNotice, resetTo, activeSessionRef, sidebarOrderRef, handoffRef,
    abandonFirstPrompt, closeModelMenus, terminalGridRef, timelineItems, journalList, provider, agents,
  } = deps;
  // 窗口标题随会话与状态更新:任务栏/Alt-Tab 上也能看出 agent 在跑还是在等。
  // 后端 apply_language 已不再写 chat 窗标题(双写互相覆盖);窗口无装饰,标题只出现在
  // 任务栏,宜短。▶=在跑,●=等待/待处理,离线不加记号。
  useEffect(() => {
    const name = history?.title || t.chat.title;
    const marker = sessionWideTone === "running" || sessionWideTone === "background" ? "▶ " : tone === "pending" || tone === "waiting" ? "● " : "";
    // 非 Tauri 环境(测试/浏览器)下 getCurrentWindow 会抛错,吞掉即可(同 Sticker 的置顶写法)。
    try { void getCurrentWindow().setTitle(`${marker}${name} · Meowo`).catch(() => {}); } catch { /* noop */ }
  }, [tone, sessionWideTone, history?.title, t]);
  // 「结束会话」:结束正在跑的 Agent 此前只有终端页操作条里的入口,不开终端页的 GUI 用户
  // 无从结束,会话就一直在后台占着进程。可见性由后端 endable 门控——本 GUI 托管的 PTY,
  // 或进程仍活着的孤儿会话(broker 已收掉 PTY 记录,后端按 pid 杀树兜底);外部终端里跑的
  // 会话不亮(要先走接管)。确认+停止走与终端页共用的
  // confirmStopSession(api.ts),两个入口的协议与文案不再各自为政。
  const [endingSession, setEndingSession] = useState(false);
  const endSession = async () => {
    try {
      // 成功后不用做别的:kill → waiter 收尾 → 下一轮历史轮询里 connected/pty_managed
      // 双双翻 false,徽标退「未连接」、本按钮随之卸载。失败必须可见,否则用户以为已停。
      await confirmStopSession(
        sessionId,
        { title: t.chat.endSession, message: t.chat.endSessionConfirm },
        () => setEndingSession(true),
      );
    } catch (e) {
      setSendError(formatBackendError(e, t.locale));
    } finally {
      setEndingSession(false);
    }
  };
  // 「归档」:此前只有贴纸看板的卡片菜单能归档。用户读完一个会话往往就停在对话窗里,
  // 要收纳它却得先切回看板、在一堆卡片里找回同一条——把入口补在这里,读完即可收。
  // 语义与看板逐字一致(同一条 set_archived,同一个 archived 列):只改看板可见性,
  // 不动进程、不影响本窗继续对话,故不做二次确认(误点再点一次即还原)。
  const [archiving, setArchiving] = useState(false);
  // 归档动作与撤销条统一走 useSessionActions（C-13）：与侧栏入口同一条 set_archived、
  // 同一个「下一条」取序。对话窗不挂撤销条（用户实拍「不要显示这个」），完成的会话从
  // 侧栏「已完成」找回。
  const { archive: archiveSessions } = useSessionActions({
    onNavigate: (id) => resetTo(id),
    onError: (message) => setSendError(message),
  });
  // 标题菜单的置顶/重命名（Kimi 式）。置顶走 useStarred（看板/侧栏同款：
  // 同一份写入口 + 同窗口自定义事件/跨窗口 storage 双通道同步）。
  const [renaming, setRenaming] = useState(false);
  const { starred: starredSet, toggleStar: toggleStarById } = useStarred();
  const toggleStar = () => {
    const id = history?.ccSessionId;
    if (id) toggleStarById(id);
  };
  const renameSession = async (title: string) => {
    if (!history) return;
    // 与侧栏/看板同一条命令、同一套参数（cc_session_id 为键）。成功后标题由历史
    // 轮询自然刷新，rename_session 也会广播 board-changed 让侧栏跟上。
    await renameSessionCmd(history.cwd, history.ccSessionId, title, history.provider);
  };
  const toggleArchived = async () => {
    if (!history || archiving) return;
    const next = !history.archived;
    // 标记完成会顺带结束会话（后端 set_archived，用户要求两步合一）。Agent 正在干活时
    // 先确认：这颗钮就挨着「结束会话」，那边点了要确认，这边误触却直接停掉一个跑到一半的任务。
    // 停在提示符上的会话（等你/空闲）不拦，勾掉就是勾掉。口径与侧栏、会话管理页共用（S-1，
    // 2026-11-12）：卡在审批上的（pending）回合也没走完，同样先问。
    if (next && markDoneEndsWork(historyTone(history)) && !(await confirmMarkDone([{ working: true }], t))) return;
    setArchiving(true);
    // 乐观翻转:IPC 往返 + 下一轮轮询才回真值,期间按钮维持旧文案会让人以为没点上。
    // 失败回滚并报错——静默失败等于骗用户「已归档」。
    setHistory((current) => (current ? { ...current, archived: next } : current));
    if (next) {
      // 归档 = 收纳:侧栏里它当场消失,右边却还停在它的对话上,等于「收起来了却还摊在桌上」。
      // 顺手跳到「下一条」(取序与侧栏入口一致,见 useSessionActions);取不到(它是唯一一条,
      // 或查询失败)就留在原地——空窗比自作主张关窗好,用户仍可继续读这段对话。
      await archiveSessions({
        ids: [sessionId],
        visibleOrder: sidebarOrderRef.current,
        activeId: sessionId,
        fallbackNext: async () => {
          const page = await getLiveSessionsPage("all", null, null, 5).catch(() => null);
          const fallback = page?.items.find((item) => item.session.id !== sessionId);
          return fallback ? fallback.session.id : null;
        },
        // 回滚仅限还停在这条会话上:跳转是乐观的,失败时人若已切走,翻的会是新会话的 history。
        onFailure: () => {
          if (activeSessionRef.current === sessionId) {
            setHistory((current) => (current ? { ...current, archived: false } : current));
          }
        },
        errorMessage: (reason) => formatBackendError(reason, t.locale),
      });
      setArchiving(false);
      return;
    }
    try {
      await setArchivedCmd(sessionId, false);
    } catch (e) {
      setHistory((current) => (current ? { ...current, archived: true } : current));
      setSendError(formatBackendError(e, t.locale));
    } finally {
      setArchiving(false);
    }
  };
  // 标题栏查到的 PR（ChatTitleBar 回报），命令面板的「打开 PR」用它。
  const [titlePullRequest, setTitlePullRequest] = useState<PullRequestDto | null>(null);

  /// 复制到其他引擎（用户要求：转移不如直接复制）：后端导出交接文件并起独立的新会话 →
  /// 本窗切到临时负 id（既有 binding 轮询会把它换成真 id）→ 注入 effect 在新终端就绪后
  /// 发交接提示。原会话不结束也不改，所以不弹确认——想回去点回原会话即可。
  const startProviderCopy = async (target: AgentDescriptor, model?: string) => {
    closeModelMenus();
    setSending(true);
    setSendError("");
    try {
      const started = await copySessionToProvider(sessionId, target.id, model ? { model } : undefined);
      // 创建新会话可以慢于用户切换窗口。此时不得覆盖新会话的首条消息或把焦点抢回去。
      if (activeSessionRef.current !== sessionId) return;
      abandonFirstPrompt();
      handoffRef.current = { prompt: t.chat.handoffPrompt(started.handoffPath), failMessage: t.chat.handoffInjectFailed, expectProvider: target.id, at: Date.now(), tempId: started.tempId, realId: null };
      resetTo(started.tempId);
    } catch (error) {
      if (activeSessionRef.current === sessionId) setSendError(formatBackendError(error, t.locale));
    } finally {
      if (activeSessionRef.current === sessionId) setSending(false);
    }
  };

  // 在自己的终端里接着跑本会话的命令（对照 Kimi「复制 Session ID」，见后端 ChatUi.resume_command）。
  // 带 cd：claude 等按目录找会话，换个目录直接粘贴会报找不到。分号在 PowerShell 与 bash/zsh 都通用。
  // 可选链：手机页可能先于安装版后端更新，旧后端不下发这个字段。
  const resumeCommand = chatUi?.resume_command?.length && history?.ccSessionId && sessionId > 0
    ? `${history.cwd ? `cd "${history.cwd}"; ` : ""}${[...chatUi.resume_command, history.ccSessionId].join(" ")}`
    : null;
  // 会话还在这里跑着就去终端恢复，会有两个进程写同一份会话（对照 Kimi 的「会话已被其他进程
  // 更新」警告：它是事后发现，我们在复制这一刻就能提醒）。命令照给，只把回执换成提醒。
  // 会话菜单的导出（复制对话 / 最终回答 / 导出文件）：chat/useConversationExport。
  const journalConversation = useMemo(
    () => (journalList ? { lines: journalConversationLines(journalList), hasContent: journalShowsAnything(journalList) } : null),
    [journalList],
  );
  const conversationExport = useConversationExport({
    items: timelineItems,
    conversation: journalConversation,
    title: history?.title,
    provider,
    agents,
    onNotice: (text) => setCopyNotice({ text }),
    onError: setSendError,
  });
  const copyResumeCommand = (command: string) => {
    const live = !!history?.connected;
    void copyPlainText(command).then((ok) => setCopyNotice(
      !ok ? { text: t.chat.copyFailed }
        : live ? { text: t.chat.resumeCommandCopiedLive, long: true }
          : { text: t.chat.resumeCommandCopied },
    ));
  };
  /// 分叉会话（对照 Kimi 会话菜单的「分叉会话」）：后端用 CLI 原生分叉在原目录起一个独立的
  /// 新会话（带完整上下文，原会话不动），这里切过去——与切换引擎同样落在临时会话上等认领。
  const forkCurrent = async () => {
    if (sessionId <= 0) return false;
    setSending(true);
    setSendError("");
    try {
      // 分叉出来的终端与当前终端同尺寸（写死的话首屏先按占位宽度排版，挂上后再整屏重排）。
      // 标题菜单在外壳里、两种会话共用：对话会话分出来的也是对话会话（Claude --fork-session、Codex thread/fork、ACP session/fork）。
      let next: number;
      if (chatPage) {
        next = await forkChatSession(sessionId);
      } else {
        const grid = launchGrid(terminalGridRef.current);
        next = await forkSession(sessionId, grid.cols, grid.rows);
      }
      if (activeSessionRef.current !== sessionId) return false;
      resetTo(next);
      return true;
    } catch (error) {
      if (activeSessionRef.current === sessionId) setSendError(formatBackendError(error, t.locale));
      return false;
    } finally {
      if (activeSessionRef.current === sessionId) setSending(false);
    }
  };

  return {
    endingSession,
    archiving,
    renaming,
    titlePullRequest,
    resumeCommand,
    conversationExport,
    endSession,
    toggleArchived,
    toggleStar,
    renameSession,
    closeRename: () => setRenaming(false),
    startProviderCopy,
    copyResumeCommand,
    forkCurrent,
    /** ChatTitleBar 的归档、结束会话、PR 回报。 */
    titleBar: {
      archive: history && !history.archived && sessionId > 0 ? { busy: archiving, onClick: () => void toggleArchived() } : null,
      end: history?.endable ? { busy: endingSession, onClick: () => void endSession() } : null,
      onPullRequest: setTitlePullRequest,
    },
    /** ChatTitleMenu 的会话操作（标题、引擎、目录、搜索、副标题由装配层给）。只在 history 已回时用。 */
    titleMenu: {
      archiving,
      starred: !!history?.ccSessionId && starredSet.has(history.ccSessionId),
      onToggleStar: toggleStar,
      onRename: () => setRenaming(true),
      // 目录已删：分叉与恢复命令都要在原目录里跑，注定失败，不给入口。
      onFork: canFork && sessionId > 0 && !dirGone ? () => void forkCurrent() : undefined,
      onCopyResume: resumeCommand && !remoteUi() && !dirGone ? () => copyResumeCommand(resumeCommand) : undefined,
      onCopyConversation: conversationExport.hasContent ? conversationExport.copyConversation : undefined,
      onCopyFinalAnswer: conversationExport.hasFinalAnswer ? conversationExport.copyFinalAnswer : undefined,
      onExportConversation: conversationExport.hasContent ? () => void conversationExport.exportConversation() : undefined,
      forkDisabled: tone === "running" || sending,
      onToggleArchived: () => void toggleArchived(),
      archiveDisabledReason: history?.archived && dirGone ? t.chat.dirGoneNoReopen : undefined,
    },
  };
}
