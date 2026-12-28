import { useEffect, useRef, useState } from "react";
import { copyDirectRelay, directRelayStatus, setDirectRelay, setDirectRelayEnabled, type DirectRelayStatus } from "../../api";
import { appConfirm } from "../../confirm";
import { useFlash } from "../../hooks/useFlash";
import { useT } from "../../i18n";
import { InfoTip } from "./InfoTip";
import { SecretInput } from "./SecretInput";
import { Switch } from "./widgets";

const DEFAULT_ORIGIN = "https://p2p.meowo.io";

// 公网页面本身能读取配对密钥，仅允许显式配置和桌面 CSP 一致的 Worker 域名。
function workerOrigin(text: string) {
  const origin = text.trim().toLowerCase().replace(/\/$/, "");
  if (origin === DEFAULT_ORIGIN) return origin;
  return /^https:\/\/([a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.){2}workers\.dev$/.test(origin) ? origin : null;
}

export function DirectAccess({ origin, onChange, onOnlineChange }: {
  origin: string;
  onChange: (url: string) => void;
  onOnlineChange?: (online: boolean) => void;
}) {
  const { remote: t } = useT();
  const [text, setText] = useState(origin || DEFAULT_ORIGIN);
  const [online, setOnline] = useState(false);
  const [timedOut, setTimedOut] = useState(false);
  const onOnlineRef = useRef(onOnlineChange);
  onOnlineRef.current = onOnlineChange;
  useEffect(() => {
    setOnline(false);
    setTimedOut(false);
    onOnlineRef.current?.(false);
    if (!origin || typeof BroadcastChannel !== "function") return;
    const channel = new BroadcastChannel("meowo.direct.status");
    const timer = window.setTimeout(() => setTimedOut(true), 15_000);
    channel.onmessage = e => {
      if (typeof e.data !== "boolean") return;
      setOnline(e.data);
      onOnlineRef.current?.(e.data);
      if (e.data) {
        setTimedOut(false);
        window.clearTimeout(timer);
      }
    };
    channel.postMessage("status");
    return () => {
      window.clearTimeout(timer);
      channel.close();
    };
  }, [origin]);
  const next = workerOrigin(text);
  const invalid = Boolean(text.trim()) && !next;
  const showReset = (origin || text) !== DEFAULT_ORIGIN;
  const reset = () => {
    if (origin) onChange(DEFAULT_ORIGIN);
    else setText(DEFAULT_ORIGIN);
  };
  const timeoutHint = t.directTimeoutHint;
  return <div className="row remote-port-row">
    <div className="row-text">
      <div className="row-label">{t.directTitle}</div>
      <div className="row-desc">{origin ? (online ? t.directOnline : t.directWaiting) : t.directTrust}</div>
      {origin && !online && timedOut && <div className="row-desc" role="status">{timeoutHint}</div>}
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

// 连接串含密钥，保存后只显示地址；关闭只停用中转，保留配置方便再次开启。
export function RelayAccess() {
  const { remote: t } = useT();
  const [status, setStatus] = useState<DirectRelayStatus | null | undefined>(undefined);
  const [text, setText] = useState("");
  const [failed, setFailed] = useState(false);
  const [copyFailed, setCopyFailed] = useState(false);
  const { shown: copied, flash: flashCopied, fx: copiedFx } = useFlash();
  useEffect(() => {
    let alive = true;
    directRelayStatus().then(s => { if (alive) setStatus(s); }).catch(() => { if (alive) setStatus(null); });
    return () => { alive = false; };
  }, []);
  const link = text.trim();
  const invalid = Boolean(link) && !RELAY_LINK.test(link);
  const refresh = () => directRelayStatus().then(setStatus);
  const save = (next: string) => {
    setFailed(false);
    setCopyFailed(false);
    setDirectRelay(next)
      .then(refresh)
      .then(() => setText(""))
      .catch(() => setFailed(true));
  };
  const remove = () => {
    // 移除会清空已保存的 TURN 凭据，先做危险确认避免误点。
    void appConfirm(t.relayRemoveConfirm, { title: t.relayRemove, confirmLabel: t.relayRemove, danger: true }).then((yes) => {
      if (yes) save("");
    });
  };
  const toggle = () => {
    if (!status?.address) return;
    setFailed(false);
    setCopyFailed(false);
    setDirectRelayEnabled(!status.enabled)
      .then(refresh)
      .catch(() => setFailed(true));
  };
  const copyShare = () => {
    setFailed(false);
    setCopyFailed(false);
    void copyDirectRelay().then(flashCopied).catch(() => setCopyFailed(true));
  };
  if (status === undefined) return null;
  const address = status?.address ?? null;
  return <div className="row remote-port-row">
    <div className="row-text">
      <div className="row-label">{t.relayTitle}<InfoTip tip={t.relayDesc} /></div>
      {address && <div className="row-desc">{status?.enabled ? t.relayOn(address) : t.relayOff(address)}</div>}
    </div>
    <div className={address ? "remote-url-row" : "remote-url-row direct-url"}>
      {!address && <SecretInput className="ns-input" value={text} onChange={e => setText(e.target.value)}
        placeholder={t.relayPlaceholder} spellCheck={false} autoComplete="off" aria-label={t.relayTitle} aria-invalid={invalid} />}
      {address
        ? <>
          <Switch checked={status?.enabled ?? false} onChange={toggle} label={t.relayTitle} />
          <button type="button" className={"remote-copy fb-press" + copiedFx} onClick={copyShare}>{copied ? t.relayCopied : t.relayCopy}</button>
          <button className="remote-copy" onClick={remove}>{t.relayRemove}</button>
        </>
        : <button className="remote-copy" disabled={!link || invalid} onClick={() => save(link)}>{t.relaySave}</button>}
    </div>
    {(invalid || failed || copyFailed) && <div role="alert" className="remote-port-err">{invalid ? t.relayInvalid : copyFailed ? t.relayCopyFailed : t.relayFailed}</div>}
  </div>;
}
