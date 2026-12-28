import { useCallback, useEffect, useRef, useState } from "react";
import { getSettings, remoteUpdateStatus, setKeepAwake, setPushPaused, type Settings, type ThemeMode } from "../api";
import { remoteThemeMode, setRemoteThemeMode } from "../appearance";
import { appConfirm } from "../confirm";
import { directMode, forgetDirect } from "../direct/client";
import { useDismissable } from "../hooks/useDismissable";
import { useHistoryLayer } from "../hooks/useHistoryLayer";
import { useT } from "../i18n";
import { REMOTE_SETTINGS_EVENT } from "../remoteMode";
import { CHAT_TEXT_DEFAULT, remoteChatText, useChatTextPrefs } from "../chatTextSize";
import { Switch } from "../views/settings/widgets";
import { Icon } from "../icons/Icon";
import { icBell, icCheck, icClose, icContrast, icDownload, icMonitor, icSettings } from "../icons/glyphs";
import { icChevronLeft, icTextSize } from "../icons/glyphs.chat";
import { RemoteUsage, SettingsNavRow, useAgentLabel } from "./RemoteUsage";
import { ChatTextSizeControls } from "./TextSizeSheet";
import { RemoteUpdatePanel } from "./RemoteUpdate";
import { unpairRemote } from "./transport";
import { useRemotePhone } from "../views/chat/useMediaQuery";

/** 设置里推进去的子页。首页只放开关和导航行，内容多的（外观三选一、某家的账号与用量）各占一页。 */
export type RemoteSettingsPage = { kind: "theme" } | { kind: "textSize" } | { kind: "update" } | { kind: "usage"; provider: string };

/// 设置项本体。两处共用：手机竖屏是底栏「设置」进来的一整屏（RemoteSettingsScreen），
/// 宽屏（平板横屏、电脑浏览器）是侧栏头齿轮下的小面板（RemoteSettings）。
/// 首页按 iOS 设置分组：开关就地拨，内容多的给导航行推进子页（2026-12-05 用户：「现在所有都堆在一起」，
/// 原来几家的账号列表和用量条全摊在首页，一屏只看得到一家半）。
/// - 这台手机：外观（子页三选一）、对话文字大小、退出配对。只存手机浏览器里，不碰电脑。
/// - 电脑：运行时防止休眠、暂停手机推送。各走一个只改该字段的接口，整份 set_settings 远程仍禁止。
///   软件更新（子页，remote_update.rs）：行尾是电脑上的版本号，点进去检查、更新并重启。
/// - 账号与用量：首页每家一行（用得最多的那条额度），点进去是这家的账号列表、用量与切换（2026-11-15 放开）。
///   登录、退出、新建、删除、改名、合并仍只在电脑上做。
/// 代理、账号登录/退出、远程访问本身这些不放：手机令牌泄露时影响太大，改错了还可能连不回来。
/// 每组的行包在 .remote-settings-card 里：整屏形态下它是一张 L2 分组卡，小面板里只是个透明容器。
function RemoteSettingsBody({ active, page, onPage, onReturnToSession }: {
  active: boolean;
  page: RemoteSettingsPage | null;
  onPage: (page: RemoteSettingsPage | null) => void;
  onReturnToSession?: () => void;
}) {
  const t = useT();
  const phone = useRemotePhone();
  const [theme, setTheme] = useState<ThemeMode>(remoteThemeMode);
  const textSize = useChatTextPrefs(remoteChatText);
  const [settings, setSettingsState] = useState<Settings | null>(null);
  const [loadState, setLoadState] = useState<"loading" | "ready" | "error">("loading");
  const [error, setError] = useState(false);
  // 电脑上 Meowo 的版本号，「软件更新」行尾显示。读不到（旧版电脑没有这条命令）就不显示。
  const [hostVersion, setHostVersion] = useState<string | null>(null);
  const aliveRef = useRef(true);

  const loadSettings = useCallback(() => {
    setLoadState((prev) => (prev === "ready" ? prev : "loading"));
    getSettings()
      .then((s) => {
        if (!aliveRef.current) return;
        setSettingsState(s);
        setLoadState("ready");
      })
      .catch(() => {
        if (!aliveRef.current) return;
        setLoadState((prev) => (prev === "ready" ? prev : "error"));
      });
  }, []);

  // 打开时取一次最新设置；开着期间电脑那边改了（12s 轮询发现变化）也跟上。
  useEffect(() => {
    if (!active) return;
    aliveRef.current = true;
    setError(false);
    loadSettings();
    remoteUpdateStatus().then((s) => { if (aliveRef.current) setHostVersion(s.current); }).catch(() => {});
    const onRemote = (e: Event) => {
      setSettingsState((e as CustomEvent<Settings>).detail);
      setLoadState("ready");
    };
    window.addEventListener(REMOTE_SETTINGS_EVENT, onRemote);
    return () => {
      aliveRef.current = false;
      window.removeEventListener(REMOTE_SETTINGS_EVENT, onRemote);
    };
  }, [active, loadSettings]);

  // 电脑上的开关先改界面再写，写失败退回原值并提示。
  const toggleDesktop = (patch: Partial<Settings>, write: () => Promise<void>) => {
    if (!settings) return;
    const before = settings;
    setError(false);
    setSettingsState({ ...settings, ...patch });
    write().catch(() => {
      setSettingsState(before);
      setError(true);
    });
  };

  const confirmUnpair = async () => {
    const ok = await appConfirm(t.remote.unpairConfirm, {
      title: t.remote.unpairTitle,
      danger: true,
      confirmLabel: t.remote.unpair,
    });
    if (!ok) return;
    if (directMode) forgetDirect();
    else unpairRemote();
  };

  const themeOptions: { value: ThemeMode; label: string }[] = [
    { value: "system", label: t.settings.themeSystem },
    { value: "light", label: t.settings.themeLight },
    { value: "dark", label: t.settings.themeDark },
  ];

  if (page?.kind === "theme") {
    return (
      <div className="remote-settings-card" role="radiogroup" aria-label={t.remote.themeLabel}>
        {themeOptions.map((option) => (
          <button
            key={option.value}
            type="button"
            role="radio"
            aria-checked={theme === option.value}
            className="remote-settings-row remote-settings-choice"
            onClick={() => {
              setTheme(option.value);
              setRemoteThemeMode(option.value);
            }}
          >
            <span className="remote-settings-text"><span className="remote-settings-label">{option.label}</span></span>
            {theme === option.value && <Icon glyph={icCheck} size={20} className="remote-settings-check" />}
          </button>
        ))}
      </div>
    );
  }
  if (page?.kind === "textSize") {
    return <div className="remote-settings-card remote-settings-textsize"><ChatTextSizeControls /></div>;
  }
  if (page?.kind === "update") {
    return <RemoteUpdatePanel />;
  }
  if (page?.kind === "usage") {
    return (
      <>
        <RemoteUsage activeProfiles={settings?.active_profile} provider={page.provider} onReturnToSession={onReturnToSession} />
        <div className="remote-usage-hint">{t.remote.profilesDesktopOnly}</div>
      </>
    );
  }

  // 未加载完不先闪 ON，等设置回来再反映真实状态。
  const keepAwake = settings ? settings.keep_awake_while_running : false;
  const pushOn = settings ? !(settings.bark_paused ?? false) : false;
  // 没配推送地址时开关没有意义（地址只能在电脑上填），不显示。
  const hasPush = !!settings?.bark_url?.trim();

  return (
    <>
    <div className="remote-settings-group">{phone ? t.remote.settingsPhone : t.remote.settingsBrowser}</div>
    <div className="remote-settings-card">
    <SettingsNavRow
      icon={<Icon glyph={icContrast} size={20} />}
      label={t.remote.themeLabel}
      value={themeOptions.find((option) => option.value === theme)?.label}
      onClick={() => onPage({ kind: "theme" })}
    />
    {/* 滑杆加行距分段占三行高，摊在首页又会把「电脑」那组挤下去；同外观，首页只给当前值，点进去调。
        子页与会话页顶栏菜单里的文字大小面板是同一组控件、同一份值。 */}
    <SettingsNavRow
      icon={<Icon glyph={icTextSize} size={20} />}
      label={t.remote.textSize}
      value={textSize.size === CHAT_TEXT_DEFAULT ? t.remote.textSizeDefault : t.remote.textSizePoints(textSize.size)}
      onClick={() => onPage({ kind: "textSize" })}
    />
    <button type="button" className="remote-settings-row remote-settings-danger" onClick={() => void confirmUnpair()}>
      <span className="remote-settings-icon" aria-hidden="true"><Icon glyph={icClose} size={20} /></span>
      <span className="remote-settings-text"><span className="remote-settings-label">{t.remote.unpair}</span></span>
    </button>
    </div>

    <div className="remote-settings-group">{t.remote.settingsDesktop}</div>
    <div className="remote-settings-card">
    <div className="remote-settings-row">
      <span className="remote-settings-icon" aria-hidden="true"><Icon glyph={icMonitor} size={20} /></span>
      <div className="remote-settings-text">
        <div className="remote-settings-label">{t.settings.keepAwake}</div>
      </div>
      <Switch
        checked={keepAwake}
        disabled={!settings}
        onChange={() => toggleDesktop({ keep_awake_while_running: !keepAwake }, () => setKeepAwake(!keepAwake))}
        label={t.settings.keepAwake}
      />
    </div>
    {hasPush && (
      <div className="remote-settings-row">
        <span className="remote-settings-icon" aria-hidden="true"><Icon glyph={icBell} size={20} /></span>
        <div className="remote-settings-text">
          <div className="remote-settings-label">{t.remote.pushToggle}</div>
        </div>
        <Switch
          checked={pushOn}
          disabled={!settings}
          onChange={() => toggleDesktop({ bark_paused: pushOn }, () => setPushPaused(pushOn))}
          label={t.remote.pushToggle}
        />
      </div>
    )}
    <SettingsNavRow
      icon={<Icon glyph={icDownload} size={20} />}
      label={t.remote.update}
      value={hostVersion ? `v${hostVersion}` : undefined}
      onClick={() => onPage({ kind: "update" })}
    />
    </div>
    {!settings && loadState === "loading" && (
      <div className="usage-stale" role="status">{t.remote.gateLoading}</div>
    )}
    {!settings && loadState === "error" && (
      <div className="remote-settings-error remote-inline-retry">
        <span role="alert">{t.remote.settingsLoadFailed}</span>
        <button type="button" className="provider-card-action provider-card-action-sm" onClick={loadSettings}>{t.settings.retry}</button>
      </div>
    )}
    {error && <div className="remote-settings-error" role="alert">{t.remote.settingFailed}</div>}
    <RemoteUsage activeProfiles={settings?.active_profile} onOpen={(provider) => onPage({ kind: "usage", provider })} />
    </>
  );
}

/** 子页标题：外观 / 某家 Agent 的显示名（复用 useAgentLabel，避免 Opencode 大小写漂移）。 */
function pageTitle(page: RemoteSettingsPage, t: ReturnType<typeof useT>, agentLabel: (id: string) => string): string {
  if (page.kind === "theme") return t.remote.themeLabel;
  if (page.kind === "textSize") return t.remote.textSize;
  if (page.kind === "update") return t.remote.update;
  return agentLabel(page.provider);
}

/** 子页顶栏：左上返回 + 居中标题（同 iOS 推入页）。返回钮的读屏名说清回到哪。 */
function SettingsPageBar({ page, agentLabel, onBack }: { page: RemoteSettingsPage; agentLabel: (id: string) => string; onBack: () => void }) {
  const t = useT();
  return (
    <div className="remote-settings-pagebar">
      <button type="button" className="remote-settings-back" aria-label={t.remote.settingsBack} onClick={onBack}>
        <Icon glyph={icChevronLeft} size={20} />
      </button>
      <h2>{pageTitle(page, t, agentLabel)}</h2>
    </div>
  );
}

/// 宽屏远程页侧栏头的齿轮 + 小面板。子页在面板里原地换内容，顶上一行返回。
export function RemoteSettings() {
  const t = useT();
  const agentLabel = useAgentLabel();
  const [open, setOpen] = useState(false);
  const [page, setPage] = useState<RemoteSettingsPage | null>(null);
  const boxRef = useRef<HTMLDivElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);
  useDismissable(boxRef, { open, onClose: () => { setOpen(false); setPage(null); }, escFocusReturn: () => buttonRef.current });

  // 子页内按 Esc 先退回设置首页，不直接关整张下拉小面板（捕获段拦截，避开 useDismissable）。
  useEffect(() => {
    if (!open || !page) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      setPage(null);
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [open, page]);

  return (
    <div className="remote-settings" ref={boxRef}>
      <button
        ref={buttonRef}
        type="button"
        className="remote-settings-btn"
        aria-label={t.remote.settingsLabel}
        aria-expanded={open}
        aria-haspopup="dialog"
        onClick={() => { setOpen((v) => !v); setPage(null); }}
      >
        <Icon glyph={icSettings} size={20} />
      </button>
      {open && (
        <div className="remote-settings-panel" role="dialog" aria-label={page ? pageTitle(page, t, agentLabel) : t.remote.settingsLabel}>
          {page && <SettingsPageBar page={page} agentLabel={agentLabel} onBack={() => setPage(null)} />}
          <RemoteSettingsBody active page={page} onPage={setPage} />
        </div>
      )}
    </div>
  );
}

/// 手机竖屏的设置屏：列表页里由底栏「设置」切过来，和会话列表是同级的一屏，不是弹层。
/// 子页从右边推入、盖住整屏（含大标题和底栏），左上返回；浏览器返回（右滑）同样回到设置首页，
/// 不会一滑离开 Meowo（useHistoryLayer）。
export function RemoteSettingsScreen({ page, onPage, onReturnToSession }: {
  page: RemoteSettingsPage | null;
  onPage: (page: RemoteSettingsPage | null) => void;
  onReturnToSession?: () => void;
}) {
  const t = useT();
  const agentLabel = useAgentLabel();
  useHistoryLayer(page != null, () => onPage(null));
  return (
    <>
      {/* 子页开着时首页卸掉：回来重新挂载，行尾的当前值（外观、额度）读的是子页里刚改过的。 */}
      {!page && (
        <div className="remote-settings-screen">
          <RemoteSettingsBody active page={null} onPage={onPage} onReturnToSession={onReturnToSession} />
        </div>
      )}
      {page && (
        <div className="remote-settings-subpage" role="region" aria-label={pageTitle(page, t, agentLabel)}>
          <SettingsPageBar page={page} agentLabel={agentLabel} onBack={() => onPage(null)} />
          <div className="remote-settings-screen">
            <RemoteSettingsBody active page={page} onPage={onPage} onReturnToSession={onReturnToSession} />
          </div>
        </div>
      )}
    </>
  );
}
