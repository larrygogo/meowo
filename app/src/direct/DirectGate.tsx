import { useEffect, useState, useSyncExternalStore, type ReactNode } from "react";
import { useT } from "../i18n";
import logoUrl from "../../src-tauri/icons/128x128@2x.png";
import { connectDirect, directDiagnostic, directFailure, directStatus, directSteps, forgetDirect, pairDirect, restoringDirect, subscribeDirect } from "./client";
import { directKeyFromLink } from "./pairing";

// 本地识别局域网配对链接，避免与 mobile/transport.ts 形成循环依赖。
function looksLikeLanTokenLink(text: string): boolean {
  return /(?:^|[#&?])token=/.test(text);
}

async function copyText(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    /* 回退到选区复制 */
  }
  try {
    const area = document.createElement("textarea");
    area.value = text;
    area.style.position = "fixed";
    area.style.opacity = "0";
    document.body.append(area);
    area.select();
    const ok = document.execCommand("copy");
    area.remove();
    return ok;
  } catch {
    return false;
  }
}

export function DirectGate({ children, onReady }: { children: ReactNode; onReady?: () => void }) {
  const t = useT();
  const state = useSyncExternalStore(subscribeDirect, directStatus);
  const [link, setLink] = useState("");
  const [revealed, setRevealed] = useState(false);
  const [inputError, setInputError] = useState<null | "lan" | "invalid">(null);
  const [copyState, setCopyState] = useState<"idle" | "done" | "failed">("idle");
  const [started, setStarted] = useState(restoringDirect);
  const ready = state === "connected";
  const keepShell = started && state !== "empty";
  const resuming = keepShell && state === "connecting";
  const reconnectFailed = keepShell && state === "failed";
  const diagnostic = state === "failed" ? directDiagnostic() : undefined;
  const steps = state === "failed" ? directSteps() : "";
  const diagText = diagnostic
    ? [
      t.remote.directDetails(diagnostic.phase, diagnostic.phone, diagnostic.desktop, diagnostic.accepted, diagnostic.relay),
      steps,
    ].filter(Boolean).join("\n")
    : steps;

  useEffect(() => {
    if (ready) {
      setStarted(true);
      onReady?.();
    }
  }, [ready, onReady]);

  useEffect(() => {
    if (copyState === "idle") return;
    const timer = window.setTimeout(() => setCopyState("idle"), 1800);
    return () => window.clearTimeout(timer);
  }, [copyState]);

  const resetPairing = () => {
    setStarted(false);
    setInputError(null);
    setCopyState("idle");
    forgetDirect();
  };

  const submit = () => {
    const trimmed = link.trim();
    if (!trimmed) return;
    const pairing = directKeyFromLink(trimmed, location.origin);
    if (!pairing) {
      setInputError(looksLikeLanTokenLink(trimmed) ? "lan" : "invalid");
      return;
    }
    setInputError(null);
    setLink("");
    pairDirect(pairing);
  };

  const copyDiagnostic = () => {
    if (!diagText) return;
    void copyText(diagText).then((ok) => setCopyState(ok ? "done" : "failed"));
  };

  // 断线重试保留已挂载的对话和输入草稿，主动更换配对时才清空。
  return <>
    {keepShell && <div className="direct-shell">{children}</div>}
    {resuming && (
      <div className="direct-resuming" role="status">
        <span className="direct-resuming-pill">{t.remote.directWaiting}</span>
      </div>
    )}
    {reconnectFailed && <div className="direct-reconnect" role="alert">
      <span>{t.remote[directFailure()]}</span>
      <div className="direct-reconnect-actions">
        <button type="button" onClick={() => connectDirect()}>{t.settings.retry}</button>
        <button type="button" className="is-quiet" onClick={resetPairing}>{t.remote.directChangePair}</button>
      </div>
    </div>}
    {(!started || state === "empty") && <div className="remote-gate direct-gate">
      <div className="remote-gate-card">
        <div className="remote-gate-brand">
          <img src={logoUrl} width="42" height="42" alt="" />
          <span>Meowo</span>
        </div>
        <h1>{t.remote.directTitle}</h1>
        {state === "empty" && (
          <form className="remote-gate-form" onSubmit={(e) => { e.preventDefault(); submit(); }}>
            <p>{t.remote.directPair}</p>
            {inputError === "lan" && <p className="remote-gate-err" role="alert">{t.remote.directLinkLanHint}</p>}
            {inputError === "invalid" && <p className="remote-gate-err" role="alert">{t.remote.directLinkInvalid}</p>}
            <div className="remote-gate-field">
              <input
                type={revealed ? "text" : "password"}
                value={link}
                enterKeyHint="go"
                autoCapitalize="none"
                autoCorrect="off"
                autoComplete="off"
                spellCheck={false}
                onChange={(e) => {
                  setLink(e.target.value);
                  if (inputError) setInputError(null);
                }}
                aria-label={t.remote.directLink}
                placeholder={t.remote.directLink}
              />
              <button
                type="button"
                className="remote-gate-toggle"
                aria-pressed={revealed}
                onClick={() => setRevealed((v) => !v)}
              >
                {revealed ? t.remote.hideSecret : t.remote.showSecret}
              </button>
            </div>
            <button type="submit" className="btn-primary" disabled={!link.trim()}>{t.remote.gateConnect}</button>
          </form>
        )}
        {state === "connecting" && <>
          <p role="status">{t.remote.gateConnecting}</p>
          <button type="button" onClick={resetPairing}>{t.remote.directChangePair}</button>
        </>}
        {state === "failed" && <>
          <p role="alert">{t.remote[directFailure()]}</p>
          {diagText && (
            <details className="direct-diag">
              <summary>{t.remote.directDiagSummary}</summary>
              <div className="direct-diag-body">
                {diagnostic && <p>
                  {t.remote.directDetails(diagnostic.phase, diagnostic.phone, diagnostic.desktop, diagnostic.accepted, diagnostic.relay)}
                </p>}
                {steps && <p className="direct-steps">{steps}</p>}
                <button type="button" className="direct-diag-copy" onClick={copyDiagnostic}>
                  {copyState === "done" ? t.chat.codeCopied : copyState === "failed" ? t.chat.imageCopyFailed : t.chat.codeCopy}
                </button>
              </div>
            </details>
          )}
          <button type="button" className="btn-primary" onClick={() => connectDirect()}>{t.settings.retry}</button>
          <button type="button" onClick={resetPairing}>{t.remote.directReset}</button>
        </>}
      </div>
    </div>}
  </>;
}
