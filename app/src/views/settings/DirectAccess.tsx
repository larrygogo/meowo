import { useEffect, useState } from "react";
import { useT } from "../../i18n";

const DEFAULT_ORIGIN = "https://p2p.meowo.io";

// 公网页面本身能读取配对密钥，仅允许显式配置和桌面 CSP 一致的 Worker 域名。
function workerOrigin(text: string) {
  const origin = text.trim().toLowerCase().replace(/\/$/, "");
  if (origin === DEFAULT_ORIGIN) return origin;
  return /^https:\/\/([a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.){2}workers\.dev$/.test(origin) ? origin : null;
}

export function DirectAccess({ origin, onChange }: { origin: string; onChange: (url: string) => void }) {
  const { remote: t } = useT();
  const [text, setText] = useState(origin || DEFAULT_ORIGIN);
  const [online, setOnline] = useState(false);
  useEffect(() => {
    setText(origin || DEFAULT_ORIGIN);
    setOnline(false);
    if (!origin || typeof BroadcastChannel !== "function") return;
    const channel = new BroadcastChannel("meowo.direct.status");
    channel.onmessage = e => { if (typeof e.data === "boolean") setOnline(e.data); };
    channel.postMessage("status");
    return () => channel.close();
  }, [origin]);
  const next = workerOrigin(text);
  const invalid = Boolean(text.trim()) && !next;
  const showReset = (origin || text) !== DEFAULT_ORIGIN;
  const reset = () => {
    if (origin) onChange(DEFAULT_ORIGIN);
    else setText(DEFAULT_ORIGIN);
  };
  return <div className="row remote-port-row">
    <div className="row-text">
      <div className="row-label">{t.directTitle}</div>
      <div className="row-desc">{origin ? (online ? t.directOnline : t.directWaiting) : t.directTrust}</div>
    </div>
    <div className={origin ? "remote-url-row" : "remote-url-row direct-url"}>
      {!origin && <input className="ns-input" value={text} onChange={e => setText(e.target.value)}
        placeholder={DEFAULT_ORIGIN} spellCheck={false} aria-label={t.directOrigin} aria-invalid={invalid} />}
      {showReset && <button className="remote-copy" onClick={reset}>{t.directDefault}</button>}
      {origin
        ? <button className="remote-copy" onClick={() => onChange("")}>{t.directOff}</button>
        : <button className="remote-copy" disabled={!next} onClick={() => { if (next) onChange(next); }}>{t.directStart}</button>}
    </div>
    {invalid && <div role="alert" className="remote-port-err">{t.directInvalid}</div>}
  </div>;
}
