// 设置页「手机远程」分区：手机远程访问（局域网/Tailscale + token）开关与扫码配对。
//
// token 是进门凭据，绝不上网线：二维码把它放 URL fragment（`#token=`，不进服务端日志
// 也不随请求发出），手机端首次打开即存 localStorage 并清掉 hash。开关/端口经 set_settings
// 落盘后由后端 remote::apply 热生效；token 由 remote_access_info 惰性生成（首次开启才产生）。
import { useCallback, useEffect, useState } from "react";
import { useFlash } from "../../hooks/useFlash";
import { renderSVG } from "uqr";
import { regenerateRemoteToken, remoteAccessInfo, type RemoteAccessInfo, type RemoteBindMode } from "../../api";
import { appConfirm } from "../../confirm";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { useSettingsState } from "./state";
import { Switch, SettingsError, SavedNote, useSavedFlash } from "./widgets";
import { Dropdown } from "../menu";
import { DirectAccess, RelayAccess } from "./DirectAccess";
import { InfoTip } from "./InfoTip";
import { listen } from "@tauri-apps/api/event";

/// 端口输入：本地草稿 + 失焦/回车提交（同 NetworkSection 的 UrlInput，避免每键一存打后端）。
function PortInput({ value, onCommit, conflict }: {
  value: number;
  onCommit: (port: number) => Promise<string | null>;
  /** 启动时这个端口被占用的说明：与「端口不合法」同一位置、同一红框（报错贴着出问题的那一项）。 */
  conflict?: string | null;
}) {
  const t = useT();
  const [text, setText] = useState(String(value));
  // 7S-6：非法输入此前**静默**回退成磁盘值（默认 18620），用户看着自己敲的 70000
  // 变回 18620、没有一个字解释。改成留住输入 + 行内说明，直到改对或清空。
  const [invalid, setInvalid] = useState(false);
  const saved = useSavedFlash();
  useEffect(() => { setText(String(value)); setInvalid(false); }, [value]);
  const commit = () => {
    const raw = text.trim();
    if (raw === "") { setText(String(value)); setInvalid(false); return; }
    const n = Number.parseInt(raw, 10);
    if (!Number.isInteger(n) || n < 1 || n > 65535 || String(n) !== raw) { setInvalid(true); return; }
    setInvalid(false);
    if (n !== value) void onCommit(n).then((err) => { if (!err) saved.flash(); });
  };
  return (
    <>
      <input
        className={"ns-input remote-port-input" + (invalid || conflict ? " is-invalid" : "")}
        type="text"
        inputMode="numeric"
        autoComplete="off"
        spellCheck={false}
        aria-invalid={invalid || !!conflict || undefined}
        value={text}
        onChange={(e) => { setText(e.target.value); setInvalid(false); saved.hide(); }}
        onBlur={commit}
        onKeyDown={(e) => {
          // T-5（2026-11-12）：回车提交、焦点留在框里；此前 blur() 让焦点掉到 body。
          if (e.key === "Enter") commit();
        }}
      />
      <SavedNote shown={saved.shown} fx={saved.fx} />
      {invalid
        ? <div className="proxy-err remote-port-err" role="alert">{t.remote.portInvalid}</div>
        : conflict && <div className="proxy-err remote-port-err" role="alert">{conflict}</div>}
    </>
  );
}

export function RemoteAccessCard() {
  const t = useT();
  // patchError 与兄弟分区同款：开关/端口落盘被拒时不能静默回滚（开关自己弹回去零解释）。
  const [settings, patch, patchError, clearPatchError] = useSettingsState();
  const [info, setInfo] = useState<RemoteAccessInfo | null>(null);
  const [choice, setSelectedIp] = useState<string | null>(null);
  const [directOnline, setDirectOnline] = useState(false);
  const [copyErr, setCopyErr] = useState(false);
  const { shown: copied, flash: flashCopied, fx: copiedFx } = useFlash();

  const refresh = useCallback(() => {
    remoteAccessInfo()
      .then((i) => {
        setInfo(i);
      })
      .catch(() => {});
  }, []);
  useEffect(refresh, [refresh]);
  useEffect(() => {
    const unsub = listen("direct-changed", refresh);
    return () => { void unsub.then(fn => fn()); };
  }, [refresh]);

  const enabled = settings?.remote_access_enabled ?? false;
  const port = settings?.remote_access_port ?? 18620;
  // 持久化值可能是未知字符串(手改 settings.json / 旧数据损坏),直接传给 Dropdown 会
  // 显示空标签。未知值回退 "all",与后端 unknown→all 的兼容语义一致。
  const rawBind = settings?.remote_access_bind;
  const bind: RemoteBindMode = rawBind === "loopback" || rawBind === "tailscale" ? rawBind : "all";

  // 开关/端口落盘后重取信息：remote::apply 是 fire-and-forget,set_settings resolve 时
  // server 往往还没 bind 完——立刻 refresh 会读到 apply 前的 last_error(端口被占也显
  // 「一切正常」的假二维码)。再延迟补一拍,拿到 bind 结果后的真 last_error。
  const refreshSettled = () => {
    refresh();
    window.setTimeout(refresh, 600);
  };
  const toggle = () => {
    void patch({ remote_access_enabled: !enabled }).then(refreshSettled);
  };
  const changePort = (next: number) => {
    const task = patch({ remote_access_port: next });
    void task.then(refreshSettled);
    return task;
  };
  // 换绑定模式同样走 apply 的差异比对热重启;tailscale 模式找不到接口会被后端拒启,
  // last_error 红字如实显示(不静默回退 0.0.0.0)。
  const changeBind = (next: RemoteBindMode) => {
    void patch({ remote_access_bind: next }).then(refreshSettled);
  };
  // 手机预览（leader 2026-11-24 关卡 B：远程访问开着就自动可用，这里是关掉它的地方）。关掉时后端
  // 立即回收已开的预览端口；缺字段的旧设置按开处理，与后端 serde 默认一致。
  const previewOn = settings?.remote_preview_enabled ?? true;
  const togglePreview = () => {
    void patch({ remote_preview_enabled: !previewOn });
  };
  const bindOptions = [
    { value: "all" as const, label: t.remote.bindAll },
    { value: "loopback" as const, label: t.remote.bindLoopback },
    { value: "tailscale" as const, label: t.remote.bindTailscale },
  ];

  const origin = settings?.remote_direct_origin ?? "";
  const direct = origin && info?.direct?.origin === origin ? info.direct : null;
  // 设置落盘早于直连服务启动。只记住用户亲自选的地址，避免旧响应抢走新二维码。
  const selectedIp = choice && info?.ips.some(c => c.ip === choice)
    ? choice
    : direct ? "direct" : info?.ips[0]?.ip ?? null;
  const url = selectedIp === "direct"
    ? enabled && direct ? direct.origin + "/#direct=" + direct.key : null
    : enabled && selectedIp && info?.token
      ? // 二维码按本实例**实际监听**端口生成（boundPort）：多实例共享 settings.json 时
        // info.port 是被另一实例改过的配置值，照它生成会指向别的实例的 server（实拍：
        // dev 改 18622 后，安装版 QR 指向 18622 而它自己还听在 18621）。
        `http://${selectedIp}:${info.boundPort ?? info.port}/#token=${info.token}`
      : null;
  const svg = url ? renderSVG(url, { border: 2 }) : null;

  // T-1（2026-11-12 走查，原代码 `.catch(() => {})`）：这颗钮的用途是吊销丢失/泄露手机上的令牌，
  // 失败若不出声，用户会以为旧令牌已经作废，实际它照样能连。失败必须说清「旧令牌仍有效」并给重试；
  // 成功也要说一句，否则只是二维码悄悄变了，用户不确定吊销是否生效。
  const [regenState, setRegenState] = useState<{ kind: "done" } | { kind: "failed"; reason: string } | null>(null);
  const regenerate = () => {
    setRegenState(null);
    regenerateRemoteToken()
      .then(() => { setRegenState({ kind: "done" }); refreshSettled(); })
      .catch((error: unknown) => setRegenState({ kind: "failed", reason: formatBackendError(error, t.locale) }));
  };

  const copy = () => {
    if (!url) return;
    setCopyErr(false);
    const clip = navigator.clipboard;
    if (!clip?.writeText) { setCopyErr(true); return; }
    void clip
      .writeText(url)
      .then(flashCopied)
      .catch(() => setCopyErr(true));
  };

  // 桌面端猜不出手机在哪个网,只能把每个候选「是什么、什么情况下能通」标清楚让用户选。
  const kindLabel = (kind: "tailscale" | "lan") =>
    kind === "tailscale" ? t.remote.netTailscale : t.remote.netLan;
  const candidates = info?.ips ?? [];
  const ipOptions = candidates.map((c) => ({ value: c.ip, label: `${kindLabel(c.kind)} · ${c.ip}` }));
  if (direct) ipOptions.unshift({ value: "direct", label: t.remote.directTitle });
  const selectedCandidate = selectedIp && selectedIp !== "direct" ? candidates.find((c) => c.ip === selectedIp) ?? null : null;
  const lanFallback = candidates.find((c) => c.kind === "lan") ?? candidates[0] ?? null;
  const channelBadge = selectedIp === "direct"
    ? `${t.remote.directTitle} · ${directOnline ? t.remote.directOnline : t.remote.directWaiting}`
    : selectedCandidate
      ? kindLabel(selectedCandidate.kind)
      : null;
  const switchBackLanLabel = t.remote.switchBackLan;
  // 启动失败是端口被占：贴在端口行说（换个端口就是解法），不另起一块报错。
  const portConflict = info?.lastError === "remote/port_in_use" ? formatBackendError(info.lastError, t.locale) : null;

  return (
    <>
    {/* 主卡只放每次都要用的：开关、扫码、手机预览。服务地址、中转、端口、网卡、令牌这些配一次就不再碰，收进「高级」。 */}
    <div className="row-card remote-access-card">
      <div className="row">
        <div className="row-text">
          <div className="row-label">{t.remote.enable}</div>
        </div>
        <Switch checked={enabled} onChange={toggle} label={t.remote.enable} />
      </div>

      {enabled &&
        (url && svg ? (
          // 配对行与其余设置行同构:文字列居左,二维码当作行右侧的「控件」。
          <div className="row remote-pair-row">
            <div className="row-text">
              <div className="remote-scan-head">
                <div className="row-label">{t.remote.scan}</div>
                {channelBadge && <span className="provider-badge remote-channel-badge" role="status">{channelBadge}</span>}
              </div>
              {/* 不配文字标签:选项本身是「Tailscale · IP」已自解释,窄列里标签只会被挤成竖排。 */}
              {ipOptions.length > 1 && (
                <div className="remote-ip-pick">
                  <Dropdown value={selectedIp ?? ""} options={ipOptions} onChange={setSelectedIp} />
                </div>
              )}
              {selectedIp === "direct" && !directOnline && (
                <div className="row-desc" role="status">
                  {t.remote.directWaiting}
                  {lanFallback && (
                    <>
                      {" "}
                      <button type="button" className="provider-card-action" onClick={() => setSelectedIp(lanFallback.ip)}>
                        {switchBackLanLabel}
                      </button>
                    </>
                  )}
                </div>
              )}
              {/* 地址不明文上屏(那串 token 又长又吵还含凭据),只给复制按钮;二维码即是地址本体。 */}
              <div className="remote-url-row">
                <button type="button" className={"remote-copy fb-press" + copiedFx} onClick={copy}>
                  {copied ? t.remote.copied : t.remote.copy}
                </button>
              </div>
              {selectedCandidate?.kind === "lan" && bind === "all" && (
                <div className="row-desc is-full remote-qr-warn">{t.remote.bindWarnAll}</div>
              )}
              {copyErr && <div className="proxy-err" role="alert">{t.remote.relayCopyFailed}</div>}
            </div>
            {/* renderSVG 产出完整 <svg> 字符串，本地生成、不含用户可注入内容。 */}
            <div className="remote-qr" dangerouslySetInnerHTML={{ __html: svg }} />
          </div>
        ) : (
          <div className="row">
            <div className="row-text">
              <div className="row-label">{t.remote.scan}</div>
              <div className="row-desc">{t.remote.noIp}</div>
            </div>
          </div>
        ))}

      {enabled && (
        <div className="row">
          <div className="row-text">
            <div className="row-label">{t.remote.preview}<InfoTip tip={t.remote.previewDesc} /></div>
          </div>
          <Switch checked={previewOn} onChange={togglePreview} label={t.remote.preview} />
        </div>
      )}
      {/* 手机推送（Bark）搬到「通知」页（设置页精简 2026-11-19）：推送不依赖远程访问，和别的提醒放一起才找得到。 */}
    </div>

    {enabled && (
      <section>
        <div className="sec-caption">{t.remote.advanced}</div>
        <div className="row-card remote-access-card">
          {/* 只在服务地址切换时重置草稿和在线状态。挂载后再回填会覆盖刚输入的地址。 */}
          <DirectAccess
            key={origin}
            origin={origin}
            onOnlineChange={setDirectOnline}
            onChange={next => {
              setSelectedIp(null);
              if (!next) setDirectOnline(false);
              void patch({ remote_direct_origin: next }).then(refreshSettled);
            }}
          />
          {origin && <RelayAccess />}
          <div className="row remote-port-row">
            <div className="row-text">
              <div className="row-label">{t.remote.port}</div>
              {/* 配置与实际监听分叉（多实例共享 settings.json，另一实例改端口写盘而本实例
                  listener 未跟随）：不是错误——本实例服务本身健康，但配置值已不可信，说明白。 */}
              {info?.boundPort != null && info.boundPort !== port && (
                <div className="row-desc is-full">{t.remote.boundMismatch(port, info.boundPort)}</div>
              )}
            </div>
            <PortInput value={port} onCommit={changePort} conflict={portConflict} />
          </div>
          <div className="row">
            <div className="row-text">
              <div className="row-label">{t.remote.bind}</div>
              {/* 选 all 时把明文风险顶到说明位——这是唯一把令牌暴露给整个同网段的模式。 */}
              {bind === "all" && <div className="row-desc is-full">{t.remote.bindWarnAll}</div>}
            </div>
            <Dropdown value={bind} options={bindOptions} onChange={changeBind} />
          </div>
          <div className="row">
            <div className="row-text">
              <div className="row-label">{t.remote.token}</div>
              {regenState?.kind === "done" && <div className="row-desc" role="status">{t.remote.regenerateDone}</div>}
            </div>
            {/* 换发即吊销:apply 比对 token 差异重启 server,已配对手机全部 401 回配对页。
                但无可逆破坏——重新扫码即可配对,不销毁任何数据,故不用 danger 红(S-14)。 */}
            <button
              type="button"
              className="remote-copy"
              onClick={() => {
                void appConfirm(t.remote.regenerateConfirm, { title: t.remote.regenerate, confirmLabel: t.remote.regenerate }).then((yes) => {
                  if (yes) regenerate();
                });
              }}
            >
              {t.remote.regenerate}
            </button>
          </div>
        </div>
      </section>
    )}
    {/* 报错放在卡片外、紧跟其后（此前夹在卡片两行之间，用户实拍「位置不对」）。端口被占贴在端口行
        （portConflict），这里只剩保存失败与其余启动失败。7S-7：错误统一走 SettingsError（带 ×、role=alert）。 */}
    <SettingsError preformatted error={patchError} onDismiss={clearPatchError} />
    {regenState?.kind === "failed" && (
      <SettingsError
        preformatted
        error={t.remote.regenerateFailed(regenState.reason)}
        action={{ label: t.settings.retry, onClick: regenerate }}
        onDismiss={() => setRegenState(null)}
      />
    )}
    {/* 自己 format 一次再套语境句，并告诉 SettingsError 别再 format——两边都做的话，
        「启动失败：绑定端口 18620 失败：…」这种双前缀就出来了（复核指出）。 */}
    {info?.lastError && !portConflict && (
      <SettingsError
        preformatted
        error={t.remote.startError(formatBackendError(info.lastError, t.locale))}
        onDismiss={() => setInfo((cur) => (cur ? { ...cur, lastError: null } : cur))}
      />
    )}
    </>
  );
}
