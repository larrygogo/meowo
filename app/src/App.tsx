import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  getLiveSessionsPage,
  getSettings,
  setSettings,
  openNewSessionWindow,
  openSettingsWindow,
} from "./api";
import { useBoardRefresh } from "./hooks/useBoardRefresh";
import { useSettingsEffect } from "./hooks/useSettings";
import { useTauriEvent } from "./hooks/useTauriEvent";
import type { IslandCompactStyle, Settings } from "./api";
import { type Item } from "./views/sticker/types";
import { Island, IslandStrip, ISLAND_ALERT_SIZE, ISLAND_EAR, ISLAND_PILL_HEIGHT, ISLAND_STRIP_SIZE } from "./views/Island";
import { IslandPanel } from "./views/island/IslandPanel";
import { liveIslandUsage, useIslandUsage } from "./views/island/useIslandUsage";
import { openIslandSession, type IslandOpenError } from "./views/island/openSession";
import { byUrgency, islandCounts, islandTone, menubarSegments } from "./views/Island";
import { EYES_BUSY_AT, useEyeCue, useEyeMode } from "./views/island/islandParts";
import type { IslandAlertEvent } from "./generated/contracts/IslandAlertEvent";
import { useUpdate } from "./useUpdate";
import { useShowWhenReady } from "./useShowWhenReady";
import { useT } from "./i18n";
import { sessionToneLabels } from "./i18n/statusVocab";
import { FLOATING_HOST, isMac, type IslandHost } from "./platform";
import { reconcileRows, sameRefs, type RowCache as SharedRowCache } from "./rowCache";
import { pushEscLayer } from "./escLayers";
import { isExternalSession } from "./externalSessions";
import {
  initStickerWindowState,
  updateStickerWindowState,
} from "./windowState";

type IslandMode = "compact" | "alert" | "expanded";
/// 展开面板的窗口宽度（含两侧耳朵）。高度按面板实测。
const ISLAND_PANEL_WIDTH = 600 + ISLAND_EAR * 2;
/// 面板没量过之前先按这个高度摆（三行会话 + 页码点的常见高度）。
const ISLAND_PANEL_HEIGHT_GUESS = 250;
/// 胶囊最窄宽度（逻辑像素）：空态也得是一颗好点的胶囊，不是一条缝。
const ISLAND_PILL_MIN_WIDTH = 120;
/// 提醒停留时长的缺省值（设置里可改 4 / 6 / 10 秒）。
const ISLAND_ALERT_MS_DEFAULT = 6_000;
/// 提醒种类 → 设置里的开关。计划确认、屏幕上挂着交互都算「等待审批」，用户分不出也不必分。
function islandAlertSwitch(kind: string): string {
  return kind === "plan" || kind === "blocked" ? "approval" : kind;
}
/// 要人做决定的提醒（审批、提问、计划、屏幕阻塞、出错）插到队头。跑完只是告知，可以晚点看。
function isUrgentAlert(kind: string): boolean {
  return kind !== "waiting";
}
/// 急事插队时，正在显示的「跑完」至少露这么久再让位：刚弹出就被换掉像闪了一下。
/// 再加两条提醒之间 300ms 的间隔，审批在 1.5s 内弹出（二期定：原来排在三条跑完后面要等约 19s）。
const ISLAND_ALERT_YIELD_MS = 1_200;
/// 鼠标从提醒上移开后，提醒再留多久才缩回。
const ISLAND_ALERT_LINGER_MS = 3_000;
/// 鼠标停在提醒上最多留多久（i5）：提醒压在最大化窗口的标题栏上，人想点底下的东西，光标一移上去
/// 倒计时就停，提醒反而不走。到点照常缩回；要细看的有「打开」和对话窗。
const ISLAND_ALERT_HOVER_MAX_MS = 15_000;
/// 收回动画时长，与 styles.css 的 --dur-island（.island-shell.is-leaving 在用）同源。
const ISLAND_LEAVE_MS = 180;
// 菜单栏释放焦点、NSPanel 成为 key 的过程中，WebKit 可能短暂失焦。
const MENUBAR_FOCUS_SETTLE_MS = 160;

// 行级 JSON 缓存 + 结构共享（实现见 ./rowCache）：空转刷新整表引用不变，跳过 setState。
type RowCache = SharedRowCache<Item>;



export function App() {
  // 灵动岛关掉后主窗口仍负责自动更新，设置变化也要能唤回它。
  const { status: upStatus, version: upVersion } = useUpdate({ automatic: true });
  useEffect(() => {
    // 后开的对话窗也能取到当前状态，避免每个窗口各自检查和下载。
    const channel = new BroadcastChannel("meowo-update");
    const publish = () => channel.postMessage({ status: upStatus, version: upVersion });
    channel.onmessage = ({ data }) => {
      if (data === "request") publish();
    };
    publish();
    return () => channel.close();
  }, [upStatus, upVersion]);

  const [settings, applySettings] = useState<Settings | null>(null);
  useSettingsEffect(applySettings);
  const visible = settings?.island_visible ?? true;
  useEffect(() => {
    if (visible) return;
    void invoke("island_set_visible", { visible: false, focus: false }).catch(() => {});
    if (isMac()) void invoke("set_menubar_status", { tone: "idle", segments: [], mood: "open" }).catch(() => {});
  }, [visible]);
  // 卸载后同时停掉光标和额度轮询、清空提醒队列，再显示时从收起态开始。
  return visible ? <IslandWindow settings={settings} /> : null;
}

function IslandWindow({ settings }: { settings: Settings | null }) {
  // 启动显示闸门（W-4/W-17）：贴纸几何（尺寸/吸附边/置顶）在 settings.json，需一次 IPC 读取；
  // 读完并完成「沿用折叠 / 还原正常尺寸」之前不渲染内容、不显示窗口——否则闪一帧
  // 「默认尺寸大框里的错误内容」。后端 show_after_grace 兜底不变。
  const [bootReady, setBootReady] = useState(false);
  // 贴纸窗口以 visible:false 创建（tauri.conf.json），首帧渲染后再显示，消除启动瞬间的白框闪烁。
  // 不抢焦点（窗口配置 focus:false，开机自启同理）。macOS 的岛是非激活面板，显隐走
  // island_set_visible（普通 show 会让它成为 key、吃掉前台应用的键盘），这里不管。
  useShowWhenReady({ focus: false, enabled: !isMac(), ready: bootReady });

  // 灵动岛恒显示全部「连接中」会话（running + waiting）；原贴纸完整列表已于 2026-11-05 下线。
  const [stripSessions, setStripSessions] = useState<Item[]>([]);
  const stripRowCacheRef = useRef<RowCache>(new Map());
  // 设置「外部终端的会话也提醒」：关着（缺省）时灵动岛不显示外部会话——它们不是在 Meowo 里起的，
  // 后端也不为它们弹提醒（watch.rs quiet_external），岛上挂着反而是另一种打扰。打开即恢复旧行为。
  const notifyExternalRef = useRef(false);
  const loadStrip = useCallback(() => {
    Promise.all([
      // includeForeign:折叠条与主列表同视野——dev 构建下安装版的连接中会话也计入。
      // includeExternal：外部会话上不上岛只看「外部终端的会话也提醒」（下面按 external 过滤），
      // 与列表的「显示外部会话」无关——后端默认会按后者把它们整个滤掉。
      getLiveSessionsPage("running", null, null, 200, null, true, false, "activity", true),
      getLiveSessionsPage("waiting", null, null, 200, null, true, false, "activity", true),
    ])
      .then(([r, w]) => {
        const map = new Map<number, Item>();
        [...r.items, ...w.items]
          .filter((s) => notifyExternalRef.current || !isExternalSession(s))
          .forEach((s) => map.set(s.session.id, s as Item));
        const next = reconcileRows(stripRowCacheRef.current, [...map.values()]);
        setStripSessions((prev) => (sameRefs(prev, next) ? prev : next));
      })
      .catch(() => {});
  }, []);
  useEffect(() => {
    loadStrip();
  }, [loadStrip]);

  // board-changed 订阅 + leading/trailing 节流统一在 useBoardRefresh：仅刷新灵动岛所需的运行/等待会话。
  useBoardRefresh(loadStrip);

  // ── 灵动岛（Windows）────────────────────────────────────────────────────────
  // 2026-11-04 用户决定：Windows 贴纸整体换成顶部居中的灵动岛（替换贴边缩略条），只能左右拖；
  // 视觉照用户给的参考图（纯黑刘海、环形进度、分页面板）。三种形态：
  //   compact  收起的胶囊（额度环 · 眼睛 · 时间 · 会话图标）
  //   alert    有事时弹几秒的提醒
  //   expanded 悬停/点击展开的黑色面板（最要紧的会话 + 额度）
  // 原来还有一种「完整列表」（原贴纸），2026-11-05 用户定案删掉，会话列表看对话窗口侧栏。
  // 窗口几何由 island.rs 管，按当前中心点对称改尺寸；刘海在窗口里水平居中，窗口长大时它在
  // 屏幕上不挪位，展开动画从它的轮廓长出来。macOS 2026-11-05 起也是灵动岛，落点见 IslandHost。
  const [islandMode, setIslandMode] = useState<IslandMode>("compact");
  const islandModeRef = useRef<IslandMode>("compact");
  islandModeRef.current = islandMode;
  const [closing, setClosing] = useState(false);
  const [alert, setAlert] = useState<IslandAlertEvent | null>(null);
  const alertQueueRef = useRef<IslandAlertEvent[]>([]);
  // 队列里还排着几条（不含正在弹的那条），提醒卡片的「忽略 N 条」钮上显示（N = 这个数 + 正在弹的那条）。
  const [alertQueued, setAlertQueued] = useState(0);
  const [queuedAlertIds, setQueuedAlertIds] = useState<number[]>([]);
  const syncAlertQueue = useCallback(() => {
    setAlertQueued(alertQueueRef.current.length);
    setQueuedAlertIds(alertQueueRef.current.map((queued) => queued.sessionId));
  }, []);
  const alertTimerRef = useRef<number | null>(null);
  // 正在显示的提醒与它弹出的时刻、倒计时到点的时刻：急事插队要据此算「跑完」还该留多久，
  // 点正文要据此知道打开哪个会话（state 在事件回调里读到的是旧值，故另存 ref）。
  const shownAlertRef = useRef<{ event: IslandAlertEvent; at: number } | null>(null);
  const alertDueRef = useRef(0);
  // 胶囊（刘海本体，不含耳朵）的实测宽度。展开/收起动画以它为起止轮廓，窗口收回时按它定尺寸。
  const [pillWidth, setPillWidth] = useState(ISLAND_PILL_MIN_WIDTH);
  const pillWidthRef = useRef(ISLAND_PILL_MIN_WIDTH);
  // 面板实测高度（宽度固定）。首次展开前没量过，先按一个常见高度摆，量到后再贴合。
  const panelHeightRef = useRef(ISLAND_PANEL_HEIGHT_GUESS);
  const draggingRef = useRef(false);
  // 形态切换进行中（窗口正在改尺寸）：期间的测量不得去改窗口尺寸。展开时窗口先长大，
  // 此刻任何「按胶囊宽度摆窗口」的调用都会把它缩回去，列表被挤进胶囊大小（DEV 实拍）。
  const transitioningRef = useRef(false);
  // 收起动画的定时器。收起途中又展开（托盘找回、再点一下胶囊）要把它作废：此前展开因形态
  // 还是 expanded 直接返回，旧定时器到点照样把面板缩回胶囊（审查复现）。
  const collapseTimerRef = useRef<number | null>(null);
  useEffect(() => () => {
    if (collapseTimerRef.current != null) window.clearTimeout(collapseTimerRef.current);
  }, []);
  // 提醒倒计时的挂法定义在 grow 之后，经 ref 取（与 pumpAlertRef 同理）。
  const armAlertRef = useRef<(ms: number) => void>(() => {});
  // 设置：收起样式、哪些事弹提醒、提醒停留多久、额度环取哪家（实时跟随设置页改动）。
  const [islandCompact, setIslandCompact] = useState<IslandCompactStyle>("counts");
  const [quotaProviders, setQuotaProviders] = useState<string[]>(["claude"]);
  const islandAlertsRef = useRef<string[] | null>(null);
  const islandAlertMsRef = useRef(ISLAND_ALERT_MS_DEFAULT);
  // 「打开」失败（I-1/I-2，走查 2026-11-12）：留住提醒或面板，就地显示原因和下一步。
  // 不自动消失：提醒的倒计时在点「打开」时就撤了，直到用户 ×、重试或收起。
  const [openError, setOpenError] = useState<IslandOpenError | null>(null);
  const openErrorRef = useRef<IslandOpenError | null>(null);
  openErrorRef.current = openError;
  const openingRef = useRef(false);
  // 极简模式：收起时只留顶边一条细条（用户 2026-11-05 要求）。ref 给布局回调同步读。
  const [islandStrip, setIslandStrip] = useState(false);
  const islandStripRef = useRef(false);
  islandStripRef.current = islandStrip;
  // 极简模式下鼠标停在细条上：临时变回正常胶囊，移开再缩回细条（用户 2026-11-05 要求）。
  const [stripPeek, setStripPeekState] = useState(false);
  const stripPeekRef = useRef(false);
  const setStripPeek = useCallback((peek: boolean) => {
    stripPeekRef.current = peek;
    setStripPeekState(peek);
  }, []);
  // 岛落在哪（见 platform.ts 的 IslandHost）。Windows 恒为 floating；macOS 启动时探一次，之后
  // 每几秒再探，插拔外接屏、合盖开盖后跟着换。ref 给布局回调同步读。
  const [host, setHostState] = useState<IslandHost>(FLOATING_HOST);
  const hostRef = useRef<IslandHost>(FLOATING_HOST);
  const setHost = useCallback((next: IslandHost) => {
    hostRef.current = next;
    setHostState(next);
  }, []);
  // 岛压在前台最大化窗口的标题栏上（island.rs 每 1.5s 判一次，变了才发 island-titlebar）：自动收成
  // 细条，光标靠近照样露出胶囊（关卡 A 定案，i6）。设置里可关（island_auto_strip，缺省开）。
  // 不改用户自己的极简模式开关：最大化窗口一走就恢复胶囊。
  const [titlebarCovered, setTitlebarCovered] = useState(false);
  const [autoStripEnabled, setAutoStripEnabled] = useState(true);
  const autoStrip = autoStripEnabled && titlebarCovered;
  const autoStripRef = useRef(false);
  autoStripRef.current = autoStrip;
  // 极简模式只在 Windows 有：刘海本身就是那条「细条」，菜单栏落点平时根本不显示。
  const stripOn = (islandStrip || autoStrip) && host.kind === "floating";
  // 刘海挡住的那一截（摄像头）：提醒和面板的内容要从它下面开始画。
  const safeTopOf = (h: IslandHost) => (h.kind === "notch" ? h.notchHeight : 0);
  useEffect(() => {
    const root = document.documentElement;
    root.style.setProperty("--isl-safe-top", `${safeTopOf(host)}px`);
    // 没刘海时面板按 macOS 菜单栏弹出面板画（styles.css 的 :root.island-menubar）。
    root.classList.toggle("island-menubar", host.kind === "menubar");
  }, [host]);
  useEffect(() => {
    if (!settings) return;
    const notifyExternal = settings.notify_external_sessions ?? false;
    if (notifyExternalRef.current !== notifyExternal) {
      notifyExternalRef.current = notifyExternal;
      loadStrip();
    }
    setIslandStrip(settings.island_strip ?? false);
    setAutoStripEnabled(settings.island_auto_strip ?? true);
    if (settings.island_compact) setIslandCompact(settings.island_compact);
    if (Array.isArray(settings.sticker_quota_providers)) setQuotaProviders(settings.sticker_quota_providers);
    if (Array.isArray(settings.island_alerts)) islandAlertsRef.current = settings.island_alerts;
    if (typeof settings.island_alert_seconds === "number") {
      islandAlertMsRef.current = Math.min(30, Math.max(2, settings.island_alert_seconds)) * 1000;
    }
  }, [settings, loadStrip]);
  const { usage, meta: usageMeta } = useIslandUsage();
  // 额度按「正在用的」排：在跑/要处理的会话的 agent 在前，再按设置顺序。
  const activeProviders = useMemo(
    () => byUrgency(stripSessions).map((item) => item.provider).filter((p, i, all) => all.indexOf(p) === i),
    [stripSessions],
  );
  const islandUsages = useMemo(
    () => liveIslandUsage(usage, quotaProviders, activeProviders, usageMeta),
    [usage, quotaProviders, activeProviders, usageMeta],
  );
  // macOS 菜单栏图标：眼睛的神态 + 右边的富文本（menubar.rs / tray_anim.rs / status_title.rs）。
  // 由这里推而不是后端自己数：这里看得到所有连着的会话（含另一个 Meowo 实例开的）和额度。
  const t = useT();
  const menubarRef = useRef("");
  // 菜单栏的眼睛和灵动岛上的同一个表情（useEyeMode 同一套规则，输入也和 Island.tsx 一致）。
  const menubarCounts = useMemo(() => islandCounts(stripSessions), [stripSessions]);
  const { cue: menubarCue } = useEyeCue(stripSessions);
  const menubarMood = useEyeMode({
    tone: islandTone(menubarCounts),
    cue: menubarCue,
    quotaPct: islandUsages[0]?.pct ?? null,
    busy: menubarCounts.running >= EYES_BUSY_AT,
    errors: menubarCounts.error,
  });
  useEffect(() => {
    if (!isMac()) return;
    const tone = islandTone(menubarCounts);
    const segments = menubarSegments(stripSessions, tone, {
      toneLabel: sessionToneLabels(t),
      untitled: t.sticker.waitingFirstInput,
    });
    const key = JSON.stringify([tone, segments, menubarMood]);
    if (key === menubarRef.current) return;
    menubarRef.current = key;
    invoke("set_menubar_status", { tone, segments, mood: menubarMood }).catch(() => {});
  }, [stripSessions, menubarCounts, t, menubarMood]);

  // monitor 只在启动还原时有；平时不带，后端缺参即按窗口当前所在屏。
  const layout = useCallback((width: number, height: number, centerRatio: number | null = null, monitor: string | null = null) =>
    invoke("island_layout", monitor ? { width, height, centerRatio, monitor } : { width, height, centerRatio }), []);
  // 菜单栏落点平时藏着，提醒、展开时摆到图标下方再显示。要等新内容画上去再显示：窗口底下的系统
  // 毛玻璃是一显示就整块出现的，先显示的话会先闪一块空玻璃（2026-11-05 Mac 录屏）。
  // 藏着的窗口里 WebView 可能停了 requestAnimationFrame，所以再挂一个 80ms 的定时器兜底，谁先到用谁。
  // 菜单栏落点收起时面板内容本来就留在窗口里（见渲染处），这里多半只是等尺寸变化画完。
  const showWhenPainted = useCallback((focus: boolean, onShown?: () => void) => {
    let done = false;
    const show = () => {
      if (done || islandModeRef.current !== (focus ? "expanded" : "alert")) return;
      done = true;
      invoke("island_set_visible", { visible: true, focus }).catch(() => {}).finally(onShown);
    };
    const fallback = window.setTimeout(show, 80);
    if (typeof window.requestAnimationFrame === "function") {
      window.requestAnimationFrame(() => window.requestAnimationFrame(show));
    }
    return () => {
      done = true;
      window.clearTimeout(fallback);
    };
  }, []);
  // 最近一次收起面板的时刻。菜单栏落点下点图标关面板：按下时「点了外面」先把面板收了，松手时
  // 图标的点击才到，不挡一下就又展开了（录屏里关了又弹开）。
  const lastCollapseRef = useRef(0);
  const alertHeight = () => ISLAND_ALERT_SIZE.height + safeTopOf(hostRef.current);
  const layoutCompact = useCallback(async (centerRatio: number | null = null, monitor: string | null = null) => {
    const h = hostRef.current;
    // 菜单栏落点：收起 = 藏起来，状态看菜单栏上的迷你岛。
    if (h.kind === "menubar") {
      await invoke("island_set_visible", { visible: false, focus: false });
      return;
    }
    if (h.kind === "floating" && (islandStripRef.current || autoStripRef.current) && !stripPeekRef.current) {
      await layout(ISLAND_STRIP_SIZE.width, ISLAND_STRIP_SIZE.height, centerRatio, monitor);
      return;
    }
    // 有刘海：高度就是刘海高，和菜单栏齐平。
    const height = h.kind === "notch" ? h.notchHeight : ISLAND_PILL_HEIGHT;
    await layout(pillWidthRef.current + ISLAND_EAR * 2, height, centerRatio, monitor);
  }, [layout]);

  // 极简模式开关一变（面板上点、设置页改、启动时读到设置），收起着的岛立刻换形。
  // 启动摆放（bootReady 之前）自己按设置摆，这里不抢。
  useEffect(() => {
    if (!bootReady || islandModeRef.current !== "compact" || transitioningRef.current) return;
    layoutCompact().catch(() => {});
  }, [stripOn, stripPeek, bootReady, layoutCompact]);
  // 细条撤掉（最大化窗口走了、关了极简模式）时把「临时露出」一起清掉，下次收细条从细条开始。
  useEffect(() => {
    if (!stripOn && stripPeekRef.current) setStripPeek(false);
  }, [stripOn, setStripPeek]);
  useTauriEvent<boolean>("island-titlebar", (event) => setTitlebarCovered(event.payload === true));

  // 胶囊临时露出期间轮询真实光标，连续两次在窗口外才缩回细条。不用 DOM 的 pointerleave：
  // 细条长成胶囊时窗口在改尺寸，会误报一串假 leave/enter（展开态收回用轮询同一个理由）。
  useEffect(() => {
    if (!stripOn || !stripPeek || islandMode !== "compact") return;
    let outCount = 0;
    const id = window.setInterval(() => {
      if (draggingRef.current) {
        outCount = 0;
        return;
      }
      invoke<boolean>("cursor_over_window")
        .then((over) => {
          if (over) {
            outCount = 0;
            return;
          }
          outCount += 1;
          if (outCount >= 2) setStripPeek(false);
        })
        .catch(() => {});
    }, 180);
    return () => window.clearInterval(id);
  }, [stripOn, stripPeek, islandMode, setStripPeek]);

  // 面板上的极简模式按钮：先本地切（按钮立刻反映），再写回设置；写失败退回原值。
  const toggleStrip = useCallback(() => {
    const next = !islandStripRef.current;
    setIslandStrip(next);
    getSettings()
      .then((s) => setSettings({ ...s, island_strip: next }))
      .catch((err) => {
        console.error("[island] 保存极简模式失败：", err);
        setIslandStrip(!next);
      });
  }, []);

  /// 切到一个更大的形态：先把窗口放大（刘海居中，屏幕位置不动），再换内容、播动画。
  /// 顺序反过来会让内容先在小窗口里挤一帧（W-4 同一课）。
  const grow = useCallback(async (mode: "expanded", width: number, height: number) => {
    if (alertTimerRef.current != null) {
      window.clearTimeout(alertTimerRef.current);
      alertTimerRef.current = null;
    }
    transitioningRef.current = true;
    try {
      await layout(width, height);
    } catch (err) {
      transitioningRef.current = false;
      console.error("[island] 展开失败：", err);
      // 从提醒展开失败：开头清掉了它的倒计时，重新挂上，不然提醒一直挂着。
      // 从胶囊展开失败：展开途中排进来的提醒补弹（pumpAlert 在展开途中只排队不弹）。
      if (islandModeRef.current === "alert") armAlertRef.current(ISLAND_ALERT_LINGER_MS);
      else pumpAlertRef.current();
      return;
    }
    // 展开时只暂停弹出、不清空队列：否则展开瞬间或展开期间来的提醒会静默丢失，改为收起后继续弹，
    // 面板顶部也直接给出「待处理 N」入口。若是从提醒态展开，把正在显示的那条放回队首等待打开后移出。
    if (islandModeRef.current === "alert" && shownAlertRef.current) {
      const current = shownAlertRef.current.event;
      shownAlertRef.current = null;
      alertQueueRef.current = [
        current,
        ...alertQueueRef.current.filter((queued) => queued.sessionId !== current.sessionId),
      ];
      syncAlertQueue();
    }
    setAlert(null);
    setOpenError(null);
    // ref 先同步改：重渲染落地前到达的测量回调读到的就已经是新形态，不会去缩窗口。
    islandModeRef.current = mode;
    setIslandMode(mode);
    // 展开过就不算「临时露出」了：收起时按极简模式回到细条。
    setStripPeek(false);
    transitioningRef.current = false;
    loadStrip();
  }, [layout, loadStrip, setStripPeek, syncAlertQueue]);

  const expand = useCallback(() => {
    const mode = islandModeRef.current;
    if (mode === "expanded" && collapseTimerRef.current != null) {
      // 收起动画还没播完：窗口还是面板尺寸，作废收起、停在面板上即可。
      window.clearTimeout(collapseTimerRef.current);
      collapseTimerRef.current = null;
      setClosing(false);
      return;
    }
    if (mode === "expanded" || draggingRef.current) return;
    void grow("expanded", ISLAND_PANEL_WIDTH, panelHeightRef.current);
  }, [grow]);

  // 提醒排队：一次只弹一条，弹完缩回再弹下一条。
  // 提醒到点缩回胶囊，再弹队列里的下一条。pumpAlert 经 ref 取，两者互相引用。
  const pumpAlertRef = useRef<() => void>(() => {});
  // 鼠标是否停在提醒上：停着时倒计时换成 15s 上限，急事也不插队（人在看）。
  const alertHoverRef = useRef(false);
  const finishAlert = useCallback(() => {
    alertTimerRef.current = null;
    alertHoverRef.current = false;
    shownAlertRef.current = null;
    if (islandModeRef.current !== "alert") return;
    setAlert(null);
    setOpenError(null);
    islandModeRef.current = "compact";
    setIslandMode("compact");
    layoutCompact()
      .catch(() => {})
      // 两条提醒之间留一拍，别让人以为是同一条换了字。
      .finally(() => window.setTimeout(() => pumpAlertRef.current(), 300));
  }, [layoutCompact]);
  const armAlertTimer = useCallback((ms: number) => {
    if (alertTimerRef.current != null) window.clearTimeout(alertTimerRef.current);
    alertDueRef.current = Date.now() + ms;
    alertTimerRef.current = window.setTimeout(finishAlert, ms);
  }, [finishAlert]);
  armAlertRef.current = armAlertTimer;
  const pumpAlert = useCallback(() => {
    // transitioningRef：正在展开（grow 在等窗口长大），形态还是 compact。这时弹提醒会把窗口
    // 改成提醒尺寸、盖掉展开的尺寸，面板被截在提醒高度里（审查复现）。只排队，展开失败再补弹。
    if (islandModeRef.current !== "compact" || alertTimerRef.current != null || transitioningRef.current) return;
    const next = alertQueueRef.current.shift();
    syncAlertQueue();
    if (!next) return;
    shownAlertRef.current = { event: next, at: Date.now() };
    alertHoverRef.current = false;
    setAlert(next);
    islandModeRef.current = "alert";
    setIslandMode("alert");
    layout(ISLAND_ALERT_SIZE.width, alertHeight())
      .then(() => { if (hostRef.current.kind === "menubar") showWhenPainted(false); })
      .catch((err) => console.error("[island] 弹出提醒失败：", err));
    armAlertTimer(islandAlertMsRef.current);
  }, [layout, armAlertTimer, showWhenPainted, syncAlertQueue]);
  pumpAlertRef.current = pumpAlert;
  // 鼠标停在提醒上：倒计时换成 ISLAND_ALERT_HOVER_MAX_MS 上限，移开后再留 ISLAND_ALERT_LINGER_MS 给人去点。
  // 此前停上去会触发「悬停展开」，提醒被换成面板，还没看完就没了（用户反馈）；之后改成无限暂停，
  // 又成了「挡在标题栏上赶不走」（i5），所以设上限。
  const onAlertHover = useCallback((hovering: boolean) => {
    if (islandModeRef.current !== "alert") return;
    alertHoverRef.current = hovering;
    // 打开失败的提醒不再有倒计时（含原因和按钮的提示不在读完前消失，impl 准则 2026-11-12）。
    if (openErrorRef.current) return;
    armAlertTimer(hovering ? ISLAND_ALERT_HOVER_MAX_MS : ISLAND_ALERT_LINGER_MS);
  }, [armAlertTimer]);
  // 提醒上的 ×：只关这一条，排队的照常接着弹（i5）。先撤倒计时：不撤的话旧定时器到点会把下一条提前收掉。
  const dismissAlert = useCallback(() => {
    if (islandModeRef.current !== "alert") return;
    if (alertTimerRef.current != null) window.clearTimeout(alertTimerRef.current);
    finishAlert();
  }, [finishAlert]);
  // 「全部忽略」：清空队列再关这一条。
  const dismissAllAlerts = useCallback(() => {
    alertQueueRef.current = [];
    syncAlertQueue();
    dismissAlert();
  }, [dismissAlert, syncAlertQueue]);

  useTauriEvent<IslandAlertEvent>("island-alert", (event) => {
    // 设置还没读到时（启动头一两秒）按全开处理，宁可多弹一次也别漏掉要人处理的事。
    const enabled = islandAlertsRef.current;
    if (enabled && !enabled.includes(islandAlertSwitch(event.payload.kind))) return;
    // 同一会话排队中的旧提醒换成新的：一个会话接连变状态时只弹最新的那条，不连弹好几次。
    // 展开态不再丢弃提醒，改为继续按 sessionId 去重入队，收起后接着弹、打开某会话时移出对应项。
    const rest = alertQueueRef.current.filter((queued) => queued.sessionId !== event.payload.sessionId);
    const urgent = isUrgentAlert(event.payload.kind);
    // 急事排在已有急事之后、所有「跑完」之前：急事之间仍按先来后到。
    const at = urgent ? rest.findIndex((queued) => !isUrgentAlert(queued.kind)) : -1;
    alertQueueRef.current = at < 0 ? [...rest, event.payload] : [...rest.slice(0, at), event.payload, ...rest.slice(at)];
    syncAlertQueue();
    // 正在显示「跑完」时让它提前让位。鼠标停在上面（倒计时已暂停）说明人在看，不打断。
    const shown = shownAlertRef.current;
    if (urgent && islandModeRef.current === "alert" && alertTimerRef.current != null && !alertHoverRef.current && shown && !isUrgentAlert(shown.event.kind)) {
      const wait = Math.max(0, ISLAND_ALERT_YIELD_MS - (Date.now() - shown.at));
      if (Date.now() + wait < alertDueRef.current) armAlertTimer(wait);
    }
    pumpAlert();
  });
  // 原先与 island-alert 订阅同一个 effect：订阅迁去 useTauriEvent 后，撤倒计时的清理时机原样保留
  //（卸载、pumpAlert / armAlertTimer 换引用时）。
  useEffect(() => () => {
    if (alertTimerRef.current != null) window.clearTimeout(alertTimerRef.current);
  }, [pumpAlert, armAlertTimer]);

  const collapse = useCallback(() => {
    const mode = islandModeRef.current;
    if (mode !== "expanded") return;
    lastCollapseRef.current = Date.now();
    setOpenError(null);
    // 菜单栏落点：直接藏起窗口，不播收回动画。系统毛玻璃不跟着内容淡出，播动画就会剩一块空玻璃。
    if (hostRef.current.kind === "menubar") {
      islandModeRef.current = "compact";
      setIslandMode("compact");
      layoutCompact()
        .catch((err) => console.error("[island] 收起失败：", err))
        .finally(() => pumpAlert());
      return;
    }
    if (collapseTimerRef.current != null) return;
    setClosing(true);
    // 先播收回动画（缩回胶囊轮廓），播完再把窗口缩小。
    collapseTimerRef.current = window.setTimeout(() => {
      collapseTimerRef.current = null;
      if (islandModeRef.current !== "expanded") return;
      setClosing(false);
      islandModeRef.current = "compact";
      setIslandMode("compact");
      layoutCompact()
        .catch((err) => console.error("[island] 收起失败：", err))
        .finally(() => pumpAlert());
    }, ISLAND_LEAVE_MS);
  }, [layoutCompact, pumpAlert]);

  // 面板标题行的动作（新建会话 / 打开对话窗 / 设置）：执行后收起面板。收起动画进行中（或菜单栏落点已经
  // 收起）再点直接忽略：collapse 自己防住了重复收起，但动作本身会再执行一次，双击「新建会话」就开两次窗口，
  // 后端两个线程还会抢着建同名窗口（审查 2026-11-09，从 chore/remove-edge-snap 移植）。
  const panelAction = useCallback((run: () => void) => {
    if (islandModeRef.current !== "expanded" || collapseTimerRef.current != null) return;
    run();
    collapse();
  }, [collapse]);

  const onMeasure = useCallback((width: number) => {
    const next = Math.max(ISLAND_PILL_MIN_WIDTH, width);
    // 宽度没变就不动窗口：测量回调在窗口改尺寸、字体加载等时候都会触发，多数时候宽度根本没变。
    if (next === pillWidthRef.current) return;
    pillWidthRef.current = next;
    setPillWidth(next);
    if (islandModeRef.current === "compact" && !transitioningRef.current) layoutCompact().catch(() => {});
  }, [layoutCompact]);

  const onPanelMeasure = useCallback((height: number) => {
    if (height <= 0 || height === panelHeightRef.current) return;
    panelHeightRef.current = height;
    if (islandModeRef.current === "expanded" && !transitioningRef.current) {
      layout(ISLAND_PANEL_WIDTH, height).catch(() => {});
    }
  }, [layout]);

  // 左右拖：按下后横向挪过 3px 才算拖动，否则松手当一次点击。位置由后端按真实光标算
  // （island.rs），只动横向、始终贴顶；松手把中心比例记进 settings。
  const startDrag = useCallback((target: HTMLElement, pointerId: number, startX: number, onClick: () => void) => {
    try { target.setPointerCapture(pointerId); } catch { /* 测试环境无 pointer capture */ }
    let dragging = false;
    let frame = 0;
    const move = (event: PointerEvent) => {
      // macOS 的岛钉在刘海上或菜单栏图标下，不能拖：按下松开一律当点击。
      if (isMac()) return;
      if (!dragging && Math.abs(event.screenX - startX) > 3) {
        dragging = true;
        draggingRef.current = true;
        invoke("island_drag_begin").catch(() => {});
      }
      if (dragging && !frame) {
        frame = window.requestAnimationFrame(() => {
          frame = 0;
          invoke("island_drag_update").catch(() => {});
        });
      }
    };
    // pointercancel（失去捕获、触控手势被系统接管）不是用户松手：没拖起来就什么都不做，
    // 此前同走 finish 被当成一次点击，岛自己展开或打开了对话窗（审查复现）。
    const finish = (event: PointerEvent) => {
      target.removeEventListener("pointermove", move);
      target.removeEventListener("pointerup", finish);
      target.removeEventListener("pointercancel", finish);
      if (frame) window.cancelAnimationFrame(frame);
      if (!dragging) {
        if (event.type !== "pointercancel") onClick();
        return;
      }
      // 记下中心比例和所在显示器：只记比例的话，拖到副屏的岛重启后按同一比例落回主屏（审查发现）。
      invoke<{ ratio: number; monitor: string | null } | null>("island_drag_end")
        .then((spot) => {
          if (spot && typeof spot.ratio === "number") updateStickerWindowState({ island_center: spot.ratio, island_monitor: spot.monitor ?? null });
        })
        .catch(() => {})
        .finally(() => { draggingRef.current = false; });
    };
    target.addEventListener("pointermove", move);
    target.addEventListener("pointerup", finish);
    target.addEventListener("pointercancel", finish);
  }, []);

  // 点胶囊上的会话图标（没拖动）直接打开那个会话；点别处展开面板。openSession 定义在后面，经 ref 取。
  const openSessionRef = useRef<(sessionId: number) => void>(() => {});
  const onPillPointerDown = useCallback((event: React.PointerEvent<HTMLElement>) => {
    if (event.button !== 0) return;
    const hit = (event.target as HTMLElement | null)?.closest?.("[data-session-id]");
    // 提醒在场时点正文 = 打开那条会话（与系统通知横幅一致，二期定）；只有空闲胶囊点了才展开面板。
    const alerting = islandModeRef.current === "alert" ? shownAlertRef.current?.event.sessionId : undefined;
    const sessionId = hit ? Number(hit.getAttribute("data-session-id")) : alerting ?? NaN;
    const onClick = Number.isFinite(sessionId) ? () => openSessionRef.current(sessionId) : expand;
    startDrag(event.currentTarget, event.pointerId, event.screenX, onClick);
  }, [startDrag, expand]);

  const onPanelHeadPointerDown = useCallback((event: React.PointerEvent<HTMLElement>) => {
    if (event.button !== 0) return;
    startDrag(event.currentTarget, event.pointerId, event.screenX, () => {});
  }, [startDrag]);

  // 托盘找回：Windows 贴纸已删（2026-11-05 用户
  // 定案），岛本来就在顶上，找回就是展开面板。
  useTauriEvent("recall-sticker", () => expand());

  // macOS 没刘海时，菜单栏图标就是迷你岛：点它展开 / 收起面板（menubar.rs 的 on_left_click）。
  useTauriEvent("island-tray-toggle", () => {
    if (islandModeRef.current === "expanded") collapse();
    // 刚因为按下图标（算「点了外面」）收起的，这次点击是来关面板的，不再展开。
    else if (Date.now() - lastCollapseRef.current > 500) expand();
  });

  // macOS：几秒问一次落点。插上外接屏、合盖、开盖后，有没有刘海会变；变了就收起回胶囊、
  // 按新落点重摆（菜单栏落点下是藏起来）。
  useEffect(() => {
    if (!isMac()) return;
    const id = window.setInterval(() => {
      invoke<IslandHost>("island_host")
        .then((next) => {
          const cur = hostRef.current;
          if (next.kind === cur.kind && next.notchWidth === cur.notchWidth && next.notchHeight === cur.notchHeight) return;
          setHost(next);
          if (alertTimerRef.current != null) {
            window.clearTimeout(alertTimerRef.current);
            alertTimerRef.current = null;
          }
          setAlert(null);
          islandModeRef.current = "compact";
          setIslandMode("compact");
          layoutCompact()
            .then(() => (next.kind === "notch" ? invoke("island_set_visible", { visible: true, focus: false }) : undefined))
            .catch(() => {});
        })
        .catch(() => {});
    }, 3000);
    return () => window.clearInterval(id);
  }, [setHost, layoutCompact]);

  // 换显示器缩放（拖到另一块屏、系统改缩放）：按当前形态的逻辑尺寸重摆一次。
  useEffect(() => {
    let un: (() => void) | undefined;
    try {
      getCurrentWindow()
        .onScaleChanged(() => {
          const mode = islandModeRef.current;
          if (mode === "expanded") layout(ISLAND_PANEL_WIDTH, panelHeightRef.current).catch(() => {});
          else if (mode === "alert") layout(ISLAND_ALERT_SIZE.width, alertHeight()).catch(() => {});
          else layoutCompact().catch(() => {});
        })
        .then((f) => { un = f; })
        .catch(() => {});
    } catch {
      /* 非 Tauri 环境（测试/浏览器）忽略 */
    }
    return () => un?.();
  }, [layout, layoutCompact]);

  // 启动：读 settings 的位置与置顶偏好，按记住的横向位置把胶囊贴顶摆好再显示（bootReady 闸门，
  // 几何落地前不渲染、不显示，W-4/W-17）。macOS 先探落点（有没有刘海）再摆。
  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const s = await initStickerWindowState();
        // 先读极简模式再摆：否则开机先摆成胶囊、设置到了再缩成细条，闪一下。
        const settings = await getSettings().catch(() => null);
        if (cancelled) return;
        if (settings?.island_strip) {
          islandStripRef.current = true;
          setIslandStrip(true);
        }
        if (isMac()) {
          const found = await invoke<IslandHost>("island_host").catch(() => null);
          if (found) setHost(found);
        }
        if (cancelled) return;
        await layoutCompact(s.island_center ?? 0.5, s.island_monitor);
        if (cancelled) return;
        // 刘海落点摆好就显示（不抢键盘）；菜单栏落点平时藏着，等点图标。
        if (hostRef.current.kind === "notch") await invoke("island_set_visible", { visible: true, focus: false });
      } catch (err) {
        console.error("[island] 启动摆放失败：", err);
      } finally {
        // 成功失败都放行显示：失败时窗口留在默认几何，藏着不显示只会更糟。
        if (!cancelled) setBootReady(true);
      }
    })();
    return () => {
      cancelled = true;
    };
    // 仅启动跑一次
    // eslint-disable-next-line react-hooks/exhaustive-deps -- 启动流程只跑一次
  }, []);

  // 展开态收回：点岛外面才收，光标移开不收（用户 2026-11-05 要求；原来光标出窗口就收，
  // 想挪去点别处的东西面板先没了）。点到别的窗口 → 岛失焦，靠 blur；点桌面空白、任务栏
  // 这类岛可能从没拿过焦点的地方，blur 不来，再轮询全局「鼠标按着且在窗口外」兜底。
  // 60ms 一拍：一次普通点击按下约 100ms，间隔再长会漏。
  useEffect(() => {
    if (islandMode !== "expanded" || closing) return;
    // 从原生窗口真正显示后开始计时，避免把绘制等待算进去。Esc 和图标点击直接走 collapse。
    const menubar = host.kind === "menubar";
    let dismissAfter = menubar ? Infinity : 0;
    const cancelShow = isMac() ? showWhenPainted(true, () => {
      if (menubar) dismissAfter = performance.now() + MENUBAR_FOCUS_SETTLE_MS;
    }) : undefined;
    let disposed = false;
    const canDismiss = () => !disposed && !draggingRef.current && performance.now() >= dismissAfter;
    const onBlur = () => {
      if (canDismiss()) collapse();
    };
    window.addEventListener("blur", onBlur);
    let busy = false;
    const id = window.setInterval(() => {
      if (busy || !canDismiss()) return;
      busy = true;
      invoke<boolean>("mouse_pressed_outside_window")
        .then((outside) => {
          // 上一次展开时发出的查询，可能在面板再次打开后才返回。
          if (outside && canDismiss()) collapse();
        })
        .catch(() => {})
        .finally(() => {
          busy = false;
        });
    }, 60);
    return () => {
      disposed = true;
      cancelShow?.();
      window.removeEventListener("blur", onBlur);
      window.clearInterval(id);
    };
  }, [islandMode, closing, collapse, host.kind, showWhenPainted]);

  // 展开态的键盘出口：Esc 收回（P2-12 同一课）。注册 Esc 层，展开的面板本身就是一层浮层。
  useEffect(() => {
    if (islandMode !== "expanded") return;
    const popLayer = pushEscLayer();
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      const active = document.activeElement;
      if (active instanceof HTMLElement && (active.tagName === "INPUT" || active.tagName === "TEXTAREA")) return;
      e.preventDefault();
      collapse();
    };
    window.addEventListener("keydown", onKey);
    return () => {
      popLayer();
      window.removeEventListener("keydown", onKey);
    };
  }, [islandMode, collapse]);

  // 打开某个会话的对话窗：提醒里点「打开」后缩回胶囊；面板里点会话后收起面板。
  // 等开窗结果再收（I-1，走查 2026-11-12）：此前先收再说，失败时提醒已经没了，用户点了毫无反应。
  const openSession = useCallback(async (sessionId: number) => {
    if (openingRef.current) return;
    openingRef.current = true;
    // 点了「打开」是明确意图：先撤提醒倒计时，免得等结果时提醒自己收走，错误无处可报。
    if (islandModeRef.current === "alert" && alertTimerRef.current != null) {
      window.clearTimeout(alertTimerRef.current);
      alertTimerRef.current = null;
    }
    setOpenError(null);
    const failure = await openIslandSession({ sessionId, locale: t.locale })
      .finally(() => { openingRef.current = false; });
    const mode = islandModeRef.current;
    if (failure) {
      if (mode === "expanded" || mode === "alert") setOpenError(failure);
      return;
    }
    // 真正打开某会话后，才把它的排队提醒移出。
    const nextQueue = alertQueueRef.current.filter((queued) => queued.sessionId !== sessionId);
    if (nextQueue.length !== alertQueueRef.current.length) {
      alertQueueRef.current = nextQueue;
      syncAlertQueue();
    }
    if (shownAlertRef.current?.event.sessionId === sessionId) shownAlertRef.current = null;
    if (mode === "expanded") {
      collapse();
      return;
    }
    if (alertTimerRef.current != null) {
      window.clearTimeout(alertTimerRef.current);
      alertTimerRef.current = null;
    }
    setAlert(null);
    islandModeRef.current = "compact";
    setIslandMode("compact");
    layoutCompact().catch(() => {}).finally(() => pumpAlert());
  }, [collapse, layoutCompact, pumpAlert, syncAlertQueue, t.locale]);
  openSessionRef.current = openSession;

  if (!bootReady) {
    return null;
  }
  // 菜单栏落点收起时窗口是藏着的，但里面照样留着面板：下次点图标直接显示，不用等重新渲染
  // （藏着的 WebView 可能不画，先显示再画就会闪一块空玻璃）。
  if (islandMode === "expanded" || (host.kind === "menubar" && islandMode === "compact")) {
    return (
      <div
        className={`island-shell${closing ? " is-leaving" : " is-entering"}`}
        // 收回动画缩向收起后的形状：极简模式缩成细条，否则缩回胶囊。
        style={(stripOn
          ? { "--island-pill-w": `${ISLAND_STRIP_SIZE.width}px`, "--island-pill-h": `${ISLAND_STRIP_SIZE.height}px` }
          : {
            "--island-pill-w": `${pillWidth}px`,
            "--island-pill-h": `${host.kind === "notch" ? host.notchHeight : ISLAND_PILL_HEIGHT}px`,
          }) as React.CSSProperties}
      >
        <IslandPanel
          sessions={stripSessions}
          usage={usage}
          usageMeta={usageMeta}
          quotaProviders={quotaProviders}
          queuedAlertIds={queuedAlertIds}
          onOpenSession={openSession}
          openError={openError}
          focusOnOpen={islandMode === "expanded"}
          onRetryOpen={(id) => void openSession(id)}
          onDismissOpenError={() => setOpenError(null)}
          onMeasure={onPanelMeasure}
          onPointerDownDrag={onPanelHeadPointerDown}
          onNewSession={() => panelAction(() => {
            openNewSessionWindow().catch((err) => console.error("[island] 打开新建会话失败：", err));
          })}
          onOpenChat={() => panelAction(() => {
            invoke("open_latest_chat").catch((err) => console.error("[island] 打开对话窗口失败：", err));
          })}
          onOpenSettings={() => panelAction(() => {
            openSettingsWindow().catch((err) => console.error("[island] 打开设置失败：", err));
          })}
          // 按钮只反映用户自己的极简模式开关；最大化窗口触发的自动细条不算（不然点一下「退出」反而打开了它）。
          strip={islandStrip && host.kind === "floating"}
          onToggleStrip={host.kind === "floating" ? toggleStrip : undefined}
        />
      </div>
    );
  }
  if (islandMode === "compact" && stripOn && !stripPeek) {
    return (
      <IslandStrip
        sessions={stripSessions}
        onPointerDownDrag={onPillPointerDown}
        onActivate={expand}
        onHover={() => setStripPeek(true)}
      />
    );
  }
  return (
    <Island
      sessions={stripSessions}
      compactStyle={islandCompact}
      alert={islandMode === "alert" ? alert : null}
      alertQueued={alertQueued}
      usages={islandUsages}
      onMeasure={onMeasure}
      onActivate={expand}
      onOpenSession={openSession}
      openError={openError}
      onPointerDownDrag={onPillPointerDown}
      onAlertHover={onAlertHover}
      onDismissAlert={dismissAlert}
      onDismissAllAlerts={dismissAllAlerts}
      notch={host.kind === "notch" ? { width: host.notchWidth, height: host.notchHeight } : undefined}
    />
  );
}
