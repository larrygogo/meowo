// 设置窗口「账号」页：每个 provider 的安装 / 登录 / 用量三态卡片。
// 从 About.tsx 抽出（体量最大、最内聚，且已被 About.account.test.tsx 单独覆盖）。
import { chatVersionOk } from "../sessionSurface";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { appConfirm } from "../../confirm";
import {
  listAllAgents,
  recheckAgents,
  openLink,
  availableTerminals,
  setAgentHooks,
  type AgentId,
  type AgentDescriptor,
  type ProfileView,
  type ResumeTerminal,
  type Settings,
} from "../../api";
import {
  getAccounts,
  refreshUsage,
  refreshProfileUsage,
  savedProfileUsage,
  checkProviderHooks,
  repairProviderHooks,
  logoutAgent,
  apiKeyLogin,
  agentPathGap,
  addAgentToUserPath,
  openInstallLog,
  checkAgentUpdates,
  installedAgentVersions,
  getLiveSessionsPage,
  type AgentUpdateInfo,
  type ProviderAccountPayload,
  type ProviderUsage,
  type UsageLane,
  type HooksStatus,
  revealTerminalPath,
} from "../../api";
import { agentAssets } from "../../providers";
import { AgentAppIcon } from "../chat/AgentAppIcon";
import { useT, repairFailMessage } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import type { Dict } from "../../i18n/zh";
import { Switch, SettingsError, Segmented } from "./widgets";
import { ExtensionsSection } from "./ExtensionsSection";
import { ActionMenu } from "../menu";
import { AgentLaunchDefaults, AllAgentsPermission, permissionBadge } from "./AgentLaunchDefaults";
import { AgentLaunchCustom } from "./AgentLaunchCustom";
import { useSettingsState } from "./state";
import { agentSurface, globalSurface, withAgentSurface } from "../sessionSurface";
import { RelayAccess } from "./RelayAccess";
import { ProfileList } from "./ProfileAccounts";
import { ApiTokenUsage } from "../usage/ApiTokenUsage";
import { InfoTip } from "./InfoTip";
import { fmtResetIn, fmtUpdatedAt, laneLabel, renderNote, usageFailure, usageFailureText, usageTone, type UsageFailure } from "../usage/usageView";
import { profileLabel, sameAccountName } from "../../profileLabel";
import { useTauriEvent } from "../../hooks/useTauriEvent";
import { ACTIVE_PROFILE_CHANGED } from "../island/useIslandUsage";
import { useLoginOperations, type LoginOperationState } from "../../hooks/useLoginOperations";
import { useInstallOperations, type InstallOperationState } from "../../hooks/useInstallOperations";
import { isWindows } from "../../platform";
import { Icon } from "../../icons/Icon";
import { icAlert, icChevronDown, icDownload, icRefreshCw } from "../../icons/glyphs";
import { icChevronLeft, icChevronRight } from "../../icons/glyphs.chat";
import { remoteUi } from "../../remoteMode";
import { SETTINGS_ACCOUNTS_FOCUS_KEY, SETTINGS_AGENT_KEY } from "../../settingsNav";
import { icInfo } from "../../icons/glyphs.settings";
import { busyProps } from "../../busyButton";
import type { ShareTopic } from "../../generated/contracts/ShareTopic";
import type { InstallMode } from "../../generated/contracts/InstallMode";

function RefreshIcon({ spinning }: { spinning?: boolean }) {
  return (
    <Icon glyph={icRefreshCw} size={14} className={spinning ? "spin" : undefined} />
  );
}

function IconDownload() {
  return (
    <Icon glyph={icDownload} size={14} />
  );
}

/** 版本行只显版本号：`--version` 原样输出常带产品名（claude 实拍 `2.1.280 (Claude Code)`），
 *  在标题正下方重复一遍名字纯属噪音。抠不出数字段就原样返回，不吞信息。 */
function displayVersion(raw: string): string {
  return raw.match(/\d+\.\d+(?:\.\d+)?(?:[-+][\w.]+)?/)?.[0] ?? raw.trim();
}

export { chatVersionOk };

export { sameAccountName } from "../../profileLabel";

function UsageBar({ lane, label }: { lane: UsageLane; label: string }) {
  const t = useT();
  if (lane.used_pct != null) {
    const pct = Math.max(0, Math.min(100, lane.used_pct));
    return (
      <div className="usage-row">
        <div className="usage-head">
          <span className="usage-label">{label}</span>
          <span className="usage-pct">{pct.toFixed(0)}%</span>
        </div>
        <div className={"usage-track" + usageTone(pct)} role="progressbar" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(pct)}>
          <i style={{ width: `${pct}%` }} />
        </div>
        {lane.resets_at && <div className="usage-reset">{fmtResetIn(lane.resets_at, t)}</div>}
      </div>
    );
  }
  // 余额型：显数值，不画进度条
  const valText = lane.used != null ? `${lane.used}${lane.unit ? ` ${lane.unit}` : ""}` : "—";
  return (
    <div className="usage-row">
      <div className="usage-head">
        <span className="usage-label">{label}</span>
        <span className="usage-pct">{valText}</span>
      </div>
    </div>
  );
}

// 单个 provider 卡片：安装/登录/用量三态。已装且登录 = 现有账号信息 + 用量泳道 + 刷新按钮 + 贴纸显示开关；
// 已装未登录 = 提示语；未装 = 一键安装按钮。
function ProviderCard({ provider, name, installed, supportsAccount, supportsLogin = true, supportsLogout = true, supportsApiKeyLogin, supportsProfiles, supportsApiProfiles = false, apiModelOptional = false, movesSessionsAcrossAccounts, profileShares = [], supportsContext, supportsChatUi = false, hookToggle = false, relay, payload, usage, err, onRefresh, installOp, onStartInstall, onCancelInstall, installMode = "app", homepage = null, onRecheck, onLoggedIn, loginState, onStartLogin, onCancelLogin, refreshing, settings, patchSettings, onToggleQuota, usageRefreshedAt, updateInfo, mcpConfigUnreadable = null, embedded = false, part, headExtra, onGoLogin }: {
  provider: AgentId;
  /** 展示名，来自后端 list_agents()（产品名，不翻译）。 */
  name: string;
  /** null = 安装状态检测中（listAgents() 尚未 resolve），此时不渲染未安装/已安装的判定分支。 */
  installed: boolean | null;
  /**
   * 该 agent 有没有账号概念。false → 不显示登录态、不给登录入口。
   *
   * 不能靠 `payload == null` 推断：那既可能是「没有账号能力」，也可能是「账号还没加载出来」
   * 或「真的没登录」。三者混在一起的后果就是给没有登录入口的 agent 亮出登录按钮——它的
   * `login_argv()` 是 None，点下去只会得到一句「拉起登录失败」。
   */
  supportsAccount: boolean;
  /** 有交互式登录入口（后端 `supports_login`）。antigravity 能读账号却拉不起登录，不给「登录」。 */
  supportsLogin?: boolean;
  /** 有登出办法（后端 `supports_logout`）。antigravity 没有登出命令也没有凭据文件，不给「退出登录」。 */
  supportsLogout?: boolean;
  /**
   * 该 agent 能否用 API Key 登录（ApiKeyLoginCap；通用能力，目前没有插件声明，最初为已移除的 gemini 插件引入）。
   * true → 未登录时在「登录」旁边多一个「API Key 登录」入口。
   */
  supportsApiKeyLogin: boolean;
  /**
   * 该 agent 能否有多个账号。false（antigravity：数据目录没有可覆盖的环境变量）→ 不显示账号列表。
   *
   * 不能靠「列表只有一条」推断——那与「只建了默认账号」长得一模一样。
   */
  supportsProfiles: boolean;
  /** 账号列表能添加 API 账号（后端 supports_api_profiles）；此时不再给全局「接入方式」。 */
  supportsApiProfiles?: boolean;
  /** API 账号的模型能否留空（后端 api_model_optional）。 */
  apiModelOptional?: boolean;
  /**
   * 切账号时该 agent 的会话能否跟着搬到新账号（后端 `moves_sessions_across_accounts`，
   * ＝插件声明了 `CrossAccountSession`）。true → 切换后可把运行中的会话重启到新账号；
   * false 的 agent 恢复时仍回到会话原本的账号，重启只是白杀一次进程，故连问都不问。
   * **不得按 id 判断**——覆盖面是插件声明的事实，会随取证进展变。
   */
  movesSessionsAcrossAccounts: boolean;
  /** 后端 `profile_shares`：各账号和默认账号共用哪些东西（插件声明，前端不按 id 推）。 */
  profileShares?: ShareTopic[];
  /** meowo 能否显示该 agent 的上下文占用。false（opencode）→ 卡片显式标注「不支持」。 */
  supportsContext: boolean;
  supportsChatUi?: boolean;
  /** Claude 兼容家族成员：给「状态上报」开关（关掉即撤掉 Meowo 的 hook，照 Orca 停用 agent）。 */
  hookToggle?: boolean;
  relay: AgentDescriptor["relay"];
  payload: ProviderAccountPayload | null;
  usage: ProviderUsage | null;
  /** 最近一次取用量失败的分类；null = 没失败。 */
  err: UsageFailure | null;
  onRefresh: () => void;
  /** 页面级安装状态（useInstallOperations）；切换 provider 导致卡片重挂载时仍会保留。 */
  installOp: InstallOperationState | undefined;
  /** 发起后台安装（状态机在页面级）。 */
  onStartInstall: () => void;
  /** 取消进行中的安装（S-8：安装曾是不可中断的黑盒）。 */
  onCancelInstall: () => void;
  /** 没装时怎么装：app = Meowo 后台装；terminal = 终端里跑官方命令；link = 只有官网。 */
  installMode?: InstallMode;
  /** 官网或安装说明页；没装时给「安装说明」。 */
  homepage?: string | null;
  /** 「再检查一次」：刷新 PATH 后重查名单。 */
  onRecheck?: () => Promise<void>;
  /** 登录成功后重查账号（令卡片转「已登录」并显示身份/用量）。 */
  onLoggedIn: () => void;
  /** 页面级登录状态；切换 provider 导致卡片重挂载时仍会保留。 */
  loginState: LoginOperationState | undefined;
  onStartLogin: (profile?: string | null) => Promise<boolean>;
  onCancelLogin: () => Promise<boolean>;
  refreshing: boolean;
  /** 当前应用设置，用于读取 sticker_quota_providers 开关态。 */
  settings: Settings | null;
  /** 保存模型接入方式及中转元数据。 */
  patchSettings: (p: Partial<Settings>) => Promise<string | null>;
  /** 切换本 provider 的贴纸配额显示开关。 */
  onToggleQuota: () => void;
  /** 最近一次联网刷新配额的时刻（epoch ms）；null = 本次会话尚未刷新过（只显示缓存）。 */
  usageRefreshedAt?: number | null;
  /** 页面级探测的版本/更新信息（check_agent_updates）。null = 尚未探测或探测失败——整块不渲染。 */
  updateInfo: AgentUpdateInfo | null;
  /** 嵌在 Agent 名单的行里：外层不画卡片框。已装的再省掉图标、名字和账号行（行头已经显示），
   *  对话界面开关也不画（行头有「对话 | 终端」分段）。 */
  embedded?: boolean;
  /** 只画一半：agent 页只要 agent 本身（版本更新、安装、状态上报、能力说明），账号页只要账号
   *  （登录退出、API Key、中转、配额、多账号）。不给就是整张卡。 */
  part?: "agent" | "account";
  /** Agent 页上装完还没登录时的「去登录」：登录按钮在账号页，跳过去。 */
  onGoLogin?: () => void;
  /** 卡片头最右侧再放一样东西（账号页的「Agent 设置」入口）。 */
  headExtra?: ReactNode;
  /** 后端 `mcp_config_unreadable`：Meowo 发图工具要登记进这家 CLI 的配置文件，但那份文件读不懂（如带注释的 JSONC），
   *  这里是它的路径。有值就提示「发图工具没能接上」。只看字段有无，不看是哪家。 */
  mcpConfigUnreadable?: string | null;
}) {
  const t = useT();
  const acc = payload?.account ?? null;
  // null = 看 active 账号。非 active 的数据只住在这张卡片里，不进 active 缓存，也不影响贴纸。
  const [viewingProfile, setViewingProfile] = useState<ProfileView | null>(null);
  const [hookErr, setHookErr] = useState("");
  const [profileUsage, setProfileUsage] = useState<ProviderUsage | null>(null);
  const [profileErr, setProfileErr] = useState<UsageFailure | null>(null);
  const [profileRefreshing, setProfileRefreshing] = useState(false);
  const [profileUpdatedAt, setProfileUpdatedAt] = useState<number | null>(null);
  const profileRequest = useRef(0);
  useEffect(() => () => { profileRequest.current += 1; }, []);

  const loadProfileUsage = (profile: ProfileView) => {
    const request = ++profileRequest.current;
    setProfileRefreshing(true);
    setProfileErr(null);
    // 先摆上次成功的数字和时刻：账号在用不便刷新、或刷新失败时，卡片接着显示它，失败原因写在下面。
    let fresh = false;
    savedProfileUsage(provider, profile.id)
      .then((saved) => {
        if (fresh || !saved || profileRequest.current !== request) return;
        setProfileUsage((cur) => cur ?? saved.usage);
        setProfileUpdatedAt((cur) => cur ?? saved.fetchedAt);
      })
      .catch(() => {});
    refreshProfileUsage(provider, profile.id)
      .then((next) => {
        fresh = true;
        if (profileRequest.current !== request) return;
        setProfileUsage(next);
        setProfileUpdatedAt(Date.now());
      })
      .catch((e) => {
        if (profileRequest.current !== request) return;
        setProfileErr(usageFailure(e));
      })
      .finally(() => {
        if (profileRequest.current === request) setProfileRefreshing(false);
      });
  };
  const viewProfile = (profile: ProfileView) => {
    if (profile.active) {
      profileRequest.current += 1;
      setViewingProfile(null);
      setProfileUsage(null);
      setProfileErr(null);
      setProfileRefreshing(false);
      setProfileUpdatedAt(null);
      return;
    }
    setViewingProfile(profile);
    setProfileUsage(null);
    setProfileErr(null);
    setProfileUpdatedAt(null);
    // API 账号没有官方额度，不发请求。
    if (profile.api) {
      profileRequest.current += 1;
      setProfileRefreshing(false);
      setProfileErr({ kind: "unsupported" });
      return;
    }
    loadProfileUsage(profile);
  };
  const profilesChanged = () => {
    // 删除、改名、切换 active 后，原来选中的视图都可能已失效，回到新的 active 快照。
    profileRequest.current += 1;
    setViewingProfile(null);
    setProfileUsage(null);
    setProfileErr(null);
    setProfileRefreshing(false);
    setProfileUpdatedAt(null);
    onLoggedIn();
  };
  // 别处（手机远程、另一个窗口）切了这家的账号：正在看的「某账号用量」可能就是新的当前账号，
  // 或已不再成立，退回看当前账号。账号列表和额度由 ProfileList / 页面级各自跟上。
  useTauriEvent<string>(ACTIVE_PROFILE_CHANGED, ({ payload }) => {
    if (payload !== provider) return;
    profileRequest.current += 1;
    setViewingProfile(null);
    setProfileUsage(null);
    setProfileErr(null);
    setProfileRefreshing(false);
    setProfileUpdatedAt(null);
  });
  /** 要显示 token 用量的 API 账号：正在看的那个，或没在看别的时的当前账号。 */
  const tokenProfile: { id: string; label: string } | null = viewingProfile
    ? viewingProfile.api && viewingProfile.id ? { id: viewingProfile.id, label: profileLabel(viewingProfile, t) } : null
    : payload?.active_is_api && payload.active_profile_id
      ? { id: payload.active_profile_id, label: payload.active_profile_name || payload.active_profile_id }
      : null;
  const shownUsage = viewingProfile ? profileUsage : usage;
  const shownErr = viewingProfile ? profileErr : err;
  const shownRefreshing = viewingProfile ? profileRefreshing : refreshing;
  const shownUpdatedAt = viewingProfile ? profileUpdatedAt : usageRefreshedAt;

  // 后台安装态从页面级 useInstallOperations 派生（installOp prop）：状态曾住在本卡片里，
  // 安装中切换下拉 = 卡片卸载 + install-done 监听注销，回来显示「安装」按钮诱导二次安装，
  // 失败原因永久丢失。idle=未装可点 / installing=转圈 / error=失败可重试。
  // 不透传安装脚本的英文原始输出，进度只用 i18n 文案（随界面语言）。
  const installState: "idle" | "installing" | "error" =
    installOp?.phase === "installing"
      ? "installing"
      : installOp?.phase === "error" || (installOp?.phase === "done" && !installOp.ok)
        ? "error"
        : "idle";
  // 安装失败时的日志落点（后端把脚本输出重定向到该文件）。只展示路径，不透传英文原文。
  const installLog = installOp?.phase === "done" ? installOp.logPath : null;
  // 「打开安装日志」的失败就地提示（S-8：日志路径从纯文本改可点按钮）。
  const [logOpenMsg, setLogOpenMsg] = useState<string | null>(null);
  const openLog = () => {
    setLogOpenMsg(null);
    openInstallLog(provider)
      .catch((e) => setLogOpenMsg(t.account.installLogOpenFailed(formatBackendError(e, t.locale))));
  };
  // 后端在**跑脚本之前**就失败时的诊断（如引导脚本被 Cloudflare 人机校验拦截）。这是我们自己写的
  // 中文诊断，不是脚本的英文输出，故直接展示——此时还没有日志文件，不给这句话用户就一点线索都没有。
  const installMsg = installOp?.phase === "error" ? formatBackendError(installOp.message, t.locale) : null;
  // 装好了但 bin 目录不在持久 PATH 上时，这里是那个目录——终端里敲命令会找不到。
  // 官方安装器不保证写 PATH（claude 在 Windows 上只打印一行提示就 exit 0），而 meowo 启动
  // agent 走绝对路径、察觉不到，故须显式检测并给用户一键写入。
  const [pathGapDir, setPathGapDir] = useState<string | null>(null);
  const [addingPath, setAddingPath] = useState(false);
  const [pathMsg, setPathMsg] = useState<string | null>(null);
  const [hooksStatus, setHooksStatus] = useState<HooksStatus | null>(null);
  // 本机实际可用的终端（后端探测）。只用来判「存值还算不算数」，不参与选择。
  const [availTerms, setAvailTerms] = useState<ResumeTerminal[] | null>(null);
  useEffect(() => { availableTerminals().then(setAvailTerms).catch(() => setAvailTerms([])); }, []);
  const [repairingHooks, setRepairingHooks] = useState(false);
  const [repairMsg, setRepairMsg] = useState<string | null>(null);
  const hooksSwitchedOff = hookToggle && (settings?.hooks_off ?? []).includes(provider);
  const loginBusy = loginState?.phase === "pending";
  // 登录窗口开在哪个终端由后端按 settings.resume_terminal 决定（install.rs login_agent）。
  // pending 文案必须说清「窗口在哪、最多等多久」——一句裸「等待登录…」让人干等没抓手。
  const loginTermLabels: Record<string, string> = {
    terminal: "Terminal", iterm: "iTerm2", ghostty: "Ghostty",
    wt: "Windows Terminal", wezterm: "WezTerm", powershell: "PowerShell",
    cmd: t.settings.cmdPrompt,
  };
  // 7S-1：resume_terminal 的默认值是 "terminal"（macOS 的 Terminal.app），Windows 上
  // 后端另有一套回退（wt 装了走 Windows Terminal，否则 PowerShell，见 terminal.rs），
  // 前端却照着存值念「已在 Terminal 打开」——弹出来的根本不是那个东西。前端探不到
  // wt 装没装，那就不猜终端名，退回不带名字的等待文案。
  const macOnlyTerminals = new Set(["terminal", "iterm", "ghostty"]);
  const termKey = settings?.resume_terminal;
  // 存值还得**当前这台机器上真的装着**才敢念它的名字：选过 wezterm 之后把它卸了，
  // 后端会回退到 wt/PowerShell，界面却还在说「已在 WezTerm 打开」（复核指出的小遗留）。
  // availTerms 未加载完（null）时按「不确定」处理，不猜。
  const termInstalled = availTerms === null ? false : availTerms.some((term) => term === termKey);
  const loginTerm = termKey && termInstalled && !(isWindows() && macOnlyTerminals.has(termKey))
    ? loginTermLabels[termKey] ?? null
    : null;
  const loginMsg = loginState?.phase === "pending"
    ? loginTerm
      ? t.account.loginWaiting(loginTerm)
      : t.account.loggingIn
    : loginState?.phase === "error"
      ? loginState.action === "start" ? t.account.loginFailed : t.account.loginCancelled
      : loginState?.phase === "done" && loginState.outcome !== "success"
        ? loginState.outcome === "cancelled" ? t.account.loginCancelled : t.account.loginTimeout
        : null;
  const [logoutBusy, setLogoutBusy] = useState(false);
  const [logoutMsg, setLogoutMsg] = useState<string | null>(null);
  // 成功/失败共用 logoutMsg：成功语义不能渲染在错误红（.agent-install-error）上。
  const [logoutOk, setLogoutOk] = useState(false);
  // API Key 登录：输入区开合 + 输入值 + 保存中 + 错误。key 不落任何前端持久化，提交即清。
  const [apiKeyOpen, setApiKeyOpen] = useState(false);
  const [apiKeyValue, setApiKeyValue] = useState("");
  const [apiKeyBusy, setApiKeyBusy] = useState(false);
  const [apiKeyMsg, setApiKeyMsg] = useState<string | null>(null);
  // 刚装完（本次会话内）→ 把「登录」按钮标为下一步，把「装完 → 登录」串成一条链路。
  const [justInstalled, setJustInstalled] = useState(false);
  // 安装耗时 tick：无进度事件的一两分钟里，秒数是「还活着」的唯一证据。仅安装中运转。
  const [installNow, setInstallNow] = useState(0);
  useEffect(() => {
    if (installOp?.phase !== "installing") return;
    setInstallNow(Date.now());
    const timer = window.setInterval(() => setInstallNow(Date.now()), 1_000);
    return () => window.clearInterval(timer);
  }, [installOp]);
  const installElapsed = installOp?.phase === "installing"
    ? Math.max(0, Math.floor((installNow - installOp.startedAt) / 1000))
    : 0;

  useEffect(() => {
    let cancelled = false;
    checkProviderHooks(provider)
      .then((st) => { if (!cancelled) setHooksStatus(st); })
      .catch(() => {});
    // 挂载即查：早就装好、但从来没进过 PATH 的用户（本 bug 的多数受害者）也要看到提示，
    // 不能只在「本次装完」时查。后端对未安装的 agent 返回 null，无需先判 installed。
    agentPathGap(provider)
      .then((d) => { if (!cancelled) setPathGapDir(d); })
      .catch(() => {});
    return () => { cancelled = true; };
  }, [provider]);

  /** 把 agent 的 bin 目录写进用户级 PATH。成功后清掉提示条，并告知需重开终端。 */
  const addPath = () => {
    if (addingPath) return;
    setAddingPath(true);
    setPathMsg(null);
    addAgentToUserPath(provider)
      .then(() => {
        setPathGapDir(null);
        setPathMsg(t.account.pathAdded);
      })
      .catch((error) => setPathMsg(t.account.pathAddFailed(formatBackendError(error, t.locale))))
      .finally(() => setAddingPath(false));
  };

  const repairHooks = () => {
    if (repairingHooks) return;
    setRepairingHooks(true);
    setRepairMsg(null);
    repairProviderHooks(provider)
      .then((res) => {
        setHooksStatus(res.status);
        // 修复后仍非 installed → 接线没真正生效；按后端回传的 reason 给出精准提示
        // （如 kimi 未登录 → 「请先登录」），不再静默吞掉。
        setRepairMsg(res.status === "installed" ? null : repairFailMessage(t, res.reason));
      })
      .catch(() => setRepairMsg(repairFailMessage(t, null)))
      .finally(() => setRepairingHooks(false));
  };

  // 发起安装：状态机在页面级（useInstallOperations），卡片只是触发器。
  const startInstall = () => onStartInstall();
  // 「再检查一次」：终端里装的、照官网装的，Meowo 看不到结果，只能刷新 PATH 再查。
  const [rechecking, setRechecking] = useState(false);
  const recheck = () => {
    if (rechecking || !onRecheck) return;
    setRechecking(true);
    void onRecheck().finally(() => setRechecking(false));
  };
  const recheckButton = onRecheck && (
    <button
      type="button"
      className="provider-card-action"
      data-testid={"agent-install-recheck-" + provider}
      {...busyProps(rechecking, recheck)}
    >
      {rechecking ? t.account.rechecking : t.account.recheckInstall}
    </button>
  );

  // 「更新」= 重跑幂等安装（五条安装通道装的都是 latest）。仿 U0-12：重装前先看该 provider
  // 有没有活跃托管会话——更新会重拉 agent 本体，正在跑的会话可能当场出事，n>0 必须过危险
  // 确认（主按钮说后果）；查询失败按 0 处理，不挡流程。busy 态复用安装中的转圈+取消，不另造。
  const startUpdate = async () => {
    if (installState === "installing") return;
    let managed = 0;
    try {
      const page = await getLiveSessionsPage("all", null, null, 200);
      managed = page.items.filter((l) => l.connected && l.pty_managed && l.provider === provider).length;
    } catch {
      /* 查询失败按 0 处理，不挡更新 */
    }
    if (managed > 0) {
      const ok = await appConfirm(t.account.updateConfirm(managed), {
        title: t.account.update,
        danger: true,
        confirmLabel: t.account.update,
      });
      if (!ok) return;
    }
    onStartInstall();
  };

  /** 拉起交互式登录。成功 spawn 后不清 busy——等 login-done（或 5 分钟超时 / 用户取消）才落回。 */
  const startLogin = () => {
    if (loginBusy) return;
    void onStartLogin().catch(() => {});
  };

  /**
   * 取消等待。终端可能已经被关掉（用户手动关、崩溃、agent 自己退出），而后端只轮询账号文件，
   * 要 5 分钟才超时——这五分钟里按钮一直不可点。
   *
   * 不检测「终端还活着吗」：`wt.exe` 拉起窗口后自身立即退出，真正跑登录的是它的孙进程；
   * 而 `powershell -NoExit` 又会一直活着。三种终端行为不一致，靠监视进程只会时灵时不灵。
   *
   * 收尾由后端 emit 带 operationId 的 `login-done`，故这里不抢先清 busy。
   */
  const cancelLoginWait = () => {
    if (!loginBusy) return;
    void onCancelLogin().catch(() => {});
  };

  // 装完（成功）后的卡片侧后续动作。install-done 事件由页面级 useInstallOperations 消费
  // （名单重查也在那边）——卡片对 installOp 的**状态变迁**响应，安装中切走再切回也不漏：
  // installOp 在重挂后仍是 done，effect 照常触发一次。
  const installDoneHandledRef = useRef<InstallOperationState | undefined>(undefined);
  useEffect(() => {
    if (installDoneHandledRef.current === installOp) return;
    installDoneHandledRef.current = installOp;
    if (installOp?.phase !== "done" || !installOp.ok) return;
    setJustInstalled(true); // 装完通常尚未登录 → 高亮「登录」作为下一步
    // 「退出码 0」不等于「装好就能用」：claude 的安装器不写 PATH 也照样 exit 0。
    agentPathGap(provider).then(setPathGapDir).catch(() => {});
    // 后端装完顺手接了 hooks（best-effort）——重查一下，接上了就让「未接入」提示条自动消失。
    // 装完常常还没登录（kimi 的 config.toml 尚不存在），此时多半仍未接上，那就等登录后再接。
    checkProviderHooks(provider).then(setHooksStatus).catch(() => {});
  }, [installOp, provider]);

  // 成功事件由页面级状态机匹配；卡片只处理与展示相关的后续动作。
  useEffect(() => {
    if (loginState?.phase !== "done" || loginState.outcome !== "success") return;
    setJustInstalled(false);
    // 登录后配置文件才生成，是三家都接得上 hooks 的时机——后端已顺手接了，这里重查让提示条消失。
    checkProviderHooks(provider).then(setHooksStatus).catch(() => {});
  }, [loginState, provider]);

  /** 保存 API Key。后端同步落盘（写进 agent 自己的配置），成功即已登录，无需轮询等待。 */
  const saveApiKey = () => {
    const key = apiKeyValue.trim();
    if (!key || apiKeyBusy) return;
    setApiKeyBusy(true);
    setApiKeyMsg(null);
    apiKeyLogin(provider, key)
      .then(() => {
        setApiKeyOpen(false);
        setApiKeyValue("");
        onLoggedIn();
        // 后端保存时顺手接了 hooks（settings.json 此刻必然存在）——重查让「未接入」提示条消失。
        checkProviderHooks(provider).then(setHooksStatus).catch(() => {});
      })
      .catch((e) => setApiKeyMsg(t.account.apiKeyFailed(formatBackendError(e, t.locale))))
      .finally(() => setApiKeyBusy(false));
  };

  // 当前 provider 是否在贴纸配额列表中
  const inQuota = settings?.sticker_quota_providers?.includes(provider) ?? false;

  // 退出登录可逆(重新登录即可,数据不删),不弹确认——直接执行,结果就地提示。
  const startLogout = async () => {
    setLogoutBusy(true);
    setLogoutMsg(null);
    setLogoutOk(false);
    try {
      await logoutAgent(provider);
      setLogoutMsg(t.account.loggedOut);
      setLogoutOk(true);
      onLoggedIn();
    } catch (e) {
      setLogoutMsg(t.account.logoutFailed(formatBackendError(e, t.locale)));
    } finally {
      setLogoutBusy(false);
    }
  };

  // 安装态优先：未安装时一律按未安装展示（即使本地缓存了旧账号信息），
  // 只有「已安装且账号存在」才展示登录身份与用量。
  const isInstalled = installed === true;
  const showAgent = part !== "account";
  const showAccount = part !== "agent";
  // 设置页切换接入方式后应立即反映，不等待账号接口下一次刷新；老后端 payload 仍作为加载前回退。
  const relayEnabled = settings?.relay?.per_agent[provider]?.enabled ?? payload?.relay_enabled ?? false;
  // 有账号列表时，登录 / 退出都在列表的卡片上做（照 Orca：只有一处入口）。之前卡片头和列表各一套同名按钮，
  // 头部那套作用于「当前活跃账号」，用户分不清点的是哪个账号。
  // 只能建 API 账号的家（antigravity）也列：系统默认 + API 账号。
  const listsProfiles = isInstalled && (supportsProfiles || supportsApiProfiles) && !relayEnabled;
  // 当前账号是 API 账号：没有登录态，但能用；卡头不报「未登录」，也不显示官方额度。
  const apiActive = isInstalled && !relayEnabled && (payload?.active_is_api ?? false);
  const isLoggedIn = isInstalled && ((acc != null && !acc.login_expired) || relayEnabled || apiActive);
  // 无账号概念的 agent：已装即到此为止——它没有「登录」这回事，所以不报「未登录」、也不给登录按钮。
  const statusBadge = relayEnabled
    ? t.account.relayBadge
    : apiActive
    ? null
    : !isInstalled
    ? installed === false
      ? t.account.notInstalled
      : null
    : acc || !supportsAccount
    ? null
    : t.account.notLoggedIn;
  // 只显示邮箱：显示名 + 邮箱 + 组织三段拼起来又长又重复（个人账号的组织名就是
  // 「<邮箱>'s Organization」）。邮箱本身已足够标识「登录的是哪个账号」。
  // 回退链兜住没有邮箱的登录方式（如 codex 的 API key，只有 login_label）。
  const desc = relayEnabled
    ? t.account.relayActive
    : apiActive
    ? t.account.apiActive
    : isLoggedIn
    ? acc?.email ?? acc?.display_name ?? acc?.login_label ?? ""
    : installed === false
    ? installMode === "terminal"
      ? t.account.installInTerminalHint
      : installMode === "link"
      ? t.account.installLinkOnlyHint
      : t.account.installHint
    : isInstalled && supportsAccount
    ? t.account.notLoggedInHint
    : "";

  return (
    <>
    <div className={embedded ? "provider-card provider-card-embedded" + (isInstalled ? " is-installed" : "") : "row-card provider-card"} data-testid={"agent-card-" + provider}>
      <div className="provider-card-head">
        {/* 与新建会话页、欢迎面板同一枚应用图标（AgentAppIcon），卡片里不套方底（44px 外框）。 */}
        {!(embedded && isInstalled) && <AgentAppIcon provider={provider} />}
        <div className="provider-card-title">
          {!(embedded && isInstalled) && <div className="provider-card-title-row">
            <span className="provider-name">{name}</span>
            {!relayEnabled && isLoggedIn && acc?.plan && <span className="provider-badge provider-badge-plan">{acc.plan}</span>}
            {/* 活跃账号持续可见：切到过自定义账号就一直挂着这个徽章，防「切过一次就忘了」。
                默认账号（active_profile_name 为空）不显示——没建过账号的用户零感知。
                账号名就是下面那行邮箱时也不显示：同一串字挂两遍纯属噪音（用户要求隐藏）。 */}
            {!relayEnabled && payload?.active_profile_name && !sameAccountName(payload.active_profile_name, desc) && (
              <span
                className="provider-badge provider-badge-profile"
                data-testid={"agent-profile-" + provider}
                data-tip={t.account.activeProfileBadge(payload.active_profile_name)}
              >
                {t.account.activeProfileBadge(payload.active_profile_name)}
              </span>
            )}
            {statusBadge && !(embedded && installed === false) && <span className={"provider-badge" + (installed === false ? " provider-badge-off" : "")}>{statusBadge}</span>}
          </div>}
          {/* 版本与更新入口紧贴标题行：低调一行小字。探测失败的降级全在这里收口——
              installed_version 为 null 整块不渲染；latest_version 为 null（unknown）只显当前版本、
              不给更新入口；check_agent_updates 整体失败时 updateInfo 为 null，同样什么都不显示。 */}
          {/* 嵌在 设置 › Agent 名单里时，行标题下已经写着版本号：这里不再重复「当前 vX」，只在有新版时出现更新入口。 */}
          {showAgent && isInstalled && updateInfo?.installed_version && (!embedded || updateInfo.update_available) && (
            <div className="provider-card-version" data-testid={"agent-version-" + provider}>
              {!embedded && <span className="provider-card-version-current">{t.account.versionCurrent(displayVersion(updateInfo.installed_version))}</span>}
              {updateInfo.update_available && updateInfo.latest_version != null && (
                installState === "installing" ? (
                  <div className="agent-install-progress" data-testid={"agent-installing-" + provider}>
                    <RefreshIcon spinning />
                    <span className="agent-install-step">
                      {installElapsed >= 5 ? t.account.installingFor(installElapsed) : t.account.installing}
                    </span>
                    <button
                      type="button"
                      className="provider-card-action provider-card-action-sm"
                      data-testid={"agent-install-cancel-" + provider}
                      onClick={onCancelInstall}
                    >
                      {t.account.cancelInstall}
                    </button>
                  </div>
                ) : (
                  <>
                    <span className="provider-card-version-new" data-testid={"agent-update-available-" + provider}>
                      {t.account.updateAvailable(updateInfo.latest_version)}
                    </span>
                    <button
                      type="button"
                      className="provider-card-action provider-card-action-sm"
                      data-testid={"agent-update-" + provider}
                      onClick={() => void startUpdate()}
                    >
                      {t.account.update}
                    </button>
                  </>
                )
              )}
            </div>
          )}
          {/* 账号信息紧贴标题下方。邮箱可能很长，单行省略；data-tip 兜住完整值。 */}
          {desc && !(embedded && isInstalled) && (
            <div className="provider-card-desc" data-tip={desc} data-testid={"agent-desc-" + provider}>
              {desc}
            </div>
          )}
        </div>
        {/* 终端里装：标题行只留「再检查一次」，等待说明在卡片下方单独一行（三个按钮挤在标题行会把字挤没）。 */}
        {installed === false && installMode === "terminal" && installState === "installing" && recheckButton}
        {installed === false && installMode === "terminal" && installState !== "installing" && (
          <>
            <button
              type="button"
              className="provider-card-action btn-primary"
              data-testid={"agent-install-" + provider}
              onClick={startInstall}
            >
              <IconDownload />
              {installState === "error" ? t.account.installRetry : t.account.install}
            </button>
            {installState === "error" && recheckButton}
          </>
        )}
        {installed === false && installMode === "link" && (
          <>
            {homepage && (
              <button
                type="button"
                className="provider-card-action btn-primary"
                data-testid={"agent-install-guide-" + provider}
                onClick={() => void openLink(homepage).catch(() => {})}
              >
                {t.account.installGuide}
              </button>
            )}
            {!embedded && recheckButton}
          </>
        )}
        {installed === false && installMode === "app" &&
          (installState === "installing" ? (
            <div className="agent-install-progress" data-testid={"agent-installing-" + provider}>
              <RefreshIcon spinning />
              {/* 带耗时：官方安装脚本动辄一两分钟且无进度事件，静止的「安装中…」看不出死活。 */}
              <span className="agent-install-step">
                {installElapsed >= 5 ? t.account.installingFor(installElapsed) : t.account.installing}
              </span>
              {/* 取消安装（S-8）：不可中断的黑盒必须给出口。后端杀脚本进程树/丢弃直下结果，
                  cancelled 的 install-done 到达后卡片回到「安装」按钮。 */}
              <button
                type="button"
                className="provider-card-action"
                data-testid={"agent-install-cancel-" + provider}
                onClick={onCancelInstall}
              >
                {t.account.cancelInstall}
              </button>
            </div>
          ) : (
            <button
              type="button"
              className="provider-card-action btn-primary"
              data-testid={"agent-install-" + provider}
              onClick={startInstall}
            >
              <IconDownload />
              {installState === "error" ? t.account.installRetry : t.account.install}
            </button>
          ))}
        {installed === false && installMode !== "link" && homepage && (
          <button
            type="button"
            className="provider-card-action"
            data-testid={"agent-install-guide-" + provider}
            onClick={() => void openLink(homepage).catch(() => {})}
          >
            {t.account.installGuide}
          </button>
        )}
        {/* 顶部这两个按钮作用于**当前活跃账号**（卡片头部显示的正是它的信息）。下面账号列表里的
            同名按钮则针对具体某一行——两者并存不是冗余：一个是「当前账号」的快捷方式，
            一个是「哪一个账号」的精确操作。 */}
        {showAccount && isInstalled && !isLoggedIn && !relayEnabled && supportsAccount && supportsLogin && !listsProfiles && (
          <button
            type="button"
            className={"provider-card-action" + (justInstalled ? " btn-primary" : "")}
            data-testid={"agent-login-" + provider}
            // 等待中不再是死按钮：终端可能已被关掉（用户手动关/崩溃），而后端只轮询账号文件，
            // 要 5 分钟才超时。点它即取消等待，立刻落回可点状态。
            onClick={loginBusy ? cancelLoginWait : startLogin}
            data-tip={loginBusy ? t.account.cancelLogin : undefined}
          >
            {loginBusy ? t.account.cancelLogin : t.account.login}
          </button>
        )}
        {/* API Key 登录：交互式 OAuth 之外的第二入口（给 OAuth 走不通的 CLI；最初为已移除的
            gemini 插件引入）。点击开合输入区，不打断旁边的交互式登录等待。 */}
        {showAccount && isInstalled && !isLoggedIn && !relayEnabled && supportsAccount && supportsApiKeyLogin && (
          <button
            type="button"
            className="provider-card-action"
            data-testid={"agent-api-key-login-" + provider}
            onClick={() => {
              setApiKeyMsg(null);
              setApiKeyOpen((o) => !o);
            }}
          >
            {t.account.apiKeyLogin}
          </button>
        )}
        {showAccount && isInstalled && acc && !relayEnabled && supportsLogout && !listsProfiles && (
          <button
            type="button"
            className="provider-card-action"
            data-testid={"agent-logout-" + provider}
            {...busyProps(logoutBusy, startLogout)}
          >
            {logoutBusy ? t.account.loggingOut : t.account.logout}
          </button>
        )}
        {/* 刚装完、还没登录：下一步就是登录，按钮在账号页，这里给一个主要按钮跳过去。 */}
        {part === "agent" && onGoLogin && justInstalled && isInstalled && !isLoggedIn && !relayEnabled && supportsAccount && supportsLogin && (
          <button type="button" className="provider-card-action btn-primary" data-testid={"agent-go-login-" + provider} onClick={onGoLogin}>
            {t.account.rosterGoLogin}
          </button>
        )}
        {/* 「状态上报」关着时 hook 本来就不该在，不给修复入口（修了也不会接，只会报「未生效」）。 */}
        {showAgent && isInstalled && !hooksSwitchedOff && hooksStatus && (hooksStatus === "missing" || hooksStatus === "unknown") && (
          <button
            type="button"
            className="provider-card-action"
            data-testid={"agent-repair-hooks-" + provider}
            {...busyProps(repairingHooks, repairHooks)}
            // S-8：按钮凭空出现零解释——tooltip 说清它做什么、何时需要点。
            data-tip={t.newSession.repairHooksTip}
          >
            {repairingHooks ? t.newSession.repairingHooks : t.newSession.repairHooks}
          </button>
        )}
        {headExtra}
      </div>

      {/* API Key 输入区：type=password——key 是机密，屏幕上不明示。Enter 提交、Esc 收起。 */}
      {showAccount && apiKeyOpen && isInstalled && !isLoggedIn && (
        <div className="provider-card-body" data-testid={"agent-api-key-form-" + provider}>
          <div className="profile-add-row">
            <input
              type="password"
              className="profile-add-input"
              autoFocus
              placeholder={t.account.apiKeyPlaceholder}
              value={apiKeyValue}
              data-testid={"agent-api-key-input-" + provider}
              onChange={(e) => setApiKeyValue(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") saveApiKey();
                if (e.key === "Escape") setApiKeyOpen(false);
              }}
            />
            <button
              type="button"
              className="provider-card-action btn-primary"
              data-testid={"agent-api-key-save-" + provider}
              disabled={!apiKeyValue.trim()}
              {...busyProps(apiKeyBusy, saveApiKey)}
            >
              {apiKeyBusy ? t.account.apiKeySaving : t.account.apiKeySave}
            </button>
            <button
              type="button"
              className="provider-card-action"
              {...busyProps(apiKeyBusy, () => {
                setApiKeyOpen(false);
                setApiKeyValue("");
              })}
            >
              {t.account.cancelEdit}
            </button>
          </div>
          <div className="profile-hint">{t.account.apiKeyHint}</div>
          {apiKeyMsg && (
            <div className="agent-install-error" data-testid={"agent-api-key-error-" + provider}>
              {apiKeyMsg}
            </div>
          )}
        </div>
      )}

      {/* 未安装时不给「接入方式」——还没有可运行的 agent，配官方账号还是中转都无从谈起，
          先把它装上。装好后这一段才出现。 */}
      {showAccount && isInstalled && relay && !supportsApiProfiles && (
        <RelayAccess
          agent={{ id: provider, display_name: name, relay }}
          settings={settings}
          patch={patchSettings}
        />
      )}

      {installed === false && installMode === "terminal" && installState === "installing" && (
        // 进度在终端里，Meowo 看不到；这里说清在等它，并给「不等了」的出口。
        <div className="provider-card-body agent-install-waiting" data-testid={"agent-installing-" + provider}>
          <RefreshIcon spinning />
          <span className="agent-install-step">{t.account.installingInTerminal}</span>
          <button
            type="button"
            className="agent-path-gap-btn"
            data-testid={"agent-install-cancel-" + provider}
            onClick={onCancelInstall}
          >
            {t.account.stopWaiting}
          </button>
        </div>
      )}

      {/* 安装/更新失败就地报错（无 toast 纪律）：未安装时是「安装」失败，已安装时是「更新」失败，
          同一呈现。更新入口在版本行里，失败后按钮回落可重试，错误原因必须有处可看。 */}
      {showAgent && installState === "error" && (
        <div className="provider-card-body agent-install-error" data-testid={"agent-install-error-" + provider}>
          {/* 有后端诊断（被 CF 拦、取不到脚本）就显示它；否则脚本跑失败了，给通用文案 + 日志路径。 */}
          {installMsg ?? (installMode === "terminal" ? t.account.installNotDetected(name) : t.account.installFailed)}
          {installLog && (
            <div className="agent-install-log" data-testid={"agent-install-log-" + provider}>
              {/* 可点按钮打开日志（S-8：纯文本路径没法点）；完整路径进 tooltip。 */}
              <button
                type="button"
                className="agent-path-gap-btn"
                data-testid={"agent-open-log-" + provider}
                data-tip={installLog}
                onClick={openLog}
              >
                {t.account.installLogOpen}
              </button>
              {logOpenMsg && <span className="agent-path-gap-text">{logOpenMsg}</span>}
            </div>
          )}
        </div>
      )}

      {/* 装好了却不在 PATH 上：终端里敲不出来。
          **刻意低调**：对多数人这是背景噪音（装完就在 PATH 上），横一条长提示喧宾夺主。
          正文只留一句「为什么该点」，完整路径与后果进 tooltip；按钮做成文字链接的样子。 */}
      {showAgent && isInstalled && pathGapDir && (
        <div
          className="provider-card-body agent-path-gap"
          data-testid={"agent-path-gap-" + provider}
          data-tip={t.account.pathGapDetail(pathGapDir)}
        >
          <span className="agent-path-gap-text">{t.account.pathGap}</span>
          <button
            type="button"
            className="agent-path-gap-btn"
            data-testid={"agent-add-path-" + provider}
            {...busyProps(addingPath, addPath)}
          >
            {addingPath ? t.account.addingToPath : t.account.addToPath}
          </button>
        </div>
      )}

      {showAgent && isInstalled && mcpConfigUnreadable && <McpConfigUnreadableNote provider={provider} path={mcpConfigUnreadable} />}

      {showAgent && pathMsg && (
        <div className="provider-card-body agent-path-msg" data-testid={"agent-path-msg-" + provider}>
          {pathMsg}
        </div>
      )}

      {showAccount && loginMsg && (
        <div className="provider-card-body agent-install-error" data-testid={"agent-login-error-" + provider}>
          {loginMsg}
        </div>
      )}

      {showAccount && logoutMsg && (
        <div className={"provider-card-body " + (logoutOk ? "agent-path-msg" : "agent-install-error")} data-testid={"agent-logout-error-" + provider}>
          {logoutMsg}
        </div>
      )}

      {showAgent && repairMsg && (
        <div className="provider-card-body agent-install-error" data-testid={"agent-repair-failed-" + provider}>
          {repairMsg}
        </div>
      )}


      {/* API 账号没有官方额度：换成按会话日志统计的 token 用量。 */}
      {showAccount && !relayEnabled && tokenProfile && (
        <ApiTokenUsage
          provider={provider}
          profile={tokenProfile.id}
          title={t.account.usageFor(tokenProfile.label)}
          scopeTip={<InfoTip tip={t.account.tokenScopeTip} />}
          agentName={name}
        />
      )}
      {showAccount && ((isLoggedIn && !apiActive) || viewingProfile) && !relayEnabled && !tokenProfile && (
        <div className="provider-usage">
          <div className="usage-bar-head">
            <span className="usage-card-title">{viewingProfile ? t.account.usageFor(profileLabel(viewingProfile, t)) : t.account.quota}</span>
            {/* 数据时刻：没有它，开着设置页越久显示的越陈旧且毫无提示——用户判断
                「要不要现在跑大任务」依据的可能是十几分钟前的额度。 */}
            {shownUpdatedAt != null && (
              <span className="usage-updated">
                {fmtUpdatedAt(shownUpdatedAt, t)}
              </span>
            )}
            <button className="icon-btn" data-tip={t.account.refresh} aria-label={t.account.refresh} disabled={shownErr?.kind === "unsupported" || (!viewingProfile && !(payload?.usage_supported ?? false) && !shownUsage)} {...busyProps(shownRefreshing, () => viewingProfile ? loadProfileUsage(viewingProfile) : onRefresh())}>
              <RefreshIcon spinning={shownRefreshing} />
            </button>
          </div>
          {shownUsage ? (
            <>
              {shownUsage.lanes.map((lane, i) => (
                <UsageBar key={`${lane.kind}-${i}`} lane={lane} label={laneLabel(lane, t)} />
              ))}
              {shownUsage.note && <div className="usage-extra">{renderNote(shownUsage.note, t)}</div>}
              {/* 失败时保留上次的数字，并说清为什么没更新（照 Orca：出错保留旧数据）。 */}
              {shownErr && shownErr.kind !== "unsupported" && (
                // 原因不明时沿用原来那句「刷新失败，显示缓存值」；认得出原因才换成具体说法。
                <div className="usage-stale">{shownErr.kind === "unknown" ? t.account.refreshFailed : `${usageFailureText(shownErr, t, name)}。${t.account.usageStale}`}</div>
              )}
            </>
          ) : (!viewingProfile && !(payload?.usage_supported ?? false)) || shownErr?.kind === "unsupported" ? (
            <div className="usage-stale">{viewingProfile?.api ? t.account.apiNoQuota : t.account.usageUnsupported}</div>
          ) : shownErr ? (
            <div className="usage-stale">{usageFailureText(shownErr, t, name)}</div>
          ) : (
            <div className="usage-stale">{t.account.loading}</div>
          )}
          {/* 贴纸始终展示 active 账号；查看其他账号时不让开关误导成「贴这个账号」。 */}
          {!viewingProfile && (
            <div className="usage-sticker-row">
              <span className="usage-sticker-label">{t.settings.showQuotaOnSticker}</span>
              <Switch checked={inQuota} onChange={onToggleQuota} label={t.settings.showQuotaOnSticker} />
            </div>
          )}
        </div>
      )}

      {/* 能力如实告知：上下文占用不支持时明写「不支持」，不留空白让用户以为是 bug。
          只在已装时显示——没装谈不上能力。 */}
      {showAgent && isInstalled && !supportsContext && (
        <div className="provider-cap-note" data-testid={"agent-context-unsupported-" + provider}>
          <Icon glyph={icInfo} size={12} className="provider-cap-note-ico" />
          <span>{t.account.contextUnsupported}</span>
        </div>
      )}
      {/* 状态上报（Claude 兼容家族）：关 = 摘掉 Meowo 写的 hook，启动也不再接。后端先改、成功后再同步本地设置。 */}
      {showAgent && isInstalled && hookToggle && (
        <div className="provider-chat-ui-row" data-testid={"agent-hook-toggle-" + provider}>
          <div className="provider-chat-ui-text">
            <span className="usage-sticker-label">{t.account.hookReport}</span>
            <span className="provider-chat-ui-hint">{hookErr ? t.account.hookReportFailed + hookErr : t.account.hookReportHint}</span>
          </div>
          <Switch
            checked={!(settings?.hooks_off ?? []).includes(provider)}
            onChange={() => {
              const off = settings?.hooks_off ?? [];
              const enable = off.includes(provider);
              setHookErr("");
              setRepairMsg(null);
              setAgentHooks(provider, enable)
                .then(() => patchSettings({ hooks_off: enable ? off.filter((id) => id !== provider) : [...off, provider] }))
                // 接线状态随之变了：重查一次，否则开了之后「修复连接」还挂着旧的「未接」。
                .then(() => checkProviderHooks(provider).then(setHooksStatus))
                .catch((error) => setHookErr(formatBackendError(error, t.locale)));
            }}
            label={t.account.hookReport}
          />
        </div>
      )}
      {/* 这家用对话打开（关 = CLI）：声明了结构化协议的 agent 才有。没单独改过时跟全局默认，只影响之后新建的会话。 */}
      {showAgent && isInstalled && supportsChatUi && !embedded && (
        <div className="provider-chat-ui-row" data-testid={"agent-chat-ui-" + provider}>
          <div className="provider-chat-ui-text">
            <span className="usage-sticker-label">{t.account.chatUi}</span>
            <span className="provider-chat-ui-hint">{t.account.chatUiHint}</span>
          </div>
          <Switch
            checked={agentSurface(settings, provider, true) === "chat"}
            onChange={() => {
              const next = agentSurface(settings, provider, true) === "chat" ? "terminal" : "chat";
              void patchSettings({ agent_ui: withAgentSurface(settings, provider, next) });
            }}
            label={t.account.chatUi}
          />
        </div>
      )}


    </div>
    {/* 多账号：已装且支持（登录账号或 API 账号）时才给。两样都不支持的连列表都不显示——
        列一个孤零零的「默认账号」除了占地方没有任何信息。
        中转模式下也不给：账号列表管的是官方登录身份，中转与之互斥，列出来只会误导。 */}
    {showAccount && listsProfiles && (
      <ProfileList
        provider={provider}
        agentName={name}
        highlightLogin={justInstalled}
        movesSessionsAcrossAccounts={movesSessionsAcrossAccounts}
        profileShares={profileShares}
        switchRunning={settings?.profile_switch_running ?? "ask"}
        onSwitchRunningChange={(v) => void patchSettings({ profile_switch_running: v })}
        // 看「任一账号能查」：当前账号要重新登录时状态条仍在轮询其余账号，开关不能消失（真实账号实拍 2026-11-28）。
        usagePolling={(payload?.usage_supported_any ?? payload?.usage_supported) ? !(settings?.usage_polling_disabled ?? []).includes(provider) : null}
        onUsagePollingChange={(on) => {
          const rest = (settings?.usage_polling_disabled ?? []).filter((p) => p !== provider);
          void patchSettings({ usage_polling_disabled: on ? rest : [...rest, provider] });
        }}
        onChanged={profilesChanged}
        viewingProfile={viewingProfile}
        onViewUsage={viewProfile}
        loginState={loginState}
        onStartLogin={onStartLogin}
        onCancelLogin={onCancelLogin}
        apiRelay={supportsApiProfiles ? relay ?? null : null}
        apiModelOptional={apiModelOptional}
        loginProfiles={supportsProfiles}
        supportsLogin={supportsLogin}
      />
    )}
    </>
  );
}

/** 顶部模型切换记住上次选择的 localStorage 键。 */
const SELECTED_AGENT_KEY = SETTINGS_AGENT_KEY;
/** 「可以安装」默认露出的家数，其余折叠。 */
const MISSING_PREVIEW = 7;

/** Agent 页的两段：账号与用量 / 扩展。共用顶部同一个 Agent 选择器（设置页精简 2026-11-19）。 */
export type AgentView = "account" | "extensions";

export function AccountSection({ view = "account", onViewChange, showAll = false, mode = "agents", focus = null, onOpenAccounts, onOpenAgents }: {
  /** agents：Agent 页（装、更新、打开方式、状态上报、扩展）；accounts：账号页（登录、中转、配额、多账号）。 */
  mode?: "agents" | "accounts";
  /** 别的页要求定位到某一家（nonce 变了就滚过去；agent 页还会展开它）。 */
  focus?: { id: string; nonce: number } | null;
  /** Agent 页某一行的「账号 › 管理」：跳到账号页的这一家。 */
  onOpenAccounts?: (id: string) => void;
  /** 账号页某一家的「Agent 设置」：跳回 Agent 页并展开它。 */
  onOpenAgents?: (id: string) => void;
  view?: AgentView;
  /// 给了才画分段控件（设置窗的 Agent 页）；单独渲染账号卡（测试、旧用法）时不画。
  onViewChange?: (view: AgentView) => void;
  /// 设置搜索时两段都渲染：折在另一段里的行搜不到就等于没有。
  showAll?: boolean;
} = {}) {
  const t = useT();
  // 读取/写入应用设置（用于贴纸配额开关）。patchError 与其它分区同款：保存被拒时
  // 开关会被回读弹回去，必须有一行说明（S-3）。
  const [settings, patchSettings, patchError, clearPatchError] = useSettingsState();
  // 顶部下拉选中的 agent id。模型一多，全部竖排要滚半天——改为一次只看一张卡。
  // 记进 localStorage，跨次打开设置页仍停在上次那个。
  // 别处（对话页「去安装」）指定了某一家：名单出来后把那一行滚进视野。本页点行展开不滚。
  const scrollPending = useRef(true);
  const [selectedAgent, setSelectedAgent] = useState<string | null>(() => {
    try { return localStorage.getItem(SELECTED_AGENT_KEY); } catch { return null; }
  });
  const pickAgent = (id: string) => {
    setSelectedAgent(id);
    try { localStorage.setItem(SELECTED_AGENT_KEY, id); } catch { /* 隐私模式禁写：仅失去记忆，不影响切换 */ }
  };
  // 另一页要求定位到某一家：Agent 页展开它，两页都滚过去。放在 effect 里：渲染期改状态在
  // 开发版 StrictMode 双渲染下会丢（ref 先记成已处理，状态更新被丢掉）。
  useEffect(() => {
    if (!focus) return;
    if (mode === "agents") pickAgent(focus.id);
    const anchor = (mode === "accounts" ? "settings-account-" : "settings-agent-") + focus.id;
    const timer = window.setTimeout(() => document.getElementById(anchor)?.scrollIntoView?.({ block: "start" }), 0);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- 只认 nonce 变化，pickAgent 每次渲染新建
  }, [focus?.nonce]);
  // 别的窗口（对话页「去安装」）经 openAgentSettings 指定 agent 时，设置窗若已开着只会被聚焦：
  // 跟着 storage 事件切过去（只有别的窗口写才触发，本窗 pickAgent 不会自触发）。
  useEffect(() => {
    const onStorage = (event: StorageEvent) => {
      if (event.key === SELECTED_AGENT_KEY && event.newValue) {
        setSelectedAgent(event.newValue);
        scrollPending.current = true;
      }
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, []);
  const [payloads, setPayloads] = useState<ProviderAccountPayload[]>([]);
  // usageMap: provider key → 最新 ProviderUsage（缓存先填，联网值覆盖）
  const [usageMap, setUsageMap] = useState<Record<string, ProviderUsage>>({});
  const [refreshingSet, setRefreshingSet] = useState<Set<string>>(new Set());
  // errMap: provider key → 错误类型（unsupported/error/null）
  const [errMap, setErrMap] = useState<Record<string, UsageFailure | null>>({});
  // agents: 后端下发的 agent 名单（含展示名与安装态）。前端不再自己维护这份名单。
  // 初值 null = 检测中：首帧不判定任何一张卡为未安装，避免 listAgents() resolve 前误闪「未安装 + 安装按钮」。
  const [agents, setAgents] = useState<AgentDescriptor[] | null>(null);
  // 首次名单查询失败标记：null + 失败曾直接渲染整页空白，分不清「没装任何 agent」和「坏了」。
  const [agentsError, setAgentsError] = useState(false);
  // 账号数据（getAccounts）首读失败标记：失败曾静默，已登录会显示成「未登录」。
  const [accountsError, setAccountsError] = useState(false);
  const [recheckingAll, setRecheckingAll] = useState(false);
  const [showAllMissing, setShowAllMissing] = useState(false);
  // 展开行里改了新会话默认值：行上的权限徽章跟着重算（值存在 localStorage，不在 React 状态里）。
  const [, setLaunchTick] = useState(0);
  const installed = agents === null ? null : new Set(agents.filter((a) => a.installed).map((a) => a.id));
  // provider → 版本/更新探测结果。探测失败静默降级为空：版本与更新入口整块不出现，
  // 不红字、不显示任何错误——版本探测是锦上添花，不该打扰账号页主流程。
  const [updateMap, setUpdateMap] = useState<Record<string, AgentUpdateInfo>>({});
  // 两段式：先本机版本（纯本地，亚秒）后联网。联网要等各 agent 的远端源，版本行曾因此迟迟不出现。
  // 串行而非并发：后者会让两条命令同时对同一 CLI 起 `--version`；串行时第二段直接命中后端版本缓存。
  const refreshAgentUpdates = () => {
    installedAgentVersions()
      .then((list) => {
        // 只补本机版本、不覆盖已有的联网结果：窗口聚焦重查时，更新入口不该先闪没再回来。
        // 在 prev 上叠加而非重建：本段返回空表（后端 spawn_blocking 出错会吞成 []）时不能清空
        // 已有结果；已卸载 agent 的残留由随后的联网结果整表替换清掉（PR #74 review）。
        setUpdateMap((prev) => {
          const next: Record<string, AgentUpdateInfo> = { ...prev };
          list.forEach((info) => {
            const old = prev[info.provider];
            next[info.provider] = old ? { ...old, installed_version: info.installed_version } : info;
          });
          return next;
        });
      })
      .catch(() => {})
      .then(() => checkAgentUpdates())
      .then((list) => {
        const next: Record<string, AgentUpdateInfo> = {};
        list.forEach((info) => { next[info.provider] = info; });
        setUpdateMap(next);
      })
      .catch(() => {});
  };
  // 重查 agent 名单（安装态会变）。挂载、窗口聚焦、后台安装成功各处复用。
  // 名单到手后一并刷新版本/更新探测（后端有 10 分钟缓存，聚焦高频不会扇出；
  // 后端在安装成功后失效版本缓存，install-done 走到这里正好拿到新值）。
  // 用 listAllAgents：下拉要列出没装的基础档，给它们安装入口。
  const refreshInstalled = (): Promise<void> =>
    listAllAgents()
      .then((list) => {
        setAgents(list);
        setAgentsError(false);
        refreshAgentUpdates();
      })
      .catch(() => setAgentsError(true));
  useEffect(() => { void refreshInstalled(); }, []);
  // 窗口聚焦：重查安装态 + 账号态。用户常在外部终端完成登录后切回来——此前只查安装态，
  // 登录超时文案指向的「刷新」按钮在未登录态根本不渲染，登录完成只有重开设置窗才被看见。
  // 只回填缓存、不逐 provider 联网刷配额（那是挂载/登录成功时的事，聚焦高频不该扇出网络请求）。
  useEffect(() => {
    const onFocus = () => {
      refreshInstalled();
      getAccounts()
        .then((ps) => {
          setAccountsError(false); // 聚焦重试成功即撤掉加载失败横幅
          setPayloads(ps);
          setUsageMap((m) => {
            const next = { ...m };
            ps.forEach((p) => { if (p.usage && !next[p.provider]) next[p.provider] = p.usage; });
            return next;
          });
        })
        .catch(() => {});
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, []);

  // 切换某 provider 在贴纸配额列表中的开关状态
  const toggleQuotaProvider = (provider: string) => {
    if (!settings) return;
    const list = settings.sticker_quota_providers ?? [];
    const next = list.includes(provider)
      ? list.filter((p) => p !== provider)
      : [...list, provider];
    patchSettings({ sticker_quota_providers: next });
  };

  // provider → 最近一次联网刷新成功的时刻（本次会话内）。缓存预填不算——它的年龄未知。
  const [usageRefreshedAt, setUsageRefreshedAt] = useState<Record<string, number>>({});
  const doRefresh = (provider: string) => {
    setRefreshingSet((s) => new Set([...s, provider]));
    setErrMap((m) => ({ ...m, [provider]: null }));
    const startedAt = Date.now();
    refreshUsage(provider)
      .then((u) => {
        setUsageMap((m) => ({ ...m, [provider]: u }));
        setUsageRefreshedAt((m) => ({ ...m, [provider]: Date.now() }));
      })
      .catch((e) => {
        setErrMap((m) => ({ ...m, [provider]: usageFailure(e) }));
      })
      .finally(() => {
        // 最短转 500ms：本地(codex)/缓存(60s 内)刷新近乎瞬时，否则 spinner 一闪即逝、看不见动画。
        const wait = Math.max(0, 500 - (Date.now() - startedAt));
        setTimeout(() => {
          setRefreshingSet((s) => { const n = new Set(s); n.delete(provider); return n; });
        }, wait);
      });
  };

  // 这家换了账号（手机远程或别的窗口切的）：后端已清掉它的用量缓存。先丢掉页面里属于旧账号的
  // 额度、刷新时刻和错误，再按新快照重取——聚焦回填只补空位，不处理就一直顶着旧账号的数字
  // （独立审查 2026-11-15）。只动这一家，不像 loadAccounts 那样扇出全部 provider 联网。
  useTauriEvent<string>(ACTIVE_PROFILE_CHANGED, ({ payload: provider }) => {
    const drop = <T,>(m: Record<string, T>) => {
      if (!(provider in m)) return m;
      const next = { ...m };
      delete next[provider];
      return next;
    };
    setUsageMap(drop);
    setUsageRefreshedAt(drop);
    setErrMap(drop);
    getAccounts()
      .then((ps) => {
        setAccountsError(false);
        setPayloads(ps);
        const row = ps.find((p) => p.provider === provider);
        if (row?.usage) setUsageMap((m) => ({ ...m, [provider]: row.usage! }));
        if (row && row.account != null && row.usage_supported && !row.relay_enabled) doRefresh(provider);
      })
      .catch(() => setAccountsError(true));
  });

  // 先从 getAccounts 拿缓存数据快速渲染，再对每个 usage_supported provider 联网刷新。
  // 挂载时与登录成功后各调一次（登录成功前该 provider 的 account 为 null，卡片显示「未登录」）。
  const loadAccounts = () => {
    getAccounts()
      .then((ps) => {
        setAccountsError(false);
        setPayloads(ps);
        // 用缓存 usage 预填
        const initial: Record<string, ProviderUsage> = {};
        ps.forEach((p) => { if (p.usage) initial[p.provider] = p.usage; });
        setUsageMap(initial);
        // 对支持用量的 provider 发起联网刷新。过滤与贴纸对齐（Sticker.tsx 同款）：
        // 未登录/走中转的 provider 发请求纯属浪费，还会把失败写进 errMap 误报。
        ps.filter((p) => p.account != null && p.usage_supported && !p.relay_enabled)
          .forEach((p) => doRefresh(p.provider));
      })
      // 失败不能静默：缓存 payloads 为空时卡片会把已登录显示成「未登录」。
      .catch(() => setAccountsError(true));
  };
  // 挂在 AccountSection 而不是 keyed ProviderCard 内：切换下拉项不会遗失仍在后端等待的 operationId。
  const loginOperations = useLoginOperations((event) => {
    if (event.outcome === "success") loadAccounts();
  });
  // 安装状态同理挂页面级：安装动辄一两分钟，切换下拉不能丢转圈态/失败原因（登录早修过同一坑）。
  const installOperations = useInstallOperations((event) => {
    if (event.ok) refreshInstalled();
  });
  useEffect(() => { loadAccounts(); }, []);
  // 配额自动刷新：与贴纸同节奏（5 分钟）。设置页开着不动时数据不再越放越陈旧。
  // 过滤条件与贴纸对齐：已登录 + 支持用量 + 未走中转（未登录/中转发请求纯属浪费还写 errMap）。
  const payloadsRef = useRef(payloads);
  payloadsRef.current = payloads;
  useEffect(() => {
    const id = window.setInterval(() => {
      payloadsRef.current
        .filter((p) => p.account != null && p.usage_supported && !p.relay_enabled)
        .forEach((p) => doRefresh(p.provider));
    }, 5 * 60_000);
    return () => window.clearInterval(id);
    // doRefresh 每次渲染新建但只用稳定 setter，按挂载一次即可。
    // eslint-disable-next-line react-hooks/exhaustive-deps -- doRefresh 每次渲染新建但只用稳定 setter，挂载一次即可
  }, []);

  // 三态区分（曾一律 return null 整页空白）：检测中给文案占位；失败给重试；
  // 名单真空（registry 恒非空，纯保底）给空态说明。
  if (agents === null) {
    return agentsError ? (
      <div className="sec-hint" role="alert">
        {t.account.agentsLoadFailed}
        <button type="button" className="provider-card-action" style={{ marginLeft: 8 }} onClick={() => void refreshInstalled()}>
          {t.sticker.retry}
        </button>
      </div>
    ) : (
      <div className="sec-hint">{t.newSession.detectingAgents}</div>
    );
  }
  const rawList = agents;
  if (rawList.length === 0) return <div className="sec-hint">{t.newSession.noAgents}</div>;

  // 名单分两组：已装的在上，没装的在下。分区而非 sort：同组内保持后端注册顺序。
  const installedList = rawList.filter((a) => a.installed);
  const missingList = rawList.filter((a) => !a.installed);

  // 展开的那一家：记住的优先；从没选过（null）时展开首个已装的；收起全部时记成空串。
  const expanded =
    selectedAgent === null
      ? installedList[0]?.id ?? ""
      : rawList.some((a) => a.id === selectedAgent) ? selectedAgent : "";
  const toggleRow = (id: string) => pickAgent(expanded === id ? "" : id);
  // 账号页：别处（对话里的 `/usage`）指定了某一家，名单出来后滚到它，只滚这一次。
  if (mode === "accounts" && payloads.length > 0) {
    let target: string | null = null;
    try {
      target = localStorage.getItem(SETTINGS_ACCOUNTS_FOCUS_KEY);
      if (target) localStorage.removeItem(SETTINGS_ACCOUNTS_FOCUS_KEY);
    } catch { /* 隐私模式禁写：不滚 */ }
    if (target) window.setTimeout(() => document.getElementById("settings-account-" + target)?.scrollIntoView?.({ block: "start" }), 0);
  }
  if (mode === "agents" && scrollPending.current && expanded) {
    scrollPending.current = false;
    const target = expanded;
    // 等这一帧渲染完再滚到视野中间；默认展开的首家本来就在顶上，滚了也不动。
    window.setTimeout(() => document.getElementById("settings-agent-" + target)?.scrollIntoView?.({ block: "center" }), 0);
  }
  // 「可以安装」默认只露前几家；被跳转定位到的那家在折叠区里时自动展开全部。
  const missingFolded = !showAll && !showAllMissing && missingList.length > MISSING_PREVIEW
    && !missingList.slice(MISSING_PREVIEW).some((a) => a.id === expanded);
  const missingShown = missingFolded ? missingList.slice(0, MISSING_PREVIEW) : missingList;

  const cardFor = (cur: AgentDescriptor, part: "agent" | "account" = "agent", headExtra?: ReactNode) => (
    <ProviderCard
      key={cur.id}
      embedded={part === "agent"}
      part={part}
      headExtra={headExtra}
      onGoLogin={part === "agent" && onOpenAccounts ? () => onOpenAccounts(cur.id) : undefined}
      provider={cur.id}
      name={cur.display_name}
      installed={installed === null ? null : installed.has(cur.id)}
      supportsAccount={cur.supports_account}
      supportsLogin={cur.supports_login}
      supportsLogout={cur.supports_logout}
      supportsApiKeyLogin={cur.supports_api_key_login ?? false}
      supportsProfiles={cur.supports_profiles}
      supportsApiProfiles={cur.supports_api_profiles ?? false}
      apiModelOptional={cur.api_model_optional ?? false}
      movesSessionsAcrossAccounts={cur.moves_sessions_across_accounts ?? false}
      profileShares={cur.profile_shares ?? []}
      supportsContext={cur.supports_context ?? true}
      supportsChatUi={cur.supports_chat_ui ?? false}
      hookToggle={cur.hook_toggle ?? false}
      relay={cur.relay}
      payload={payloads.find((x) => x.provider === cur.id) ?? null}
      usage={usageMap[cur.id] ?? null}
      err={errMap[cur.id] ?? null}
      onRefresh={() => doRefresh(cur.id)}
      installOp={installOperations.states.get(cur.id)}
      // 从「可以安装」点安装时顺手记住这一家：装好移到已安装组后就是展开的，接着登录。
      onStartInstall={() => { if (!cur.installed) pickAgent(cur.id); installOperations.start(cur.id); }}
      onCancelInstall={() => installOperations.cancel(cur.id)}
      installMode={cur.install_mode}
      homepage={cur.homepage}
      onRecheck={() => recheckAgents().catch(() => {}).then(refreshInstalled)}
      onLoggedIn={loadAccounts}
      loginState={loginOperations.states.get(cur.id)}
      onStartLogin={(profile) => loginOperations.start(cur.id, { profile })}
      onCancelLogin={() => loginOperations.cancel(cur.id)}
      refreshing={refreshingSet.has(cur.id)}
      settings={settings}
      patchSettings={patchSettings}
      onToggleQuota={() => toggleQuotaProvider(cur.id)}
      usageRefreshedAt={usageRefreshedAt[cur.id] ?? null}
      updateInfo={updateMap[cur.id] ?? null}
      mcpConfigUnreadable={cur.mcp_config_unreadable ?? null}
    />
  );

  // 扩展子页：从某一行的「扩展 › 查看」推进来，顶上给「全部 Agent」返回。
  const extAgent = rawList.find((a) => a.id === expanded) ?? installedList[0] ?? rawList[0];
  if (onViewChange && !showAll && view === "extensions") {
    return (
      <>
        <div className="agent-subpage-head">
          <button type="button" className="agent-back" data-testid="agent-ext-back" onClick={() => onViewChange("account")}>
            <ChevronIcon dir="left" />
            {t.account.rosterBack}
          </button>
          <span className="agent-subpage-title">
            <span className="agent-row-icon"><AgentAppIcon provider={extAgent.id} /></span>
            {extAgent.display_name}
            <span className="agent-subpage-sub">{t.account.rosterExtensions}</span>
          </span>
        </div>
        <ExtensionsSection agent={extAgent.id} />
      </>
    );
  }

  if (mode === "accounts") {
    // 只列已装、而且有账号概念或能走中转的；不用登录的几家在这里没东西可管。
    const withAccounts = installedList.filter((a) => a.supports_account || !!a.relay);
    return (
      <>
        {accountsError && (
          <div className="sec-hint proxy-err" role="alert">
            {t.account.accountsLoadFailed}
            <button type="button" className="provider-card-action" style={{ marginLeft: 8 }} onClick={loadAccounts}>
              {t.sticker.retry}
            </button>
          </div>
        )}
        {withAccounts.length === 0 && <div className="sec-hint">{t.account.accountsPageEmpty}</div>}
        <div className="account-page-list">
          {withAccounts.map((a) => (
            <div key={a.id} id={"settings-account-" + a.id} className="account-page-item" data-testid={"account-group-" + a.id}>
              {cardFor(a, "account", onOpenAgents && (
                <button type="button" className="agent-row-link" data-testid={"account-agent-open-" + a.id} onClick={() => onOpenAgents(a.id)}>
                  {t.account.accountsAgentLink}
                  <ChevronIcon dir="right" />
                </button>
              ))}
            </div>
          ))}
        </div>
        <SettingsError preformatted error={patchError} onDismiss={clearPatchError} />
      </>
    );
  }

  // 重新检测：挂在第一组的组头。照官网装完、终端里装完没被认出来，都点它。
  const recheckAll = (
    <button
      type="button"
      className="agent-row-link"
      data-tip={t.account.rosterRecheckTip}
      data-testid="agent-recheck-all"
      {...busyProps(recheckingAll, () => {
        setRecheckingAll(true);
        void recheckAgents().catch(() => {}).then(refreshInstalled).finally(() => setRecheckingAll(false));
      })}
    >
      <RefreshIcon spinning={recheckingAll} />
      {t.account.rosterRecheck}
    </button>
  );
  const defaultAgent = settings?.default_agent ?? null;
  const rowFor = (a: AgentDescriptor) => {
    const open = showAll || expanded === a.id;
    const info = updateMap[a.id] ?? null;
    // 副标题只写 agent 本身：版本，状态上报关着时注明。账号在账号页。
    const version = info?.installed_version ? "v" + displayVersion(info.installed_version) : null;
    const hooksOff = (a.hook_toggle ?? false) && (settings?.hooks_off ?? []).includes(a.id);
    const hasAccount = a.supports_account || !!a.relay;
    const perm = permissionBadge(a, t);
    const updating = installOperations.states.get(a.id)?.phase === "installing";
    const chatTooOld = a.supports_chat_ui && !chatVersionOk(a.chat_ui_min_version, info?.installed_version);
    const menuItems = [
      ...(defaultAgent !== a.id ? [{ key: "default", label: t.account.rosterSetDefault, onSelect: () => void patchSettings({ default_agent: a.id }) }] : []),
      { key: "updates", label: t.account.rosterCheckUpdates, onSelect: refreshAgentUpdates },
      ...(a.homepage ? [{ key: "docs", label: t.account.rosterDocs, onSelect: () => void openLink(a.homepage!).catch(() => {}) }] : []),
    ];
    return (
      // .row-card：设置搜索按卡片判命中（名字命中整行保留）。名单里的行去掉卡片外观，见 .agent-row。
      <div key={a.id} id={"settings-agent-" + a.id} className={"row-card agent-row" + (open ? " is-open" : "")} data-testid={"agent-row-" + a.id}>
        <div
          className="agent-row-main"
          role="button"
          tabIndex={0}
          aria-expanded={open}
          onClick={() => toggleRow(a.id)}
          onKeyDown={(e) => {
            if (e.target !== e.currentTarget) return;
            if (e.key === "Enter" || e.key === " ") { e.preventDefault(); toggleRow(a.id); }
          }}
        >
          <span className="agent-row-icon"><AgentAppIcon provider={a.id} /></span>
          <div className="agent-row-text">
            <div className="agent-row-name">
              <span className="agent-row-title">{a.display_name}</span>
              {defaultAgent === a.id && <span className="provider-badge" data-testid={"agent-default-" + a.id}>{t.account.rosterDefault}</span>}
              {perm && <span className={"provider-badge" + (perm.risky ? " agent-row-risky" : "")} data-testid={"agent-perm-" + a.id}>{perm.label}</span>}
              {info?.update_available && info.latest_version != null && !updating && (
                <span className="provider-badge agent-row-update" data-tip={`${info.installed_version ?? ""} → ${info.latest_version}`}>{t.account.rosterUpdate}</span>
              )}
              {updating && <span className="provider-badge">{t.account.installing}</span>}
            </div>
            {/* 没有版本号时不再补一行「已安装」：它就在「已安装」分组里（2026-12-01 文案删减）。 */}
            {(version || hooksOff) && <div className="agent-row-sub">
              {version && <span data-testid={"agent-version-row-" + a.id}>{version}</span>}
              {/* 版本不够用对话界面：原因写在看得见的地方（不只在悬停里），展开这一行有「更新」。 */}
              {chatTooOld && a.chat_ui_min_version && (
                <span className="agent-row-warn" data-testid={"agent-chat-too-old-" + a.id}>{t.account.rosterChatNeedsVersionShort(a.chat_ui_min_version)}</span>
              )}
              {hooksOff && <span>{t.account.rosterHooksOff}</span>}
            </div>}
          </div>
          {/* 右侧控件各自处理点击，不冒泡成「展开/收起」。 */}
          <div className="agent-row-ctrls" onClick={(e) => e.stopPropagation()} onKeyDown={(e) => e.stopPropagation()}>
            {a.supports_chat_ui && !chatTooOld ? (
              <Segmented
                value={agentSurface(settings, a.id, true)}
                options={[
                  { value: "chat" as const, label: t.account.rosterOpenChat },
                  { value: "terminal" as const, label: t.account.rosterOpenTerminal },
                ]}
                onChange={(v) => void patchSettings({ agent_ui: withAgentSurface(settings, a.id, v) })}
                label={t.account.rosterOpenAs}
              />
            ) : (
              <span
                className="agent-row-seg-slot agent-row-term-only"
                data-tip={
                  a.supports_chat_ui && a.chat_ui_min_version
                    ? t.account.rosterChatNeedsVersion(a.display_name, a.chat_ui_min_version)
                    : t.account.rosterTerminalOnlyHint(a.display_name)
                }
                data-testid={"agent-terminal-only-" + a.id}
              >
                {t.account.rosterTerminalOnly}
              </span>
            )}
            <ActionMenu items={menuItems} label={t.account.rosterMenu} testId={"agent-menu-" + a.id} />
          </div>
          <ChevronIcon dir={open ? "down" : "right"} className="agent-row-chev" />
        </div>
        {open && (
          <div className="agent-row-detail">
            {cardFor(a)}
            <AgentLaunchDefaults agent={a} onChange={() => setLaunchTick((n) => n + 1)} />
            <AgentLaunchCustom agent={a} config={settings?.agent_launch?.[a.id]} />
            {hasAccount && onOpenAccounts && !showAll && (
              <div className="agent-row-line">
                <span className="agent-row-line-label">{t.account.rosterAccounts}</span>
                <button type="button" className="agent-row-link" data-testid={"agent-accounts-open-" + a.id} onClick={() => onOpenAccounts(a.id)}>
                  {t.account.rosterAccountsOpen}
                  <ChevronIcon dir="right" />
                </button>
              </div>
            )}
            {onViewChange && !showAll && (
              <div className="agent-row-line">
                <span className="agent-row-line-label">{t.account.rosterExtensions}<em>{t.account.rosterExtensionsHint}</em></span>
                <button
                  type="button"
                  className="agent-row-link"
                  data-testid={"agent-ext-open-" + a.id}
                  onClick={() => { pickAgent(a.id); onViewChange("extensions"); }}
                >
                  {t.account.rosterExtensionsView}
                  <ChevronIcon dir="right" />
                </button>
              </div>
            )}
          </div>
        )}
      </div>
    );
  };

  return (
    <>
      {/* 账号数据首读失败的细横幅：不替换名单（按缓存/空态照常渲染），只给重试入口。 */}
      {accountsError && (
        <div className="sec-hint proxy-err" role="alert">
          {t.account.accountsLoadFailed}
          <button type="button" className="provider-card-action" style={{ marginLeft: 8 }} onClick={loadAccounts}>
            {t.sticker.retry}
          </button>
        </div>
      )}
      {/* 所有 agent 共用的权限，各行展开后可单独设。 */}
      {/* 新会话默认用对话还是 CLI 打开（做法取自 Orca 设置 › Agents 的「Open as chat or CLI」）。
          改它时，名单里没单独改过的那几家一起变。 */}
      {installedList.length > 0 && (
        <div className="row-card agent-surface-all" data-testid="agent-surface-default"><div className="row">
          <div className="row-text">
            <div className="row-label">{t.account.defaultSurface}</div>
            <div className="row-desc">{t.account.defaultSurfaceHint}</div>
          </div>
          <Segmented
            value={globalSurface(settings)}
            options={[
              { value: "chat" as const, label: t.account.rosterOpenChat },
              { value: "terminal" as const, label: t.account.rosterOpenTerminal },
            ]}
            onChange={(v) => void patchSettings({ agent_default_ui: v })}
            label={t.account.defaultSurface}
          />
        </div></div>
      )}
      {installedList.length > 0 && <AllAgentsPermission onChange={() => setLaunchTick((n) => n + 1)} />}
      {installedList.length > 0 && (
        <section className="agent-group" data-testid="agent-group-installed">
          <div className="agent-group-head">
            <h3 className="agent-group-title">{t.account.rosterInstalled}<span className="agent-group-count">{installedList.length}</span></h3>
            {recheckAll}
          </div>
          <div className="agent-list">{installedList.map(rowFor)}</div>
        </section>
      )}
      {missingList.length > 0 && (
        <section className="agent-group is-available" data-testid="agent-group-available">
          <div className="agent-group-head">
            <h3 className="agent-group-title is-muted">{t.account.rosterAvailable}<span className="agent-group-count">{missingList.length}</span></h3>
            {installedList.length === 0 && recheckAll}
          </div>
          <div className="agent-list">
            {missingShown.map((a) => (
              <div
                key={a.id}
                id={"settings-agent-" + a.id}
                className={"row-card agent-row is-missing" + (expanded === a.id ? " is-target" : "")}
                data-testid={"agent-row-" + a.id}
              >
                {cardFor(a)}
              </div>
            ))}
            {missingFolded && (
              <button type="button" className="agent-show-more" data-testid="agent-show-more" onClick={() => setShowAllMissing(true)}>
                {t.account.rosterShowMore(missingList.length - MISSING_PREVIEW)}
                <ChevronIcon dir="down" />
              </button>
            )}
          </div>
        </section>
      )}
      {showAll && extAgent && <ExtensionsSection agent={extAgent.id} />}
      {/* T-6 兄弟场景（2026-11-12）：此前是手写的红字 + 内联样式 ×，与其余分区的 SettingsError 两套样式。 */}
      <SettingsError preformatted error={patchError} onDismiss={clearPatchError} />
    </>
  );
}

/** 名单里的小箭头（行尾展开、返回、显示更多）。 */
function ChevronIcon({ dir, className }: { dir: "left" | "right" | "down"; className?: string }) {
  const glyph = dir === "left" ? icChevronLeft : dir === "down" ? icChevronDown : icChevronRight;
  return <Icon glyph={glyph} size={14} className={className} />;
}

/// 发图工具没能接上：这家 CLI 的配置文件 Meowo 读不懂（如带注释的 JSONC），不敢改写，就没登记进去。
/// 说清后果（agent 发不了图）、原因与那份文件，给「在文件夹中显示」让用户自己去看、去改。
/// 样式沿用卡片里的安装日志行（小字、文字链接式按钮），只有图标用提醒色，不整条标红：agent 本身照常能用。
function McpConfigUnreadableNote({ provider, path }: { provider: AgentId; path: string }) {
  const t = useT();
  const [msg, setMsg] = useState<string | null>(null);
  const reveal = () => {
    setMsg(null);
    revealTerminalPath("", path).catch((e: unknown) => setMsg(formatBackendError(e, t.locale)));
  };
  return (
    <div className="provider-card-body agent-mcp-unreadable" role="note" data-testid={"agent-mcp-unreadable-" + provider}>
      <div className="agent-mcp-unreadable-head">
        <Icon glyph={icAlert} size={14} />
        <span>{t.account.mcpConfigUnreadable}</span>
      </div>
      <div className="agent-install-log">
        {t.account.mcpConfigUnreadableReason}
        <span className="agent-mcp-unreadable-path">{path}</span>
        {!remoteUi() && (
          <button type="button" className="agent-path-gap-btn" data-testid={"agent-mcp-reveal-" + provider} onClick={reveal}>
            {t.account.mcpConfigReveal}
          </button>
        )}
        {msg && <span className="agent-mcp-unreadable-err">{msg}</span>}
      </div>
    </div>
  );
}
