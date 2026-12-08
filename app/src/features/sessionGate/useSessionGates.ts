import { useEffect, useRef, useState, type Dispatch, type MutableRefObject, type SetStateAction } from "react";
import {
  continueInChat, continueInOrigin, continueInTerminal, managedTerminalSnapshot, openNewSessionWindow,
  type AgentDescriptor, type ChatHistory,
} from "../../api";
import type { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { folderName } from "../../paths";
import type { SendErrorExit } from "../../views/chat/SendErrorExits";
import { launchGrid, type TerminalGrid } from "../../views/chat/terminalGrid";

type T = ReturnType<typeof useT>;

/// 对话页意外退出说明附几行终端输出：够看出报错，不把输入框上方铺满。
export const CRASH_TAIL_LINES = 4;

export type SessionGatesDeps = {
  sessionId: number;
  history: ChatHistory | null;
  t: T;
  /** 目录已删且进程不在：只读回看。 */
  dirGone: boolean;
  /** 目录已删时推得出的原项目（新开会话、在原项目继续的去处）。 */
  dirGoneOrigin: string | null;
  /** 已停用的「Meowo 托管」会话（只读保留）。 */
  retiredManaged: NonNullable<ChatHistory["retiredManaged"]> | null;
  /** 会话活在用户自己的终端里（外部占用）。 */
  externalRunning: boolean;
  /** 屏幕上的卡摆在眼前时会往终端写按键的控件停用（chat/composerCardLock）。 */
  composerLocked: boolean;
  provider: string | null | undefined;
  agents: readonly AgentDescriptor[] | null;
  sendError: string;
  sendErrorExit: SendErrorExit | null;
  setSendError: (message: string) => void;
  setCopyNotice: Dispatch<SetStateAction<{ text: string; long?: boolean } | null>>;
  /** 正在看的会话（按回调执行那一刻读）。 */
  activeSessionRef: MutableRefObject<number>;
  /** 终端当前行列（转到终端时新终端同尺寸）。 */
  terminalGridRef: MutableRefObject<(() => TerminalGrid | null) | null>;
  /** 切到另一条会话（装配层的 resetTo）。 */
  resetTo: (id: number) => void;
  /** 立刻重读一次会话（装配层的轮询 refresh）。 */
  refresh: () => Promise<void>;
  /** 发送守卫：拉起 / 接管托管终端（ensureWritableTerminal）后跑 body。 */
  withSendGuard: (body: () => Promise<boolean>) => Promise<boolean>;
  /** 就地接管外部进程（确认后结束它、在 Meowo 的 PTY 里恢复），然后重试。 */
  takeoverAndRetry: (retry: () => void | Promise<void>) => Promise<void>;
};

export type SessionGates = ReturnType<typeof useSessionGates>;

/**
 * 输入框上方的门卡与会话生命周期出口：外部占用（接管）、已结束（恢复 / CLI 意外退出说明）、
 * 已停用的托管会话、已被接替（去链尾，/clear 换代时自动跟随）、目录已删（在原项目里继续 / 新开会话）、
 * 对话会话「在终端中继续」、CLI 会话「在对话中继续」。三个 effect（意外退出快照、换会话清掉「在原项目
 * 继续」的报错、/clear 换代跟随）按原来的先后注册。发送守卫、接管、重读、切会话由装配层注入。
 */
export function useSessionGates({
  sessionId, history, t, dirGone, dirGoneOrigin, retiredManaged, externalRunning, composerLocked,
  provider, agents, sendError, sendErrorExit, setSendError, setCopyNotice, activeSessionRef, terminalGridRef,
  resetTo, refresh, withSendGuard, takeoverAndRetry,
}: SessionGatesDeps) {
  // 会话不可直接对话(外部终端占用/已结束)时,composer 让位给「先接管/先恢复」门卡:
  // 输入框摆着也发不出去,placeholder 引导远不如把唯一可行的动作直接放在手边(用户反馈)。
  // ptyManaged 用**严格 === false**:它是 DTO 必填字段,真实后端总有值;宁可在信号缺失时
  // 退回旧路径(发送失败再给接管条),也不能把一个其实能对话的会话锁在门外。
  // background 例外:它没有终端可接管,composer 是唯一出口(发送时后端另有拒绝话术)。
  // 已停用的「Meowo 托管」会话不看 supported：没绑定原生 id 的读不到原生记录（supported=false），
  // 也得锁住输入框、给出停用说明——托管通道已删，消息发不出去。
  // 目录已删除同样锁住输入框，门卡换成只读说明（见 dirGone）。
  const composerGated = dirGone || (!!history && !history.background && history.ptyManaged === false
    && (retiredManaged != null || (history.supported && (externalRunning || history.status === "ended"))));
  // CLI 意外退出（二期 #7）：已结束的会话问一次托管终端的定格快照，后端判定为意外退出
  //（退出码非 0、不是用户结束、不在重启窗口内）就把「会话已结束」换成退出码 + 最后几行输出。
  // since 给最大值：只要退出信息，不要整段 1MiB 的输出回放。
  const endedHere = composerGated && !dirGone && !externalRunning && sessionId > 0;
  // 停用说明只在门卡还挂着时生效：「用官方 CLI 打开」之后 ptyManaged 翻 true，它就是普通原生会话，
  // 占位文字与 + 菜单（附件/斜杠/@）必须恢复（做空 R4：此前恢复后仍显示「已停用」、+ 永久置灰）。
  const retiredGate = composerGated && !dirGone ? retiredManaged : null;
  const [crash, setCrash] = useState<{ id: number; code: number; tail: string | null } | null>(null);
  useEffect(() => {
    if (!endedHere) return;
    let cancelled = false;
    managedTerminalSnapshot(sessionId, Number.MAX_SAFE_INTEGER)
      .then((snap) => {
        if (cancelled || !snap.exited || !snap.exitUnexpected || snap.exitCode == null) return;
        const lines = (snap.exitTail ?? "").split(/\r?\n/).map((line) => line.trimEnd()).filter(Boolean);
        setCrash({ id: sessionId, code: snap.exitCode, tail: lines.length > 0 ? lines.slice(-CRASH_TAIL_LINES).join("\n") : null });
      })
      .catch(() => {});
    return () => { cancelled = true; };
  }, [endedHere, sessionId]);
  // 换了会话或会话恢复了就不再显示（id 对不上即作废，省一次清零的 effect）。
  // 对话进程自己报了失败（崩溃原因已在 acpFailure 里）：终端快照里那次退出是更早的一段，不再显示。
  const crashShown = endedHere && crash?.id === sessionId && !history?.acpFailure ? crash : null;
  // 已被跨 provider 切换接替的会话：只读回看。禁发优先于其它门卡——「恢复会话」对它
  // 是错误动作（会让接续链分叉，store 层也会拒绝再次接替），唯一正确的出口是去链尾。
  const supersededTo = history?.supersededBy ?? null;
  // gate 态(外部占用/已结束/已被接替)禁用而非卸载:卸载会把输入框草稿整个藏起来,
  // 禁用则草稿原样可见,门卡横幅在上方给出唯一可行的动作(接管/恢复/去链尾)。
  const composerDisabled = composerLocked || composerGated || supersededTo != null;
  /// 「已被接替」门卡的「去链尾」。
  const goSuperseded = () => { if (supersededTo != null) resetTo(supersededTo); };
  // 原项目还在、这家 Agent 实测能换到原项目主目录用原会话 id 续接（后端 origin_continue）：主按钮是「在原项目里继续」，
  // 「新开会话」降为次按钮。续不上的家照旧只给「在原项目新开会话」，不给一个点了注定失败的按钮。
  const [continuingInOrigin, setContinuingInOrigin] = useState(false);
  const [originContinueError, setOriginContinueError] = useState("");
  useEffect(() => { setOriginContinueError(""); }, [sessionId]);
  const dirGoneOriginName = dirGoneOrigin ? folderName(dirGoneOrigin) || dirGoneOrigin : "";
  const dirGoneContinue = !!dirGoneOrigin && !!history?.originContinue;
  /// 「目录已删」门卡的「新开会话」：推得出原项目就预填它。
  const openNewInOrigin = () => void openNewSessionWindow({ cwd: dirGoneOrigin, provider: history?.provider }).catch(() => {});
  // 同一条错误只显示一处：带按钮的（在终端打开、去登录、重试）在底部错误条，不带的在门卡里。
  const sendErrorHasExits = !!sendErrorExit && (!!sendErrorExit.retry || !!sendErrorExit.terminal || !!sendErrorExit.actions?.length);
  const gateShowsError = supersededTo == null && composerGated && !dirGone && !sendErrorHasExits && sendError !== t.chat.sendNeedsTakeover;
  // 本会话的 agent 已不在本机（名单里没有它、或深度档标着没装）：恢复必然失败，给「去安装」。
  // 名单没到手时不下结论。
  const providerMissing = !!provider && Array.isArray(agents)
    && !agents.some((agent) => agent.id === provider && agent.installed);
  // /clear 换代自动跟随：正开着的会话在眼前被同一 PTY 的新段接替（supersededBy 由空变有）
  // 时直接跳到新段——终端进程还是同一个，留在旧段只剩定格画面。冷打开旧段回看时首帧就带
  // supersededBy，不构成「由空变有」，不跳；门卡的「去链尾」仍是回看的出口。
  const supersededWatchRef = useRef({ sid: 0, had: false });
  useEffect(() => {
    if (!history || sessionId <= 0) return;
    const watch = supersededWatchRef.current;
    const had = history.supersededBy != null;
    if (watch.sid !== sessionId) {
      supersededWatchRef.current = { sid: sessionId, had };
      return;
    }
    if (!watch.had && history.supersededBy != null) resetTo(history.supersededBy);
    watch.had = had;
  }, [sessionId, history, resetTo]);
  // 门卡上的「恢复会话」:只拉起托管终端(withSendGuard 里的 ensureWritableTerminal),
  // 不发任何内容;成功后轮询把 ptyManaged 翻真,门卡自动让位给 composer。
  const resumeForChat = () => void withSendGuard(async () => true);
  // 门卡上的「恢复会话」只给终端会话（对话会话没有门卡，发消息时自动重新打开）。
  const resumeEnded = () => resumeForChat();
  /// 门卡主按钮：外部占用 → 接管；停用的托管会话 → 用官方 CLI 打开；已结束 → 恢复。
  const gateAction = () => {
    if (externalRunning && !retiredManaged) void takeoverAndRetry(() => {});
    else if (retiredManaged) resumeForChat();
    else resumeEnded();
  };
  // 「在原项目里继续」：后端只复制会话记录、把目录改成原项目并放回进行中；接着走与目录从没删过时同一套恢复。
  // 终端会话就地拉起托管终端（恢复计划按插件声明带上新目录）；对话会话不用拉，输入框随 history 解锁，
  // 发第一句话时照常重新打开。
  const runContinueInOrigin = async () => {
    if (sessionId <= 0 || continuingInOrigin) return;
    const id = sessionId;
    const chatSession = !!history?.chatSession || !!history?.acp;
    setContinuingInOrigin(true);
    setOriginContinueError("");
    try {
      await continueInOrigin(id);
      await refresh();
      if (!chatSession && activeSessionRef.current === id) resumeForChat();
    } catch (error) {
      if (activeSessionRef.current === id) setOriginContinueError(formatBackendError(error, t.locale));
    } finally {
      setContinuingInOrigin(false);
    }
  };
  // 对话会话的「在终端中继续」：与「在对话中继续」对称，同一条会话原地换通道（见 continue_in_terminal）。
  const [forkingToTerminal, setForkingToTerminal] = useState(false);
  // CLI 会话「在对话中继续」：后端收掉终端、接成对话会话后，下一次轮询 history 就带上 acp，
  // 这个窗口随之换成对话页（会话 id 不变）。收终端之前就查得出的问题（没有对话界面、账号或目录没了）终端照旧开着；
  // 收掉以后对话才失败的，后端照实说并让用户在终端里恢复。原因写在终端上方。
  const [continuingInChat, setContinuingInChat] = useState(false);
  const supportsChat = !!provider && !!agents?.some((agent) => agent.id === provider && agent.supports_chat_ui);
  const runContinueInChat = async () => {
    if (sessionId <= 0 || continuingInChat) return;
    setContinuingInChat(true);
    setCopyNotice({ text: t.chat.continuingInChat, long: true });
    try {
      await continueInChat(sessionId);
      setCopyNotice(null);
    } catch (error) {
      setCopyNotice({ text: formatBackendError(error, t.locale), long: true });
    } finally {
      setContinuingInChat(false);
    }
  };
  const forkToTerminal = async () => {
    if (sessionId <= 0 || forkingToTerminal) return;
    setForkingToTerminal(true);
    setSendError("");
    try {
      // 同一条会话原地转到终端（后端收掉对话进程再在终端里恢复），不再分叉出新会话（2026-12-04 用户：
      // 「为什么每次点终端切换，就直接在原会话上开了一个新的分叉」）。下一轮轮询这条会话就不是对话会话了，
      // 窗口随之换成终端画面（cliView）。
      const grid = launchGrid(terminalGridRef.current);
      await continueInTerminal(sessionId, grid.cols, grid.rows);
    } catch (error) {
      setSendError(formatBackendError(error, t.locale));
    } finally {
      setForkingToTerminal(false);
    }
  };

  return {
    composerGated, retiredGate, crashShown, supersededTo, composerDisabled, goSuperseded,
    dirGone, dirGoneOrigin, dirGoneOriginName, dirGoneContinue, continuingInOrigin, originContinueError,
    runContinueInOrigin, openNewInOrigin,
    retiredManaged, externalRunning, providerMissing, sendErrorHasExits, gateShowsError, gateAction,
    forkingToTerminal, forkToTerminal, continuingInChat, supportsChat, runContinueInChat,
  };
}
