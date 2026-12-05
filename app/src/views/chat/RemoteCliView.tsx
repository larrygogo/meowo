import { useState } from "react";
import { startManagedTerminal } from "../../api";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { RemoteTerminalKeys } from "./RemoteTerminalKeys";

/**
 * 手机上的 CLI 会话：终端画面 + 按键 + 输入框（手机没有 xterm，画面取自后端的终端仿真）。
 * 桌面上 CLI 会话只有终端画面，手机上同样不再把对话记录和屏幕识别画成对话页（2026-12-04 取消
 * 「终端会话套对话页」）。想用对话就点标题栏的「在对话中继续」（和桌面同一个位置，不在画面上方占一行）。CLI 没在运行时给两个出口：在终端里恢复、在对话中继续，
 * 不把人推回电脑（remote-no-desktop-deadend）。
 */
export function RemoteCliView({ sessionId, live, continueInChat, resumeOptions, backgroundNote = null }: {
  sessionId: number;
  /** Meowo 正托管着这个会话的终端（history.ptyManaged）。 */
  live: boolean;
  /** 这家有对话界面时给；busy = 正在转。 */
  continueInChat?: { busy: boolean; run: () => void };
  resumeOptions?: Record<string, string>;
  /** 主回合停了、后台还有活时的那句提示（同桌面终端下方的状态行）；没有就不出。 */
  backgroundNote?: string | null;
}) {
  const t = useT();
  const [resuming, setResuming] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const resume = async () => {
    if (resuming) return;
    setResuming(true);
    setError(null);
    try {
      // 手机上没有真实的终端尺寸，按常见的 100×30 起；电脑上打开时终端会按窗口重排。
      await startManagedTerminal(sessionId, 100, 30, resumeOptions);
    } catch (e) {
      setError(formatBackendError(e, t.locale));
    } finally {
      setResuming(false);
    }
  };
  return (
    <section className="chat-remote-cli" data-testid="remote-cli-view">
      {/* 按会话换一套：画面、回看区、草稿都是这条会话自己的，切会话不串。 */}
      {live && backgroundNote && (
        <div className="chat-terminal-status" role="status">
          <span className="chat-terminal-status-dot" aria-hidden="true" />
          <span>{backgroundNote}</span>
        </div>
      )}
      {live ? (
        <RemoteTerminalKeys key={sessionId} sessionId={sessionId} full />
      ) : (
        <div className="chat-remote-cli-ended" role="status">
          <p>{t.chat.remoteCliNotRunning}</p>
          <button type="button" className="btn-primary" aria-busy={resuming || undefined} onClick={() => void resume()}>
            {resuming ? t.chat.remoteCliResuming : t.chat.remoteCliResume}
          </button>
          {continueInChat && (
            <button
              type="button"
              data-testid="remote-continue-in-chat"
              aria-busy={continueInChat.busy || undefined}
              aria-disabled={continueInChat.busy || undefined}
              onClick={() => { if (!continueInChat.busy) continueInChat.run(); }}
            >
              {continueInChat.busy ? t.chat.continuingInChat : t.chat.continueInChat}
            </button>
          )}
          {error && <span className="chat-remote-keys-error" role="alert">{error}</span>}
        </div>
      )}
    </section>
  );
}
