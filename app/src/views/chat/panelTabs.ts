/**
 * 对话窗右侧面板的页签模型（纯逻辑，无 React）。
 *
 * 照 Kimi Code 1.3.1 的面板做（2026-11-06 拆包 + 实操，用户要求「整个侧栏的架构和交互参考
 * Kimi Code」）：
 * - 改动、文件、终端、浏览器都是同一排页签，都能关。改动和文件同时只开一个（再打开就是切过去），
 *   终端和浏览器可以开多个。
 * - 关掉一个页签落到它右边那个，没有右边就落到左边；关掉最后一个，面板跟着收起。
 * - 页签、当前页签、面板开没开、是否展开，按会话各存一份；面板宽度全局一份（见 useDiffPanelWidth）。
 *
 * 终端和浏览器背后是后端进程（shell_terminal.rs / browser_pane.rs）。这里只记编号：
 * 编号为空或后端已经没有这个进程（应用重启过）时，切到这个页签再按存下的目录 / 网址重新起一个。
 */

export type PanelTab =
  | { key: string; type: "diff" }
  | { key: string; type: "files" }
  | { key: string; type: "term"; shellId: number | null; cwd: string }
  | { key: string; type: "browser"; paneId: number | null; url: string; title: string }
  /** Lead 任务（停靠区 Lead 面板的完整版）：内容按会话 cwd 现读，页签本身只记「开着」。 */
  | { key: string; type: "lead" }
  /** 事项进展页签（当前方案、进展台账与关联子会话）：只在该会话属于某条事项时可用。 */
  | { key: string; type: "item" }
  /** 主会话派出的子任务。task 是正在看的那件，没有就是列表；taskView 记住对话/记录视图。 */
  | { key: string; type: "tasks"; task?: string; taskView?: "chat" | "record" };

export type PanelTabType = PanelTab["type"];

export type PanelState = {
  tabs: PanelTab[];
  active: string | null;
  visible: boolean;
  expanded: boolean;
  /** 对话里点了某个文件，要在这个页签里定位到它（见 panelReveal.ts）。一次性请求：页签处理完就清掉，
   *  不进 localStorage——否则重开应用、切回会话都会再跳一次。 */
  reveal?: PanelReveal | null;
};

/** 定位时只显示树行。项目外文件的临时目录只随本次请求交给「文件」，不影响仓库选择。 */
export type FileRevealOptions = { selectOnly?: boolean; externalRoot?: string };
/** line：对话里点的是带行号的路径（`a.ts:42`）时，「文件」打开后滚到这一行并标出来；没有就只打开。 */
export type PanelReveal = FileRevealOptions & { tab: "diff" | "files"; path: string; nonce: number; line?: number | null };

export const EMPTY_PANEL: PanelState = { tabs: [], active: null, visible: false, expanded: false };

/** 同时只开一个的页签类型：再打开就是切过去。Lead / 事项进展一个会话只有一个，开两份只会重复。 */
export const SINGLETON_TYPES: readonly PanelTabType[] = ["diff", "files", "lead", "item", "tasks"];

let seq = 0;
export function newTabKey(type: PanelTabType): string {
  seq += 1;
  return `${type}-${Date.now().toString(36)}-${seq}`;
}

export function activeTab(state: PanelState): PanelTab | null {
  return state.tabs.find((tab) => tab.key === state.active) ?? null;
}

/** 打开改动 / 文件 / Lead / 事项进展：已经开着就切过去，没开就加在最右边。面板随之显示（收起时先展开）。 */
export function openSingleton(state: PanelState, type: "diff" | "files" | "lead" | "item" | "tasks"): PanelState {
  const existing = state.tabs.find((tab) => tab.type === type);
  if (existing) return { ...state, active: existing.key, visible: true };
  const tab: PanelTab = { key: newTabKey(type), type };
  return { ...state, tabs: [...state.tabs, tab], active: tab.key, visible: true };
}

let revealSeq = 0;
/** 打开「更改」/「文件」并要求定位到 path（绝对路径）。面板收起着也一并展开。
 *  nonce 每次都换：同一个文件连点两次（中间用户在面板里点去了别处）也要再定位一次。 */
export function revealIn(state: PanelState, tab: "diff" | "files", path: string, line: number | null = null, options?: FileRevealOptions): PanelState {
  revealSeq += 1;
  return { ...openSingleton(state, tab), reveal: { tab, path, nonce: revealSeq, line, ...options } };
}

/** 页签处理完定位请求。只清自己处理的那一个：处理期间又来了新的点击，不能被一起清掉。 */
export function consumeReveal(state: PanelState, nonce: number): PanelState {
  return state.reveal?.nonce === nonce ? { ...state, reveal: null } : state;
}

/** 子任务页签里换一件看，null 回到列表（保留视图模式偏好）。 */
export function selectTask(state: PanelState, task: string | null): PanelState {
  const tab = state.tabs.find((item) => item.type === "tasks");
  return tab && tab.type === "tasks"
    ? updateTab(state, tab.key, () => ({
      key: tab.key,
      type: "tasks",
      ...(task ? { task } : {}),
      ...(tab.taskView ? { taskView: tab.taskView } : {}),
    }))
    : state;
}

/** 更新子任务页签内的视图模式（对话 / 记录）。 */
export function setTasksView(state: PanelState, taskView: "chat" | "record"): PanelState {
  const tab = state.tabs.find((item) => item.type === "tasks");
  return tab && tab.type === "tasks"
    ? updateTab(state, tab.key, () => ({ ...tab, taskView }))
    : state;
}

/** 新开一个终端 / 浏览器页签，加在最右边并切过去。 */
export function addTab(state: PanelState, tab: PanelTab): PanelState {
  return { ...state, tabs: [...state.tabs, tab], active: tab.key, visible: true };
}

export function activate(state: PanelState, key: string): PanelState {
  if (!state.tabs.some((tab) => tab.key === key)) return state;
  return { ...state, active: key, visible: true };
}

export function updateTab(state: PanelState, key: string, change: (tab: PanelTab) => PanelTab): PanelState {
  let changed = false;
  const tabs = state.tabs.map((tab) => {
    if (tab.key !== key) return tab;
    const next = change(tab);
    if (next !== tab) changed = true;
    return next;
  });
  return changed ? { ...state, tabs } : state;
}

/** 关掉一批页签。当前页签被关时落到原位置右边那个，没有就落到左边；一个不剩就收起面板。 */
export function closeTabs(state: PanelState, keys: readonly string[]): PanelState {
  if (keys.length === 0) return state;
  const drop = new Set(keys);
  const tabs = state.tabs.filter((tab) => !drop.has(tab.key));
  if (tabs.length === state.tabs.length) return state;
  if (tabs.length === 0) return { ...state, tabs, active: null, visible: false, expanded: false };
  let active = state.active;
  if (active === null || drop.has(active)) {
    const at = state.tabs.findIndex((tab) => tab.key === state.active);
    const right = state.tabs.slice(at + 1).find((tab) => !drop.has(tab.key));
    const left = [...state.tabs.slice(0, Math.max(at, 0))].reverse().find((tab) => !drop.has(tab.key));
    active = (right ?? left ?? tabs[0]).key;
  }
  return { ...state, tabs, active };
}

/** 右键菜单的「关闭其他」「关闭右侧」「关闭所有」要关掉哪些。 */
export function keysToClose(state: PanelState, key: string, scope: "one" | "others" | "right" | "all"): string[] {
  const at = state.tabs.findIndex((tab) => tab.key === key);
  if (at < 0) return [];
  switch (scope) {
    case "one":
      return [key];
    case "others":
      return state.tabs.filter((tab) => tab.key !== key).map((tab) => tab.key);
    case "right":
      return state.tabs.slice(at + 1).map((tab) => tab.key);
    case "all":
      return state.tabs.map((tab) => tab.key);
  }
}

/** 把页签挪到 index 位置（拖拽排序、Alt+←/→）。 */
export function moveTab(state: PanelState, key: string, index: number): PanelState {
  const from = state.tabs.findIndex((tab) => tab.key === key);
  if (from < 0) return state;
  const to = Math.max(0, Math.min(index, state.tabs.length - 1));
  if (from === to) return state;
  const tabs = [...state.tabs];
  const [tab] = tabs.splice(from, 1);
  tabs.splice(to, 0, tab);
  return { ...state, tabs };
}

/** Ctrl+Tab / Ctrl+Shift+Tab：循环切换。 */
export function cycle(state: PanelState, step: 1 | -1): PanelState {
  if (state.tabs.length === 0) return state;
  const at = Math.max(0, state.tabs.findIndex((tab) => tab.key === state.active));
  const next = state.tabs[(at + step + state.tabs.length) % state.tabs.length];
  return { ...state, active: next.key, visible: true };
}

/** 开合面板：收起时页签都留着；打开时没有当前页签就落到第一个（一个都没有就显示启动列表）。 */
export function setVisible(state: PanelState, visible: boolean): PanelState {
  if (!visible) return { ...state, visible: false, expanded: false };
  return { ...state, visible: true, active: state.active ?? state.tabs[0]?.key ?? null };
}

// ── 持久化 ──────────────────────────────────────────────

const STORE_PREFIX = "meowo-panel-tabs.v1:";
/** 存多少个会话的面板。超出按最近保存时间淘汰最旧的。 */
const STORE_LIMIT = 100;

type Stored = { tabs: PanelTab[]; active: string | null; visible: boolean; expanded: boolean; savedAt: number };

function isTab(value: unknown): value is PanelTab {
  if (!value || typeof value !== "object") return false;
  const tab = value as Record<string, unknown>;
  if (typeof tab.key !== "string") return false;
  switch (tab.type) {
    case "diff":
    case "files":
    case "lead":
    case "item":
      return true;
    case "tasks":
      return (tab.task === undefined || typeof tab.task === "string")
        && (tab.taskView === undefined || tab.taskView === "chat" || tab.taskView === "record");
    case "term":
      return typeof tab.cwd === "string";
    case "browser":
      return typeof tab.url === "string";
    default:
      return false;
  }
}

export function loadPanel(sessionId: number, storage: Storage | null = safeStorage()): PanelState {
  if (!storage) return EMPTY_PANEL;
  try {
    const raw = JSON.parse(storage.getItem(STORE_PREFIX + sessionId) || "null") as Partial<Stored> | null;
    if (!raw || !Array.isArray(raw.tabs)) return EMPTY_PANEL;
    const tabs = raw.tabs.filter(isTab).map((tab) => {
      if (tab.type === "term") return { ...tab, shellId: typeof tab.shellId === "number" ? tab.shellId : null };
      if (tab.type === "browser") return { ...tab, paneId: typeof tab.paneId === "number" ? tab.paneId : null, title: typeof tab.title === "string" ? tab.title : "" };
      return tab;
    });
    const active = tabs.some((tab) => tab.key === raw.active) ? (raw.active as string) : tabs[0]?.key ?? null;
    // 开合按会话记（用户要求）：没有页签、只开着启动列表的面板也记成开着。
    return { tabs, active, visible: !!raw.visible, expanded: !!raw.expanded && tabs.length > 0 };
  } catch {
    return EMPTY_PANEL;
  }
}

export function savePanel(sessionId: number, state: PanelState, storage: Storage | null = safeStorage()): void {
  if (!storage) return;
  const key = STORE_PREFIX + sessionId;
  try {
    // 没有页签且关着 = 和从没开过一样，不留记录。
    if (state.tabs.length === 0 && !state.visible) {
      storage.removeItem(key);
      return;
    }
    const stored: Stored = { tabs: state.tabs, active: state.active, visible: state.visible, expanded: state.expanded, savedAt: Date.now() };
    storage.setItem(key, JSON.stringify(stored));
    evict(storage);
  } catch { /* 存不下就只在内存里，下次打开从空面板开始 */ }
}

/** 会话换了编号（新会话认领、/clear 换代）：面板记录挪到新编号。新编号已有页签就不覆盖。 */
export function movePanel(from: number, to: number, storage: Storage | null = safeStorage()): void {
  if (!storage || from === to) return;
  const moved = loadPanel(from, storage);
  if (moved.tabs.length === 0 && !moved.visible) return;
  if (loadPanel(to, storage).tabs.length === 0) savePanel(to, moved, storage);
  forgetPanel(from, storage);
}

/** 会话结束 / 关闭后，它的面板记录作废（后端已经把终端和浏览器关了）。 */
export function forgetPanel(sessionId: number, storage: Storage | null = safeStorage()): void {
  try { storage?.removeItem(STORE_PREFIX + sessionId); } catch { /* 删不掉就留着，下次打开时页签会按记录重新起 */ }
}

function evict(storage: Storage): void {
  const entries: { key: string; savedAt: number }[] = [];
  for (let i = 0; i < storage.length; i += 1) {
    const key = storage.key(i);
    if (!key?.startsWith(STORE_PREFIX)) continue;
    let savedAt = 0;
    try { savedAt = Number(JSON.parse(storage.getItem(key) || "{}").savedAt) || 0; } catch { /* 坏数据排最旧 */ }
    entries.push({ key, savedAt });
  }
  if (entries.length <= STORE_LIMIT) return;
  entries.sort((a, b) => a.savedAt - b.savedAt);
  for (const entry of entries.slice(0, entries.length - STORE_LIMIT)) storage.removeItem(entry.key);
}

function safeStorage(): Storage | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}
