import { useEffect, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useShowWhenReady } from "../useShowWhenReady";
import { languageOptions, useT } from "../i18n";
import { getAccounts, openNewSessionWindow, type ProviderAccountPayload, type ThemeMode } from "../api";
import { useAgents } from "../useAgents";
import { openAgentUsage, openInstallSettings } from "../settingsNav";
import { Segmented } from "./settings/widgets";
import { Dropdown } from "./menu";
import { AgentAppIcon } from "./chat/AgentAppIcon";
import { useSettingsState } from "./settings/state";
import logoUrl from "../../src-tauri/icons/128x128.png";
import { useEscClose } from "../hooks/useEscClose";
import { Icon } from "../icons/Icon";
import { icClose, icContrast, icGlobe } from "../icons/glyphs";

type Dict = ReturnType<typeof useT>;

// 平台判定与真实设置页一致（WKWebView 的 UA 含 "Mac"）。吸边要点仅 Windows 拼接。
const IS_MAC = typeof navigator !== "undefined" && /Mac/i.test(navigator.userAgent);

// ── 每步的「迷你界面示意图」：用 div 复刻真实界面的观感（三层模型、状态色、青柠主按钮）。

/** 欢迎页：迷你对话窗。照三层模型画：窗口底上坐着侧栏，右边一张内容面，里面一张待批准卡和输入框。
 *  原先画的是贴纸卡片列表，贴纸 2026-11-04/05 已下线，首屏就教用户一个找不到的界面（UI 调研 shell #3）。 */
function HeroChat() {
  return (
    <div className="obm-chat" aria-hidden>
      <div className="obm-chat-side">
        <div className="obm-chat-bar">
          <img src={logoUrl} width={12} height={12} alt="" className="obm-logo" />
          <b>Meowo</b>
        </div>
        <i className="obm-chat-item is-on"><i className="obm-island-dot is-wait" /><i className="obm-island-bar" /></i>
        <i className="obm-chat-item"><i className="obm-island-dot is-run" /><i className="obm-island-bar" /></i>
        <i className="obm-chat-item"><i className="obm-island-dot is-off" /><i className="obm-island-bar" /></i>
      </div>
      <div className="obm-chat-main">
        <i className="obm-chat-msg is-user" />
        <i className="obm-chat-msg" />
        <i className="obm-chat-msg is-short" />
        <div className="obm-chat-approve">
          <i className="obm-island-dot is-wait" />
          <i className="obm-chat-msg" />
          <i className="obm-chat-btn" />
          <i className="obm-chat-btn is-go" />
        </div>
        <div className="obm-chat-input"><i className="obm-chat-send" /></div>
      </div>
    </div>
  );
}

/** 「连接 AI CLI」：由已注册 Agent 名册驱动图标汇到灵动岛上。原先这一步写死 5 家、没有跟后端名册走。 */
function HeroConnect() {
  const { agents } = useAgents();
  const ids = agents && agents.length > 0
    ? agents.map((a) => a.id)
    : ["claude", "codex", "kimi", "antigravity", "opencode"];
  return (
    <div className="obm-connect" aria-hidden>
      <div className="obm-connect-agents">
        {ids.map((id) => (
          <AgentAppIcon key={id} provider={id} className="obm-connect-agent" tiled />
        ))}
      </div>
      <i className="obm-connect-link" />
      <span className="obm-island-pill" style={{ borderRadius: 10 }}>
        <span className="obm-island-eyes"><i /><i /></span>
        <i className="obm-island-dot is-wait" />
        <i className="obm-island-dot is-run" />
      </span>
    </div>
  );
}

/** 「如何读到进度」：泛化为 CLI 配置文件与自动备份，不再只写死 Claude 的路径。 */
function HeroHooks({ t }: { t: Dict }) {
  const fileName = t.onboarding.progress.configFileLabel;
  return (
    <div className="obm-hooks" aria-hidden>
      <div className="obm-hooks-file">
        <span className="obm-hooks-name">{fileName}</span>
        <span className="obm-hooks-line"><i className="obm-island-bar" /></span>
        <span className="obm-hooks-line is-added">+ hooks: meowo-reporter</span>
        <span className="obm-hooks-line"><i className="obm-island-bar" style={{ width: 64 }} /></span>
      </div>
      <span className="obm-hooks-bak">*.meowo-bak</span>
    </div>
  );
}

/** 灵动岛示意：屏幕顶边垂下的胶囊（青柠眼睛 + 状态点），下面是点开后的黑色面板。 */
function HeroIsland() {
  return (
    <div className="obm-desktop obm-desktop-island" aria-hidden>
      <div className="obm-island">
        <span className="obm-island-pill">
          <span className="obm-island-eyes"><i /><i /></span>
          <i className="obm-island-dot is-wait" />
          <i className="obm-island-dot is-run" />
        </span>
        <span className="obm-island-panel">
          <i className="obm-island-row"><i className="obm-island-dot is-wait" /><i className="obm-island-bar" /><i className="obm-island-btn" /></i>
          <i className="obm-island-row"><i className="obm-island-dot is-run" /><i className="obm-island-bar" /></i>
          <i className="obm-island-row"><i className="obm-island-dot is-off" /><i className="obm-island-bar" /></i>
        </span>
      </div>
    </div>
  );
}

// 设置行前置图标：一眼分辨每项在调什么（尤其语言）。lucide 风格、16px、描边。
const SI = {
  lang: (
    <Icon glyph={icGlobe} size={16} />
  ),
  theme: (
    <Icon glyph={icContrast} size={16} />
  ),
};

// 欢迎步就地设置:只留最关键的语言与外观两项(其余项全用默认值,设置页随时可改)。
// 引导从 6 步压到 3 步:配置项与设置页重复的步骤删除,是「操作更简」的一部分。
function WelcomeConfig({ t }: { t: Dict }) {
  const [settings, patch] = useSettingsState();
  const language = settings?.language ?? "auto";
  const theme = (settings?.theme ?? "dark") as ThemeMode;
  return (
    <div className="ob-set">
      <div className="ob-set-row">
        <span className="ob-set-ico">{SI.lang}</span>
        <div className="ob-set-text">
          <div className="ob-set-label">{t.settings.language}</div>
        </div>
        <Dropdown
          value={language}
          options={languageOptions(t)}
          onChange={(v) => patch({ language: v })}
        />
      </div>
      <div className="ob-set-row">
        <span className="ob-set-ico">{SI.theme}</span>
        <div className="ob-set-text">
          <div className="ob-set-label">{t.settings.theme}</div>
        </div>
        <Segmented
          value={theme}
          options={[
            { value: "dark" as const, label: t.settings.themeDark },
            { value: "light" as const, label: t.settings.themeLight },
            { value: "system" as const, label: t.settings.themeSystem },
          ]}
          onChange={(v: ThemeMode) => patch({ theme: v })}
          label={t.settings.theme}
        />
      </div>
    </div>
  );
}

/** 「连接 AI CLI」一步：当场列出各 agent 装没装，未装给「去安装」直达设置「账号与用量」。
 *  原先只有三条文字、每条前面打对勾，一个 CLI 没装也像已完成（UI 调研 shell #4）；新建页早就有
 *  「检测 + 去安装」（7T-8），引导反而落后。装完会收到 install-done，useAgents 自动重取。 */
function AgentCheck({ t }: { t: Dict }) {
  const { agents } = useAgents();
  const [accounts, setAccounts] = useState<ProviderAccountPayload[] | null>(null);
  useEffect(() => {
    let alive = true;
    getAccounts()
      .then((rows) => {
        if (alive && Array.isArray(rows)) setAccounts(rows);
      })
      .catch(() => {});
    return () => { alive = false; };
  }, []);
  if (agents === null) return <p className="ob-agents-note">{t.newSession.detectingAgents}</p>;
  const missing = agents.some((a) => !a.installed);
  return (
    <div className="ob-agents">
      <ul className="ob-agent-list">
        {agents.map((a) => {
          const payload = accounts?.find((p) => p.provider === a.id) ?? null;
          // 仅在账号数据明确返回「未登录且未走中转」时标为已装未登录；查询缺失时退回显示已安装。
          const needLogin = a.installed && !!a.supports_account && payload != null && payload.account == null && !payload.relay_enabled;
          const stateLabel = !a.installed
            ? t.onboarding.connect.missing
            : needLogin
              ? t.account.notLoggedIn
              : t.onboarding.connect.installed;
          return (
            <li key={a.id} className={"ob-agent" + (a.installed && !needLogin ? " is-ok" : "")}>
              <span className="ob-agent-name">{a.display_name}</span>
              <span className="ob-agent-state">{stateLabel}</span>
              {needLogin && (
                <button type="button" className="provider-card-action" onClick={() => openAgentUsage(a.id)}>
                  {t.account.rosterGoLogin}
                </button>
              )}
            </li>
          );
        })}
      </ul>
      {missing && (
        <button type="button" className="sbtn" onClick={() => openInstallSettings()}>{t.newSession.goInstall}</button>
      )}
    </div>
  );
}

type Step = {
  hero?: ReactNode;
  title: string;
  desc?: string;
  points?: string[];
  body?: ReactNode;
};

/**
 * 使用引导窗口（label "onboarding"）。首次启动直接进入对话，引导可从托盘、菜单栏或设置页打开。
 */
export function Onboarding() {
  const t = useT();
  // 窗口以 visible:false 创建（window.rs），首帧渲染后再显示，消除打开瞬间的白框闪烁。
  useShowWhenReady();
  const [step, setStep] = useState(0);

  // 4 步:欢迎(含语言/外观两项就地设置) → 连接 AI CLI → Meowo 如何读到进度 → 灵动岛与对话窗口。
  // 其余配置项全用默认值,设置页随时可改——配置型步骤与设置页重复,已删。
  // 「连接 AI CLI」不能省：此前引导只字未提装 agent/登录，用户走完面对一块空看板。
  // 「如何读到进度」同理（S-12）：hooks 改写 CLI 配置曾全程零告知，必须明写备份与移除方式。
  const steps: Step[] = [
    { hero: <HeroChat />, title: t.onboarding.welcome.title, desc: t.onboarding.welcome.desc, body: <WelcomeConfig t={t} /> },
    { hero: <HeroConnect />, title: t.onboarding.connect.title, points: t.onboarding.connect.points, body: <AgentCheck t={t} /> },
    { hero: <HeroHooks t={t} />, title: t.onboarding.progress.title, points: t.onboarding.progress.points },
    // 两个平台都是灵动岛（Windows 2026-11-04、macOS 2026-11-05 起替换贴纸），没有卡片了，
    // 「看板与卡片」「窗口与设置」两步合成这一步。macOS 的岛钉在刘海上或藏在菜单栏图标里，要点另一组。
    { hero: <HeroIsland />, title: t.onboarding.window.islandTitle, points: IS_MAC ? t.onboarding.window.macIslandPoints : t.onboarding.window.islandPoints },
  ];
  const total = steps.length;
  const isFirst = step === 0;
  const isLast = step === total - 1;
  const cur = steps[step];

  // 落盘带短超时：防止后端卡住把用户关在引导窗里，同时尽量确保下次不再重复弹。
  const markSeen = () =>
    Promise.race([
      invoke("mark_onboarding_seen").catch(() => {}),
      new Promise<void>((resolve) => window.setTimeout(resolve, 800)),
    ]);
  const dismiss = () => {
    void markSeen().finally(() => {
      getCurrentWindow().close().catch(() => {});
    });
  };
  const startFirstSession = () => {
    void markSeen().finally(() => {
      void openNewSessionWindow().catch(() => {});
      getCurrentWindow().close().catch(() => {});
    });
  };
  // Esc = 跳过（与点 ✕ 同语义，一样落盘「已看过」）。
  useEscClose(dismiss);
  const next = () => (isLast ? startFirstSession() : setStep((s) => Math.min(s + 1, total - 1)));
  const back = () => setStep((s) => Math.max(s - 1, 0));
  const startFirstLabel = t.onboarding.startFirst;
  const laterLabel = t.onboarding.later;

  return (
    <div className="onboarding">
      <div className="ob-bar" data-tauri-drag-region>
        {!isLast && (
          <button className="ob-skip" onClick={dismiss}>
            {t.onboarding.skip}
          </button>
        )}
        {/* reopen 提示贴跳过路径：页尾那句只有走完最后一步的人才看得到，跳过者只经过这里。 */}
        {!isLast && <span className="ob-reopen ob-reopen-bar">{t.onboarding.window.reopenHint}</span>}
        <button className="winclose" data-tip={t.settings.close} aria-label={t.settings.close} onClick={dismiss}>
          <Icon glyph={icClose} size={14} />
        </button>
      </div>

      {/* key=step 触发每步淡入，弱化切换的生硬感 */}
      <div className="ob-body" key={step}>
        {cur.hero && <div className="ob-hero">{cur.hero}</div>}
        <h1 className="ob-title">{cur.title}</h1>
        {cur.desc && <p className="ob-desc">{cur.desc}</p>}
        {cur.points && (
          <ul className="ob-points">
            {cur.points.map((p, i) => (
              <li key={i}>
                {/* 说明条目用编号，不用对勾：对勾读起来是「已完成」，而这些是要用户去做或要知道的事（shell #4）。 */}
                <span className="ob-num" aria-hidden>{i + 1}</span>
                <span>{p}</span>
              </li>
            ))}
          </ul>
        )}
        {cur.body}
        {isLast && <p className="ob-reopen">{t.onboarding.window.reopenHint}</p>}
      </div>

      <div className="ob-foot">
        {/* 步骤圆点是导航，不是 tab（无对应 tabpanel）：用 aria-current="step" 表达当前步。 */}
        <div className="ob-dots" role="group" aria-label={t.onboarding.stepsLabel}>
          {steps.map((_, i) => (
            <button
              key={i}
              className={"ob-dot" + (i === step ? " on" : "")}
              aria-label={t.onboarding.stepOf(i + 1, total)}
              aria-current={i === step ? "step" : undefined}
              onClick={() => setStep(i)}
            />
          ))}
        </div>
        <div className="ob-actions">
          {!isFirst && (
            <button className="sbtn" onClick={back}>
              {t.onboarding.back}
            </button>
          )}
          {isLast && (
            <button className="sbtn" onClick={dismiss}>
              {laterLabel}
            </button>
          )}
          <button className="sbtn btn-primary" onClick={next}>
            {isLast ? startFirstLabel : t.onboarding.next}
          </button>
        </div>
      </div>
    </div>
  );
}
