// 输入框下方的提示条：发送错误条（含模型菜单、残图拦截、带出路的错误、接管四种出口按钮）、终端就绪等待条、
// 斜杠菜单识别窗口条、题面未知的软拦条，以及手机上就地展开的终端画面与按键（RemoteTerminalKeys）。
// JSX 逐字搬自 ChatWindow，类名、DOM 结构、条件与顺序不变；手机分支（remoteUi()）在组件内。
// 「展开终端按键」的开合（remoteKeysOpen）归这个模块：useRemoteKeysToggle 由 ChatWindow 在原来 useState 的位置调用，
// 生命期跟 ChatWindow 一样长、不随会话归零（同改前）；若放进本组件自己的 useState，输入框区一卸载（切到列表、
// 切到终端页、目录被删）开合就丢，是行为变化。
import { useState, type Dispatch, type ReactNode, type RefObject, type SetStateAction } from "react";
import { busyProps } from "../../busyButton";
import type { useT } from "../../i18n";
import { remoteUi } from "../../remoteMode";
import type { TerminalAttention } from "../../terminalAttention";
import { RemoteTerminalKeys } from "../../views/chat/RemoteTerminalKeys";
import { SendErrorExits, type SendErrorExit } from "../../views/chat/SendErrorExits";
import { unrecognizedPromptNotice } from "../../views/chat/sendCopy";
import type { ComposerAttachments } from "../composer/useComposerAttachments";
import type { useModelMenuOrchestration } from "../modelMode/useModelMenuOrchestration";
import type { SetSendError, TerminalIo } from "../terminalIo/useTerminalIo";
import type { SendPipeline } from "./useSendPipeline";

type T = ReturnType<typeof useT>;

/** 终端就绪等待超过这么多秒才上横幅（之前只有发送钮转圈，见横幅处注释）。 */
export const TERMINAL_WAIT_NOTICE_S = 20;

/** 远程：软拦横幅里就地展开的终端画面与按键（RemoteTerminalKeys）的开合。 */
export function useRemoteKeysToggle() {
  const [open, setOpen] = useState(false);
  return { open, setOpen };
}
export type RemoteKeysToggle = ReturnType<typeof useRemoteKeysToggle>;

export type SendErrorBarProps = {
  sessionId: number;
  sendError: string;
  sendErrorExit: SendErrorExit | null;
  setSendError: SetSendError;
  sending: boolean;
  /** 门卡自己在说这条错误（useSessionGates）：错误条让位。 */
  gateShowsError: boolean;
  terminalAttention: TerminalAttention | null;
  /** 模型 / 斜杠菜单的识别状态（useModelMenuRefs、useModelProbe、useModelModeData）。 */
  terminalMenuOpen: boolean;
  menuWatching: boolean;
  modelProbing: boolean;
  modelPicking: boolean;
  io: Pick<TerminalIo, "needsTakeover" | "retryRef" | "takeoverAndRetry" | "terminalWaitSeconds">;
  send: Pick<SendPipeline, "softPromptNotice" | "setSoftPromptNotice">;
  modelMenu: Pick<ReturnType<typeof useModelMenuOrchestration>, "cancelTerminalMenu" | "terminalMenuDone">;
  composerFiles: Pick<ComposerAttachments, "imageDraftBlocked" | "clearImageDraftBlock">;
  remoteKeys: RemoteKeysToggle;
  /** 接管时的恢复权限档下拉（ChatWindow 装配，门卡也用同一份）。 */
  resumePermissionPicker: ReactNode;
  setView: Dispatch<SetStateAction<"chat" | "terminal">>;
  promptInputRef: RefObject<HTMLTextAreaElement>;
  t: T;
};

export function SendErrorBar({
  sessionId, sendError, sendErrorExit, setSendError, sending, gateShowsError, terminalAttention,
  terminalMenuOpen, menuWatching, modelProbing, modelPicking,
  io, send, modelMenu, composerFiles, remoteKeys, resumePermissionPicker, setView, promptInputRef, t,
}: SendErrorBarProps) {
  const { needsTakeover, retryRef, takeoverAndRetry, terminalWaitSeconds } = io;
  const { softPromptNotice, setSoftPromptNotice } = send;
  const { cancelTerminalMenu } = modelMenu;
  const { imageDraftBlocked } = composerFiles;
  const { open: remoteKeysOpen, setOpen: setRemoteKeysOpen } = remoteKeys;
  return (
    <>
      {/* 整条横幅的显隐挂 needsTakeover 而不是 sendError：打字会清掉 sendError（见
          textarea 的 onChange），但外部进程还活着，接管入口不能跟着一起消失——此前
          一敲键盘「接管」按钮就没了，needsTakeover 还悬着。错误文本被清掉时回落到
          接管原因本身。 */}
      {(sendError || needsTakeover) && !(gateShowsError && !needsTakeover && !terminalMenuOpen) && <div className="chat-send-error">
        {/* role=alert 只罩文本部分：alert 容器内嵌交互按钮会让读屏把按钮一并当通报
            内容播报（G-16 同款教训），动作按钮留在容器里但在 alert 外。 */}
        <span role="alert">{sendError || t.chat.sendNeedsTakeover}</span>
        {/* 会话确实活在外部终端里：就地给接管入口。此前这里只有一句「请切到终端页接管」，
            用户得自己跨页找按钮，回来还要重打一遍刚才的消息。 */}
        {terminalMenuOpen && !terminalAttention && <>
          {!remoteUi() && <button type="button" className="chat-send-takeover" onClick={() => setView("terminal")}>{t.chat.goTerminal}</button>}
          {/* 远程看不到终端，「已在终端完成选择」无从谈起：改给直接关掉菜单的出口。 */}
          {remoteUi() ? <button type="button" className="chat-send-takeover" onClick={cancelTerminalMenu}>{t.chat.closeTerminalMenu}</button>
          : <button type="button" className="chat-send-takeover" onClick={modelMenu.terminalMenuDone}>{t.chat.terminalMenuCleared}</button>}
        </>}
        {/* 残图拦截：这个 Agent 的输入框 Meowo 认不出，没法替用户清（能认出的在发送前已自动清掉，
            见 withSendGuard）。给看终端画面的出口（手机就地展开画面与按键，此前手机上也给「去终端页」，
            点了没反应），清完点「已清理」解除拦截。 */}
        {imageDraftBlocked && <SendErrorExits
          exit={{ terminal: true }}
          sessionId={sessionId}
          onGoTerminal={() => setView("terminal")}
          dismissLabel={t.chat.imageDraftCleared}
          onDismiss={() => {
            composerFiles.clearImageDraftBlock();
            setSendError("");
          }}
          focusComposer={() => promptInputRef.current?.focus()}
        />}
        {/* 其余错误：带出路的给出路（重试 / 看终端画面），一律给「收起」——此前大多数错误
            既没按钮也没关闭钮，只能靠打字清掉（走查 C-4）。key 跟着文案走，换一条错误终端画面收起。 */}
        {sendError && !imageDraftBlocked && !needsTakeover && !(terminalMenuOpen && !terminalAttention) && !(gateShowsError) && <SendErrorExits
          key={sendError}
          exit={sendErrorExit ?? {}}
          sessionId={sessionId}
          onGoTerminal={() => setView("terminal")}
          onDismiss={() => setSendError("")}
          focusComposer={() => promptInputRef.current?.focus()}
        />}
        {needsTakeover && <>
          {resumePermissionPicker}
          <button
            type="button"
            className="chat-send-takeover"
            {...busyProps(sending, () => { const retry = retryRef.current; void takeoverAndRetry(() => retry?.()); })}
          >{t.chat.terminalTakeover}</button>
        </>}
      </div>}
      {/* 终端就绪等待（恢复/接管拉起新 PTY，最长 45s）的进度：只转圈没有下文时
          用户分不清「还在启动」还是「卡死了」。显示已等秒数，并给「去终端页看」
          的出口——启动交互（目录信任等）与报错都画在那边。
          正常启动 5–15 秒，那段时间发送钮的转圈就够了，逢恢复必出一条横幅是噪声（用户
          实拍「能不能不要显示」）；过了 TERMINAL_WAIT_NOTICE_S 才多半是真卡住，再给出口。
          需要用户操作的启动交互不等这个阈值，由就绪等待直接转成卡片。 */}
      {terminalWaitSeconds != null && terminalWaitSeconds >= TERMINAL_WAIT_NOTICE_S && !sendError && <div className="chat-send-error" role="status">
        <span>{t.chat.terminalWaitingReady(terminalWaitSeconds)}</span>
        {!remoteUi() && <button type="button" className="chat-send-takeover" onClick={() => setView("terminal")}>{t.chat.goTerminal}</button>}
        {/* 手机没有终端页：就地展开启动画面与按键（启动卡在信任/登录询问时能当场按掉），
            此前远程只有一句「可去终端页查看」，是死路。 */}
        {remoteUi() && <button type="button" className="chat-send-takeover" aria-expanded={remoteKeysOpen} onClick={() => setRemoteKeysOpen((open) => !open)}>{t.chat.remoteOpenKeys}</button>}
        {remoteUi() && remoteKeysOpen && <RemoteTerminalKeys sessionId={sessionId} />}
      </div>}
      {/* 静默探测（问模型清单）期间不出这条等待条：那次交互对用户是不可见的，
          忙态只体现在模型按钮上。用户主动发的斜杠菜单命令照旧显示。 */}
      {menuWatching && !modelProbing && !modelPicking && !terminalAttention && <div className="chat-send-error" role="status">
        <span>{t.chat.slashMenuOpened}</span>
        {!remoteUi() && <button type="button" className="chat-send-takeover" onClick={() => setView("terminal")}>{t.chat.goTerminal}</button>}
        <button type="button" className="chat-send-takeover" onClick={cancelTerminalMenu}>{t.chat.slashMenuDismiss}</button>
      </div>}
      {/* 题面未知时不提交普通消息，给跳终端/收起两个出口。
          terminalAttention 出现说明识别成功变成了卡片,此横幅即让位。 */}
      {softPromptNotice && !terminalAttention && <div className="chat-send-error" role="status">
        <span>{unrecognizedPromptNotice(t)}</span>
        {!remoteUi() && <button type="button" className="chat-send-takeover" onClick={() => setView("terminal")}>{t.chat.goTerminal}</button>}
        {/* 远程的「去终端」：就地展开终端画面与按键（同降级审批卡）。 */}
        {remoteUi() && <button type="button" className="chat-send-takeover" aria-expanded={remoteKeysOpen} onClick={() => setRemoteKeysOpen((open) => !open)}>{t.chat.remoteOpenKeys}</button>}
        <button type="button" className="chat-send-takeover" onClick={() => { setSoftPromptNotice(false); setRemoteKeysOpen(false); }}>{t.chat.slashMenuDismiss}</button>
        {remoteUi() && remoteKeysOpen && <RemoteTerminalKeys sessionId={sessionId} />}
      </div>}
    </>
  );
}
