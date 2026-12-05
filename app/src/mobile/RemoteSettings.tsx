import { useEffect, useRef, useState } from "react";
import { getSettings, setKeepAwake, setPushPaused, type Settings, type ThemeMode } from "../api";
import { remoteThemeMode, setRemoteThemeMode } from "../appearance";
import { useDismissable } from "../hooks/useDismissable";
import { useT } from "../i18n";
import { REMOTE_SETTINGS_EVENT } from "../remoteMode";
import { remoteTurnFolding, setRemoteTurnFolding } from "../remotePrefs";
import { Segmented, Switch } from "../views/settings/widgets";
import { Icon } from "../icons/Icon";
import { icSettings } from "../icons/glyphs";
import { RemoteUsage } from "./RemoteUsage";
import { ChatTextSizeControls } from "./TextSizeSheet";

/// 设置项本体。两处共用：手机竖屏是底栏「设置」进来的一整屏（RemoteSettingsScreen），
/// 宽屏（平板横屏、电脑浏览器）是侧栏头齿轮下的小面板（RemoteSettings）。
/// - 这台手机：明暗模式、对话文字大小、消息自动折叠。只存手机浏览器里，不碰电脑。
/// - 电脑：运行时防止休眠、暂停手机推送。各走一个只改该字段的接口，整份 set_settings 远程仍禁止。
/// - 账号与用量：展示电脑缓存、单家刷新；多账号的家可看各账号用量并切换（2026-11-15 放开）。
///   登录、退出、新建、删除、改名、合并仍只在电脑上做。
/// 代理、账号登录/退出、远程访问本身这些不放：手机令牌泄露时影响太大，改错了还可能连不回来。
/// 每组的行包在 .remote-settings-card 里：整屏形态下它是一张 L2 分组卡，小面板里只是个透明容器。
function RemoteSettingsBody({ active }: { active: boolean }) {
  const t = useT();
  const [theme, setTheme] = useState<ThemeMode>(remoteThemeMode);
  const [settings, setSettingsState] = useState<Settings | null>(null);
  const [fold, setFold] = useState<boolean | null>(remoteTurnFolding);
  const [error, setError] = useState(false);

  // 打开时取一次最新设置；开着期间电脑那边改了（12s 轮询发现变化）也跟上。
  useEffect(() => {
    if (!active) return;
    let alive = true;
    setError(false);
    getSettings().then((s) => { if (alive) setSettingsState(s); }).catch(() => {});
    const onRemote = (e: Event) => setSettingsState((e as CustomEvent<Settings>).detail);
    window.addEventListener(REMOTE_SETTINGS_EVENT, onRemote);
    return () => {
      alive = false;
      window.removeEventListener(REMOTE_SETTINGS_EVENT, onRemote);
    };
  }, [active]);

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

  const foldOn = fold ?? settings?.chat_fold_turns !== false;
  const keepAwake = settings?.keep_awake_while_running ?? true;
  const pushOn = !(settings?.bark_paused ?? false);
  // 没配推送地址时开关没有意义（地址只能在电脑上填），不显示。
  const hasPush = !!settings?.bark_url?.trim();

  return (
    <>
    <div className="remote-settings-group">{t.remote.settingsPhone}</div>
    <div className="remote-settings-card">
    <div className="remote-settings-row">
      <div className="remote-settings-text">
        <div className="remote-settings-label">{t.remote.themeLabel}</div>
      </div>
      <Segmented<ThemeMode>
        value={theme}
        options={[
          { value: "system", label: t.settings.themeSystem },
          { value: "light", label: t.settings.themeLight },
          { value: "dark", label: t.settings.themeDark },
        ]}
        onChange={(mode) => {
          setTheme(mode);
          setRemoteThemeMode(mode);
        }}
        label={t.remote.themeLabel}
      />
    </div>
    <div className="remote-settings-row">
      <div className="remote-settings-text">
        <div className="remote-settings-label">{t.settings.turnFolding}</div>
        <div className="remote-settings-desc">{t.remote.foldDesc}</div>
      </div>
      <Switch
        checked={foldOn}
        onChange={() => {
          setFold(!foldOn);
          setRemoteTurnFolding(!foldOn);
        }}
        label={t.settings.turnFolding}
      />
    </div>
    {/* 与会话页顶栏菜单里的文字大小面板是同一组控件、同一份值。这里看不到对话，提示一句捏合，
        让人知道在对话里能边看边调。 */}
    <div className="remote-settings-row is-stacked">
      <div className="remote-settings-text">
        <div className="remote-settings-label">{t.remote.textSize}</div>
        <div className="remote-settings-desc">{t.remote.textSizePinchHint}</div>
      </div>
      <ChatTextSizeControls />
    </div>
    </div>

    <div className="remote-settings-group">{t.remote.settingsDesktop}</div>
    <div className="remote-settings-card">
    <div className="remote-settings-row">
      <div className="remote-settings-text">
        <div className="remote-settings-label">{t.settings.keepAwake}</div>
        <div className="remote-settings-desc">{t.remote.keepAwakeDesc}</div>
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
        <div className="remote-settings-text">
          <div className="remote-settings-label">{t.remote.pushToggle}</div>
          <div className="remote-settings-desc">{t.remote.pushToggleDesc}</div>
        </div>
        <Switch
          checked={pushOn}
          disabled={!settings}
          onChange={() => toggleDesktop({ bark_paused: pushOn }, () => setPushPaused(pushOn))}
          label={t.remote.pushToggle}
        />
      </div>
    )}
    </div>
    <RemoteUsage activeProfiles={settings?.active_profile} />
    {error && <div className="remote-settings-error" role="alert">{t.remote.settingFailed}</div>}
    </>
  );
}

/// 宽屏远程页侧栏头的齿轮 + 小面板。
export function RemoteSettings() {
  const t = useT();
  const [open, setOpen] = useState(false);
  const boxRef = useRef<HTMLDivElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);
  useDismissable(boxRef, { open, onClose: () => setOpen(false), escFocusReturn: () => buttonRef.current });

  return (
    <div className="remote-settings" ref={boxRef}>
      <button
        ref={buttonRef}
        type="button"
        className="remote-settings-btn"
        aria-label={t.remote.settingsLabel}
        aria-expanded={open}
        aria-haspopup="dialog"
        onClick={() => setOpen((v) => !v)}
      >
        <Icon glyph={icSettings} size={20} />
      </button>
      {open && (
        <div className="remote-settings-panel" role="dialog" aria-label={t.remote.settingsLabel}>
          <RemoteSettingsBody active />
        </div>
      )}
    </div>
  );
}

/// 手机竖屏的设置屏：列表页里由底栏「设置」切过来，和会话列表是同级的一屏，不是弹层。
export function RemoteSettingsScreen() {
  return (
    <div className="remote-settings-screen">
      <RemoteSettingsBody active />
    </div>
  );
}
