// 配对闸门:决定手机端是否放行到 ChatWindow。令牌来源两条——
//  1. 扫码/点链接进来时 URL fragment `#token=…`(桌面二维码编码的正是它):transport 在装桥前
//     就收走并清 hash(primeTokenFromHash,时序原因见其注释),这里只读 localStorage。
//  2. 已配对过:localStorage 里有令牌,直接放行。
// 令牌失效(rpc 收 401)时 transport 广播 auth-lost,这里保留已挂载页面并以浮层盖住要求重配,
// 避免卸载整棵应用丢失草稿和当前位置;主动「退出配对」才卸载清理。
import { useEffect, useRef, useState, type ReactNode } from "react";
import { getToken, setToken, clearToken, onAuthLost, onUnpaired, parsePairingInput, probeToken, primeFileToken } from "./transport";
import { markFirstPairPending } from "../direct/client";
import { useT } from "../i18n";
import logoUrl from "../../src-tauri/icons/128x128@2x.png";
import { busyProps } from "../busyButton";

export function TokenGate({ children, onReady }: { children: ReactNode; onReady?: () => void }) {
  const t = useT();
  const [started, setStarted] = useState<boolean>(() => getToken() != null);
  const [ready, setReady] = useState<boolean>(() => getToken() != null);
  const [manual, setManual] = useState("");
  const [revealed, setRevealed] = useState(false);
  const [checking, setChecking] = useState(false);
  const [error, setError] = useState<null | "invalid" | "unreachable" | "expired">(null);
  const inputRef = useRef<HTMLInputElement>(null);

  // 401 弹回配对浮层:保留已挂载的对话与草稿,此时 hash 早清了,必须说明原因并引导重配。
  useEffect(() => onAuthLost(() => {
    setReady(false);
    setError("expired");
  }), []);

  useEffect(() => onUnpaired(() => {
    setReady(false);
    setStarted(false);
    setManual("");
    setError(null);
  }), []);

  useEffect(() => {
    if (!ready) inputRef.current?.focus();
  }, [ready]);

  const submit = () => {
    if (!manual.trim() || checking) return;
    // 整段地址、#token=…、纯令牌都认（parsePairingInput）；认不出令牌就直接说令牌不对，不白打一发请求。
    const token = parsePairingInput(manual);
    if (!token) {
      setError("invalid");
      return;
    }
    setChecking(true);
    setError(null);
    // 先验后放行:直接 setReady 的话,错令牌要等第一发业务请求 401 才弹回,
    // 界面闪一下又回到原地,零解释。
    void probeToken(token).then((result) => {
      setChecking(false);
      if (result === "ok") {
        const firstPair = !started;
        setToken(token);
        primeFileToken();
        if (firstPair) markFirstPairPending();
        setStarted(true);
        setReady(true);
        setManual("");
        setError(null);
        // 令牌刚落地:立刻对齐一次主题/语言,不等 12s 的下一拍(7M-5)。
        onReady?.();
      } else {
        // 7M-6:令牌错 → 重抄令牌;连不上 → 检查网络/看桌面端还在不在。
        setError(result === "unauthorized" ? "invalid" : "unreachable");
      }
    });
  };

  return (
    <>
      {started && <div className="direct-shell">{children}</div>}
      {!ready && (
        <div className={"remote-gate" + (started ? " direct-gate" : "")}>
          <div className="remote-gate-card">
            <div className="remote-gate-brand">
              <img src={logoUrl} width="42" height="42" alt="" />
              <span>Meowo</span>
            </div>
            <h1>{t.remote.gateTitle}</h1>
            <p>{t.remote.gateHint}</p>
            {error === "expired" && <p className="remote-gate-err" role="alert">{t.remote.gateErrExpired}</p>}
            {error === "invalid" && <p className="remote-gate-err" role="alert">{t.remote.gateErrInvalid}</p>}
            {error === "unreachable" && <p className="remote-gate-err" role="alert">{t.remote.gateErrUnreachable}</p>}
            <form className="remote-gate-form" onSubmit={(e) => { e.preventDefault(); submit(); }}>
              <div className="remote-gate-field">
                <input
                  ref={inputRef}
                  type={revealed ? "text" : "password"}
                  inputMode="text"
                  enterKeyHint="go"
                  autoCapitalize="none"
                  autoCorrect="off"
                  autoComplete="off"
                  spellCheck={false}
                  value={manual}
                  onChange={(e) => {
                    setManual(e.target.value);
                    if (error) setError(null);
                  }}
                  placeholder={t.remote.gateTokenLabel}
                  aria-label={t.remote.gateTokenLabel}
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
              <button type="submit" className="btn-primary" disabled={!manual.trim()} {...busyProps(checking)}>
                {checking ? t.remote.gateConnecting : t.remote.gateConnect}
              </button>
            </form>
          </div>
        </div>
      )}
    </>
  );
}

// 供入口在挂载前清理旧令牌(极少用,预留)。
export { clearToken };
