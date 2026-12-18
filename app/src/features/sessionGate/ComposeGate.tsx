import type { ReactNode } from "react";
import { busyProps } from "../../busyButton";
import { useT } from "../../i18n";
import { remoteUi } from "../../remoteMode";
import { openAgentSettings } from "../../settingsNav";
import type { SessionGates } from "./useSessionGates";

/** 已被接替：去链尾。两种会话共用。 */
export function SupersededGate({ onGo }: { onGo: () => void }) {
  const t = useT();
  return (
    <div className="chat-compose-gate">
      <span>{t.chat.supersededBanner}</span>
      <div className="chat-compose-gate-actions">
        <button
          type="button"
          className="chat-send-takeover"
          onClick={onGo}
        >{t.chat.supersededGo}</button>
      </div>
    </div>
  );
}

/** 目录已删：在原项目里继续（这家能续时）/ 新开会话。两种会话共用。 */
export function DirGoneGate({ gates }: { gates: Pick<SessionGates, "dirGoneOrigin" | "dirGoneOriginName" | "dirGoneContinue" | "originContinueError" | "continuingInOrigin" | "runContinueInOrigin" | "openNewInOrigin"> }) {
  const t = useT();
  const { dirGoneOrigin, dirGoneOriginName, dirGoneContinue, originContinueError, continuingInOrigin } = gates;
  return (
    <div className="chat-compose-gate is-dir-gone" data-testid="compose-dir-gone">
      <span>{dirGoneContinue ? t.chat.dirGoneContinueBanner(dirGoneOriginName) : t.chat.dirGoneBanner}</span>
      {originContinueError && <span className="chat-compose-gate-error" role="alert">{originContinueError}</span>}
      <div className="chat-compose-gate-actions">
        {dirGoneContinue && dirGoneOrigin && (
          <button
            type="button"
            className="sbtn btn-primary"
            data-testid="dir-gone-continue"
            data-tip={t.chat.dirGoneContinueTip(dirGoneOrigin)}
            {...busyProps(continuingInOrigin, () => void gates.runContinueInOrigin())}
          >{t.chat.dirGoneContinueIn(dirGoneOriginName)}</button>
        )}
        <button
          type="button"
          className="sbtn"
          data-tip={dirGoneOrigin ? t.chat.dirGoneNewInTip(dirGoneOrigin) : undefined}
          onClick={gates.openNewInOrigin}
        >{dirGoneContinue ? t.chat.dirGoneNew : dirGoneOrigin ? t.chat.dirGoneNewIn(dirGoneOriginName) : t.chat.dirGoneNew}</button>
      </div>
    </div>
  );
}

/**
 * 终端会话输入框上方的门卡（composer 保持挂载、整体禁用，草稿不被藏起）：
 * 已被接替 > 目录已删 > 外部占用 / 已结束（含 CLI 意外退出）/ 已停用的托管会话。
 * superseded / dirGone 两张卡由装配层传入（对话会话页也用同一张）。
 */
export function ComposeGate({ gates, superseded, dirGone, hasHistory, sendError, sending, provider, resumePicker }: {
  gates: SessionGates;
  superseded: ReactNode;
  dirGone: ReactNode;
  /** 会话读到了（目录已删的卡要等 history 到手）。 */
  hasHistory: boolean;
  sendError: string;
  /** 恢复 / 接管进行中：主按钮转圈。 */
  sending: boolean;
  /** 「去安装」要打开的 agent（providerMissing 为真时必有值）。 */
  provider: string | null | undefined;
  /** 恢复时的权限改选下拉（没声明权限选项的 agent 为 null）。 */
  resumePicker: ReactNode;
}) {
  const t = useT();
  const { supersededTo, composerGated, retiredManaged, externalRunning, crashShown } = gates;
  return (
    <>
      {supersededTo != null && superseded}
      {supersededTo == null && gates.dirGone && hasHistory && dirGone}
      {supersededTo == null && composerGated && !gates.dirGone && <div className="chat-compose-gate">
        <span>{retiredManaged ? t.chat.managedRetired : externalRunning ? t.chat.sendNeedsTakeover : crashShown ? t.chat.agentCrashed(crashShown.code) : t.chat.composerGateEnded}</span>
        {!retiredManaged && crashShown?.tail && <pre className="chat-compose-gate-tail">{crashShown.tail}</pre>}
        {/* 恢复失败的原因就地可见（接管态的主文案已是同一句，不重复）。 */}
        {sendError && sendError !== t.chat.sendNeedsTakeover && !gates.sendErrorHasExits && (
          <span className="chat-compose-gate-error" role="alert">{sendError}</span>
        )}
        {/* 恢复失败且这家 agent 没装（被卸载了）：给去设置装它的入口。手机上没有设置窗，不给。 */}
        {sendError && gates.providerMissing && !remoteUi() && (
          <button
            type="button"
            className="sbtn"
            data-testid="chat-gate-install-agent"
            onClick={() => openAgentSettings(provider!)}
          >{t.newSession.goInstall}</button>
        )}
        {/* 停用的托管会话没绑定过原生 id 时没有可恢复的 CLI 会话，只留说明。 */}
        {(!retiredManaged || retiredManaged.resumable) && <div className="chat-compose-gate-actions">
          {resumePicker}
          <button
            type="button"
            // 用官方 CLI 打开是正常主操作，用中性按钮（.sbtn）；红描边 .chat-send-takeover 留给接管这类破坏性动作。
            className={retiredManaged ? "sbtn" : "chat-send-takeover"}
            {...busyProps(sending, gates.gateAction)}
          >{retiredManaged ? t.chat.managedRetiredOpenCli : externalRunning ? t.chat.terminalTakeover : t.chat.resumeSession}</button>
        </div>}
      </div>}
    </>
  );
}
