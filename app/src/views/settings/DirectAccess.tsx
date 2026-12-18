import { useEffect, useState } from "react";
import { directRelayAddress, setDirectRelay } from "../../api";
import { useT } from "../../i18n";
import { InfoTip } from "./InfoTip";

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

const RELAY_LINK = /^turn:\/\/[A-Za-z0-9]{16,128}@(\[[0-9A-Fa-f:.]+\]|[A-Za-z0-9.-]+):\d{1,5}\/?$/;

// 连接串含密钥，保存后只显示地址；要换就先移除再粘贴新的。
export function RelayAccess() {
  const { remote: t } = useT();
  const [address, setAddress] = useState<string | null | undefined>(undefined);
  const [text, setText] = useState("");
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let alive = true;
    directRelayAddress().then(a => { if (alive) setAddress(a); }).catch(() => { if (alive) setAddress(null); });
    return () => { alive = false; };
  }, []);
  const link = text.trim();
  const invalid = Boolean(link) && !RELAY_LINK.test(link);
  const save = (next: string) => {
    setFailed(false);
    setDirectRelay(next)
      .then(() => directRelayAddress())
      .then(a => { setAddress(a); setText(""); })
      .catch(() => setFailed(true));
  };
  if (address === undefined) return null;
  return <div className="row remote-port-row">
    <div className="row-text">
      <div className="row-label">{t.relayTitle}<InfoTip tip={t.relayDesc} /></div>
      {address && <div className="row-desc">{t.relayOn(address)}</div>}
    </div>
    <div className={address ? "remote-url-row" : "remote-url-row direct-url"}>
      {!address && <input className="ns-input" type="password" value={text} onChange={e => setText(e.target.value)}
        placeholder={t.relayPlaceholder} spellCheck={false} autoComplete="off" aria-label={t.relayTitle} aria-invalid={invalid} />}
      {address
        ? <button className="remote-copy" onClick={() => save("")}>{t.relayRemove}</button>
        : <button className="remote-copy" disabled={!link || invalid} onClick={() => save(link)}>{t.relaySave}</button>}
    </div>
    {(invalid || failed) && <div role="alert" className="remote-port-err">{invalid ? t.relayInvalid : t.relayFailed}</div>}
  </div>;
}
