import { useEffect, useState, useSyncExternalStore, type ReactNode } from "react";
import { useT } from "../i18n";
import logoUrl from "../../src-tauri/icons/128x128@2x.png";
import { connectDirect, directDiagnostic, directFailure, directStatus, directSteps, forgetDirect, restoringDirect, subscribeDirect } from "./client";
import { directKeyFromLink } from "./pairing";

export function DirectGate({ children, onReady }: { children: ReactNode; onReady?: () => void }) {
  const t = useT();
  const state = useSyncExternalStore(subscribeDirect, directStatus);
  const [link, setLink] = useState("");
  const [started, setStarted] = useState(restoringDirect);
  const ready = state === "connected";
  const keepShell = started && state !== "empty";
  const resuming = keepShell && state === "connecting";
  const reconnectFailed = keepShell && state === "failed";
  const diagnostic = state === "failed" ? directDiagnostic() : undefined;
  useEffect(() => {
    if (ready) {
      setStarted(true);
      onReady?.();
    }
  }, [ready, onReady]);
  const pairing = directKeyFromLink(link.trim(), location.origin);
  // 断线重试保留已挂载的对话和输入草稿，主动更换配对时才清空。
  return <>
    {keepShell && <div className="direct-shell">{children}</div>}
    {resuming && <div className="direct-resuming" role="status" aria-label={t.remote.gateConnecting} />}
    {reconnectFailed && <div className="direct-reconnect" role="alert">
      <span>{t.remote[directFailure()]}</span>
      <button type="button" onClick={() => connectDirect()}>{t.settings.retry}</button>
    </div>}
    {(!started || state === "empty") && <div className="remote-gate direct-gate">
      <div className="remote-gate-card">
        <div className="remote-gate-brand">
          <img src={logoUrl} width="42" height="42" alt="" />
          <span>Meowo</span>
        </div>
        <h1>{t.remote.directTitle}</h1>
        {state === "empty" && <>
          <p>{t.remote.directPair}</p>
          <input type="password" value={link} autoComplete="off" spellCheck={false}
            onChange={e => setLink(e.target.value)} aria-label={t.remote.directLink} placeholder={t.remote.directLink} />
          <button className="btn-primary" disabled={!pairing} onClick={() => {
            if (!pairing) return;
            history.replaceState(null, "", "/#direct=" + pairing);
            location.reload();
          }}>{t.remote.gateConnect}</button>
        </>}
        {state === "connecting" && <p role="status">{t.remote.gateConnecting}</p>}
        {state === "failed" && <>
          <p role="alert">{t.remote[directFailure()]}</p>
          {diagnostic && <p>
            {t.remote.directDetails(diagnostic.phase, diagnostic.phone, diagnostic.desktop, diagnostic.accepted, diagnostic.relay)}
          </p>}
          {directSteps() && <p className="direct-steps">{directSteps()}</p>}
          <button className="btn-primary" onClick={() => connectDirect()}>{t.settings.retry}</button>
          <button onClick={() => { setStarted(false); forgetDirect(); }}>{t.remote.directReset}</button>
        </>}
      </div>
    </div>}
  </>;
}
