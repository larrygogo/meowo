// 写终端的共同底座：发送管线（features/send）与卡片作答（features/requestCards）都经这里拿到
// 「往托管终端写字、等它就绪、需要时接管」的能力。代码原样搬自 ChatWindow，行为不变：
// - submitToTerminal：真写进终端那一刻收掉建议回复（所有往终端提交消息的路径都经这里）；
// - ensureWritableTerminal：没有可写的托管终端就地拉起、等就绪，外部进程活着时给接管入口；
// - takeoverAndRetry：确认后结束外部进程、在 Meowo 的 PTY 里恢复，再重放被拒的动作；
// - 终端就绪等待的已等秒数、接管卡（needsTakeover）与重放动作（retryRef）；
// - 已挂载的 ManagedTerminal 暴露的重启复位（rearm）与网格读取（grid）两个口；
// - writeKeys：只写原始按键的薄口（卡片作答用），不拉起、不等就绪。
// 没有 effect：在 ChatWindow 里的调用位置不影响任何 effect 的先后。
import { useRef, type Dispatch, type MutableRefObject, type SetStateAction } from "react";
import { agentChatUi, managedTerminalSnapshot, startManagedTerminal, takeoverManagedTerminal, writeManagedTerminal, type ChatHistory, type ChatUi } from "../../api";
import { appConfirm } from "../../confirm";
import type { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import type { AttentionGrammar, TerminalAttention } from "../../terminalAttention";
import { logChatEvent } from "../../views/chat/chatDiag";
import { cardLockHint, lockForScreenCard } from "../../views/chat/composerCardLock";
import { ComposerBlocked, composerBlockEvent, composerBlockExit, composerBlockNotice, type NextSend } from "../../views/chat/nativeDraft";
import type { SendErrorExit } from "../../views/chat/SendErrorExits";
import { useSessionState, type SessionScope } from "../../views/chat/sessionScope";
import { launchGrid, type TerminalGrid } from "../../views/chat/terminalGrid";
import { submitToTerminal as writeToTerminal, waitForTerminalReady, type TerminalReadyMessages, type TerminalStartupResult } from "../../views/chat/terminalSubmit";

type T = ReturnType<typeof useT>;

export type SetSendError = (value: SetStateAction<string>, exit?: SendErrorExit | null) => void;

export type TerminalIoDeps = {
  scope: SessionScope;
  sessionId: number;
  t: T;
  history: ChatHistory | null;
  chatUi: ChatUi | null;
  provider: string | null | undefined;
  cwd: string | null;
  /** 恢复/接管时的权限改选（随本次拉起下发）。 */
  resumeOptions: Record<string, string> | undefined;
  /** 屏幕识别文法（接管后等就绪用）。 */
  attentionGrammar: AttentionGrammar;
  /** 前端看到的外部占用（后端的拒绝本身同样算数）。 */
  externalRunning: boolean;
  /** 发起这次操作的会话是否仍是正在看的那一条（装配层按纪元判定）。 */
  isCurrentOperation: () => boolean;
  setSendError: SetSendError;
  /** 输入框的发送在途态（装配层的共用状态：标题栏、门卡、模型切换也读写它）。 */
  setSending: Dispatch<SetStateAction<boolean>>;
  /** 启动交互（信任/登录）拦路时亮出的屏幕卡。 */
  setTerminalAttention: Dispatch<SetStateAction<TerminalAttention | null>>;
  /** 终端视图「显示过」：启动交互要在终端画面上处理，标记后终端常驻。 */
  terminalEverShownRef: MutableRefObject<boolean>;
  /** 收掉建议回复（chat/useComposerSuggestion）。 */
  dismissSuggestion: () => void;
  /** 终端输入框没收拾好时「重试 / 仍然发送」要带的下一次发送选项（chat/nativeDraft）。 */
  nativeDraft: { setNext: (next: NextSend) => void };
};

export type TerminalIo = ReturnType<typeof useTerminalIo>;

/// 只往托管终端写原始按键：就是 api 的 writeManagedTerminal 直写，不拉起终端、不等就绪、不收建议回复。
/// 卡片作答（审批数字键、提问选项、排队答案落键）一直是这样写的：卡片出现时终端必然在跑，
/// 若改走 ensureWritableTerminal，答卡会去拉起终端，反而是行为变化。放在这里只为统一写终端的入口。
export const writeTerminalKeys = (sessionId: number, data: string): Promise<void> => writeManagedTerminal(sessionId, data);

export function useTerminalIo({
  scope, sessionId, t, history, chatUi, provider, cwd, resumeOptions, attentionGrammar, externalRunning,
  isCurrentOperation, setSendError, setSending, setTerminalAttention, terminalEverShownRef, dismissSuggestion, nativeDraft,
}: TerminalIoDeps) {
  // 终端就绪等待(waitForTerminalReady,最长 45s)的已等秒数:null = 没在等。
  // 只转圈没有下文时用户分不清「还在启动」还是「卡死」——显示秒数并给「去终端页看」。
  const [terminalWaitSeconds, setTerminalWaitSeconds] = useSessionState<number | null>(scope, null);
  // 会话确实还活在用户自己的终端里（后端按 pid 判定）：就地给接管入口，而不是把用户
  // 打发去终端页自己找按钮。retryRef 记住被拒的那个动作，接管成功后原样重放。
  const [needsTakeover, setNeedsTakeover] = useSessionState(scope, false);
  const retryRef = useRef<(() => void | Promise<void>) | null>(null);
  // 已挂载的 ManagedTerminal 暴露的重启复位钩子：对话页重启 PTY（sendText/changeMode）后
  // 调它把输出偏移归零，否则新进程的输出全被旧偏移判成重复而丢弃。
  const terminalRearmRef = useRef<(() => void) | null>(null);
  // 已挂载的 ManagedTerminal 暴露的当前网格读取口：恢复/接管的 PTY 初始尺寸用它
  // （硬编码 100×30 会让 CLI 先按占位宽度排版，fit 落地后再 resize 整屏重排一遍）。
  const terminalGridRef = useRef<(() => TerminalGrid | null) | null>(null);
  // 终端起不来的三种报错（启动后退出 / 拉不起 / 等不到就绪）以异常抛出，落到发送错误条。
  // 原因都在终端画面上（退出前的输出、卡住的启动交互），错误条得给看画面的出口（手机上
  // 就地展开画面与按键），此前文案写「请在终端页查看」，手机上没有终端页（走查 C-4 同类）。
  // 记下产出过的文案，catch 里据此认出它们，挂上 terminal 出口。
  const startupFailureTextsRef = useRef(new Set<string>());
  const rememberStartupFailure = (text: string) => { startupFailureTextsRef.current.add(text); return text; };
  const terminalReadyMessages: TerminalReadyMessages = {
    exited: (code, tail) => rememberStartupFailure(t.chat.terminalStartExited(code, tail)),
    failed: rememberStartupFailure(t.chat.terminalStartFailed),
    timeout: rememberStartupFailure(t.chat.terminalReadyTimeout),
  };
  /// 把异常写进错误条；终端启动类的报错带上看终端画面的出口。
  const failWithError = (error: unknown) => {
    // 终端输入框没收拾好：说清原因，给能在对话页完成的出路（重试 / 仍然发送、看终端画面）。
    if (error instanceof ComposerBlocked) {
      logChatEvent(sessionId, composerBlockEvent(error.block));
      setSendError(composerBlockNotice(error.block, t).message, composerBlockExit(error.block, t, (next) => { nativeDraft.setNext(next); void retryRef.current?.(); }));
      return;
    }
    const message = formatBackendError(error, t.locale);
    const raw = error instanceof Error ? error.message : String(error ?? "");
    setSendError(message, startupFailureTextsRef.current.has(raw) ? { terminal: true } : null);
  };
  // 所有往终端提交消息的路径（输入框、出错卡「继续」、方案卡、排队、侧问）都经这里：真写进终端那一刻，
  // 那句建议就过期了，别在回合跑起来之前又冒出来、Tab 又填回去。放在写终端处而不是发送入口：
  // 被拦下没发的不算（独立审查第 1 条与复验第 1、2 条）。
  const submitToTerminal: typeof writeToTerminal = (...args) => {
    dismissSuggestion();
    return writeToTerminal(...args);
  };
  /// 恢复/接管的完成时刻:险区窗口内(RESUME_VERIFY_WINDOW_MS)的发送做写后回显验证。
  const resumedAtRef = useRef(0);
  /// 确保有一个可写的托管终端；没有就地拉起。返回 false 表示已把原因写进 sendError。
  ///
  /// 关键点：**不再靠前端的 status 猜**「是不是还在外部终端跑着」。status 为 stale 只说明
  /// 一段时间没上报，进程很可能早就没了——而旧逻辑会把这类会话一律拒掉，用户明明可以直接发。
  /// 后端的 `session_agent_alive` 是按 pid 的权威判定，让它来拒：拒了才说明进程真活着，
  /// 这时给出就地接管入口，而不是一句「请自己切到终端页」的死路。
  ///
  /// detached:正文消息的发送(见 withSendGuard)。切走会话后照样拉起终端、等就绪——
  /// 只有接管卡、等待秒数、注意力卡、错误条这些界面提示限于正在看的会话。需要用户拍板的
  /// (外部进程要接管、启动时弹信任/登录提示)切走时没人能确认,返回 false 让消息标发送失败,
  /// 回来点重发会重新走这一趟、提示照常出现。
  async function ensureWritableTerminal(detached = false): Promise<boolean> {
    const alive = () => detached || isCurrentOperation();
    const snapshot = await managedTerminalSnapshot(sessionId);
    // 必须同时 managed:后台会话旁路的快照 active 只代表旁观连接活着,不代表能输入。
    // 曾只看 active,恢复会话被旁路活性短路——托管 PTY 根本没起,之后终端打字全无回显。
    if (snapshot.active && snapshot.managed) return true;
    if (!alive()) return false;
    // capability 查询通常已随 history 完成；用户极快发送时就在这里补等一次，不能因为
    // React 状态尚未落下而漏掉 provider 声明的信任/登录提示。
    const ui = chatUi ?? (provider ? await agentChatUi(provider, cwd, sessionId).catch(() => null) : null);
    // 初始网格取当前 xterm 的 cols/rows：硬编码 100×30 会让 CLI 先按占位宽度排版，
    // 终端页 fit 落地后再 resize 整屏重排一遍（首屏闪）。终端未挂载时才退回占位尺寸。
    const grid = launchGrid(terminalGridRef.current);
    try {
      await startManagedTerminal(sessionId, grid.cols, grid.rows, resumeOptions);
    } catch (error) {
      // 拉终端可跑 45s,await 期间用户可能已切走:这条路的失败结果(接管卡/错误)只属于
      // 发起它的会话,落到当前正看的别的会话就是凭空冒出的「需要接管」。切走了就静默收场
      //(正文消息随之标发送失败,回来重发时接管入口照常出现)。
      if (!isCurrentOperation()) return false;
      // Agent 自己的守护进程托管着它（FleetView 后台会话）：接管这条路走不通——杀掉进程
      // 只会被 supervisor 按 respawnFlags 拉回来。给一句说明而不是一个注定失败的按钮。
      if (history?.background) {
        setSendError(t.chat.sendBackgroundSession);
        return false;
      }
      // 后端确认进程仍活着 → 接管要杀掉外部进程，必须由用户显式确认，不能由一次发送代劳。
      // 后端的拒绝本身就是权威判定（terminal.rs「会话仍在外部终端运行，请先在终端页选择接管」）：
      // 前端的 externalRunning 还没跟上时也照样给就地接管入口，不把那句「请先在终端页选择接管」
      // 甩给用户（手机上没有终端页，第三轮验收 13）。
      const raw = error instanceof Error ? error.message : String(error ?? "");
      if (externalRunning || raw.startsWith("会话仍在外部终端运行，请先在终端页")) {
        setNeedsTakeover(true);
        setSendError(t.chat.sendNeedsTakeover);
        return false;
      }
      throw error;
    }
    // 已挂载的后台终端还停在旧进程的输出偏移上，必须归零重拉，否则新 PTY 的输出
    // 会被它当成「已写过」整段丢弃，画面定格、屏幕识别全部失效。挂着的终端跟着正在看的
    // 会话走:切走了就别去重置别人的终端,切回来时它按会话复位、自己从头拉。
    if (!alive()) return false;
    if (isCurrentOperation()) terminalRearmRef.current?.();
    // 刚拉起的终端进入回显验证险区(见 RESUME_VERIFY_WINDOW_MS)。
    resumedAtRef.current = Date.now();
    // 等待进度上屏(最长 45s 不能只有转圈):整秒翻动由 waitForTerminalReady 报送,
    // 切走后旧路径的晚到报送/清理不得动新会话的状态(同 sending 的纪律)。
    const reportWaitProgress = (seconds: number | null) => {
      if (isCurrentOperation()) setTerminalWaitSeconds(seconds);
    };
    let startup: TerminalStartupResult;
    try {
      startup = await waitForTerminalReady(sessionId, ui?.startup_attention_markers ?? [], terminalReadyMessages, { provider: history?.provider, selectorAnchors: ui?.selector_anchors ?? [], attentionPatterns: ui?.attention_patterns ?? [] }, reportWaitProgress);
    } finally {
      reportWaitProgress(null);
    }
    // 就绪等待(最长 45s)期间切走的话,注意力卡/错误不再落到当前会话。
    if (!alive()) return false;
    if (startup !== "ready") {
      if (isCurrentOperation()) {
        terminalEverShownRef.current = true;
        setTerminalAttention(startup);
        setSendError(cardLockHint(lockForScreenCard(startup), t));
      }
      return false;
    }
    return true;
  }

  /// 就地接管：结束外部进程、在 Meowo 的 PTY 里恢复同一会话，然后重试刚才那个动作。
  /// 接管是破坏性的（杀掉用户自己终端里的 agent），故必须显式确认。
  const takeoverAndRetry = async (retry: () => void | Promise<void>) => {
    // 确认框走应用内模态(appConfirm)。**不是 `window.confirm`**:后者在 Tauri 的
    // webview(尤其 macOS WKWebView)里会被直接吞掉、恒返回 false;系统原生 MessageBox
    // (plugin-dialog)则与应用样式脱节,已弃用。
    const yes = await appConfirm(t.chat.terminalTakeoverConfirm, {
      title: t.chat.terminalTakeover,
      danger: true,
      // 主按钮说后果（S-14）：结束外部进程，不是通用「确定」。
      confirmLabel: t.chat.terminalTakeover,
    });
    if (!yes) return;
    setSending(true);
    setSendError("");
    // 接管等待的进度上屏(同 ensureWritableTerminal):秒数 + 「去终端页看」。
    const reportWaitProgress = (seconds: number | null) => {
      if (isCurrentOperation()) setTerminalWaitSeconds(seconds);
    };
    try {
      // 初始网格取当前 xterm(同 ensureWritableTerminal):硬编码占位会让首屏重排一遍。
      const grid = launchGrid(terminalGridRef.current);
      await takeoverManagedTerminal(sessionId, grid.cols, grid.rows, resumeOptions);
      if (!isCurrentOperation()) return;
      terminalRearmRef.current?.();
      // 接管刚完成同样进入回显验证险区(见 RESUME_VERIFY_WINDOW_MS)。
      resumedAtRef.current = Date.now();
      setNeedsTakeover(false);
      const startup = await waitForTerminalReady(sessionId, chatUi?.startup_attention_markers ?? [], terminalReadyMessages, attentionGrammar, reportWaitProgress);
      if (!isCurrentOperation()) return;
      if (startup !== "ready") {
        terminalEverShownRef.current = true;
        setTerminalAttention(startup);
        setSendError(cardLockHint(lockForScreenCard(startup), t));
        return;
      }
    } catch (error) {
      if (isCurrentOperation()) failWithError(error);
      return;
    } finally {
      reportWaitProgress(null);
      if (isCurrentOperation()) setSending(false);
    }
    if (isCurrentOperation()) await retry();
  };

  return {
    terminalWaitSeconds,
    needsTakeover, setNeedsTakeover,
    retryRef,
    terminalRearmRef,
    terminalGridRef,
    rememberStartupFailure,
    terminalReadyMessages,
    failWithError,
    submitToTerminal,
    resumedAtRef,
    ensureWritableTerminal,
    takeoverAndRetry,
    writeKeys: writeTerminalKeys,
  };
}
