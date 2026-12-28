import { LAUNCH_OPTS_KEY, LAUNCH_OPTS_V2_KEY, loadAllAgentsTier, withInheritedPermission, withoutInheritedPermission } from "./permissionDefault";
import { useEffect, useRef, useState, type Dispatch, type SetStateAction } from "react";
import {
  type AgentId,
  type AgentDescriptor,
  type HooksStatus,
  newSession,
  recentCwds,
  checkProviderHooks,
  repairProviderHooks,
  getSettings,
  listAgents,
  getAccounts,
  isLoggedIn,
  agentLaunchDefaults,
  agentModelCatalog,
  modelSources,
  type ModelSourceView,
  agentDynamicModeChoices,
  type DynamicModeChoice,
  type LaunchDefaults,
  type ModelCatalogEntry,
  type Settings,
  CHAT_SESSION_MARKER,
  installedAgentVersions,
  setApiProfileModel,
} from "../api";
import { normalizePath, pathKey, unquotePath } from "../paths";
import { useAgentListRefresh } from "../useAgents";
import { useTauriEvent } from "../hooks/useTauriEvent";
import { codexEffortArgs, splitArgs } from "../features/modelMode/launchArgs";
import type { ModelSwitcher, SourcePick } from "../features/modelMode/ModelSources";
import { useSettingsEffect } from "../hooks/useSettings";
import { ACTIVE_PROFILE_CHANGED } from "./island/useIslandUsage";
import { useLoginOperations } from "../hooks/useLoginOperations";
import { useT, repairFailMessage } from "../i18n";
import { formatBackendError } from "../i18n/errors";
import { initialChoice, withModelCatalog } from "./chat/modeChoices";
import { remoteUi } from "../remoteMode";
import { agentSurface, chatVersionOk, type SessionSurface } from "./sessionSurface";
import { clearStoredNewSessionDraft, saveStoredNewSessionDraft, type NewSessionDraft } from "./chat/drafts";

/// 新建会话的表单状态与动作（目录、agent、启动选项、hook / 登录检查、启动）。
/// 对话窗里的新建会话页（chat/NewSessionPage，桌面与手机两种排法）用它；状态与动作抽在这里，
/// 页面只管长相。行为测试见 chat/NewSessionPage.form.test.tsx。


/** 启动选项记忆（provider → {option id → choice id}）。常用「跳过权限确认 / 指定模型」的
 *  用户每开一个会话都要重选两次下拉，且极易忘记而以默认档起会话——恢复路径早有持久化
 *  （会话存档回放），新建路径此前完全没有。localStorage 即可：这是 UI 预填偏好，
 *  未知 id 由后端声明表忽略/落默认，脏数据无害。 */
/// 设置页「会话」里的新建会话默认值读写的也是这一份（对照 Kimi 的「Agent 默认值」）：
/// 两边改的是同一件事，新建时改了会记住，设置里改了下次新建就预选它。
export function loadStoredOpts(): Record<string, Record<string, string>> {
  try {
    const raw = JSON.parse(localStorage.getItem(LAUNCH_OPTS_KEY) ?? "{}");
    return raw && typeof raw === "object" && !Array.isArray(raw) ? migrateStoredOpts(raw) : {};
  } catch {
    return {};
  }
}

/** 2026-12-01 权限栏改了两处，之前记下的选择迁一次：
 *  - Claude 的 `default` 现在是「请求批准」（显式 `--permission-mode default`），原来的 `default`（不带参数、
 *    跟 Claude 自己的配置）改名 `own`。旧记录里的 `default` 去掉，改为跟全局（旧版默认跟随各 Agent 自己的设置）。
 *  - 计划模式从权限栏拆成单独的计划栏（work）：Claude 权限栏的 `plan`、Antigravity 审批栏的 `plan`
 *    挪到计划栏，权限改回跟全局。 */
function migrateStoredOpts(raw: Record<string, Record<string, string>>): Record<string, Record<string, string>> {
  try {
    if (localStorage.getItem(LAUNCH_OPTS_V2_KEY)) return raw;
    // 新建页会先读启动选项，需在写入迁移标记前识别初次安装。
    loadAllAgentsTier();
    localStorage.setItem(LAUNCH_OPTS_V2_KEY, "1");
  } catch {
    return raw;
  }
  let next = raw;
  const move = (agent: string, column: string, from: string, to: Record<string, string>) => {
    if (next[agent]?.[column] !== from) return;
    const opts = { ...next[agent], ...to };
    delete opts[column];
    next = { ...next, [agent]: opts };
  };
  move("claude", "permission", "default", {});
  move("claude", "permission", "plan", { work: "plan" });
  move("antigravity", "approval", "plan", { work: "plan" });
  if (next === raw) return raw;
  try {
    localStorage.setItem(LAUNCH_OPTS_KEY, JSON.stringify(next));
  } catch {
    /* 隐私模式禁写 */
  }
  return next;
}
export function saveStoredOpts(provider: string, opts: Record<string, string>) {
  try {
    localStorage.setItem(LAUNCH_OPTS_KEY, JSON.stringify({ ...loadStoredOpts(), [provider]: opts }));
  } catch {
    /* 隐私模式禁写：只失去记忆 */
  }
}

/** 已保存的启动默认值叠上新建页里改过的栏（null = 这栏清回默认，如模型选回「默认」）。 */
function withOptEdits(saved: Record<string, string>, edits: Record<string, string | null> | undefined): Record<string, string> {
  if (!edits) return saved;
  const next = { ...saved };
  for (const [key, value] of Object.entries(edits)) {
    if (value === null) delete next[key];
    else next[key] = value;
  }
  return next;
}

export function useNewSessionForm(startCwd: string, startProvider: AgentId | null, draft: NewSessionDraft | null = null) {
  const t = useT();
  // 明确带预填的入口优先；普通重开恢复切走前用户亲手选的（草稿只记亲手选的，没选过照旧取最近目录）。
  const [cwd, setCwdState] = useState(startCwd || draft?.cwd || "");
  const [provider, setProviderState] = useState<AgentId>(() => {
    if (startProvider) return startProvider;
    if (draft?.provider) return draft.provider;
    return lastAgent() ?? "";
  });
  // 用户操作入口才记进草稿；最近目录预填、默认 Agent、未装时换人这些自动改动走 *State，不记
  // （PR #287 审查：打开就整份写入，设置里改的默认 Agent / 最近目录下次都不生效）。
  const setCwd = (value: string) => {
    setCwdState(value);
    saveStoredNewSessionDraft({ cwd: value });
  };
  const setProvider = (value: AgentId) => {
    setProviderState(value);
    rememberAgent(value);
    saveStoredNewSessionDraft({ provider: value });
  };
  const [recent, setRecent] = useState<string[]>([]);
  const [hooks, setHooks] = useState<Record<string, HooksStatus>>({});
  const [busy, setBusy] = useState(false);
  // 启动进行到哪一步（N-2，走查 2026-11-12）：原先只有发送钮在转圈，看不出是在启动还是卡住了。null = 没在启动。
  const [phase, setPhase] = useState<"starting" | null>(null);
  // state 要到下一次 render 才更新；同一事件批次里的双击必须用 ref 同步挡住第二次 IPC。
  const launchPendingRef = useRef(false);
  const [repairing, setRepairing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // agents: 后端下发的名单（null = 尚未 resolve）。avail = 其中已安装的那些。
  const [agents, setAgents] = useState<AgentDescriptor[] | null>(null);
  const avail = agents === null ? null : agents.filter((a) => a.installed).map((a) => a.id);
  // 启动选项按 provider 分开：不同 agent 的选项 id 可能撞名（如都叫 approval）但语义不同，
  // 不能串用；切走再切回仍保留各家这次未启动的选择。权限没单独设过时跟全局（permissionDefault.ts）。
  // 只记这次在新建页改过、且与已保存默认值不同的栏，其余每次渲染现读已保存的默认值：设置页改的
  // 启动默认（同一份 LAUNCH_OPTS_KEY）立即生效，启动时也不会把打开那一刻的旧值写回去（PR #287 审查）。
  const [optEdits, setOptEdits] = useState<NewSessionDraft["opts"]>(() => draft?.opts ?? {});
  const optEditsRef = useRef(optEdits);
  const ownOpts = withOptEdits(loadStoredOpts()[provider] ?? {}, optEdits[provider]);
  const setOpts: Dispatch<SetStateAction<Record<string, string>>> = (update) => {
    const saved = loadStoredOpts()[provider] ?? {};
    const before = withOptEdits(saved, optEditsRef.current[provider]);
    const after = typeof update === "function" ? update(before) : update;
    const edits = { ...optEditsRef.current[provider] };
    for (const key of new Set([...Object.keys(before), ...Object.keys(after)])) {
      if (before[key] === after[key]) continue;
      // 改回已保存的默认值就不算改过：之后设置里再改默认，这一栏照样跟着变。
      if (saved[key] === after[key]) delete edits[key];
      else edits[key] = after[key] ?? null;
    }
    const next = { ...optEditsRef.current, [provider]: edits };
    if (Object.keys(edits).length === 0) delete next[provider];
    optEditsRef.current = next;
    setOptEdits(next);
    saveStoredNewSessionDraft({ opts: next });
  };
  // null = 尚未拿到账号（或取不到）→ 不显示未登录提示，避免误闪/误报。
  const [loggedIn, setLoggedIn] = useState<Record<string, boolean> | null>(null);
  // 各 provider 当前活跃账号的展示名（null = 默认账号）。非默认账号活跃时在启动按钮旁提示，
  // 防「切过一次账号就忘了，新会话全写进隔离账号」。
  const [activeProfiles, setActiveProfiles] = useState<Record<string, string | null>>({});
  // relay 启用的 provider → 中转固定的模型。中转的 --model 在 argv 里压轴（terminal.rs），
  // 面板选的模型静默不生效——model 档置灰并注明固定值，不留「选了却没生效」的坑。
  const [relayPins, setRelayPins] = useState<Record<string, string>>({});
  // 钉死的是 API 账号的模型、而中转上还有别的模型：菜单不置灰，选了就改账号的模型。
  const [relaySwitch, setRelaySwitch] = useState<Record<string, { id: string; models: string[] }>>({});
  const [sessionPick, setSessionPick] = useState<{ provider: string; profile: string; model: string }>();
  const selected = sessionPick?.provider === provider && sessionPick.profile === relaySwitch[provider]?.id ? sessionPick : undefined;
  // 用户在设置里关掉了「状态上报」的家族成员：本来就不接 hook，不提示「尚未接入」，也不给修复入口。
  const [hooksOff, setHooksOff] = useState<string[]>([]);
  // 打开方式（对话 / CLI）：默认按设置（这家单独选的 > 全局默认），新建时可以临时改，只管这一次。
  // 换 agent 时清掉临时选的，回到那家的默认（做法取自 Orca 新建选择器的「以对话打开 / 在终端打开」）。
  const [surfaceSettings, setSurfaceSettings] = useState<Pick<Settings, "agent_ui" | "agent_default_ui"> | null>(null);
  // 按 provider 分桶暂存临时打开方式，来回切换 Agent 时不会冲掉各自的选择。
  const [surfacePicks, setSurfacePicks] = useState<Record<string, SessionSurface>>(() =>
    draft?.surfacePick ? { [draft.surfacePick.provider]: draft.surfacePick.surface } : {},
  );
  const [loginTick, setLoginTick] = useState(0);
  const [loginFocusTick, setLoginFocusTick] = useState(0);
  const lastFocusReloadRef = useRef(0);
  const prevCatalogProviderRef = useRef<string>(provider);
  // 本机各家 CLI 的版本：版本不够用对话界面的那家只能 CLI，和设置页同一判定（redteam-1：新建页默认选中「对话」，
  // 建出来却是 CLI，界面上没有原因）。纯本地探测，取不到时按够算（与后端同一规则）。
  const [installedVersions, setInstalledVersions] = useState<Record<string, string | null>>({});
  useEffect(() => {
    let cancelled = false;
    installedAgentVersions()
      .then((list) => { if (!cancelled) setInstalledVersions(Object.fromEntries(list.map((info) => [info.provider, info.installed_version]))); })
      .catch(() => {});
    return () => { cancelled = true; };
  }, []);
  const loginOperations = useLoginOperations((event) => {
    const p = event.provider;
    // 登录成功与否是该 provider 的客观事实，与当前选中谁无关。
    // 取消时后端也会再查一次账号——用户可能已经在终端里登完了，只是嫌等得慢。
    if (event.outcome === "success") {
      setLoggedIn((m) => ({ ...(m ?? {}), [p]: true }));
      setLoginTick((n) => n + 1);
      if (p === provider) setLoginFocusTick((n) => n + 1);
      // 登录后重查 hook 与账号信息，避免状态栏滞留在旧结果。
      checkProviderHooks(p)
        .then((st) => setHooks((h) => ({ ...h, [p]: st })))
        .catch(() => {});
    }
    // 提示只对当前看着的那个 agent 显示，免得用户莫名看到别人的报错。
    if (p !== provider) return;
    setError(event.outcome === "success"
      ? null
      : event.outcome === "cancelled" ? t.newSession.loginCancelled : t.newSession.loginTimeout);
  });

  // agent 名单由后端下发。拿到后再据此查 hooks 接线状态与登录态——前端不再自带一份 agent 列表。
  // 失败时保持 agents=null（未探测），UI 既不显示「未检测到已安装」也不禁用启动。
  const reloadAgents = () => {
    listAgents()
      .then((list) => {
        setAgents(list);
        const installedIds = list.filter((a) => a.installed).map((a) => a.id);
        for (const { id } of list) {
          checkProviderHooks(id)
            .then((st) => setHooks((h) => ({ ...h, [id]: st })))
            .catch(() => {});
        }
        // 登录态：账号能解析出来就算已登录。取不到就保持 null（不提示），宁可不打扰也不误报未登录。
        //
        // 只给**有账号能力**的 agent 记登录态。`getAccounts()` 压根不会返回没声明该能力的 agent
        // （如 antigravity），而「查不到行」≠「未登录」——它是「无账号概念，无从谈起」。
        // 曾经把两者混为一谈：查不到 → isLoggedIn(undefined) → false → 亮出登录入口 → 点下去，
        // 后端 `login_argv()` 却是 None，只能报「拉起登录失败」。留 undefined，needLogin 即为 false。
        Promise.all([getAccounts(), getSettings()])
          .then(([rows, settings]) => {
            // 设置未就绪或失败时优先取首个已装 Agent，避免未装 Claude 的机器也被硬编码替换。
            setProviderState((current) => {
              if (current) return current;
              const preferred = settings?.default_agent;
              if (preferred && installedIds.includes(preferred)) return preferred;
              return installedIds[0] ?? preferred ?? list[0]?.id ?? "";
            });
            const m: Record<string, boolean> = {};
            const ap: Record<string, string | null> = {};
            for (const { id } of list) {
              const row = rows.find((r) => r.provider === id);
              if (row) m[id] = isLoggedIn(row);
              ap[id] = row?.active_profile_name ?? null;
            }
            setLoggedIn(m);
            setActiveProfiles(ap);
            // 钉死的模型由后端按启动时同一条规则给出（全局中转或当前 API 账号），这里不再自己读中转设置。
            const pins: Record<string, string> = {};
            const switchable: Record<string, { id: string; models: string[] }> = {};
            for (const row of rows) {
              if (row.pinned_model) pins[row.provider] = row.pinned_model;
              if (row.api_profile_id && (row.api_models?.length ?? 0) > 1) {
                switchable[row.provider] = { id: row.api_profile_id, models: row.api_models ?? [] };
              }
            }
            setRelayPins(pins);
            setRelaySwitch(switchable);
            setHooksOff(settings.hooks_off ?? []);
            setSurfaceSettings({ agent_ui: settings.agent_ui ?? {}, agent_default_ui: settings.agent_default_ui });
          })
          .catch(() => {
            setProviderState((current) => current || installedIds[0] || list[0]?.id || "");
            setLoggedIn(null);
          });
      })
      .catch(() => {});
  };

  useEffect(() => {
    loadRecent();
    reloadAgents();
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 只在打开新建页时初始化一次；startProvider 与 draft 都是打开时的快照，之后不变
  }, []);
  // 兑现「切回自动更新登录状态」：带节流的窗口聚焦重查，避免高频切窗扇出 IPC。
  useEffect(() => {
    const onFocus = () => {
      const now = Date.now();
      if (now - lastFocusReloadRef.current < 3_000) return;
      lastFocusReloadRef.current = now;
      reloadAgents();
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- reloadAgents 每次渲染新建但只调稳定 setter
  }, []);
  // 「显示外部会话」切换后，最近文件夹的口径跟着变（后端只列 Meowo 会话用过的目录）：开着的新建页当场重拉。
  const [launchConfigs, setLaunchConfigs] = useState<Settings["agent_launch"]>();
  const showExternalRef = useRef<boolean | undefined>(undefined);
  useSettingsEffect((s) => {
    setLaunchConfigs(s.agent_launch);
    const shown = s.show_external_sessions ?? false;
    if (showExternalRef.current !== undefined && showExternalRef.current !== shown) loadRecent();
    showExternalRef.current = shown;
  });

  function loadRecent() {
    // 固定的工作区由后端排在最前、占 limit 的名额：按固定个数放宽，最近用过的仍有 8 个。
    Promise.resolve()
      .then(() => getSettings())
      .catch(() => null)
      .then((s) => recentCwds(8 + (s?.pinned_workspaces?.length ?? 0)))
      .then((list) => {
        // 后端按原始字符串去重；同一目录可能因历史数据斜杠方向不同而重复。
        // 前端 normalize 后再按大小写不敏感（Windows）去重一次。
        const seen = new Set<string>();
        return list
          .map(normalizePath)
          .filter((p) => {
            const key = pathKey(p);
            if (seen.has(key)) return false;
            seen.add(key);
            return true;
          });
      })
      .then((list) => {
        setRecent(list);
        // 无 prefill 时默认选中最近一个目录（保持可改）：从托盘/空态新建时表单原本是
        // 空的，必须先点一次最近项或浏览，而九成场景就是「上次那个目录」。
        // 函数式读当前值：只在用户还没填过时预填，绝不覆盖手动输入。
        if (list.length > 0) setCwdState((current) => current || list[0]);
      })
      .catch(() => {});
  }
  // 装完一个 agent，这里的可选项就该多一个——不必关掉面板重开。
  useAgentListRefresh(reloadAgents);
  // 别处切了账号（手机远程、设置页）：开着的新建页要换上新账号名与登录态，否则会以为
  // 新会话还开在旧账号上（独立审查 2026-11-15）。
  useTauriEvent(ACTIVE_PROFILE_CHANGED, () => reloadAgents());

  // default_agent 若未装，则退到首个已装 agent（avail 加载后校正）。
  // 7T-9：换过这一手此前完全静默——用户从卡片菜单带着 codex 的预填点进来，面板上
  // 选中的却是 claude，没有一个字解释。记下「本来要用谁」，在 Agent 区下说一句。
  const [swappedFrom, setSwappedFrom] = useState<string | null>(null);
  useEffect(() => {
    if (!agents || !provider) return;
    const installed = agents.filter((agent) => agent.installed).map((agent) => agent.id);
    if (installed.includes(provider)) return;
    if (lastAgent() === provider) rememberAgent(null);
    if (!installed.length) return;
    let cancelled = false;
    getSettings().then((settings) => settings?.default_agent).catch(() => null).then((preferred) => {
      if (cancelled) return;
      setSwappedFrom(provider);
      setProviderState(preferred && installed.includes(preferred) ? preferred : installed[0]);
    });
    return () => { cancelled = true; };
  }, [agents, provider]);
  // 只在会话里能切的栏（Codex 协作模式）没有启动参数，新建页不显示。
  // CLI 自己配置里的默认值、模型清单、自定义 agent：打开新建页、换 agent、换目录时现读
  // （leader 2026-11-14：新建页的选项与默认值来自 CLI 当前配置）。
  const [cliDefaults, setCliDefaults] = useState<LaunchDefaults | null>(null);
  const [modelCatalog, setModelCatalog] = useState<ModelCatalogEntry[]>([]);
  // 未打开菜单也要知道有没有别的账号，否则当前账号只有一个固定模型时就没有入口。
  const [sources, setSources] = useState<{ provider: string; cwd: string; rows: ModelSourceView[] }>();
  const [sourcePick, setSourcePick] = useState<SourcePick>();
  const [refresh, setRefresh] = useState(0);
  const chosen = sourcePick?.provider === provider ? sourcePick : undefined;
  const sourceRows = sources?.provider === provider && sources.cwd === cwd ? sources.rows : [];
  const descriptor = agents?.find((a) => a.id === provider);
  const switcher: ModelSwitcher | undefined = descriptor && (chosen || sourceRows.filter((s) => s.current || s.models.length).length > 1)
    ? {
        agents: [descriptor], provider, chosen, catalog: { [provider]: sourceRows },
        pick: (choice) => { setSourcePick(choice); setError(null); },
        refresh: () => setRefresh((n) => n + 1),
      }
    : undefined;
  const [dynamicChoices, setDynamicChoices] = useState<DynamicModeChoice[]>([]);
  // 静态模型栏（claude）按 CLI 现列的清单展开（withModelCatalog），不再只列插件写死的几个别名。
  const launchOptions = (agents?.find((a) => a.id === provider)?.launch_options ?? [])
    .filter((option) => !option.in_session_only)
    .map((option) => withModelCatalog(option, modelCatalog, ownOpts[option.id]));
  const opts = withInheritedPermission(launchOptions, ownOpts);
  const pinned = chosen?.model ?? selected?.model ?? relayPins[provider];
  const configured = cliDefaults?.model || modelCatalog.find((item) => item.is_default)?.id;
  const model = pinned ?? (modelCatalog.some((item) => item.id === opts.model) ? opts.model : configured);
  const entry = (chosen?.models ?? modelCatalog).find((item) => item.id === model);
  const supported = cliDefaults?.reasoning_levels ?? [];
  const levels = entry?.efforts && (entry.relay || entry.efforts.length)
    ? supported.filter((level) => entry.efforts.includes(level))
    : supported;
  // 单次改选随模型和账号走，不能混进记住上次权限等选项的本地存储。
  const [effortPick, setEffortPick] = useState<{
    model?: string;
    provider: string;
    level: string;
    profile?: string | null;
  }>();
  const profile = activeProfiles[provider];
  const effortProfile = chosen ? chosen.source.id : profile;
  const picked = effortPick?.provider === provider
    && effortPick.model === model
    && effortPick.profile === effortProfile
    && levels.includes(effortPick.level)
    ? effortPick.level : undefined;
  const launchArgs = launchConfigs?.[provider]?.args;
  const agentDefault = supported.length && launchArgs ? codexEffortArgs(splitArgs(launchArgs) ?? []).level : "";
  const configuredEffort = agentDefault || cliDefaults?.choices.effort;
  const defaultEffort = [configuredEffort, entry?.default_effort].find((level) => level && levels.includes(level)) ?? "";
  // 账号的默认档可能超出当前模型上限，要把实际显示的回退档也传给 CLI。
  const fallbackEffort = entry?.relay && configuredEffort !== defaultEffort ? defaultEffort : undefined;
  const effort = levels.length ? {
    levels,
    current: picked ?? defaultEffort,
    busy,
    onPick: (level: string) => setEffortPick(level === defaultEffort ? undefined : { model, provider, profile: effortProfile, level }),
  } : undefined;
  const staticModel = launchOptions.some((option) => option.id === "model");
  useEffect(() => {
    if (!descriptor?.installed) return;
    let cancelled = false;
    const timer = window.setTimeout(() => {
      void modelSources(provider, undefined, cwd.trim() ? unquotePath(cwd) : null).then((rows) => {
        if (!cancelled && Array.isArray(rows)) setSources({ provider, cwd, rows });
      }).catch(() => {});
    }, 400);
    return () => { cancelled = true; window.clearTimeout(timer); };
  }, [provider, descriptor, cwd, refresh, loginTick]);
  useEffect(() => {
    let cancelled = false;
    // 同一 provider 仅切换 cwd 时保留旧模型目录占位，避免胶囊闪跳；换 provider 再清空。
    if (prevCatalogProviderRef.current !== provider) {
      prevCatalogProviderRef.current = provider;
      setCliDefaults(null);
      setModelCatalog([]);
      setDynamicChoices([]);
    }
    const dir = cwd.trim() ? unquotePath(cwd) : null;
    // 目录框逐字输入时不每个字起一次进程（opencode agent list 约 1~2 秒）：停手 400ms 再读（做空 L6）。
    const timer = window.setTimeout(() => {
      agentLaunchDefaults(provider, dir).then((value) => { if (!cancelled) setCliDefaults(value); }).catch(() => {});
      agentModelCatalog(provider, undefined, dir).then((value) => { if (!cancelled) setModelCatalog(value); }).catch(() => {});
      agentDynamicModeChoices(provider, dir).then((value) => { if (!cancelled) setDynamicChoices(value); }).catch(() => {});
    }, 400);
    return () => { cancelled = true; window.clearTimeout(timer); };
  }, [provider, cwd, profile, loginTick]);
  // 7T-6：Enter 与「启动」钮此前各判各的——按钮 disabled 含「一个 agent 都没装/还在
  // 检测」，Enter 路径只看目录和 busy，于是在没装 CLI 的机器上回车照样发 newSession，
  // 拿一条后端错误回来。守卫抽出来，两条路径共用。
  const canLaunch = Boolean(cwd.trim()) && !busy && !!avail?.includes(provider);

  /** 启动会话。成功返回 { tempId }（临时负 id；旧后端桌面回 null），失败把原因写进 error、返回 null。
   *  成功后保持 busy：调用方紧接着关面板 / 切去新会话，不给第二次点击留缝。 */
  async function launch(): Promise<{ tempId: number | null } | null> {
    if (!canLaunch || launchPendingRef.current) return null;
    launchPendingRef.current = true;
    setBusy(true);
    setError(null);
    try {
      // 输入框里躺的是用户原样粘的串:资源管理器「复制为路径」带引号,后端按字面
      // 找不到(7T-4)。只剥引号,不动斜杠方向——发给后端的 cwd 保持用户写法。
      const dir = unquotePath(cwd);
      setPhase("starting");
      // 每栏显式回传界面上显示的那一档（含按 CLI 配置预选的）：「每步都问」现在是带参数的明确档，
      // 不回传就会落到声明表的 default，与界面显示的配置默认档不一致（做空 M1）。
      const sent: Record<string, string> = { ...opts };
      for (const option of launchOptions) {
        const shown = initialChoice(option, opts[option.id], cliDefaults, modelCatalog.length > 0);
        const explicitDefault = option.choices.some((choice) => choice.id === option.default && choice.args.length > 0);
        // 显示的就是声明表默认、而默认档本就不带参数时不必回传（等价），其余一律回传。
        if (shown !== option.default || explicitDefault) sent[option.id] = shown;
        else delete sent[option.id];
      }
      // 打开方式随启动选项一起传，键与后端的对话会话标记相同（后端取出后不落进终端会话的启动选择）。
      // 设置还没读回来、用户也没改选时不替用户做主：不传，交给后端按设置定（redteam-1：全局选了 CLI 的人
      // 在设置回来之前点启动，会拿到对话会话）。
      if (surfaceSettings || surfacePicks[provider] !== undefined) sent[CHAT_SESSION_MARKER] = surface;
      // 旧版保存的角色不能替普通会话授权或改变它的启动方式。
      delete sent["meowo.coordinator"];
      delete sent["meowo.coordinatorWrite"];
      delete sent["meowo.coordinatorCodex"];
      // 模型钉死时界面写的是账号的模型，存着的旧选择不能跟着发出去。
      if (chosen) {
        // 只把这次选的账号和模型交给启动命令，不写全局账号或上次使用的模型。
        sent.model = chosen.model;
        delete sent.relay_profile;
      } else if (selected) {
        sent.model = selected.model;
        sent.relay_profile = selected.profile;
      } else if (relayPins[provider] !== undefined) delete sent.model;
      const launchEffort = picked ?? fallbackEffort;
      if (launchEffort) sent.effort = launchEffort;
      else delete sent.effort;
      const tempId = chosen
        ? await newSession(dir, provider, sent, chosen.source)
        : await newSession(dir, provider, sent);
      clearStoredNewSessionDraft();
      // 启动成功才记：失败的组合不该成为下次的默认。跟全局的权限不记，下次照旧跟全局。
      saveStoredOpts(provider, withoutInheritedPermission(launchOptions, ownOpts, loadStoredOpts()[provider] ?? {}));
      return { tempId };
    } catch (e) {
      launchPendingRef.current = false;
      setError(formatBackendError(e, t.locale));
      setBusy(false);
      setPhase(null);
      return null;
    }
  }

  async function repairHooks() {
    if (repairing) return;
    setRepairing(true);
    setError(null);
    try {
      const res = await repairProviderHooks(provider);
      setHooks((h) => ({ ...h, [provider]: res.status }));
      // 修复后仍非 installed → 接线没真正生效，别让用户以为「点了没反应」；
      // 按后端 reason 给出精准提示（如 kimi 未登录 → 「请先登录」）。
      if (res.status !== "installed") setError(repairFailMessage(t, res.reason));
    } catch (e) {
      setError(formatBackendError(e, t.locale));
    } finally {
      setRepairing(false);
    }
  }

  /** 拉起交互式登录。成功 spawn 后不清等待态——等 login-done 事件（或 5 分钟超时 / 用户取消）才落回。 */
  async function doLogin() {
    const target = provider; // 锁定发起时的 provider：之后用户切走了，事件仍要能对上号
    if (loginOperations.isPending(target)) return;
    setError(null);
    try {
      await loginOperations.start(target);
    } catch (e) {
      setError(formatBackendError(e, t.locale));
    }
  }

  /**
   * 取消等待。终端可能已被关掉（手动关、崩溃、agent 自己退出），而后端只轮询账号文件，
   * 要 5 分钟才超时——这期间按钮一直不可点，用户既不能重来也不知道发生了什么。
   *
   * 不检测「终端还活着吗」：`wt.exe` 拉起窗口后自身立即退出，真正跑登录的是它的孙进程；
   * 而 `powershell -NoExit` 又会一直活着。靠监视进程只会在某些终端上失灵。
   *
   * 收尾由后端 emit 带 operationId 的 `login-done`，故不在此抢先清等待态。
   */
  async function cancelLoginWait() {
    const target = provider;
    if (!loginOperations.isPending(target)) return;
    setError(null);
    try {
      await loginOperations.cancel(target);
    } catch { /* hook 已解锁该 provider，允许用户重试 */ }
  }

  const supportsChat = (descriptor?.supports_chat_ui ?? true)
    && chatVersionOk(descriptor?.chat_ui_min_version, installedVersions[provider]);
  const surface: SessionSurface = !supportsChat
    ? "terminal"
    : surfacePicks[provider] ?? agentSurface(surfaceSettings, provider, supportsChat);
  const setSurface = (next: SessionSurface) => {
    setSurfacePicks((prev) => ({ ...prev, [provider]: next }));
    saveStoredNewSessionDraft({ surfacePick: { provider, surface: next } });
  };
  // 新建页里换 API 账号的模型：改的是账号的模型，写成功了才换按钮上的字。
  const pickApiModel = async (model: string) => {
    const target = relaySwitch[provider];
    if (!target) return;
    if (remoteUi()) {
      setSessionPick({ provider, profile: target.id, model });
      return;
    }
    if (model === relayPins[provider]) return;
    try {
      await setApiProfileModel(provider as AgentId, target.id, model);
      setRelayPins((pins) => ({ ...pins, [provider]: model }));
    } catch (e) {
      setError(formatBackendError(e, t.locale));
    }
  };
  const warn = !hooksOff.includes(provider) && (hooks[provider] === "missing" || hooks[provider] === "unknown");
  // 已装但未登录才提示（loggedIn 为 null = 拿不到账号，不打扰）。
  const needLogin = !chosen && loggedIn?.[provider] === false;

  const otherLoggedInProvider = (avail ?? []).find((id) => id !== provider && loggedIn?.[id] === true) ?? null;
  const hasOtherAccount = sourceRows.some((s) => !s.current && s.models.length > 0) || otherLoggedInProvider !== null;

  return {
    cwd, setCwd, provider, setProvider, recent, hooks, busy, phase, repairing, error, setError,
    agents, avail, opts, setOpts, loggedIn, activeProfiles, relaySwitch, pickApiModel, loginOperations, switcher,
    relayPins: selected ? { ...relayPins, [provider]: selected.model } : relayPins,
    swappedFrom, launchOptions, canLaunch, launch, repairHooks, doLogin, cancelLoginWait, warn, needLogin,
    cliDefaults, effort, modelCatalog: staticModel ? [] : modelCatalog, dynamicChoices,
    // 静态模型栏折进了 launchOptions，清单本身不外传；能不能用说不准的（中转站没给列表时的官方型号）单独给出。
    uncertainModels: modelCatalog.filter((entry) => entry.uncertain).map((entry) => entry.id),
    modelCatalogReady: modelCatalog.length > 0,
    surface, setSurface, supportsChat,
    loginFocusTick,
    otherLoggedInProvider,
    hasOtherAccount,
  };
}
import { lastAgent, rememberAgent } from "./lastAgent";
