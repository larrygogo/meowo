import { createContext, Fragment, memo, useCallback, useContext, useEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type MutableRefObject, type UIEvent } from "react";
import { createPortal, flushSync } from "react-dom";
import { onSidebarAgentFilter, takePendingSidebarAgentFilter, type SidebarAgentFilter } from "./chat/sidebarAgentFilter";
import { invoke } from "@tauri-apps/api/core";
import { dropNeighbors, moveNextTo, orderKey, sidebarDirGroups, usePointerReorder, useSessionDrag, type DirGroup as SidebarDirGroup } from "./sidebarDrag";
import { WorkspaceDirectory } from "./chat/WorkspaceDirectory";
import { refreshWorkspaces, useWorkspaces, workspaceOf } from "../workspaces";
import { useTablist } from "./useTablist";
import { tipWithKeys } from "./chat/WindowModals";
import { confirmStopSession, takeoverManagedTerminal, getLiveSessionsPage, getSessionAdminPage, getSettings, delegationSessionLinks, moveSessionRank, setWorkspaceOrder as saveWorkspaceOrder, openNewSessionWindow, openProjectDir, recentCwds, renameSession, searchChatTranscripts, setArchived, type CardMenuMode, type LiveSession, type SessionTone, type TranscriptSearchHit, liveSessionTone } from "../api";
import { noteSessionMeta } from "./chat/historyCache";
import { attentionTone } from "./chat/nextAttention";
import { remoteUi } from "../remoteMode";
import { replyPreviewText } from "./chat/replyPreview";
import { useAgents } from "../useAgents";
import { openSettings, openSettingsAt } from "../settingsNav";
import { useBoardRefresh } from "../hooks/useBoardRefresh";
import { sidebarArchiveState } from "../api";
import { confirmMarkDone, markDoneEndsWork, pickNextAfterArchive, useSessionActions } from "../hooks/useSessionActions";
import { useSettingsEffect } from "../hooks/useSettings";
import { folderName, parentSegment, pathKey, worktreeNameOf } from "../paths";
import { useMenuPopup } from "./menu";
import { useDismissable } from "../hooks/useDismissable";
import { CardContextMenu } from "./sticker/CardContextMenu";
import { WorkspaceHeader } from "./chat/WorkspaceHeader";
import { SidebarGitBadgeSlot, useSidebarGitBadges } from "./chat/SidebarGitBadge";
import { editorKeyDown, fmtAgo, fmtShortAgo, fmtWaited, readSidebarSortMode, SIDEBAR_SORT_MODE_KEY, useStarred, type SidebarGroupMode, type SidebarSortMode } from "./sticker/helpers";
import { UNNAMED_SESSION_SENTINEL } from "./sticker/types";
import { CheckIcon, MoreIcon, TopIcon } from "./sticker/icons";
import { useT } from "../i18n";
import { sessionRowLabel, sessionStatusLabel } from "../i18n/statusVocab";
import { formatBackendError } from "../i18n/errors";
import { isMac } from "../platform";
import { imeComposing } from "../ime";
import { RemoteSettings } from "../mobile/RemoteSettings";
import { reconcileRows, sameRefs, type RowCache } from "../rowCache";
import type { Dict } from "../i18n/zh";
import type { DelegationSessionLink } from "../generated/contracts/DelegationSessionLink";
import { ArchivedWorktreePrompt, WorktreeRemoveButton, type RemovalOutcome } from "../worktreeCleanup";
import { Icon, type Glyph } from "../icons/Icon";
import { icChevronsDownUp, icChevronsUpDown, icClock, icFilter, icGrip, icMinus, icPlusCircle, icSidebarLeft, icSliders } from "../icons/glyphs.chat";
import { icCheck, icChevronDown, icFolder, icFolderOpen, icFolders, icFoldersOpen, icMore, icSearch, icSettings } from "../icons/glyphs";
import { canContinueHere, confirmContinueHere } from "../externalSessions";
import { FALLBACK_GRID } from "./chat/terminalGrid";
import type { ItemsStoreState } from "../features/items/useItems";
import { SidebarChildSessions, SidebarWorkspaceItems } from "../features/items/SidebarItemTree";
import "../features/delegation/delegation.css";

/** 每翻一页新增的会话数。滚到底自动加载下一页，直到后端带回 next_cursor = null 为止。 */
const PAGE_LIMIT = 60;
const SIDEBAR_TABS = ["open", "done", "workspaces"] as const;

/** 目录下拉里最多列几个工作目录（后端按最近活跃排序，超出的靠搜索/滚动够不着的本就是冷目录）。 */
const DIR_LIMIT = 24;

const SORT_MODE_KEY = SIDEBAR_SORT_MODE_KEY;
const FOLDED_KEY = "meowo-chat-sidebar-folded-dirs";
/** 整节收起 / 展开的收合动画（照 Orca sidebar-section-fold）：只在列表容器上做元素级视图过渡，
 *  不冻住整个窗口；不支持（旧 WebView）、窗口在后台或开了「减少动态效果」时直接切换。 */
function animateSectionFold(list: HTMLElement | null, toggle: () => void) {
  const scoped = list as (HTMLElement & { startViewTransition?: (update: () => void) => { ready: Promise<void> } }) | null;
  const reduced = typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  if (!scoped?.startViewTransition || document.hidden || reduced) { toggle(); return; }
  scoped.startViewTransition(() => flushSync(toggle)).ready.catch(() => {});
}

/** 整节收起的小节（「工作区」「会话」）。与组的折叠分开存：节收起后组各自的折叠状态原样保留。 */
const FOLDED_SECTIONS_KEY = "meowo-chat-sidebar-folded-sections";
type ListSection = "workspace" | "folder";

/** 分组方式（Claude Code 侧栏 Group by 同款）：不分组 / 按目录 / 按日期 / 按状态。 */
type GroupMode = SidebarGroupMode;

/** 排序方式（对照 Kimi Code 侧栏：手动排序 / 按最近活动）：
 *  - manual：手动排序，默认。后端按手动键分页，没拖过的按创建时间倒序，新会话在最上面；
 *    桌面按住拖、手机长按后拖都能调位置（见 sidebarDrag）。
 *  - recent：最近活动，后端 connected-first + 时间倒序原样透传。
 *  - name：按名称，前端排**已加载的这一页**。 */
type SortMode = SidebarSortMode;


/** 组头汇总点的召唤强度序:待处理（Agent 正卡着等你决定）> 出错 > 在等 > 在跑（用户 2026-10-29
 *  定，对照 Kimi 的优先级，取代此前「出错排第一」）。组折起来时用户只剩这一个点可看,
 *  取组内最强的那个,否则「折叠即失明」。 */
const TONE_RANK: Record<SessionTone, number> = {
  // 后台运行排在运行中之后：组里有在干活的，组头点就该是呼吸的运行点。
  pending: 4, error: 3, waiting: 2, running: 1, background: 0.5, offline: 0, ended: 0,
};

type DirGroup = SidebarDirGroup<LiveSession>;

/** 侧栏底部的失败/提示条（S-4/S-5/S-6）：text 一句结果，reason 原因（另起一行），action 下一步。 */
type SidebarNotice = { text: string; reason?: string; action?: { label: string; run: () => void } };


/** 就地编辑输入框。草稿是**本组件的**局部状态：此前草稿放在 ChatSidebar 里，每次按键
 *  setState 都让整个侧栏（无虚拟化，几百条全在 DOM）重渲染一遍——重命名逐字卡顿的根因。
 *  提交/取消语义与原实现一致：Enter/失焦提交、Esc 取消（Esc 卸载组件，React 不再发 blur）。 */
function EditorInput({ initial, placeholder, onSubmit, onCancel }: {
  initial: string;
  placeholder: string;
  /** byKey = 回车提交（焦点该回到那一行）；失焦提交时用户已点去别处，不抢焦点（S-3）。 */
  onSubmit: (value: string, byKey: boolean) => void;
  onCancel: () => void;
}) {
  const [value, setValue] = useState(initial);
  return (
    <input
      className="chat-sidebar-edit"
      autoFocus
      value={value}
      placeholder={placeholder}
      onClick={(event) => event.stopPropagation()}
      onChange={(event) => setValue(event.target.value)}
      onKeyDown={editorKeyDown(() => onSubmit(value, true), onCancel)}
      onBlur={() => onSubmit(value, false)}
    />
  );
}

/** 视图/排序菜单里每个选项前的图标（对照 Kimi Code 侧栏菜单：图标 + 文案 + 右侧勾选）。 */
const SF_ICON_PATHS: Record<SortMode, Glyph> = {
  recent: icClock,
  manual: icGrip,
};
function SfIcon({ name }: { name: keyof typeof SF_ICON_PATHS }) {
  return (
    <Icon glyph={SF_ICON_PATHS[name]} size={16} className="sf-ico" />
  );
}

/** 侧栏的视图/排序弹层（对照 Kimi Code 侧栏菜单，选项也照它）：「视图」平铺列表 / 按工作区分组，
 *  「排序」手动排序 / 按最近活动；每项图标 + 文案，选中项只在右侧打勾、文字不变色，选中即应用并收起。
 *  按日期 / 按状态分组、按名称排序、工作区筛选已去掉——筛选改由「工作空间」页签里的
 *  「只看这个工作区的会话」进入，生效时列表上方有一枚可关闭的标签。 */
function SidebarFilterMenu({ sortMode, sortLabels, onSort, onAdmin, t }: {
  sortMode: SortMode;
  sortLabels: Record<SortMode, string>;
  onSort: (mode: SortMode) => void;
  /// 分隔线下的「会话管理」（对照 Kimi）：打开会话管理页。
  onAdmin?: () => void;
  t: Dict;
}) {
  const { open, setOpen, pos, ref, btnRef, menuRef, toggle, onKeyDown } = useMenuPopup({});
  const check = <CheckIcon className="dd-check" />;
  // 选中即应用并收起：切视图 / 排序是「一次性的快速动作」，留着面板反而多一步关闭。
  const pick = (apply: () => void) => { apply(); setOpen(false); btnRef.current?.focus(); };
  const option = <M extends string>(mode: M, selected: boolean, label: string, onPick: () => void, icon: keyof typeof SF_ICON_PATHS) => (
    <button
      key={mode}
      type="button"
      role="menuitemradio"
      aria-checked={selected}
      className={"dd-item sf-opt" + (selected ? " sel" : "")}
      onClick={() => pick(onPick)}
    >
      <SfIcon name={icon} />
      <span className="dd-label">{label}</span>
      {selected && check}
    </button>
  );
  return (
    <div className="dd" ref={ref} onKeyDown={onKeyDown}>
      <button
        ref={btnRef}
        type="button"
        className="chat-sidebar-filter"
        aria-label={t.chat.sidebarFilterTip}
        data-tip={t.chat.sidebarFilterTip}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={toggle}
      >
        <Icon glyph={icFilter} size={remoteUi() ? 20 : 14} />
      </button>
      {open && (
        <div className="dd-menu sf-menu" role="menu" ref={menuRef} style={{ position: "fixed", top: pos.top, bottom: pos.bottom, right: pos.right }}>
          <div className="sf-caption">{t.chat.sidebarFilterSort}</div>
          {(["manual", "recent"] as const).map((mode) => option(mode, sortMode === mode, sortLabels[mode], () => onSort(mode), mode))}
          {onAdmin && <>
            <div className="sf-sep" role="separator" />
            <button type="button" role="menuitem" className="dd-item sf-opt" onClick={() => { setOpen(false); onAdmin(); }}>
              <Icon glyph={icSliders} size={16} className="sf-ico" />
              <span className="dd-label">{t.admin.entry}</span>
            </button>
          </>}
        </div>
      )}
    </div>
  );
}

/// 目录组的键是 pathKey(cwd)（Windows 路径带 `C:`，所以不能按「含冒号」判）；
/// 日期/状态桶的键是固定前缀。只有前者值得落盘（7C-6）。
function isDirGroupKey(key: string): boolean {
  return !key.startsWith("date:") && !key.startsWith("state:");
}

function readFoldedSections(): Set<ListSection> {
  try {
    const raw = JSON.parse(localStorage.getItem(FOLDED_SECTIONS_KEY) || "[]");
    return new Set(Array.isArray(raw) ? raw.filter((k): k is ListSection => k === "workspace" || k === "folder") : []);
  } catch {
    return new Set();
  }
}

function readFolded(): Set<string> {
  try {
    const raw = JSON.parse(localStorage.getItem(FOLDED_KEY) || "[]");
    return new Set(Array.isArray(raw) ? raw.filter((k): k is string => typeof k === "string").filter(isDirGroupKey) : []);
  } catch {
    return new Set();
  }
}

/**
 * 对话窗口左侧的会话切换列表，与右侧内容列并排、占满整窗高度。数据与看板同源
 * （get_live_sessions_page），靠 board-changed 广播刷新——它已经过后端合流去抖，
 * 这里不再自设轮询。折叠状态由 ChatWindow 持有（收起后展开入口在标题栏），
 * 本组件收起时整个卸载，数据加载随之停止。
 * memo：ChatWindow 每次击键/每秒审批倒计时都重渲染，不隔断的话上百条 item 的整棵
 * 子树跟着全量重建；父层回调已换稳定引用（resetTo/collapseSidebar 等）配合生效。
 */
export const ChatSidebar = memo(ChatSidebarImpl);

/// 手机列表页把小节右侧的图标钮（全部折叠、视图与排序）挂到大标题那一行的右边，小节标题本身不出：
/// 大标题已经写着「会话」，下面再来一行小字「会话」是重复（2026-12-05 用户要求）。
/// 提供方给一个容器元素；为 null 时照旧画小节行（桌面、宽屏远程页）。
export const SidebarHeaderSlot = createContext<HTMLElement | null>(null);

// 标题 hover 滚动的动画/复位定时器按内层 span 记账（WeakMap，条目卸载自动回收）。
// 为什么不用纯 CSS 动画 + mouseenter 挂类：悬停过程中浏览器会因 transform 移动了
// 命中目标、「⋯」按钮显隐、轮询重渲染等补发 mouseleave/mouseenter 对，每次都重启
// CSS 动画会把进度打回 0——用户实拍到的「滚不起来、卡住」就是这么来的（实测复现：
// 悬停 6s 后文字仍停在开头十几像素）。WAAPI 动画按元素持有，mouseenter 时若还在跑
// 直接返回不重启；mouseleave 也不立刻复位，留 160ms 宽限——成对抖动里的 enter 会
// 取消复位并因守卫返回，动画不间断，真正的离开才收拾干净。
const titleScrollAnims = new WeakMap<HTMLElement, Animation>();
const titleScrollTimers = new WeakMap<HTMLElement, number>();

/** 空列表的下一步。没装任何 CLI 时给「去安装」（新建了也开不起来）；新建页已经开着时只留文字——
 *  原先这里再放一个新建按钮，同屏三个新建入口（UI 调研 shell #16）。拆成子组件：只在空态挂载时
 *  才去取 agent 名单，有会话的常态零开销。手机上没有设置窗（open_settings 远程返 null），不给去安装。 */
function SidebarEmptyNext({ newSessionActive, t }: { newSessionActive: boolean; t: Dict }) {
  const { agents } = useAgents();
  // 名单没取到（旧后端/演示返回非数组）时按「装了」处理，照旧给新建入口。
  const noCli = Array.isArray(agents) && !agents.some((a) => a.installed);
  if (noCli && !remoteUi()) {
    return <button type="button" className="chat-sidebar-retry" onClick={() => openSettingsAt("account")}>{t.newSession.goInstall}</button>;
  }
  if (noCli && remoteUi()) {
    return <p className="chat-sidebar-empty-hint">{t.newSession.installOnHost}</p>;
  }
  if (newSessionActive || noCli) return null;
  return (
    <button
      type="button"
      className="chat-sidebar-retry"
      onClick={() => void openNewSessionWindow().catch(() => {})}
    >{t.sticker.newSession}</button>
  );
}

function ChatSidebarImpl({ activeId, activeItemId = null, itemsState, newSessionActive, approvalAwaitingIds, visibleOrderRef, attentionIdsRef, searchInputRef, width, remoteSettings = false, statusBar, onSelect, onSearchSelect, onSelectItem, onPrefetch, onCollapse, onOpenAdmin, onOpenSettings }: {
  statusBar?: React.ReactNode;
  activeId: number;
  /** 主区正开着未开始草稿时的高亮 id。 */
  activeItemId?: number | null;
  /** 工作区事项全量状态（由 ChatWindow / RemoteSessionList 共享传入）。 */
  itemsState?: ItemsStoreState;
  /** 主区正开着新建会话页：「新建会话」行高亮（对照 Kimi），会话行都不高亮。 */
  newSessionActive?: boolean;
  /** 有待授权请求的非当前会话：靠这里的徽标召唤用户。后端 **会** 为 broker 接管的审批把
   *  窗口切到目标会话（见 pty.rs 的 ensure_approval_window），这里是切换竞态与
   *  「消费者已注册在别的会话」时的兜底。 */
  approvalAwaitingIds: ReadonlySet<number>;
  /** 当前显示顺序的镜像（父层归档跳转用）：归档当前会话后跳「用户看到的下一条」，
   *  两个归档入口（标题菜单/侧栏菜单）取序自此一致。卸载时清空，父层退回后端现查。 */
  visibleOrderRef?: MutableRefObject<number[]>;
  /** 显示顺序里待处理或出错的会话（含等授权的），父层 Alt+Shift+↓ 跳转用。口径同状态点。 */
  attentionIdsRef?: MutableRefObject<Set<number>>;
  /** 搜索框句柄交给父层：Ctrl/Cmd+F 监听在 ChatWindow（侧栏收起后它仍要能把人带回来）。 */
  searchInputRef?: MutableRefObject<HTMLInputElement | null>;
  /** 停靠形态的栏宽（分栏柄拖拽，ChatWindow 持久化）。抽屉形态不传：CSS 的
   *  width:100% 必须生效，内联值会盖掉它。 */
  width?: number;
  /** 宽屏远程页（iPad 横屏、桌面浏览器）在侧栏头放手机设置齿轮：齿轮原本只在手机列表页头，
   *  宽屏走停靠侧栏、不进列表页，主题和保持唤醒找不到入口（调研 m7）。 */
  remoteSettings?: boolean;
  onSelect: (id: number) => void;
  /** 搜索框按 Enter 选中会话后回调（供外壳移焦到输入框）。 */
  onSearchSelect?: (id: number) => void;
  /** 选中未开始的草稿：直接带着草稿正文和截图打开新建页，按发送即原地开聊。 */
  onSelectItem?: (itemId: number) => void;
  /** 预取首屏（父层 historyCache）：手指按下、鼠标悬停片刻即触发，点进去时多半已有快照。 */
  onPrefetch?: (id: number) => void;
  onCollapse: () => void;
  /** 打开会话管理页（视图与排序菜单底部的「会话管理」）。不传就不显示这一项。 */
  onOpenAdmin?: () => void;
  /** 打开应用内设置页（底栏「打开设置」按钮）。未传时经 openSettings 触发事件或后端命令。 */
  onOpenSettings?: () => void;
}) {
  const t = useT();
  const headerSlot = useContext(SidebarHeaderSlot);
  // 悬停预取的延时：鼠标划过列表不该每条都读一遍，停留这么久才算「可能要点」。
  const prefetchTimerRef = useRef(0);
  useEffect(() => () => window.clearTimeout(prefetchTimerRef.current), []);
  // null = 首次加载尚未完成：与「真空」区分，避免首帧误闪「暂无会话」。
  const [sessions, setSessions] = useState<LiveSession[] | null>(null);
  const [foldedItemGroups, setFoldedItemGroups] = useState<Set<string>>(() => new Set());
  // 子会话归属由一次侧栏层级索引补齐。不要逐行读取 delegation_get，避免长列表把
  // IPC 放大成 N+1。旧后端没有该命令时回退为空索引，所有会话仍保留为可进入的普通行。
  const [delegationLinks, setDelegationLinks] = useState<DelegationSessionLink[]>([]);
  const delegationLinkReadSeq = useRef(0);
  useEffect(() => {
    if (!sessions) {
      setDelegationLinks([]);
      return;
    }
    const seq = ++delegationLinkReadSeq.current;
    let active = true;
    void delegationSessionLinks().then((rows) => {
      if (!active || seq !== delegationLinkReadSeq.current) return;
      setDelegationLinks(Array.isArray(rows) ? rows : []);
    }).catch(() => {
      if (active && seq === delegationLinkReadSeq.current) setDelegationLinks([]);
    });
    return () => { active = false; };
  }, [sessions]);
  // 首载失败（sessions 仍是 null）不是「暂无会话」：记失败态渲染可重试的错误行，
  // 否则后端故障会被读成「会话全没了」。已有列表时的刷新失败不进此态（保留现状，
  // 下一轮 board-changed 再试）。
  const [loadFailed, setLoadFailed] = useState(false);
  // 搜索请求失败时不能继续展示上一个关键词的结果，否则用户会把旧列表当成当前结果。
  const [searchLoadFailed, setSearchLoadFailed] = useState(false);
  // 已有列表时的刷新连续失败 ≥3 次才挂「同步中断」（与对话页 C-18 同阈值同文案）：
  // 不提示的话列表照旧显示，状态点却定格在断开前那一刻，手机上桌面一睡，绿点能一直
  // 亮着骗人。一次抖动不算，下一轮刷新成功即撤。
  const [syncLost, setSyncLost] = useState(false);
  const refreshFailStreakRef = useRef(0);
  // 接续链弹层（跨 provider 切换的回看入口）：点链徽标时惰性取链上各段。
  // 翻页用「从头取 limit 条」而不是游标续传：整段重取让 board-changed 刷新走同一条
  // 路径，不必维护「已加载的页」这份额外状态。到底与否看后端带回的 next_cursor。
  const [limit, setLimit] = useState(PAGE_LIMIT);
  const [reachedEnd, setReachedEnd] = useState(false);
  // 翻页请求在途：state 供 loading 行渲染；ref 同步镜像挡快速连滚——两个 scroll 事件
  // 可能落在同一次渲染提交前，state 版守卫看不出第一发已经把 limit 抬上去了。
  const [growing, setGrowing] = useState(false);
  const growingRef = useRef(false);
  const mountedRef = useRef(true);
  const limitRef = useRef(limit);
  limitRef.current = limit;
  // 行级结构共享的缓存（键 = session.id，只增不清，量级是本窗口见过的会话数）。
  const rowCacheRef = useRef<RowCache<LiveSession>>(new Map());
  const listRef = useRef<HTMLElement>(null);
  // 搜索框句柄：父层的 searchInputRef 是可选的，侧栏自己的焦点兜底（S-2/S-8）另持一份。
  const searchBoxRef = useRef<HTMLInputElement | null>(null);
  // 外部切换（贴纸/快捷键/审批召唤等不经由本列表点击的路径）后，当前项可能滚在视口外，
  // 高亮看不见等于没切。activeId 变化时把它滚回可视区；用户自己点击的切换本来就在
  // 视口内，block:"nearest" 下是 no-op，不打断浏览。
  useEffect(() => {
    // jsdom 无 scrollIntoView，可选调用兜底（与 composerCompletion 同法）。
    (listRef.current?.querySelector(".chat-sidebar-item.is-active") as HTMLElement | null)
      ?.scrollIntoView?.({ block: "nearest" });
  }, [activeId]);
  // 目录筛选:选中的 cwd 走后端的**专用 cwd 参数**(斜杠归一后精确比较,子目录一并命中),
  // 不是 search 的子串 LIKE——理由见下面 load 里的注释。分页与排序仍全在后端做:前端过滤
  // 只能过滤「已加载的这一页」,筛出来的清单是残缺的。
  const [dirFilter, setDirFilter] = useState<string | null>(null);
  const dirFilterRef = useRef(dirFilter);
  dirFilterRef.current = dirFilter;
  // 已归档视图:数据走后端现成的 "archived" 过滤(与设置页 ArchivedSessions 同一通道),
  // 条目菜单里自然出现「取消归档」——归档(卡片菜单)与取回自此对称。不落盘:临时视图。
  const [archivedView, setArchivedView] = useState(false);
  // 「工作空间」页签（对照 Kimi Code 的第三个页签）：列表换成工作区目录，不落盘。
  const [workspacesView, setWorkspacesView] = useState(false);
  const sidebarTab = workspacesView ? "workspaces" : archivedView ? "done" : "open";
  const selectSidebarTab = useCallback((key: (typeof SIDEBAR_TABS)[number]) => {
    setWorkspacesView(key === "workspaces");
    if (key !== "workspaces") setArchivedView(key === "done");
  }, []);
  const sidebarTabs = useTablist({ keys: SIDEBAR_TABS, active: sidebarTab, onSelect: selectSidebarTab });
  const archivedViewRef = useRef(archivedView);
  archivedViewRef.current = archivedView;
  const [dirs, setDirs] = useState<string[]>([]);
  // 虚拟工作区的名字（中枢目录显示成名字，见 workspaces.ts）：名册变了要重算标签。
  const workspaces = useWorkspaces();
  // 目录筛选下拉的显示名：同名目录（路径不同）带上上一级目录消歧——不消歧时用户面对
  // 一排「codebase」无从分辨（实拍反馈）。上一级仍同名的（祖父级才不同）极罕见，不再加深。
  const dirOptions = useMemo(() => {
    const counts = new Map<string, number>();
    // 名册里有、清单里还没有的工作区（刚建好、还没开过会话）接在后面：清单只在会话变动时重拉，
    // 不补的话新建完工作区页签里看不到，要刷新才出来（开发版实测）。
    const listed = new Set(dirs.map(pathKey));
    const all = [...dirs, ...workspaces.filter((ws) => !ws.hidden && !listed.has(pathKey(ws.hub))).map((ws) => ws.hub)];
    for (const cwd of all) {
      const name = folderName(cwd);
      counts.set(name, (counts.get(name) ?? 0) + 1);
    }
    return all.map((cwd) => {
      const name = folderName(cwd);
      // 工作区只显示用户起的名字：它的上一级是 Meowo 的存放目录（workspaces），拿来消歧只会显示成
      // 「workspaces/meowo」（2026-12-06 用户手机实拍，工作区和同名文件夹撞名）。撞名时由文件夹那边带前缀。
      if (workspaceOf(cwd) || (counts.get(name) ?? 0) <= 1) return { value: cwd, label: name };
      const parent = parentSegment(cwd);
      return { value: cwd, label: parent ? `${parent}/${name}` : name };
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps -- folderName 读虚拟工作区名册，名册变了要重算
  }, [dirs, workspaces]);
  // 分组方式默认不分组:不用的人一个像素都感知不到。旧布尔开关(只有按目录一档)自动迁移。
  // 分组不再可选（2026-12-06 用户：「取消按工作区分组这个」）：固定按「工作区 / 会话」两节分组。
  const groupMode: GroupMode = "dir";
  // 排序方式默认「创建时间」，同分组一样落盘。不默认「最近活跃」：几个会话同时在跑时，
  // 每来一条事件就换一次位置，列表顶部一直在跳，点都点不准（用户反馈）。按创建时间，
  // 新会话出现在顶上，之后位置不动。
  const [sortMode, setSortMode] = useState<SortMode>(readSidebarSortMode);
  // 「创建时间」交给后端分页（后端按 started_at 倒序扫），否则只能重排已加载的一页：
  // 新建但一直没动的会话可能根本不在第一页。load 是稳定回调，读 ref。
  const sortModeRef = useRef(sortMode);
  sortModeRef.current = sortMode;
  // 折叠的组(按 pathKey)。侧栏收起时本组件整个卸载,不落盘的话回来全展开了。
  const [folded, setFolded] = useState<Set<string>>(readFolded);
  const [foldedSections, setFoldedSections] = useState<Set<ListSection>>(readFoldedSections);

  // 会话搜索:输入防抖 300ms 后下沉后端(searchRef 是 load 的同步读源)。
  // 不落盘——搜索是临时视图,残留的词会让下次打开的列表被静默过滤(看板踩过同款坑)。
  const [search, setSearch] = useState("");
  // 工作空间页签里顶部搜索框改为过滤工作区（对照 Kimi「搜索会话或工作区」）：名称或路径包含即中。
  const workspaceOptions = useMemo(() => {
    const q = search.trim().toLowerCase();
    return q ? dirOptions.filter((option) => option.label.toLowerCase().includes(q) || option.value.toLowerCase().includes(q)) : dirOptions;
  }, [dirOptions, search]);
  const searchRef = useRef("");
  // 「只看某家 Agent」（对话里 `/resume` 打开，见 chat/sidebarAgentFilter）：只筛已加载的会话，翻页照常。
  const [agentFilter, setAgentFilter] = useState<SidebarAgentFilter | null>(takePendingSidebarAgentFilter);
  useEffect(() => onSidebarAgentFilter(setAgentFilter), []);
  // 当前列表是按哪个词拉回来的（S-8 的 Enter 打开首条命中要它：词与结果对得上才开）。
  const loadedQueryRef = useRef("");
  // searchRef 是防抖后（300ms）才落的 load 读源。深度搜索另外用上下文 ref 判定回包是否仍然有效。
  // 对话内容全文搜索(显式动作):LIKE 只覆盖标题/目录/最近往来,正文要靠后端扫
  // transcript 文件——点「搜索对话内容」才发,不随击键。结果与词绑定,词一变即作废。
  const [deepHits, setDeepHits] = useState<TranscriptSearchHit[] | null>(null);
  const [deepSearching, setDeepSearching] = useState(false);
  const deepSearchContextRef = useRef("");
  const deepSearchContext = `${search.trim()}|${archivedView ? "archived" : "all"}`;
  deepSearchContextRef.current = deepSearchContext;
  useEffect(() => {
    setDeepHits(null);
    // 关键词或会话页签变化时，旧请求仍可能在后台结束，但不能继续占住新查询的按钮。
    setDeepSearching(false);
  }, [search, archivedView, workspacesView]);
  const runDeepSearch = () => {
    const q = search.trim();
    if (!q || deepSearching) return;
    const context = `${q}|${archivedView ? "archived" : "all"}`;
    setActionError(null);
    setDeepSearching(true);
    searchChatTranscripts(q, archivedView ? "archived" : "all")
      // 词已变则丢弃回包(与 load() 的词校验同款):在途期间用户改了搜索词,
      // useEffect([search]) 已把 deepHits 清成 null,旧词结果落地会在新词视图下显错命中。
      .then((hits) => {
        if (mountedRef.current && deepSearchContextRef.current === context) setDeepHits(hits);
      })
      .catch((error) => {
        if (mountedRef.current && deepSearchContextRef.current === context) {
          fail(t.chat.sidebarSearchFailed, error, { label: t.chat.sidebarRetry, run: () => runDeepSearchRef.current() });
        }
      })
      .finally(() => {
        if (mountedRef.current && deepSearchContextRef.current === context) setDeepSearching(false);
      });
  };
  const runDeepSearchRef = useRef(runDeepSearch);
  runDeepSearchRef.current = runDeepSearch;

  // refresh = 整段重取替换（首载 / board-changed）；grow = 翻页，只把新条目**追加到尾部**。
  // 追加而非替换：后端对整页做 connected-first 排序，扩大 limit 可能把更深处的活会话
  // 顶到列表最上方——用户正停在底部等下一页，上方插行会让视口内容跳走。已加载段的
  // 重排交给下一次 refresh（那时用户多半不在翻页途中）。
  const load = useCallback((mode: "refresh" | "grow"): Promise<void> => {
    const { revision, pending } = sidebarArchiveState();
    const lim = limitRef.current;
    const dir = dirFilterRef.current;
    // 目录走专用 cwd 参数(后端斜杠归一后精确比较),不复用 search 的子串 LIKE——
    // 那会让另一种斜杠写法的会话整批消失,还把兄弟目录/标题命中漏进来。
    // 搜索走 search 参数(标题/cwd/项目名 LIKE,与看板同一条后端通道):会话上百条时
    // 靠滚动翻页找会话的路是断的,此前只能退回看板去搜。
    const q = searchRef.current.trim() || null;
    const arch = archivedViewRef.current;
    const order = sortModeRef.current === "manual" ? "manual" : "activity";
    return getLiveSessionsPage(arch ? "archived" : "all", q, null, lim, dir, false, false, order, false, true)
      .then((page) => {
        if (!mountedRef.current) return;
        // 排序切换期间发出的旧请求：装的是另一种顺序的首页，丢弃。
        if ((sortModeRef.current === "manual" ? "manual" : "activity") !== order) return;
        // 切目录/改搜索词/切归档视图期间发出的旧请求回来了:它装的是旧条件的会话,
        // 原样落盘会让列表与筛选状态对不上。丢弃。
        if (dirFilterRef.current !== dir) return;
        if (archivedViewRef.current !== arch) return;
        if ((searchRef.current.trim() || null) !== q) return;
        if (revision !== sidebarArchiveState().revision) return loadRef.current(mode);
        setReachedEnd(page.next_cursor === null);
        if (mode === "refresh") {
          loadedQueryRef.current = q ?? "";
          setLoadFailed(false);
          setSearchLoadFailed(false);
          refreshFailStreakRef.current = 0;
          setSyncLost(false);
        }
        // 行级结构共享(与看板共用 reconcileRows):board-changed 多为空转刷新,不做这层的话
        // 每 400ms 就是「整表重取 + 重建几百个卡片元素 + 全表 DOM reconcile」,而侧栏没有
        // 虚拟化、几百条全在 DOM 里。命中时整表引用不变,setState 直接短路。
        const items = pending.size ? page.items.filter((row) => pending.get(row.session.id)?.archived !== !arch) : page.items;
        const fresh = reconcileRows(rowCacheRef.current, items);
        // 记下列表已知的标题/agent/目录：点进去首读未回时顶栏先用它（historyCache.peekSessionMeta）。
        for (const row of page.items) {
          noteSessionMeta(row.session.id, { title: row.task_title, provider: row.provider, cwd: row.cwd });
        }
        if (mode === "grow") {
          setSessions((prev) => {
            if (!prev) return fresh;
            const seen = new Set(prev.map((s) => s.session.id));
            return [...prev, ...fresh.filter((s) => !seen.has(s.session.id))];
          });
        } else {
          setSessions((prev) => (prev && sameRefs(prev, fresh) ? prev : fresh));
        }
      })
      .catch(() => {
        if (!mountedRef.current || dirFilterRef.current !== dir || archivedViewRef.current !== arch
          || (searchRef.current.trim() || null) !== q
          || (sortModeRef.current === "manual" ? "manual" : "activity") !== order) return;
        // 翻页失败：limit 退回上一页的量。不退的话 loading 行永远挂着、重滚也发不出
        // 请求（limit 已被抬高，唯一能救场的只剩恰好路过的 board-changed）。
        if (mode === "grow") setLimit((n) => Math.max(PAGE_LIMIT, n - PAGE_LIMIT));
        // 首载失败保留 sessions === null 并进失败态（渲染「加载失败·重试」）：
        // 降级成空列表会把「后端故障」读成「会话全没了」；已有列表时的刷新失败
        // 保留现状即可，下一轮 board-changed 会再试。
        if (mode === "refresh") {
          if (q) {
            // 搜索失败时清掉旧结果。旧结果与当前关键词无关，继续展示会让失败看起来像是
            // 搜索成功但没有匹配项。
            setSessions(null);
            setSearchLoadFailed(true);
          } else {
            setLoadFailed(true);
          }
          refreshFailStreakRef.current += 1;
          if (refreshFailStreakRef.current >= 3) setSyncLost(true);
        }
      })
      .finally(() => {
        const current = mountedRef.current
          && dirFilterRef.current === dir
          && archivedViewRef.current === arch
          && (searchRef.current.trim() || null) === q
          && (sortModeRef.current === "manual" ? "manual" : "activity") === order;
        if (mode === "grow" && current) {
          growingRef.current = false;
          if (mountedRef.current) setGrowing(false);
        }
      });
  }, []);
  const loadRef = useRef(load);
  loadRef.current = load;

  // 目录清单与会话列表同源于库。随 board-changed 一起刷（节流由 useBoardRefresh 统一做）:
  // 只在挂载取一次的话，新目录里刚建的会话在筛选下拉里找不到，直到重开侧栏。
  const refreshDirs = useCallback(() => {
    // 手机收不到 workspaces-changed，随工作区清单一起重拉名册（桌面多一次轻量读，无妨）。
    void refreshWorkspaces();
    recentCwds(DIR_LIMIT)
      .then((list) => {
        if (!mountedRef.current) return;
        // 后端按原始字符串去重;同一目录可能因历史数据斜杠方向不同而重复。这里按归一
        // key 再去一次重,保留首次出现(最近活跃)的原始写法做显示;筛选走后端的 cwd
        // 参数,双方都斜杠归一后精确比较,选哪种写法都能命中两种存法的会话。
        const seen = new Set<string>();
        setDirs(list.filter((cwd) => {
          const key = pathKey(cwd);
          if (!cwd || seen.has(key)) return false;
          seen.add(key);
          return true;
        }));
      })
      .catch(() => {});
  }, []);
  const refreshDirsRef = useRef(refreshDirs);
  refreshDirsRef.current = refreshDirs;

  // board-changed 订阅 + 节流统一在 useBoardRefresh（订阅只建一次、不随 limit 重建：
  // unlisten → 新 listen 之间有异步空窗，恰落在空窗里的事件会被吞掉）。
  useBoardRefresh(() => {
    void loadRef.current("refresh");
    refreshDirsRef.current();
  });
  useEffect(() => {
    mountedRef.current = true;
    void loadRef.current("refresh");
    refreshDirsRef.current();
    return () => {
      mountedRef.current = false;
    };
  }, []);

  // limit 变大（滚动翻页）→ 拉一次 grow。失败回退会把 limit 改小，不能据此再发请求，
  // 否则「失败 → 回退 → 又触发加载」原地打转。
  const prevLimitRef = useRef(PAGE_LIMIT);
  useEffect(() => {
    const grew = limit > prevLimitRef.current;
    prevLimitRef.current = limit;
    if (grew) void loadRef.current("grow");
  }, [limit]);

  // 切目录 = 换一份数据源:整段重取,并把翻页状态清回首页(不清的话新目录一上来就
  // 顶着上一个目录翻到的 limit,一次拉几百条)。首挂载不重复触发(那次由挂载 effect 发)。
  const prevDirRef = useRef<string | null>(null);
  const dirTouchedRef = useRef(false);
  useEffect(() => {
    if (!dirTouchedRef.current) {
      dirTouchedRef.current = true;
      prevDirRef.current = dirFilter;
      return;
    }
    if (prevDirRef.current === dirFilter) return;
    prevDirRef.current = dirFilter;
    // limitRef 必须**当场**改回去:load 立刻就读它,而 setLimit 要等下一次渲染才落到
    // limitRef 上——只 setLimit 的话,切目录后的首个请求仍带着上一个目录翻到的 limit。
    prevLimitRef.current = PAGE_LIMIT;
    limitRef.current = PAGE_LIMIT;
    setLimit(PAGE_LIMIT);
    setReachedEnd(false);
    setSessions(null);
    // 换数据源即回到首载语义：失败态一并清零，否则新条件的首载会先闪一行旧错误。
    setLoadFailed(false);
    setSearchLoadFailed(false);
    // 在途的 grow 归属上一个目录:它的响应已被 search 守卫丢弃,这里把闸门也放开,
    // 否则新目录要等那个作废的请求 settle 才能翻页。
    growingRef.current = false;
    setGrowing(false);
    void loadRef.current("refresh");
  }, [dirFilter]);

  // 在「手动排序」与其它排序之间切换 = 后端换了扫描顺序,首页内容可能完全不同:回到
  // 首页重取(与切目录同一套重置语义)。最近活动 ↔ 按名称只是前端重排,不必重取。
  const prevOrderRef = useRef(sortMode === "manual");
  useEffect(() => {
    const byCreated = sortMode === "manual";
    if (prevOrderRef.current === byCreated) return;
    prevOrderRef.current = byCreated;
    prevLimitRef.current = PAGE_LIMIT;
    limitRef.current = PAGE_LIMIT;
    setLimit(PAGE_LIMIT);
    setReachedEnd(false);
    setLoadFailed(false);
    setSearchLoadFailed(false);
    growingRef.current = false;
    setGrowing(false);
    void loadRef.current("refresh");
  }, [sortMode]);

  // 切换已归档视图 = 换数据源:与切目录同一套重置语义。
  const prevArchRef = useRef(false);
  useEffect(() => {
    if (prevArchRef.current === archivedView) return;
    prevArchRef.current = archivedView;
    prevLimitRef.current = PAGE_LIMIT;
    limitRef.current = PAGE_LIMIT;
    setLimit(PAGE_LIMIT);
    setReachedEnd(false);
    setSessions(null);
    // 换数据源即回到首载语义：失败态一并清零，否则新条件的首载会先闪一行旧错误。
    setLoadFailed(false);
    setSearchLoadFailed(false);
    growingRef.current = false;
    setGrowing(false);
    void loadRef.current("refresh");
  }, [archivedView]);

  // 搜索词变化:防抖 300ms 重取首页(翻页状态清回首页,与切目录同一套语义)。
  // 不清 sessions——保留旧列表到新结果落地,避免每敲一个字闪一次加载占位。
  const searchTouchedRef = useRef(false);
  useEffect(() => {
    if (!searchTouchedRef.current) {
      searchTouchedRef.current = true;
      return;
    }
    // 工作区页签的搜索是本地过滤，不要为每个字向后端发会话请求。离开工作区时再按当前词加载。
    if (workspacesView) return;
    setSearchLoadFailed(false);
    const timer = window.setTimeout(() => {
      searchRef.current = search;
      prevLimitRef.current = PAGE_LIMIT;
      limitRef.current = PAGE_LIMIT;
      setLimit(PAGE_LIMIT);
      setReachedEnd(false);
      growingRef.current = false;
      setGrowing(false);
      void loadRef.current("refresh");
    }, 300);
    return () => window.clearTimeout(timer);
  }, [search, workspacesView]);

  // Ctrl/Cmd+F 聚焦搜索框的监听在 ChatWindow（侧栏收起时本组件整体卸载，挂在这里的
  // 快捷键会跟着静默失效）；本组件只把搜索框句柄经 searchInputRef 交出去。

  // 会话操作菜单:与看板卡片是同一个 CardContextMenu、同一批动作(置顶/重命名/归档/
  // 新建会话/打开目录/结束会话)。两处共用一个组件是刻意的——菜单项一旦各写一份,迟早
  // 会一边有、另一边没有。触发方式:条目右键,或条目上的「⋯」按钮。
  const [ctxMenu, setCtxMenu] = useState<{ sid: number; x: number; y: number } | null>(null);
  // 触发方式跟随「卡片菜单」设置(card_menu_mode),与看板同一个开关、同一套语义:
  // button = 条目上的「⋯」按钮,context = 右键。**二选一**,不同时存在——两个入口并存
  // 时,改设置的人会以为没生效(另一个还在),不改的人则平白多一个不知从哪来的按钮。
  // 首帧占位与后端真实默认(button)一致,与看板同步改过——占位 context 会让 ⋯ 按钮延迟弹入。
  const [menuMode, setMenuMode] = useState<CardMenuMode>("button");
  // 远程钉死 button 档:桌面设置若是 context(仅右键),触屏根本够不着菜单。
  // 工作区组的手动顺序（设置里的 workspace_order）：桌面 / 手机拖分组头写入，两端读同一份。
  const [workspaceOrder, setWorkspaceOrder] = useState<readonly string[]>([]);
  // 固定的常用工作区（设置里的 pinned_workspaces）：工作区页签标图钉，按工作区分组时这些组排最前。
  const [pinnedWorkspaces, setPinnedWorkspaces] = useState<readonly string[]>([]);
  const pinnedKeys = useMemo(() => new Set(pinnedWorkspaces.map(pathKey)), [pinnedWorkspaces]);
  // 「显示外部会话」由后端过滤列表与目录候选；改了它后端会广播 board-changed，上面的
  // useBoardRefresh 随之重拉，这里不必盯这个字段。
  useSettingsEffect((s) => {
    setMenuMode(remoteUi() ? "button" : (s.card_menu_mode ?? "button"));
    setWorkspaceOrder(s.workspace_order ?? []);
    setPinnedWorkspaces(s.pinned_workspaces ?? []);
  });
  // 菜单内容按 id 现查:刷新后置顶/归档态自动跟上,会话消失则菜单自然收起。
  const ctxItem = ctxMenu ? (sessions ?? []).find((s) => s.session.id === ctxMenu.sid) ?? null : null;
  // 置顶与看板共用同一份 localStorage(键沿用 meowo-starred,改键会丢用户已有数据),
  // 两个界面看到的是同一批置顶会话,且都排到最前(见下方 ordered)。
  // 置顶集：与看板/对话窗标题菜单共用 useStarred（同一份写入口 + 双通道同步）。
  const { starred, toggleStar } = useStarred();
  // 重命名:与看板一样就地编辑。
  // 草稿文本不在这里——住在 EditorInput 的局部状态里,按键不触发侧栏整表重渲染。
  const [editingId, setEditingId] = useState<number | null>(null);
  // 重命名失败时带回编辑框的草稿（S-4）：编辑框先关、再异步失败，不留住的话用户输的新名字就没了。
  const [editDraft, setEditDraft] = useState<string | null>(null);
  // 动作失败必须可见:静默吞掉的话,用户点了「重命名」只会看到名字没变,以为是自己没点上。
  // S-4/S-5（走查 2026-11-12）：原先 4s 自动消失、多数只有「操作失败，请稍后再试」。现在
  // text 说哪个动作没成，reason 是 formatBackendError 映射的原因，能重来的给 action 按钮；
  // 不再计时消失，留到用户点 × 或做下一个动作（含原因的提示 4 秒读不完，worktree 删除失败
  // 那种「某程序占着目录」更是要读完才知道下一步）。
  const [actionError, setActionError] = useState<SidebarNotice | null>(null);
  const fail = (text: string, error?: unknown, action?: SidebarNotice["action"]) => {
    const reason = error === undefined ? "" : formatBackendError(error, t.locale).trim();
    setActionError({ text, reason: reason || undefined, action });
  };

  // 键盘动作之后把焦点放回列表里的某一行（S-2/S-3）：被操作的行卸载或重排后焦点会掉到 body，
  // 键盘用户只能从窗口顶上重新 Tab。下一拍按 data-session-id 找（与 keyboardMove 同法）；
  // 行已不在就退到搜索框，总之不留在 body。
  const focusRow = (id: number | null) => {
    window.setTimeout(() => {
      if (!mountedRef.current) return;
      const row = id == null ? null : listRef.current?.querySelector<HTMLElement>(`.chat-sidebar-item[data-session-id="${id}"]`);
      if (row) row.focus();
      else if (document.activeElement === document.body || !document.activeElement) searchBoxRef.current?.focus();
    }, 0);
  };

  const startRename = (item: LiveSession) => {
    setActionError(null);
    setEditDraft(null);
    setEditingId(item.session.id);
  };
  const submitRename = (item: LiveSession, draft: string, byKey = false) => {
    const title = draft.trim();
    const id = item.session.id;
    if (title && title !== item.task_title) {
      renameSession(item.cwd, item.session.cc_session_id, title, item.provider)
        .catch((error) => {
          if (!mountedRef.current) return;
          // S-4：带着草稿重新打开编辑框（autoFocus 接住焦点），用户改一个字再回车即重试。
          setEditDraft(draft);
          setEditingId(id);
          fail(t.chat.sidebarRenameFailed, error);
        });
    }
    setEditingId(null);
    setEditDraft(null);
    if (byKey) focusRow(id);
  };
  const cancelRename = (id: number) => {
    setEditingId(null);
    setEditDraft(null);
    focusRow(id);
  };
  // 归档动作(单条/批量)与撤销条统一走 useSessionActions(C-13):与对话窗标题菜单同一条
  // set_archived、同一个「下一条」取序(按当前可见顺序取当前条之后的第一条)、同一个 8s 撤销窗。
  const { archive: archiveSessions } = useSessionActions({
    onNavigate: onSelect,
    onError: (reason) => setActionError({ text: t.chat.sidebarArchiveFailed, reason: reason || undefined }),
  });
  // 「标记完成」会不会结束在干活的 Agent（S-1）：口径同状态点（sessionTone），外加待授权徽标那批。
  const isWorking = (item: LiveSession) =>
    approvalAwaitingIds.has(item.session.id)
    || markDoneEndsWork(liveSessionTone(item));
  // 用户眼前的行序（折叠组里没画出来的不算）：连选、标记完成后的焦点去向都按它。
  const visibleIds = () => (renderedGroups ? renderedGroups.flatMap((entry) => entry.shown) : (ordered ?? []))
    .flatMap((item) => [item, ...(childrenByParent.get(item.session.id) ?? [])])
    .map((item) => item.session.id);
  // 批量标记完成:Ctrl/Cmd+点击(或右键菜单)进入多选,多选态下点整行即增删,
  // 底部「取消」或 Esc 清空退出。选中集按 id,刷新/翻页不受影响。
  const [selectedIds, setSelectedIds] = useState<ReadonlySet<number>>(() => new Set());
  // 搜索、目录和页签改变后，旧选择不再属于用户眼前的结果集。清掉它也避免隐藏的运行中
  // 会话被后续批量操作误处理，并让选择数量始终对应当前列表。
  useEffect(() => {
    setSelectedIds((prev) => (prev.size === 0 ? prev : new Set()));
  }, [search, dirFilter, archivedView, workspacesView, agentFilter]);
  useEffect(() => {
    if (selectedIds.size === 0) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      // 截停:多选态的 Esc 只清选择,不落到窗口级「拒绝审批」。
      event.preventDefault();
      setSelectedIds(new Set());
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [selectedIds]);
  // Shift+点击连选的锚点:最近一次单点增删的那条(没有就从当前打开的会话起,同文件管理器)。
  const selectAnchorRef = useRef<number | null>(null);
  const toggleSelected = (id: number) => {
    selectAnchorRef.current = id;
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  };
  // 整组增删(组头勾选圈):清理旧会话是「按日期分组 → 勾上『更早』整组 → 归档」一次做完
  // (对照 Kimi 会话管理页的按更新时间筛选再批量),不必逐条点几十下。组里已全选则整组取消。
  const toggleGroupSelected = (items: LiveSession[]) =>
    setSelectedIds((prev) => {
      const next = new Set(prev);
      const all = items.every((item) => prev.has(item.session.id));
      for (const item of items) {
        if (all) next.delete(item.session.id);
        else next.add(item.session.id);
      }
      return next;
    });
  const archiveSelected = async () => {
    const ids = [...selectedIds];
    if (ids.length === 0) return;
    const targets = (sessions ?? []).filter((item) => selectedIds.has(item.session.id));
    if (!(await confirmMarkDone(targets.map((item) => ({ working: isWorking(item) })), t))) return;
    if (!mountedRef.current) return;
    setActionError(null);
    // S-2：操作条随选中集清空而卸载，焦点会掉到 body；落到被摘掉那批之后的第一条（没有就往前找）。
    const shown = visibleIds();
    const lastPicked = [...shown].reverse().find((id) => selectedIds.has(id)) ?? ids[ids.length - 1];
    const focusNext = ids.includes(activeId) ? null : pickNextAfterArchive(shown, ids, lastPicked);
    setSelectedIds(new Set());
    // 乐观整批摘除;当前打开的也在其中时跳「下一条」(取序与对话窗归档一致,见 useSessionActions)。
    setSessions((prev) => prev?.filter((s) => !ids.includes(s.session.id)) ?? prev);
    void archiveSessions({
      ids,
      visibleOrder: (ordered ?? []).map((s) => s.session.id),
      activeId,
      onFailure: () => void loadRef.current("refresh"),
      errorMessage: (reason) => formatBackendError(reason, t.locale),
    });
    // 归档的含当前打开的会话时，跳到下一条并由对话窗接住焦点（输入框），这里不抢。
    if (!ids.includes(activeId)) focusRow(focusNext);
  };
  // 组头「全部标记完成」（2026-12-06 用户：「我希望我能移除这些目录」）：进行中列表里一个目录在，是因为
  // 里面还有没完成的会话；把它们全部标记完成，这个目录就从列表里走了，会话进「已完成」，撤销条照常给。
  // 列表按页加载，组里只有已加载的那几条：按目录向后端拉齐没完成的（同会话管理页「选中全部」），
  // 再并上组里已加载的（worktree 会话归在原项目组里，cwd 不同，按目录查不到）。
  const archiveGroup = async (cwd: string | null, items: readonly LiveSession[]) => {
    const targets = new Map(items.map((item) => [item.session.id, item]));
    if (cwd) {
      try {
        for (let page = 0; ; page += 1) {
          const result = await getSessionAdminPage({ workspaces: [cwd], status: "open", updatedBeforeDays: null, page, pageSize: 200 });
          for (const row of result.items) targets.set(row.session.id, row);
          if (result.items.length < 200) break;
        }
      } catch {
        // 拉不齐就只处理眼前这几条：剩下的下次刷新还在，不会凭空丢。
      }
    }
    const list = [...targets.values()].filter((item) => !item.archived);
    if (list.length === 0 || !mountedRef.current) return;
    if (!(await confirmMarkDone(list.map((item) => ({ working: isWorking(item) })), t))) return;
    if (!mountedRef.current) return;
    setActionError(null);
    const ids = list.map((item) => item.session.id);
    const focusNext = ids.includes(activeId) ? null : pickNextAfterArchive(visibleIds(), ids, ids[0]);
    setSessions((prev) => prev?.filter((s) => !ids.includes(s.session.id)) ?? prev);
    void archiveSessions({
      ids,
      visibleOrder: (ordered ?? []).map((s) => s.session.id),
      activeId,
      onFailure: () => void loadRef.current("refresh"),
      errorMessage: (reason) => formatBackendError(reason, t.locale),
    });
    if (!ids.includes(activeId)) focusRow(focusNext);
  };
  const toggleArchived = async (item: LiveSession) => {
    const target = !item.archived;
    const id = item.session.id;
    if (target && !(await confirmMarkDone([{ working: isWorking(item) }], t))) return;
    if (!mountedRef.current) return;
    setActionError(null);
    // S-2：被摘掉的那一行原本握着焦点（菜单关闭时还给它），落到下一条。
    const focusNext = id === activeId ? null : pickNextAfterArchive(visibleIds(), [id], id);
    // 归档 = 从 "all" 里消失,乐观摘掉(不等 IPC 往返),失败重取拉回。当前打开的那条也照摘:
    // 已归档 = 已收纳,列表里就不该再有它,哪怕右边还开着它的对话。
    setSessions((prev) => prev?.filter((s) => s.session.id !== id) ?? prev);
    if (target) {
      // 归档的正是当前打开的这条:右边也跟着跳到「下一条」(取序同对话窗,见 useSessionActions)。
      void archiveSessions({
        ids: [id],
        visibleOrder: (ordered ?? []).map((s) => s.session.id),
        activeId,
        onFailure: () => void loadRef.current("refresh"),
        errorMessage: (reason) => formatBackendError(reason, t.locale),
      });
      if (id !== activeId) focusRow(focusNext);
      return;
    }
    // 「已完成」页里恢复进行中，同样从这一页消失。
    if (id !== activeId) focusRow(pickNextAfterArchive(visibleIds(), [id], id));
    setArchived(id, false).catch((error) => {
      if (!mountedRef.current) return;
      fail(t.chat.sidebarReopenFailed, error);
      void loadRef.current("refresh");
    });
  };
  const endSession = (item: LiveSession) => {
    setActionError(null);
    void confirmStopSession(item.session.id, { title: t.chat.endSession, message: t.chat.endSessionConfirm })
      .catch((error) => { if (mountedRef.current) fail(t.chat.sidebarEndFailed, error, { label: t.chat.sidebarRetry, run: () => endSession(item) }); });
  };
  const openMenuAt = (item: LiveSession, x: number, y: number) => setCtxMenu({ sid: item.session.id, x, y });

  const changeSortMode = (mode: SortMode) => {
    setSortMode(mode);
    localStorage.setItem(SORT_MODE_KEY, mode);
  };
  // 只有**目录**分组的折叠值得记住：目录键是稳定的路径。日期桶（`date:today`）与状态桶
  // 的键固定、内容天天换，落盘等于「昨天折起来的今天照样折着」，新会话凭空消失（7C-6）。
  const toggleFolded = (key: string) => setFolded((prev) => {
    const next = new Set(prev);
    if (!next.delete(key)) next.add(key);
    localStorage.setItem(FOLDED_KEY, JSON.stringify([...next].filter(isDirGroupKey)));
    return next;
  });

  // 分组只在开关打开时算。**它只覆盖已加载的这一页**:滚动翻页会让组长大、后来的
  // 会话可能落进更靠上的组。选了目录时不存在这个问题(筛选在后端做,清单是完整的)。

  // 置顶浮顶:与看板同一条规则(置顶的排最前),否则「置顶」名不副实——标记亮着、位置没动。
  // Array.sort 稳定,「最近活跃」档非置顶的相对次序原样保留(后端 connected-first +
  // 时间倒序);「创建时间/名称」档在置顶之后按所选键重排(用户明确选了排序,不再保
  // connected-first——正在跑的会话有状态点可辨识)。
  // 分组开着时排序发生在**分组之前**:组内置顶在前,而组序由「组内第一条的位置」派生,
  // 于是含置顶会话的目录也跟着上浮——两套顺序不打架。
  const orderedAll = useMemo(() => {
    const scoped = sessions && agentFilter ? sessions.filter((item) => item.provider === agentFilter.provider) : sessions;
    if (!scoped || starred.size === 0) return scoped;
    const rank = (item: LiveSession) => (starred.has(item.session.cc_session_id) ? 0 : 1);
    return [...scoped].sort((a, b) => {
      const star = rank(a) - rank(b);
      if (star !== 0) return star;
      return 0;
    });
  // eslint-disable-next-line react-hooks/exhaustive-deps -- sortMode 是重排信号，切排序方式时按置顶再排一次，保留原行为
  }, [sessions, starred, sortMode, agentFilter]);
  const sessionMap = useMemo(() => {
    const map = new Map<number, LiveSession>();
    for (const s of sessions ?? []) map.set(s.session.id, s);
    return map;
  }, [sessions]);
  const nestedChildren = itemsState?.nestedChildSessionIds;
  // 外部会话（不是在 Meowo 里建的）由后端按设置「显示外部会话」过滤：关着时根本不在这一页里，
  // 开着时和其他会话同一套排序、分组，不单独成组（2026-12-06 用户：勾上后按正常逻辑展示）。
  const hierarchy = useMemo(() => {
    const byParent = new Map<number, number[]>();
    const childParent = new Map<number, number>();
    for (const link of delegationLinks) {
      // orphanChild 是明确的孤立入口，必须保留在普通列表中。只有后端确认
      // delegatedChild 且给出父会话时才缩进，并且父会话未加载时也不吞掉它。
      if (link.kind !== "delegatedChild" || link.parentId == null) continue;
      const list = byParent.get(link.parentId) ?? [];
      if (!list.includes(link.sessionId)) list.push(link.sessionId);
      byParent.set(link.parentId, list);
      childParent.set(link.sessionId, link.parentId);
    }
    // 非搜索态 delegatedChild 不回到普通顶层（父会话未加载时暂不提升，避免翻页伪装成独立会话）。
    // 搜索态若父会话不在当前命中里，保留子会话命中并挂父会话/项目次级标签，避免搜到内容却消失。
    const searching = !!search.trim();
    const presentIds = new Set((orderedAll ?? []).map((item) => item.session.id));
    const detachedParents = new Map<number, string>();
    const topLevel = (orderedAll ?? []).filter((item) => {
      const parent = childParent.get(item.session.id);
      if (parent == null) return true;
      if (searching && !presentIds.has(parent)) {
        const label = sessionMap.get(parent)?.task_title || item.project_name || "";
        detachedParents.set(item.session.id, label);
        return true;
      }
      return false;
    });
    return { byParent, childParent, topLevel, detachedParents };
  }, [orderedAll, delegationLinks, search, sessionMap]);
  const ordered = useMemo(() => {
    if (!nestedChildren?.size || search.trim()) return hierarchy.topLevel;
    const loaded = new Set(hierarchy.topLevel.map(row => row.session.id));
    return hierarchy.topLevel.filter(({ session }) => {
      const main = itemsState?.bySessionId.get(session.id)?.mainSessionId;
      return !nestedChildren.has(session.id) || main == null || !loaded.has(main);
    });
  }, [hierarchy.topLevel, nestedChildren, search, itemsState]);
  // Agent 筛选在前端完成，而分页在后端完成。当前页没有命中时自动继续翻页，避免
  // 「只看 Codex」恰好落在第一页空白就误报没有会话。
  useEffect(() => {
    if (!agentFilter || !ordered || reachedEnd || growingRef.current || ordered.length >= PAGE_LIMIT) return;
    growingRef.current = true;
    setGrowing(true);
    setLimit((n) => n + PAGE_LIMIT);
  }, [agentFilter, ordered, reachedEnd, sessions]);
  const childrenByParent = useMemo(() => {
    const rows = new Map<number, LiveSession[]>();
    const links = new Map(delegationLinks.map((link) => [link.sessionId, link]));
    // 索引按创建时间倒序，同一件任务第一次出现的就是最近一次派发。
    const latest = new Map<string, number>();
    for (const link of delegationLinks) {
      if (link.taskId && !latest.has(link.taskId)) latest.set(link.taskId, link.sessionId);
    }
    // 子会话结束后不再占位，旧记录从子任务面板的「历史」进入。失败的要用户看到，
    // 留到这件任务重派或停止为止，不受其他任务影响。正打开或等审批的照常显示。
    const shown = (item: LiveSession) => {
      const id = item.session.id;
      if (id === activeId || approvalAwaitingIds.has(id)) return true;
      if (item.archived && !archivedView) return false;
      const link = links.get(id);
      if (link?.state === "failed" && link.taskId) return latest.get(link.taskId) === id;
      return link?.state !== "stopped" && link?.state !== "accepted";
    };
    const byId = new Map((sessions ?? []).map((item) => [item.session.id, item]));
    for (const [parentId, childIds] of hierarchy.byParent) {
      const children = childIds
        .map((childId) => byId.get(childId))
        .filter((item): item is LiveSession => !!item && shown(item));
      if (children.length > 0) rows.set(parentId, [...new Map(children.map((item) => [item.session.id, item])).values()]);
    }
    return rows;
  }, [hierarchy.byParent, sessions, delegationLinks, activeId, approvalAwaitingIds, archivedView]);
  const visibleDeepHits = useMemo(() => {
    if (!deepHits) return null;
    const hitIds = new Set(deepHits.map((hit) => hit.sessionId));
    return deepHits.filter((hit) => {
      const parent = hierarchy.childParent.get(hit.sessionId);
      return parent == null || !hitIds.has(parent);
    });
  }, [deepHits, hierarchy.childParent]);
  // 「继续」：与对话页门卡同一个接管（结束外部进程、在 Meowo 的终端里恢复），同一个确认框。
  // 成功后后端把它当托管会话，下一次刷新它就回到正常列表、恢复提醒；随即打开它。
  const [continuingId, setContinuingId] = useState<number | null>(null);
  const continueHere = async (item: LiveSession) => {
    if (continuingId != null || !(await confirmContinueHere(t))) return;
    if (!mountedRef.current) return;
    setActionError(null);
    setContinuingId(item.session.id);
    try {
      // 首屏网格用默认值：侧栏拿不到对话页的终端尺寸，打开会话后终端会按实际大小重排。
      await takeoverManagedTerminal(item.session.id, FALLBACK_GRID.cols, FALLBACK_GRID.rows);
      if (!mountedRef.current) return;
      onSelect(item.session.id);
      void loadRef.current("refresh");
    } catch (error) {
      if (mountedRef.current) fail(t.chat.externalContinueFailed, error);
    } finally {
      if (mountedRef.current) setContinuingId(null);
    }
  };
  // 会话行的 PR / CI 与改动数（UI 优化 #54）：按已加载会话的工作目录批量取，同目录只算一次。
  const loadedCwds = useMemo(() => (orderedAll ?? []).map((item) => item.cwd), [orderedAll]);
  const gitBadges = useSidebarGitBadges(loadedCwds);

  const groups = useMemo(() => {
    if (!ordered || groupMode !== "dir") return null;
    return sidebarDirGroups(ordered, sortMode, workspaceOrder, pinnedWorkspaces, (dir) => !!workspaceOf(dir));
  // eslint-disable-next-line react-hooks/exhaustive-deps -- workspaces 是名册变化信号：workspaceOf 读的就是它
  }, [groupMode, ordered, sortMode, workspaceOrder, pinnedWorkspaces, workspaces]);
  // 拖分组头调整工作区顺序（手动排序、按工作区分组、非多选态；手机长按后拖）。落下即本地先排，
  // 再把整份顺序写进设置；写失败报错并回到设置里原来的顺序。
  // 「其他会话」不参与拖动：它不是工作区，永远排在最后。
  const groupKeys = useMemo(() => (groups ?? []).map((group) => group.key), [groups]);
  // 工作区和普通会话两节各排各的：分组头不能拖过节的边界。
  const groupSection = useMemo(() => new Map((groups ?? []).map((group) => [group.key, group.section ?? ""])), [groups]);
  const groupDrag = usePointerReorder<string>({
    enabled: sortMode === "manual" && groupMode === "dir" && selectedIds.size === 0,
    attr: "groupKey",
    parse: (raw) => raw || null,
    // 置顶组与其余组各成一桶：置顶组总排在最前，拖进非置顶区松手也会弹回去，干脆不让落过去。
    bucketOf: (key) => (groupKeys.includes(key) ? `${groupSection.get(key)}:${pinnedKeys.has(key) ? "pinned" : "groups"}` : null),
    listOf: (bucket) => groupKeys.filter((key) => `${groupSection.get(key)}:${pinnedKeys.has(key) ? "pinned" : "groups"}` === bucket),
    onMove: (key, above, below) => {
      const next = moveNextTo(groupKeys, (entry) => entry, key, above, below).map(orderKey);
      setWorkspaceOrder(next);
      // 只写这一个字段（不走整份 setSettings）：读改写两步之间别处改的设置会被旧快照盖掉，
      // 且手机端调不了 setSettings。
      saveWorkspaceOrder(next)
        .catch((error) => {
          if (!mountedRef.current) return;
          fail(t.chat.sidebarReorderFailed, error);
          void getSettings().then((settings) => setWorkspaceOrder(settings.workspace_order ?? [])).catch(() => {});
        });
    },
  });
  // 「会话」小节的全部折叠 / 展开（对照 Kimi）：全都折着时展开全部，否则折起全部。
  // 传 section 时只管这一节（列表分「工作区 / 会话」两节时，按钮长在各自的小节标题上）。
  type FoldScope = "workspace" | "folder" | undefined;
  const foldScopeGroups = (scope: FoldScope) => (groups ?? []).filter((group) => !scope || group.section === scope);
  const isScopeFolded = (scope: FoldScope, set: Set<string> = folded) => {
    const scoped = foldScopeGroups(scope);
    return scoped.length > 0 && scoped.every((group) => set.has(group.key));
  };
  const toggleScopeFolded = (scope: FoldScope) => setFolded((prev) => {
    const unfold = isScopeFolded(scope, prev);
    const next = new Set(prev);
    for (const group of foldScopeGroups(scope)) { if (unfold) next.delete(group.key); else next.add(group.key); }
    localStorage.setItem(FOLDED_KEY, JSON.stringify([...next].filter(isDirGroupKey)));
    return next;
  });
  // 组头 / 收起的节标题上的汇总点：折起来时它是唯一的状态出口，取里面最强的召唤。
  const summaryDot = (items: readonly LiveSession[]) => {
    const approval = items.some((item) => approvalAwaitingIds.has(item.session.id));
    const tone = items
      .map((item) => liveSessionTone(item))
      .reduce<SessionTone | null>((best, cur) => (best && TONE_RANK[best] >= TONE_RANK[cur] ? best : cur), null);
    const showDot = !!tone && TONE_RANK[tone] > 0;
    return approval
      ? <i className="chat-sidebar-dot is-approval" role="img" aria-label={t.vocab.request.approval} data-tip={t.vocab.request.approval} />
      : showDot && <i className={`chat-sidebar-dot is-${tone}`} role="img" aria-label={sessionStatusLabel(t, tone)} data-tip={sessionStatusLabel(t, tone)} />;
  };
  // 点小节标题收起整节（2026-12-06 用户：「希望有个折叠可以把整个会话或者整个工作区都折叠起来」）。
  // 「全部折叠」只把各组折成组头，组多时一节照样占满一屏；整节收起后只剩标题（对照 VS Code / Slack 侧栏分节）。
  const toggleSection = (section: ListSection) => setFoldedSections((prev) => {
    const next = new Set(prev);
    if (!next.delete(section)) next.add(section);
    localStorage.setItem(FOLDED_SECTIONS_KEY, JSON.stringify([...next]));
    return next;
  });
  // 至少有一个工作区分组时，列表分「工作区 / 会话」两节，各带小节标题；全是普通会话时只用顶上的「会话」标题。
  const hasListSections = !workspacesView && !!groups?.some((group) => group.section === "workspace");
  const allGroupsFolded = isScopeFolded(undefined);
  const toggleAllFolded = () => toggleScopeFolded(undefined);
  // 拖拽的桶：同一分组 + 同为置顶 / 非置顶（理由见 sidebarDrag）。桶内顺序取组的全部条目
  // （含收起的未运行会话），落点邻居才和后端的全局顺序对得上。
  const dragBuckets = useMemo(() => {
    const bucketOf = new Map<number, string>();
    const lists = new Map<string, number[]>();
    const lanes = groups ? groups.map((group) => ({ key: group.key, items: group.items })) : [{ key: "flat", items: ordered ?? [] }];
    for (const lane of lanes) {
      for (const item of lane.items) {
        const bucket = `${lane.key}\u0000${starred.has(item.session.cc_session_id) ? 1 : 0}`;
        bucketOf.set(item.session.id, bucket);
        const list = lists.get(bucket) ?? [];
        list.push(item.session.id);
        lists.set(bucket, list);
      }
    }
    return { bucketOf, lists };
  }, [groups, ordered, starred]);
  // 拖拽（手动排序、非多选态；手机长按后拖）：落下即本地先挪，再写后端；写失败重取回真实顺序。
  const moveSession = (id: number, above: number | null, below: number | null) => {
    setSessions((prev) => (prev ? moveNextTo(prev, (item) => item.session.id, id, above, below) : prev));
    setActionError(null);
    moveSessionRank(id, above, below).catch((error) => {
      if (!mountedRef.current) return;
      fail(t.chat.sidebarReorderFailed, error);
      void loadRef.current("refresh");
    });
  };
  const reorderEnabled = sortMode === "manual" && selectedIds.size === 0;
  // 键盘挪位的播报（S-7）。借全侧栏唯一的 live region（G-16）出声，几秒后让回状态汇总。
  const [moveAnnounce, setMoveAnnounce] = useState("");
  useEffect(() => {
    if (!moveAnnounce) return;
    const timer = window.setTimeout(() => setMoveAnnounce(""), 3_000);
    return () => window.clearTimeout(timer);
  }, [moveAnnounce]);
  // 键盘排序（调研 s8：原先只能鼠标拖）：焦点在条目上按 Ctrl/⌘+Shift+↑/↓ 在同一个桶里挪一位，
  // 与拖拽同一条写回路径。不用 Alt：Alt+↑/↓ 切会话、Alt+Shift+↓ 跳到下一个待处理会话。
  // 挪完 React 会搬动条目 DOM，焦点随之掉回 body，下一拍按 id 找回来。
  const keyboardMove = (id: number, dir: -1 | 1): boolean => {
    if (!reorderEnabled) return false;
    const bucket = dragBuckets.bucketOf.get(id);
    const list = bucket == null ? [] : dragBuckets.lists.get(bucket) ?? [];
    const neighbor = list[list.indexOf(id) + dir];
    if (neighbor === undefined) return true;
    const neighbors = dropNeighbors(list, id, { id: neighbor, after: dir > 0 });
    if (!neighbors) return true;
    moveSession(id, neighbors.above, neighbors.below);
    // S-7：读屏只会把同一行再念一遍，听不出挪没挪成、挪到了哪。播报桶内新位置（第 N / 共 M）。
    setMoveAnnounce(t.chat.sidebarMoved(list.indexOf(id) + dir + 1, list.length));
    window.setTimeout(() => {
      listRef.current?.querySelector<HTMLElement>(`.chat-sidebar-item[data-session-id="${id}"]`)?.focus();
    }, 0);
    return true;
  };
  const drag = useSessionDrag({
    enabled: reorderEnabled,
    bucketOf: (id) => dragBuckets.bucketOf.get(id) ?? null,
    listOf: (bucket) => dragBuckets.lists.get(bucket) ?? [],
    onMove: moveSession,
    // 手机长按没挪就松手 = 开菜单（iOS 长按不派发 contextmenu，Android 的那次被拖拽吞掉了）。
    onHold: (id, x, y) => {
      const item = sessions?.find((entry) => entry.session.id === id);
      if (item) openMenuAt(item, x, y);
    },
  });

  // 显示顺序镜像:分组模式的组序由 ordered 派生、组内亦是 ordered 序,写 ordered 即可。
  // 卸载清空——收起的侧栏没有「用户看到的顺序」,父层归档跳转退回后端现查。
  useEffect(() => {
    if (!visibleOrderRef) return;
    visibleOrderRef.current = (ordered ?? []).map((item) => item.session.id);
  }, [ordered, visibleOrderRef]);
  useEffect(() => () => { if (visibleOrderRef) visibleOrderRef.current = []; }, [visibleOrderRef]);
  useEffect(() => {
    if (!attentionIdsRef) return;
    attentionIdsRef.current = new Set((ordered ?? [])
      .filter((item) => approvalAwaitingIds.has(item.session.id)
        || attentionTone(liveSessionTone(item)))
      .map((item) => item.session.id));
  }, [ordered, approvalAwaitingIds, attentionIdsRef]);
  useEffect(() => () => { if (attentionIdsRef) attentionIdsRef.current = new Set(); }, [attentionIdsRef]);

  // 滚到底前 120px 就预取下一页。
  const onScroll = (event: UIEvent<HTMLElement>) => {
    if (reachedEnd || sessions === null || growingRef.current) return;
    const el = event.currentTarget;
    if (el.scrollHeight - el.scrollTop - el.clientHeight > 120) return;
    growingRef.current = true;
    setGrowing(true);
    setLimit((n) => n + PAGE_LIMIT);
  };

  // 分组的**渲染形态**（哪些组折着、每组实际画出哪几条）。此前这段算在 JSX 里，
  // roving 锚点只能拿 ordered 猜（7C-6：锚点落在折叠组里没渲染的条目上时，整张列表
  // 一个 tabIndex=0 都没有，Tab 根本进不来）。抽成 memo，锚点与渲染读同一份。
  const renderedGroups = useMemo(() => {
    if (!groups) return null;
    return groups.map((group) => {
      // 组里的会话全部显示（2026-12-06 起列表固定分组）：原先组里有在跑的会话时，没在跑的收进
      // 「显示 N 个未运行会话」。默认平铺时它们都看得见，改成默认分组不该顺带藏起来；嫌长就折起整组。
      // 当前会话所在的组不再强制展开（用户反馈折不起来）。7C-6 要防的「打开的会话落进
      // 折起来的组、自己看不见」改由下面的 effect 在切换会话时展开一次。
      // 搜索结果必须可见。搜索结束后再恢复用户原来的折叠状态。
      const searching = search.trim().length > 0;
      const isFolded = searching ? false : folded.has(group.key);
      // 整节收起时组头也不画（只分两节时才有节标题可点，否则没地方再展开）。
      const sectionHidden = !searching && hasListSections && !!group.section && foldedSections.has(group.section);
      return { group, isFolded, sectionHidden, shown: isFolded || sectionHidden ? [] : group.items };
    });
  }, [groups, folded, foldedSections, hasListSections, search]);

  // 切到一个会话时，它所在的组若折着就展开一次（7C-6：日期分桶的键固定，折过一次后
  // 第二天的新会话全落进同一个折着的桶，打开的那条自己看不见）。每个会话只展开一次：
  // 之后用户主动折起就照办，不再跟他抢。分组随列表异步加载，找到所在组才算办完。
  const unfoldedForRef = useRef<number | null>(null);
  useEffect(() => {
    if (!groups || unfoldedForRef.current === activeId) return;
    const home = groups.find((group) => group.items.some((item) => item.session.id === activeId));
    if (!home) return;
    unfoldedForRef.current = activeId;
    if (folded.has(home.key)) toggleFolded(home.key);
    // 所在的整节收着也展开一次，理由同上。
    if (home.section && foldedSections.has(home.section)) toggleSection(home.section);
    // folded 不进依赖：只在会话切换/分组就位时判一次，用户之后折起不该触发重新展开。
    // eslint-disable-next-line react-hooks/exhaustive-deps -- folded 不进依赖，用户之后折起不该触发重新展开
  }, [groups, activeId]);

  // C-17：侧栏列表 roving tabindex——上百条会话只占一个 Tab 停靠点，↑↓/Home/End 在
  // 条目间搬 DOM 焦点。可停靠条目取当前选中的那条（没被渲染出来时退回首条渲染项）。
  const tabbableId = useMemo(() => {
    const visible = (renderedGroups
      ? renderedGroups.flatMap((entry) => entry.shown)
      : (ordered ?? [])).flatMap((item) => [item, ...(childrenByParent.get(item.session.id) ?? [])]);
    if (visible.length === 0) return null;
    return visible.some((item) => item.session.id === activeId) ? activeId : visible[0].session.id;
  }, [renderedGroups, ordered, activeId, childrenByParent]);

  const selectRange = (id: number) => {
    const visible = (renderedGroups ? renderedGroups.flatMap((entry) => entry.shown) : (ordered ?? []))
      .flatMap((item) => [item, ...(childrenByParent.get(item.session.id) ?? [])])
      .map((item) => item.session.id);
    const to = visible.indexOf(id);
    const from = visible.indexOf(selectAnchorRef.current ?? activeId ?? id);
    if (to < 0 || from < 0) {
      toggleSelected(id);
      return;
    }
    const range = visible.slice(Math.min(from, to), Math.max(from, to) + 1);
    setSelectedIds((prev) => new Set([...prev, ...range]));
  };
  // 组头勾选圈:只在多选态出现,全选实心勾、部分选中横杠(aria-checked=mixed)。
  const renderGroupCheck = (items: LiveSession[], label: string) => {
    if (selectedIds.size === 0 || items.length === 0) return null;
    const count = items.filter((item) => selectedIds.has(item.session.id)).length;
    const state = count === items.length ? "true" : count > 0 ? "mixed" : "false";
    return (
      <button
        type="button"
        className={"chat-sidebar-check-btn" + (state === "false" ? "" : " is-checked")}
        role="checkbox"
        aria-checked={state}
        aria-label={t.chat.selectGroup(label)}
        onClick={(event) => {
          event.stopPropagation();
          toggleGroupSelected(items);
        }}
      >
        <span className="chat-sidebar-check" aria-hidden="true">
          {state === "true" && (
            <Icon glyph={icCheck} size={12} />
          )}
          {state === "mixed" && (
            <Icon glyph={icMinus} size={12} />
          )}
        </span>
      </button>
    );
  };

  // G-16：状态点已全部降级为 role=img（每条会话一个 role=status 就是 N 个播报源，
  // 状态秒级跳变等于播报风暴）；全侧栏只留这一个视觉隐藏的汇总 live region。
  // 文本没变时 React 不动 DOM，读屏不会重复播报。
  const liveSummary = useMemo(() => {
    if (!ordered || ordered.length === 0) return "";
    let approval = 0, waiting = 0, error = 0;
    for (const item of ordered) {
      if (approvalAwaitingIds.has(item.session.id)) approval += 1;
      const tone = liveSessionTone(item);
      if (tone === "waiting") waiting += 1;
      else if (tone === "error") error += 1;
    }
    return t.chat.sidebarLiveSummary(approval, waiting, error);
  }, [ordered, approvalAwaitingIds, t]);

  // 平铺与分组共用同一份条目渲染:两套 JSX 会各自漂移(状态点口径、标题回退文案),
  // 那正是「贴纸报错、侧栏亮绿点」那类不一致的来源。
  const renderItem = (item: LiveSession, child = false) => {
    const dir = folderName(item.cwd);
    // 与对话窗标题栏同一套口径(sessionTone,含 errored——贴纸的错误优先级由此
    // 对齐,不再出现「贴纸报错、侧栏亮绿点」)。offline/ended 不加点——图标置灰
    // (is-off)已表达「不活跃」,再叠一个灰点是噪声。
    const tone = liveSessionTone(item);
    const showDot = tone === "running" || tone === "background" || tone === "pending" || tone === "waiting" || tone === "error";
    // 回合在跑、屏幕上却挂着自动重试（请求出错 / API 无响应）：与对话页运行条同一句话，
    // 点换成警示色——不是在正常干活（实拍 2026-11-18：TUI 红字等待重试，侧栏只是普通绿点）。
    const retry = tone === "running" ? item.screen_retry : null;
    const retryLabel = retry ? (retry.kind === "stalled" ? t.chat.sidebarRetryStalled : t.chat.workingRetry(retry.attempt, retry.max)) : null;
    // 待授权徽标优先于状态点：授权在等用户决策，比「在跑/待处理」都紧急；
    // 且不依附 connected——离线会话恢复的 agent 同样可能来要权限。
    const awaitingApproval = approvalAwaitingIds.has(item.session.id);
    const editing = editingId === item.session.id;
    // 目录已删的会话不挂（点进去也恢复不了，下面另有「目录已删除」）。
    const badgeCwd = item.cwd && !item.cwd_missing ? item.cwd : null;
    // 只有手机列表卡显示，桌面不白算这段清洗。
    // last_ai_text 只在回合结束时落库，运行中的会话第二行一直停在上一轮甚至空着（2026-12-05 用户：
    // 「之前说会显示最近的一个消息，但是并没有显示」）。运行中先用 preview：列表接口每次现扫 transcript
    // 得到的最近一条 AI 正文，回合中途说的话也在里面；不在跑的以落库的 last_ai_text 为准（Stop hook 给的
    // 是整轮最后一句，比扫描截断的更完整），缺了再用 preview。
    // 都没有时退回你发的最后一句，前面标「你：」。和标题一样也照样显示：第一轮里标题就取自这句话，
    // 隐藏的话第一轮的会话永远没有第二行（独立审查 redteam-1）；标题只占一行、长句被截，第二行能把整句读完。
    const aiPreview = !remoteUi() ? null : item.session.status === "running"
      ? replyPreviewText(item.preview) ?? replyPreviewText(item.last_ai_text)
      : replyPreviewText(item.last_ai_text) ?? replyPreviewText(item.preview);
    const userPreview = remoteUi() && !aiPreview ? replyPreviewText(item.last_user_text) : null;
    const replyPreview = aiPreview ?? (userPreview ? t.chat.sidebarYouSaid(userPreview) : null);
    // 手机列表卡的状态词：只给要你出手的几种（等待输入、待授权、出错），写在最后一句回复前面；运行中只靠圆点。
    // 原来状态词单占标题右侧，「运行中 / 后台运行中」把标题挤成半句（2026-12-05 用户截图）。
    const attentionWord = remoteUi() && selectedIds.size === 0 && (awaitingApproval || (showDot && (tone === "waiting" || tone === "pending" || tone === "error")))
      ? sessionRowLabel(t, tone, awaitingApproval) : null;
    // 没有回复可写时，状态词并进下面的工作区行（「待处理 · web-app」），不单占一行把卡片撑高。
    const hasMetaline = !!(dir && groupMode !== "dir") || (groupMode === "dir" && !!worktreeNameOf(item)) || !!item.cwd_missing;
    const statusInMeta = !!attentionWord && !replyPreview && hasMetaline;
    const statusWord = attentionWord && <span className={"chat-sidebar-reply-status is-" + (awaitingApproval ? "approval" : tone)}>{attentionWord}</span>;
    // 目录已删除（worktree 清理掉了、目录被手动删了）：不管按不按目录分组都要显示——点进去只能看历史。
    // 跟在目录名后面同一行（对照 Kimi / Linear：状态标签与次要信息同排），不单开第三行：
    // 第三行让这张卡比别的卡高一截，手机列表里还曾被压扁的卡片挤到下一张卡上（2026-11-18 实拍）。
    const goneTag = item.cwd_missing ? (
      <span className="chat-sidebar-gone" data-tip={t.worktree.dirMissingTip} data-testid="sidebar-dir-missing">
        {t.worktree.dirMissing}<span className="chat-sidebar-gone-more">{t.worktree.dirMissingMore}</span>
      </span>
    ) : null;
    // 条目从 <button> 改成 role=button 的 <div>：里面要放「⋯」按钮，button 套 button 是
    // 非法 HTML（浏览器会把内层拆出去）。键盘可达性靠 tabIndex + Enter/Space 补齐；
    // tabIndex 是 roving 的——只有 tabbableId 那条进 Tab 序，其余靠列表的 ↑↓ 到达（C-17）。
    return (
      <div
        key={item.session.id}
        role="button"
        tabIndex={item.session.id === tabbableId ? 0 : -1}
        data-session-id={item.session.id}
        className={"chat-sidebar-item" + (child ? " chat-sidebar-child-item" : "") + (item.session.id === activeId ? " is-active" : "") + (selectedIds.has(item.session.id) ? " is-checked" : "")
          + (drag.dragId === item.session.id ? " is-dragging" : "")
          + (drag.dropAt?.id === item.session.id && drag.dragId !== item.session.id ? (drag.dropAt.after ? " is-drop-after" : " is-drop-before") : "")}
        aria-current={item.session.id === activeId ? "true" : undefined}
        // 多选态是切换语义，用 aria-pressed：aria-selected 对 role=button 无效（读屏收不到）。
        aria-pressed={selectedIds.size > 0 ? selectedIds.has(item.session.id) : undefined}
        onMouseDown={(event) => {
          if (editing || event.button !== 0 || !event.shiftKey) return;
          // 浏览器在按下时就会跨行选中文字。拦截后手动移焦，方便接着用 Shift+方向键连选。
          event.preventDefault();
          event.currentTarget.focus({ preventScroll: true });
        }}
        // 预取：触屏按下即读（到点击生效还有一百多毫秒），鼠标悬停 150ms 再读。多选态点行是勾选，不预取。
        onPointerDown={(event) => {
          if (selectedIds.size === 0 && !editing) onPrefetch?.(item.session.id);
          // 手动排序下按住拖动即调位置（行内按钮、编辑框不起拖）。
          if (!child && !editing && !(event.target as HTMLElement).closest("button, input, textarea, .chat-sidebar-item-menu, .chat-sidebar-check-btn")) drag.onPointerDown(event, item.session.id);
        }}
        onPointerEnter={(event) => {
          if (event.pointerType !== "mouse" || !onPrefetch) return;
          window.clearTimeout(prefetchTimerRef.current);
          prefetchTimerRef.current = window.setTimeout(() => onPrefetch(item.session.id), 150);
        }}
        onPointerLeave={() => window.clearTimeout(prefetchTimerRef.current)}
        onClick={(event) => {
          // 刚拖完松手的那次 click 不算点击，不然拖完会顺手打开会话。
          if (drag.swallowClick()) return;
          // 编辑态下点条目只用于收起编辑器，不切会话（输入框自身已 stopPropagation）。
          if (editing) { setEditingId(null); return; }
          // Ctrl/Cmd+点击 = 进入多选/增删(批量标记完成)。多选态下**普通点击整行也是增删**,
          // 不切会话:此前普通点击会退出多选并打开会话,只有右侧小勾选圈才增删——用户点行首
          // 想勾选却被带进了会话(用户反馈「多选的时候为什么点前面会直接进入会话」)。整行即
          // 勾选是 Gmail/Finder/iOS 编辑态的通行做法;退出多选走底部「取消」或 Esc。
          // Shift+点击 = 从锚点连选到这条,按用户眼前的顺序(折叠组里没画出来的不算)。
          if (event.shiftKey) {
            selectRange(item.session.id);
            return;
          }
          if (event.ctrlKey || event.metaKey || selectedIds.size > 0) {
            toggleSelected(item.session.id);
            return;
          }
          onSelect(item.session.id);
        }}
        aria-keyshortcuts={reorderEnabled ? "Control+Shift+ArrowUp Control+Shift+ArrowDown" : undefined}
        onKeyDown={(event) => {
          if (event.target !== event.currentTarget) return; // 内部按钮/输入框自理
          if ((event.ctrlKey || event.metaKey) && event.shiftKey && !event.altKey && (event.key === "ArrowUp" || event.key === "ArrowDown")) {
            // 先拦住：列表上的 ↑/↓ roving 不看修饰键，冒泡上去会把焦点挪走。S-6（走查 2026-11-12）：
            // 原先排序不可调时 keyboardMove 返回 false 不拦，焦点像普通 ↑↓ 一样下移，看着像挪了一位、
            // 其实顺序没变。现在一律拦下；按最近活动排序时说明原因并给「改用手动排序」。
            event.preventDefault();
            event.stopPropagation();
            if (!keyboardMove(item.session.id, event.key === "ArrowUp" ? -1 : 1) && sortMode !== "manual") {
              setActionError({ text: t.chat.sidebarReorderNeedsManual, action: { label: t.chat.sidebarSwitchToManual, run: () => { changeSortMode("manual"); setActionError(null); focusRow(item.session.id); } } });
            }
            return;
          }
          // S-9：多选态下 Shift+↑/↓ 从锚点连选（与 Shift+点击同一个 selectRange），Shift+空格连选到本行。
          if (selectedIds.size > 0 && event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey) {
            if (event.key === "ArrowUp" || event.key === "ArrowDown") {
              event.preventDefault();
              event.stopPropagation();
              const shown = visibleIds();
              const nextId = shown[shown.indexOf(item.session.id) + (event.key === "ArrowUp" ? -1 : 1)];
              if (nextId === undefined) return;
              selectRange(nextId);
              listRef.current?.querySelector<HTMLElement>(`.chat-sidebar-item[data-session-id="${nextId}"]`)?.focus();
              return;
            }
            if (event.key === " ") {
              event.preventDefault();
              selectRange(item.session.id);
              return;
            }
          }
          if (event.key !== "Enter" && event.key !== " ") return;
          event.preventDefault(); // 空格不要滚动列表
          if (editing) { setEditingId(null); return; }
          // 与点击同口径：多选态下 Enter/空格是增删，不切会话。
          if (selectedIds.size > 0) { toggleSelected(item.session.id); return; }
          onSelect(item.session.id);
        }}
        onContextMenu={(event) => {
          // 右键恒开菜单：条目上右键出上下文菜单是通用惯例，不随设置失效——
          // card_menu_mode 只决定「⋯」按钮是否常驻，不再关掉右键这条路。
          event.preventDefault();
          // 触屏长按归拖拽管：拖起来时 Android 补发的这次不开菜单，没挪就松手由 onHold 开。
          if (drag.swallowContextMenu()) return;
          openMenuAt(item, event.clientX, event.clientY);
        }}
        onMouseEnter={(event) => {
          // 标题溢出时 hover 自动滚动（用户要求）：纯 CSS 测不出溢出（短标题不能被
          // 平白推走），进条目时量一次，溢出才滚动。时长按「固定速度 × 实际距离」算：
          // 统一 4s 会让长标题飞快、短标题蠕行（用户实拍）。jsdom 无 WAAPI，跳过。
          const nameEl = event.currentTarget.querySelector<HTMLElement>(".chat-sidebar-name-text");
          const inner = nameEl?.querySelector<HTMLElement>(".chat-sidebar-name-inner");
          if (!nameEl || !inner || typeof inner.animate !== "function") return;
          // 减少动效：不做跑马灯位移，完整标题看悬停提示（UI 优化 fix1 排查内联动画时一并补上）。
          if (typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
          // 触屏没有悬停：点一下也会补发 mouseenter，标题滚到一半就停住不回来（2026-12-05 手机截图里标题被推走半截）。
          if (typeof window.matchMedia === "function" && window.matchMedia("(hover: none)").matches) return;
          const pendingLeave = titleScrollTimers.get(inner);
          if (pendingLeave) {
            window.clearTimeout(pendingLeave);
            titleScrollTimers.delete(inner);
          }
          // 还在跑（含 forwards 停在末尾）就不重启：重启会把进度打回 0，观感即「卡住」。
          if (titleScrollAnims.has(inner)) return;
          // 先挂上滚动态再量：让位「⋯」的 26px 只在滚动态生效（见 styles.css），量出来的溢出
          // 才含这段让位；不溢出就当帧撤掉——同一帧内增删，不会画出来，短标题后的图标不动。
          nameEl.classList.add("is-clip-scroll");
          const overflow = nameEl.scrollWidth - nameEl.clientWidth;
          if (overflow <= 4) { nameEl.classList.remove("is-clip-scroll"); return; }
          const anim = inner.animate(
            [{ transform: "translateX(0)" }, { transform: `translateX(${-(overflow + 8)}px)` }],
            { duration: Math.max((overflow / 60) * 1000, 1000), easing: "linear", fill: "forwards" },
          );
          titleScrollAnims.set(inner, anim);
        }}
        onMouseLeave={(event) => {
          const nameEl = event.currentTarget.querySelector<HTMLElement>(".chat-sidebar-name-text");
          const inner = nameEl?.querySelector<HTMLElement>(".chat-sidebar-name-inner");
          if (!nameEl || !inner) return;
          const timer = window.setTimeout(() => {
            nameEl.classList.remove("is-clip-scroll");
            titleScrollAnims.get(inner)?.cancel();
            titleScrollAnims.delete(inner);
            titleScrollTimers.delete(inner);
          }, 160);
          titleScrollTimers.set(inner, timer);
        }}
      >
        {/* 左侧 16px 状态位（对照 Kimi Code 会话行的 lead）：待授权 > 运行/待处理/出错 > 未读，
            没有状态就空着，标题照样对齐。agent 徽标不再占位：一行只留标题和时间。 */}
        <span className="chat-sidebar-lead">
          {awaitingApproval
            ? <i className="chat-sidebar-dot is-approval" role="img" aria-label={t.vocab.request.approval} data-tip={t.vocab.request.approval} />
            : showDot &&
            <i className={`chat-sidebar-dot is-${tone}` + (retryLabel ? " is-retrying" : "")} role="img" aria-label={retryLabel ?? sessionStatusLabel(t, tone)} data-tip={retryLabel ?? sessionStatusLabel(t, tone)} />}
        </span>
        <span className="chat-sidebar-text">
          {editing ? (
            <EditorInput
              initial={editDraft ?? (item.task_title && item.task_title !== UNNAMED_SESSION_SENTINEL ? item.task_title : "")}
              placeholder={t.sticker.renamePlaceholder}
              onSubmit={(value, byKey) => submitRename(item, value, byKey)}
              onCancel={() => cancelRename(item.session.id)}
            />
          ) : (
            <span className="chat-sidebar-name">
              {starred.has(item.session.cc_session_id) && (
                <span className="chat-sidebar-star" role="img" aria-label={t.sticker.star}><TopIcon /></span>
              )}
              {/* 标题必须包成自己的 span：.chat-sidebar-name 是 flex 容器（要排星标），
                  裸文本节点是匿名 flex item，容器上的 text-overflow 对它不生效——
                  长标题会溢出而不出省略号（实拍反馈）。
                  data-tip 也收窄到这里：挂整行容器时，悬到 ⋯ 按钮/目录行也弹标题（与
                  看板 U1-1 同口径）。内层再包一层 span 作滚动体：hover 自动滚动时 transform
                  只动内层，外层留作固定裁剪框——transform 加在 overflow:hidden 元素自身上
                  会连裁剪框一起推走，文字与可视窗口相对静止，视觉上卡住（实测踩过）。 */}
              <span className="chat-sidebar-name-text" data-tip={item.task_title || undefined}>
                <span className="chat-sidebar-name-inner">{item.task_title || t.sticker.waitingFirstInput}</span>
              </span>
              {/* 按工作区分组、本行没有副行（不是 worktree）时，PR/CI 与改动数跟在标题末尾，不单开一行。 */}
              {/* 手机上改动数按目录算，同组每行都一样（2026-12-05 截图里同一组三行都是 +5459 −154），挪到组头只写一次。 */}
              {groupMode === "dir" && !worktreeNameOf(item) && badgeCwd && !remoteUi() && <SidebarGitBadgeSlot store={gitBadges} cwd={badgeCwd} />}
            </span>
          )}
          {/* 手机列表卡：标题下一行淡色的「最后一句回复」，两行省略。手机上点进会话要整页切换，
              不先看一眼就分不清哪条值得点。状态词已在右列，这里不再拼「状态 · 」，免得一张卡说两遍；
              也不用 current_activity（原始工具串，用户嫌丑）。桌面侧栏窄、行密，不渲染（CSS 只在
              手机列表里放出来，宽屏远程页的侧栏同桌面）。 */}
          {!editing && (replyPreview || (attentionWord && !statusInMeta)) && (
            <span className="chat-sidebar-reply" data-testid="sidebar-reply-preview">
              {statusWord}
              {attentionWord && replyPreview && " · "}
              {replyPreview}
            </span>
          )}
          {/* 目录行 = 目录名 + 附加目录标(+N,与贴纸卡同款) + 最后活跃时间同排——前两者曾是
              纵排容器里的块级兄弟,+N 会掉到下一行(用户实拍)。按目录分组时目录名让位组头,但
              +N 照显(组头只写主仓,跨仓信息组头没有);时间恒显——此前条目完全没有时间信息,
              「哪条是刚才动的」只能靠猜。waiting 态改「已等待 X」警示色(与看板 B-3 同款,
              fmtWaited 复用 sticker/helpers):等待时长是召唤信号,「X 前」读不出急迫。 */}
          {/* 副行只在不按工作区分组时出现（对照 Kimi：平铺列表才在标题下写工作区名）。 */}
          {/* PR / CI 与改动数跟在工作区名（或 worktree 标）后面；分组视图没有副行时跟在标题行末尾（见上）。 */}
          {/* 摘要位自己订阅结果（SidebarGitBadgeSlot），回来时不重渲染整张列表。 */}
          {(() => {
            const parentTag = hierarchy.detachedParents.get(item.session.id);
            const detachedChip = parentTag
              ? <span className="chat-sidebar-meta" data-testid="sidebar-detached-parent">{parentTag}</span>
              : null;
            if (dir && groupMode !== "dir") {
              return (
                <span className="chat-sidebar-metaline">
                  {statusInMeta && <>{statusWord}<span className="chat-sidebar-meta chat-sidebar-status-sep" aria-hidden="true">·</span></>}
                  <span className="chat-sidebar-meta" data-tip={item.cwd ?? undefined}>{dir}</span>
                  {detachedChip}
                  {badgeCwd && <SidebarGitBadgeSlot store={gitBadges} cwd={badgeCwd} />}
                  {goneTag}
                </span>
              );
            }
            if (groupMode === "dir" && worktreeNameOf(item)) {
              return (
                <span className="chat-sidebar-metaline">
                  {statusInMeta && <>{statusWord}<span className="chat-sidebar-meta chat-sidebar-status-sep" aria-hidden="true">·</span></>}
                  <span className="chat-sidebar-wt" data-testid="sidebar-worktree-tag" data-tip={t.wtnew.tagTip(worktreeNameOf(item)!)}>{worktreeNameOf(item)}</span>
                  {detachedChip}
                  {badgeCwd && <SidebarGitBadgeSlot store={gitBadges} cwd={badgeCwd} />}
                  {goneTag}
                </span>
              );
            }
            if (goneTag || detachedChip) {
              return (
                <span className="chat-sidebar-metaline">
                  {statusInMeta && <>{statusWord}<span className="chat-sidebar-meta chat-sidebar-status-sep" aria-hidden="true">·</span></>}
                  {detachedChip}
                  {goneTag}
                </span>
              );
            }
            return null;
          })()}
        </span>
        {/* 右侧：时间（对照 Kimi 的紧凑「3d」），等待中换成「已等待 X」警示色；悬停时让位给「⋯」。
            旧库/合成数据可能缺 last_event_at：NaN 会让 Intl 直接抛错炸掉整棵侧栏，缺失时不显示。 */}
        <span className="chat-sidebar-act">
          {/* 手机列表卡把状态写成字（样张：标题右侧「待批准 / 运行中 / 出错了」）：触屏没有悬停提示，
              只靠 7px 圆点的颜色分不清「等待输入」和「待处理」。文案与圆点的读屏名同源；圆点已有
              读屏名，这里对读屏隐藏免得念两遍。桌面侧栏不渲染。 */}
          {/* 外部分组里的「继续」：桌面悬停才出现（与「⋯」同一个触发条件），手机常显。条目是 role=button，
              里面放真按钮会被 axe 判 nested-interactive；但这是一个不可撤销动作的唯一行内入口，
              键盘用户另有对话页门卡上的同名按钮，这里按指针热区处理（与「⋯」同法）。 */}
          {selectedIds.size === 0 && canContinueHere(item) && (
            <span
              className={"chat-sidebar-continue" + (continuingId === item.session.id ? " is-busy" : "")}
              aria-hidden="true"
              data-tip={t.chat.externalContinueTip}
              data-testid="sidebar-external-continue"
              onClick={(event) => {
                event.stopPropagation(); // 点「继续」不先切会话：确认后接管成功再打开
                void continueHere(item);
              }}
            >{t.chat.externalContinue}</span>
          )}
          {selectedIds.size === 0 && Number.isFinite(item.session.last_event_at) && (
            <span className={"chat-sidebar-time" + (tone === "waiting" ? " is-waited" : "")} data-tip={tone === "waiting" ? fmtWaited(item.session.last_event_at, t) : undefined}>
              {/* 等待中也用紧凑写法（「6m」），只换警示色：「已等待 6 分钟」在这一列太长（用户实拍），
                  左侧黄点已经说明它在等你，这里只交代等了多久。完整说法进悬停提示。 */}
              {fmtShortAgo(item.session.last_event_at, t)}
            </span>
          )}
        {selectedIds.size > 0 ? (
          /* 多选态:右侧换成勾选圈(未选空心/选中实心勾),点它增删不必按住 Ctrl。
             「⋯」菜单此间让位——多选时的动作在底部操作条上。 */
          // 条目本身是 role=button，子元素对读屏是「纯展示」，嵌在里面的按钮本来就读不到；
          // 哪怕 tabIndex=-1 + aria-hidden，可聚焦子元素仍被 axe 判 nested-interactive（serious）。
          // 所以只做指针热区（span，不可聚焦）：选中状态由条目的 aria-pressed 播报，
          // 键盘在条目上按 Enter/空格增删。
          <span
            className="chat-sidebar-check-btn"
            aria-hidden="true"
            onClick={(event) => {
              event.stopPropagation();
              toggleSelected(item.session.id);
            }}
          >
            <span className="chat-sidebar-check" aria-hidden="true">
              {selectedIds.has(item.session.id) && (
                <Icon glyph={icCheck} size={12} />
              )}
            </span>
          </span>
        ) : menuMode === "button" && (
          // 同上，只做指针热区。不占 Tab 停靠点：上百条会话每条一个 Tab 站等于列表无法
          // traverse。键盘走菜单键/Shift+F10（onContextMenu，菜单挂载即聚焦首项），
          // 读屏触屏走长按（onHold 开同一个菜单）。
          <span
            className="chat-sidebar-item-menu"
            aria-hidden="true"
            aria-label={t.sticker.cardMenu}
            onClick={(event) => {
              event.stopPropagation(); // 点菜单不切会话
              const rect = event.currentTarget.getBoundingClientRect();
              openMenuAt(item, rect.right, rect.bottom + 4);
            }}
          >{/* 手机上 ⋯ 是星标、重命名、归档的唯一入口，12px 太小看不出能点（2026-12-07 用户真机截图） */}
            {remoteUi() ? <Icon glyph={icMore} size={20} /> : <MoreIcon />}</span>
        )}
        </span>
      </div>
    );
  };

  const renderItemWithChildren = (item: LiveSession) => {
    const link = itemsState?.bySessionId.get(item.session.id);
    const isMainWithChildren = link && link.mainSessionId === item.session.id && link.item.sessions.length > 1;
    const children = childrenByParent.get(item.session.id) ?? [];
    const row = children.length === 0 ? renderItem(item) : (
      <div key={item.session.id} className="chat-sidebar-hierarchy" data-parent-session-id={item.session.id}>
        {renderItem(item)}
        <div className="chat-sidebar-child-list" aria-label={item.task_title || t.sticker.waitingFirstInput}>
          {children.map((child) => renderItem(child, true))}
        </div>
      </div>
    );
    if (!isMainWithChildren) return row;
    return (
      <Fragment key={`tree-${item.session.id}`}>
        {row}
        <SidebarChildSessions
          item={link.item}
          mainSessionId={item.session.id}
          activeSessionId={activeId}
          sessionMap={sessionMap}
          approvalAwaitingIds={approvalAwaitingIds}
          onSelectSession={onSelect}
        />
      </Fragment>
    );
  };

  return (
    <aside className="chat-sidebar" style={width != null ? { width } : undefined}>
      {/* macOS：红绿灯独占一行（52px 带内垂直居中），按钮行整行下移——挤在红绿灯
          右侧时「新建会话」CTA 会被压得只剩图标（实拍反馈）。条带本身也是拖拽区。
          折叠钮留在这一行（红绿灯右侧，Finder/Safari 的侧栏开关惯例位），图标与
          折叠后标题栏的展开钮同款（panel-left），一开一收视觉上是同一个钮。 */}
      {isMac() && (
        <div className="chat-sidebar-mac-strip" data-tauri-drag-region>
          <button
            type="button"
            className="chat-sidebar-toggle"
            aria-label={t.chat.sidebarCollapse}
            data-tip={tipWithKeys(t.chat.sidebarCollapse, "Ctrl+B")}
            onClick={onCollapse}
          >
            <Icon glyph={icSidebarLeft} size={14} />
          </button>
        </div>
      )}
      {/* 窗口无系统装饰，侧栏顶部也要能拖动窗口——与右列标题栏同为 drag region。
          头部即「新建会话」按钮（Kimi 式整宽 CTA），不再放「会话」标题 + 迷你加号。 */}
      {/* 顶部两行入口（对照 Kimi Code 侧栏）：「新建会话」「搜索」都是图标加文字的平铺行，
          不再是整宽按钮加输入框。视图与排序挪到下面的「会话」小节标题。 */}
      <div className="chat-sidebar-head" data-tauri-drag-region>
        <button
          type="button"
          className={"chat-sidebar-new" + (newSessionActive ? " is-active" : "")}
          aria-current={newSessionActive ? "page" : undefined}
          onClick={() => void openNewSessionWindow().catch(() => {})}
        >
          <Icon glyph={icPlusCircle} size={16} />
          <span>{t.sticker.newSession}</span>
        </button>
        {remoteSettings && <RemoteSettings />}
      </div>
      {/* 会话搜索（Ctrl/Cmd+F 聚焦）：标题/仓库名下沉后端 LIKE，与看板同一条通道。 */}
      <div className="chat-sidebar-search">
        <Icon glyph={icSearch} size={14} className="chat-sidebar-search-icon" />
        <input
          ref={(el) => { searchBoxRef.current = el; if (searchInputRef) searchInputRef.current = el; }}
          value={search}
          placeholder={t.chat.sidebarSearch}
          aria-label={t.chat.sidebarSearch}
          // IME 合成守卫：与看板搜索框同款，拼音中间态不下发。
          onChange={(e) => {
            if ((e.nativeEvent as InputEvent).isComposing) return;
            setSearch(e.target.value);
          }}
          onCompositionEnd={(e) => setSearch(e.currentTarget.value)}
          onKeyDown={(e) => {
            // WebKit 确认候选词时 isComposing 可能已经变成 false，但 keyCode 仍是 229。
            // 这一下不应该清空搜索，也不应该打开旧结果。
            if (imeComposing(e)) return;
            if (e.key === "Escape" && search) {
              e.stopPropagation(); // 有词时 Esc 只清词，不落到窗口级「拒绝审批」
              setSearch("");
              return;
            }
            // S-8（走查 2026-11-12）：搜索框里按 ↓ 原先不动，要 Tab 过清空钮、页签、筛选钮才到结果。
            // ↓ 进第一条结果（之后列表自己的 roving 接手）；有词时 Enter 打开第一条命中，但只在结果
            // 已按当前词刷新过时——防抖 300ms 内回车会打开旧词的第一条。
            if (workspacesView) return;
            const first = listRef.current?.querySelector<HTMLElement>(".chat-sidebar-item");
            const ready = loadedQueryRef.current === search.trim();
            if (e.key === "ArrowDown" && first && ready) {
              e.preventDefault();
              first.focus();
            } else if (e.key === "Enter" && search.trim() && first && ready) {
              e.preventDefault();
              const id = Number(first.dataset.sessionId);
              if (Number.isFinite(id)) {
                e.currentTarget.blur();
                onSearchSelect?.(id);
                onSelect(id);
                window.setTimeout(() => {
                  window.dispatchEvent(new CustomEvent("meowo-focus-composer", { detail: { sessionId: id } }));
                }, 0);
              }
            }
          }}
        />
        {search && (
          <button
            type="button"
            className="chat-sidebar-search-x"
            aria-label={t.chat.sidebarSearchClear}
            onClick={() => {
              setSearch("");
              searchBoxRef.current?.focus({ preventScroll: true });
            }}
          >×</button>
        )}
      </div>
      {agentFilter && (
        <div className="chat-sidebar-agent-filter">
          <span>{t.chat.sidebarAgentFilter(agentFilter.name)}</span>
          <button type="button" className="chat-sidebar-agent-filter-x" aria-label={t.chat.sidebarAgentFilterClear} onClick={() => setAgentFilter(null)}>×</button>
        </div>
      )}
      {/* 「进行中 / 已完成」两个标签页（对照 Kimi 的 tabOpen / tabDone）：已完成就是 archived，
          此前藏在「筛选 → 已归档会话」里、进去后还得靠一条状态条说明「换了一批会话」（7C-5）。
          做成常驻标签页，当前看的是哪一批一眼可见，取回也只要一击。 */}
      <div className="chat-sidebar-tabs" {...sidebarTabs.listProps} aria-label={t.chat.sidebarTitle}>
        {SIDEBAR_TABS.map((key) => (
          <button
            key={key}
            type="button"
            {...sidebarTabs.tabProps(key)}
            className={sidebarTab === key ? "is-active" : ""}
            onClick={() => selectSidebarTab(key)}
          >{key === "done" ? t.chat.sidebarTabDone : key === "open" ? t.chat.sidebarTabOpen : t.chat.sidebarTabWorkspaces}</button>
        ))}
      </div>
      {/* 「会话」小节标题（对照 Kimi Code）：右侧两个小图标——全部折叠 / 展开（分组时才有）、
          视图与排序。 */}
      {(() => {
        const sectionButtons = <>
        {!workspacesView && groups && groups.length > 0 && (
          <button
            type="button"
            className="chat-sidebar-section-btn"
            aria-label={allGroupsFolded ? t.chat.sidebarUnfoldAll : t.chat.sidebarFoldAll}
            data-tip={allGroupsFolded ? t.chat.sidebarUnfoldAll : t.chat.sidebarFoldAll}
            onClick={toggleAllFolded}
          >
            <Icon glyph={allGroupsFolded ? icChevronsUpDown : icChevronsDownUp} size={remoteUi() ? 20 : 14} />
          </button>
        )}
        {!workspacesView && <SidebarFilterMenu
          sortMode={sortMode}
          sortLabels={{ manual: t.chat.sortManual, recent: t.chat.sortRecent }}
          onSort={changeSortMode}
          onAdmin={onOpenAdmin}
          t={t}
        />}
        </>;
        if (headerSlot) return createPortal(<div className="chat-sidebar-section">{sectionButtons}</div>, headerSlot);
        // 列表里已分「工作区 / 会话」两节时，顶上这行「会话」和下面的小节标题重复（2026-12-06 用户：
        // 「去掉第一个会话」），按钮改长在两个小节标题右侧。
        if (hasListSections) return null;
        return (
          <div className="chat-sidebar-section">
            <span className="chat-sidebar-section-label">{workspacesView ? t.chat.sidebarWorkspaces : t.chat.sidebarTitle}</span>
            {sectionButtons}
          </div>
        );
      })()}
      {/* 工作区筛选生效时的标签（筛选从「工作空间」页签进入）：列表少了很多会话，界面上得有
          痕迹，也得有一键退出的地方（7C-5 的老问题，原先靠菜单钮上的小点）。 */}
      {dirFilter && !workspacesView && (
        <div className="chat-sidebar-scope">
          <span className="chat-sidebar-scope-label" data-tip={dirFilter}>{t.chat.sidebarScopeOnly(folderName(dirFilter) || dirFilter)}</span>
          <button type="button" className="chat-sidebar-scope-x" aria-label={t.chat.sidebarScopeClear} data-tip={t.chat.sidebarScopeClear} onClick={() => setDirFilter(null)}>×</button>
        </div>
      )}
      {workspacesView ? (
        <nav id={sidebarTabs.panelId} className="chat-sidebar-list" aria-label={t.chat.sidebarTabWorkspaces}>
          <WorkspaceDirectory
            options={workspaceOptions}
            pinned={pinnedWorkspaces}
            searching={search.trim().length > 0}
            onFilter={(cwd) => { setDirFilter(cwd); setArchivedView(false); setWorkspacesView(false); }}
            onHidden={refreshDirs}
          />
        </nav>
      ) : (
      <nav
        ref={listRef}
        id={sidebarTabs.panelId}
        className="chat-sidebar-list"
        aria-label={t.chat.sidebarTitle}
        onScroll={onScroll}
        // C-17：↑↓/Home/End 在会话条目间搬 DOM 焦点（roving，与 menu.tsx 同款）。
        // 只认焦点落在条目本体上的情况——编辑输入框/行内按钮里的方向键各自自理。
        onKeyDown={(e) => {
          if (e.key !== "ArrowDown" && e.key !== "ArrowUp" && e.key !== "Home" && e.key !== "End") return;
          const target = e.target as HTMLElement;
          if (!target.classList?.contains("chat-sidebar-item")) return;
          const items = Array.from(listRef.current?.querySelectorAll<HTMLElement>(".chat-sidebar-item") ?? []);
          if (items.length === 0) return;
          e.preventDefault();
          const at = items.indexOf(target);
          const next = e.key === "Home" ? items[0]
            : e.key === "End" ? items[items.length - 1]
            : items[(at + (e.key === "ArrowDown" ? 1 : items.length - 1)) % items.length];
          next?.focus();
        }}
      >
        {sessions !== null && syncLost && (
          <div className="chat-sync-warn is-lost chat-sidebar-sync-warn" role="alert">{t.chat.syncInterrupted}</div>
        )}
        {sessions === null && (loadFailed || searchLoadFailed) && (
          /* 首载失败：不是「暂无会话」。给重试出口——load 的失败路径已把 limit 等状态
             留在首页口径，直接重发 refresh 即可。 */
          <div className="chat-sidebar-empty is-error">
            {searchLoadFailed ? t.chat.sidebarSessionSearchFailed : t.chat.sidebarLoadFailed}
            <button
              type="button"
              className="chat-sidebar-retry"
              onClick={() => {
                setLoadFailed(false);
                setSearchLoadFailed(false);
                void loadRef.current("refresh");
              }}
            >{t.chat.sidebarRetry}</button>
          </div>
        )}
        {sessions === null && !loadFailed && !searchLoadFailed && <div className="chat-sidebar-empty">{t.chat.sidebarLoading}</div>}
        {sessions !== null && sessions.length === 0 && (
          <div className="chat-sidebar-empty">
            {search.trim() ? t.chat.sidebarEmptySearch : dirFilter ? t.chat.sidebarEmptyDir : archivedView ? t.chat.sidebarEmptyArchived : t.chat.sidebarEmpty}
            {/* 真正一条会话都没有时，空态本身给出下一步（对照 Kimi 空列表直接给新建入口），
                筛选/搜索/归档视图下的空是「条件不中」，不该引导新建。 */}
            {!search.trim() && !dirFilter && !archivedView && <SidebarEmptyNext newSessionActive={!!newSessionActive} t={t} />}
          </div>
        )}
        {renderedGroups
          ? renderedGroups.map(({ group, isFolded, sectionHidden, shown }, index) => {
              const groupDot = summaryDot(group.items);
              // 目录分组的组头汇总「N 项待处理」（对照 Kimi 的 attentionTitle）：组折起来也知道里面有几件要你决定。
              const attention = group.items.filter((item) => approvalAwaitingIds.has(item.session.id)
                || liveSessionTone(item) === "pending").length;
              // 小节标题：同时存在工作区与普通会话（或至少有一个工作区）时分两节标出；
              // 全是普通会话时上方已有「会话」标题，不再重复出一行「会话」。
              const section = group.section;
              const sectionStart = hasListSections && !!section && renderedGroups[index - 1]?.group.section !== section;
              const sectionFolded = isScopeFolded(section);
              const sectionName = section === "workspace" ? t.chat.sidebarWorkspaces : t.chat.sidebarSessionsSection;
              return (
                <Fragment key={group.key}>
                {sectionStart && (
                  <div className={"chat-sidebar-list-section" + (sectionHidden ? " is-collapsed" : "")}>
                    {/* 照 Orca 的分节标题（SidebarSectionHeader）：箭头常驻在标题左边，收起时转向右；标题区整块是收起整节的
                        按钮，没有底色块，悬停只亮箭头那一格；整节收起时「全部折叠」藏起来（2026-12-06 用户：参考 Orca）。 */}
                    <span className="chat-sidebar-section-label" role="heading" aria-level={3}>
                      <button
                        type="button"
                        className="chat-sidebar-section-fold"
                        aria-label={sectionHidden ? t.chat.sidebarSectionExpand(sectionName) : t.chat.sidebarSectionCollapse(sectionName)}
                        aria-expanded={!sectionHidden}
                        data-tip={sectionHidden ? t.chat.sidebarSectionExpand(sectionName) : t.chat.sidebarSectionCollapse(sectionName)}
                        // 鼠标点完不留焦点（Orca 同款）：不然移开后标题还亮着。
                        onClick={(event) => { animateSectionFold(listRef.current, () => toggleSection(section)); if (event.detail > 0) event.currentTarget.blur(); }}
                      />
                      <span className="chat-sidebar-section-chev" aria-hidden="true"><Icon glyph={icChevronDown} size={remoteUi() ? 16 : 14} /></span>
                      <span className="chat-sidebar-section-title">{sectionName}</span>
                      {/* 收起后这一节只剩标题：节里有要你处理的、在跑的、没看的，标题上留一个汇总点，「收起即失明」不行。 */}
                      {sectionHidden && summaryDot(groups!.filter((entry) => entry.section === section).flatMap((entry) => entry.items))}
                    </span>
                    {/* 「全部折叠」放回右侧、和筛选并排：跟在标题后面时，「工作区」「会话」字数不同，上下两节的按钮
                        错开 12px（2026-12-06 用户：「感觉都没对齐」；Orca 那里只有一节，碰不到这个问题）。 */}
                    {!sectionHidden && <button
                      type="button"
                      className="chat-sidebar-section-btn"
                      aria-label={sectionFolded ? t.chat.sidebarUnfoldAll : t.chat.sidebarFoldAll}
                      data-tip={sectionFolded ? t.chat.sidebarUnfoldAll : t.chat.sidebarFoldAll}
                      onClick={() => toggleScopeFolded(section)}
                    >
                      <Icon glyph={sectionFolded ? icChevronsUpDown : icChevronsDownUp} size={remoteUi() ? 20 : 14} />
                    </button>}
                    {index === 0 && (
                      <SidebarFilterMenu
                        sortMode={sortMode}
                        sortLabels={{ manual: t.chat.sortManual, recent: t.chat.sortRecent }}
                        onSort={changeSortMode}
                        onAdmin={onOpenAdmin}
                        t={t}
                      />
                    )}
                  </div>
                )}
                {!sectionHidden && (
                <div
                  key={group.key}
                  data-group-key={group.key}
                  className={"chat-sidebar-group"
                    + (groupDrag.dragId === group.key ? " is-dragging" : "")
                    + (groupDrag.dropAt?.id === group.key && groupDrag.dragId !== group.key ? (groupDrag.dropAt.after ? " is-drop-after" : " is-drop-before") : "")}
                  // 按住分组头拖动调整工作区顺序；组里的会话行、头上的按钮各管各的。
                  onPointerDown={(event) => {
                    const target = event.target as HTMLElement;
                    if (!target.closest(".chat-sidebar-group-head") || target.closest(".chat-sidebar-item, .chat-workspace-action, .chat-sidebar-check-btn")) return;
                    groupDrag.onPointerDown(event, group.key, target.closest<HTMLElement>(".chat-sidebar-group-head"));
                  }}
                >
                    <WorkspaceHeader
                      cwd={group.cwd}
                      count={group.items.length}
                      attention={attention}
                      trailing={renderGroupCheck(group.items, folderName(group.cwd) || t.chat.sidebarNoDir)}
                      folded={isFolded}
                      // 刚拖完分组头松手的那次 click 不算折叠。
                      onToggle={() => { if (!groupDrag.swallowClick()) toggleFolded(group.key); }}
                      leading={
                        // 对照 Kimi 的分组头：文件夹图标代替折叠箭头，折着是合上的文件夹。工作区组用叠起的两个文件夹：
                        // 工作区常与它的主文件夹同名（新建时默认取第一个文件夹的名字），两组并排只看名字分不出。
                        workspaceOf(group.cwd)
                          ? <Icon glyph={isFolded ? icFolders : icFoldersOpen} size={16} className="chat-workspace-folder" />
                          : <Icon glyph={isFolded ? icFolder : icFolderOpen} size={16} className="chat-workspace-folder" />
                      }
                      summary={<>{groupDot}{remoteUi() && group.cwd && <SidebarGitBadgeSlot store={gitBadges} cwd={group.cwd} />}</>}
                      onFilter={setDirFilter}
                      onMarkAllDone={archivedView ? undefined : () => void archiveGroup(group.cwd, group.items)}
                      pinned={pinnedKeys.has(group.key)}
                    />
                  {/* 组内的行包一层：手机列表里它是一张分组卡（一组一张、行间细线），
                      别处 display: contents，布局与不包时逐像素一样。 */}
                  <div className="chat-sidebar-group-card">
                  {!isFolded && itemsState && onSelectItem && group.cwd && (
                    <SidebarWorkspaceItems
                      items={itemsState.byWorkspace.get(pathKey(group.cwd)) ?? []}
                      archivedView={archivedView}
                      activeItemId={activeItemId}
                      activeSessionId={activeId}
                      sessionMap={sessionMap}
                      approvalAwaitingIds={approvalAwaitingIds}
                      onSelectItem={onSelectItem}
                      onSelectSession={onSelect}
                    />
                  )}
                  {shown.map(renderItemWithChildren)}
                  </div>
                </div>
                )}
                </Fragment>
              );
            })
          // 不分组时整份列表也是一张卡（同分组卡），不再一行一卡。
          : <div className="chat-sidebar-group-card">{(ordered ?? []).map(renderItemWithChildren)}</div>}
        {/* 尚无任何会话、但已有未开始事项的工作区组：让新记下的事项立即可见可点。 */}
        {!search.trim() && itemsState && onSelectItem && (() => {
          const renderedWsKeys = new Set((renderedGroups ?? []).map((g) => pathKey(g.group.cwd ?? "")));
          const orphanEntries = [...itemsState.byWorkspace.entries()].filter(([wsKey, list]) => {
            if (renderedWsKeys.has(wsKey)) return false;
            if (dirFilter && pathKey(dirFilter) !== wsKey) return false;
            return list.some((it) => (archivedView ? it.done : !it.done));
          });
          if (orphanEntries.length === 0) return null;
          return orphanEntries.map(([wsKey, list]) => {
            const wsCwd = list[0]?.workspaceCwd ?? "";
            const itemFolded = foldedItemGroups.has(wsKey);
            return (
              <div key={`item-only-${wsKey}`} className="chat-sidebar-group">
                <WorkspaceHeader
                  cwd={wsCwd}
                  count={list.length}
                  folded={itemFolded}
                  onToggle={() => setFoldedItemGroups((prev) => {
                    const next = new Set(prev);
                    if (next.has(wsKey)) next.delete(wsKey);
                    else next.add(wsKey);
                    return next;
                  })}
                  leading={<Icon glyph={workspaceOf(wsCwd) ? (itemFolded ? icFolders : icFoldersOpen) : (itemFolded ? icFolder : icFolderOpen)} size={16} className="chat-workspace-folder" />}
                />
                {!itemFolded && (
                  <div className="chat-sidebar-group-card">
                    <SidebarWorkspaceItems
                      items={list}
                      archivedView={archivedView}
                      activeItemId={activeItemId}
                      activeSessionId={activeId}
                      sessionMap={sessionMap}
                      approvalAwaitingIds={approvalAwaitingIds}
                      onSelectItem={onSelectItem}
                      onSelectSession={onSelect}
                    />
                  </div>
                )}
              </div>
            );
          });
        })()}
        {/* 下一页在路上。挂在真实在途状态上：翻页失败会清掉它，不会留下一个永远
            转不完的 loading 行。 */}
        {sessions !== null && sessions.length > 0 && growing && (
          <div className="chat-sidebar-empty">{t.chat.sidebarLoading}</div>
        )}
        {/* 对话内容全文搜索:LIKE 结果之外的第二段。显式按钮触发(扫 transcript 文件,
            不随击键);结果每会话一条(标题 + 命中摘录),点击直达。 */}
        {search.trim() && sessions !== null && (
          <div className="chat-sidebar-deep">
            {deepHits === null && !deepSearching && (
              <button type="button" className="chat-sidebar-more" onClick={runDeepSearch}>
                {t.chat.searchTranscripts}
              </button>
            )}
            {deepSearching && <div className="chat-sidebar-empty">{t.chat.searchTranscriptsRunning}</div>}
            {visibleDeepHits !== null && !deepSearching && (visibleDeepHits.length === 0
              ? <div className="chat-sidebar-empty">{t.chat.searchTranscriptsEmpty}</div>
              : <>
                  <div className="chat-sidebar-deep-head">{t.chat.searchTranscriptsHits}</div>
                  {visibleDeepHits.map((hit) => {
                    const parentId = hierarchy.childParent.get(hit.sessionId);
                    const parentTitle = parentId != null ? sessionMap.get(parentId)?.task_title : null;
                    return (
                    <button
                      type="button"
                      key={hit.sessionId}
                      className="chat-sidebar-deep-hit"
                      onClick={() => onSelect(hit.sessionId)}
                    >
                      <span className="chat-sidebar-deep-title">
                        <span className="chat-sidebar-name-text">{hit.title || t.sticker.waitingFirstInput}</span>
                        <span className="chat-sidebar-meta">{parentTitle ? `${parentTitle} · ${hit.projectName}` : hit.projectName}</span>
                      </span>
                      <span className="chat-sidebar-deep-excerpt">{hit.excerpt}</span>
                    </button>
                    );
                  })}
                </>)}
          </div>
        )}
      </nav>
      )}
      {/* G-16：全侧栏唯一的读屏汇总播报源（视觉隐藏），取代每条会话一个 role=status。 */}
      <div className="chat-sidebar-sronly" role="status">{moveAnnounce || liveSummary}</div>
      {/* 归档后所在 worktree 能清理就提示（二期包 5，不自动删）。 */}
      {!actionError && <ArchivedWorktreePrompt t={t} className="chat-sidebar-error is-undo" />}
      {/* 动作失败/提示的唯一出口（S-5）：不计时消失，× 关闭或下一个动作时让位。 */}
      {actionError && (
        <div className="chat-sidebar-error is-undo is-multiline is-notice" role="alert">
          <span>
            {actionError.text}
            {actionError.reason && <span className="chat-sidebar-error-reason">{actionError.reason}</span>}
          </span>
          {actionError.action && (
            <button type="button" onClick={() => { const run = actionError.action!.run; setActionError(null); run(); }}>{actionError.action.label}</button>
          )}
          <button type="button" className="chat-sidebar-error-x" aria-label={t.chat.close} data-tip={t.chat.close} onClick={() => setActionError(null)}>×</button>
        </div>
      )}
      {/* 批量归档操作条:多选态常驻底部(Ctrl+点击增删,Esc 退出)。 */}
      {selectedIds.size > 0 && (
        <div className="chat-sidebar-batch" role="toolbar" aria-label={t.chat.selectedCount(selectedIds.size)}>
          <span data-tip={t.chat.selectRangeHint}>{t.chat.selectedCount(selectedIds.size)}</span>
          <button type="button" className="btn-primary" onClick={() => void archiveSelected()}>{t.chat.archiveSelected}</button>
          <button type="button" onClick={() => setSelectedIds(new Set())}>{t.chat.cancelSelect}</button>
        </div>
      )}
      {ctxMenu && ctxItem && (
        <CardContextMenu
          x={ctxMenu.x}
          y={ctxMenu.y}
          starred={starred.has(ctxItem.session.cc_session_id)}
          archived={ctxItem.archived}
          onStar={() => toggleStar(ctxItem.session.cc_session_id)}
          onRename={() => startRename(ctxItem)}
          onArchive={() => void toggleArchived(ctxItem)}
          archiveDisabledReason={ctxItem.archived && ctxItem.cwd_missing ? t.chat.dirGoneNoReopen : null}
          // 多选入口:Ctrl+点击对鼠标用户不可发现,菜单里给一个显式的起点。
          onSelectMode={() => {
            selectAnchorRef.current = ctxItem.session.id;
            setSelectedIds(new Set([ctxItem.session.id]));
          }}
          onOpenDir={!remoteUi() && ctxItem.cwd ? () => void openProjectDir(ctxItem.cwd!).catch(() => {}) : null}
          // 结束会话按 endable 口径（与对话窗/贴纸同源）：本 GUI 托管的 PTY，或进程仍活着
          // 的孤儿会话（后端按 pid 杀树兜底）；外部终端里跑的会话杀不了，后台会话杀了也会
          // 被 supervisor 拉回来（endable 已内含排除）。远程同样放行:stop_managed_terminal
          // 已进 /rpc 白名单(remote.rs 头注释记录了放行理由)。
          onEndSession={ctxItem.endable ? () => endSession(ctxItem) : null}
          worktreeSessionId={ctxItem.archived && !ctxItem.foreign && !ctxItem.cwd_missing ? ctxItem.session.id : null}
          onWorktreeDone={(outcome: RemovalOutcome) => {
            if (outcome.kind === "failed") setActionError({ text: outcome.message });
            else if (outcome.kind === "removed") {
              if (!outcome.branchDeleted) setActionError({ text: t.worktree.removedKeepBranch });
              void loadRef.current("refresh");
            }
          }}
          onClose={() => setCtxMenu(null)}
        />
      )}
      {/* 常驻底部：会话列表可能很长并滚动，设置入口不能跟着滚走。
          远程 v1 不含设置页(宿主执行类,default-deny)——整条底栏隐藏。 */}
      {!remoteUi() && (
      <div className="chat-sidebar-footer">
        {statusBar}
        <button
          type="button"
          className="chat-sidebar-settings"
          onClick={() => (onOpenSettings ? onOpenSettings() : openSettings())}
        >
          <Icon glyph={icSettings} size={14} />
          <span>{t.sticker.openSettings}</span>
        </button>
      </div>
      )}
    </aside>
  );
}
