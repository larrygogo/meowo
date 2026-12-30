/// 停靠栏（对照 Kimi ChatDock 的 workbar + 向上弹出的面板）：计划、当前进度、派出去的工作。
///
/// 为什么单独成模块：这一块只读 transcript 与几项会话元信息，却把开合状态、关闭规则、入口
/// 显隐判定、四块面板、连同只有它用的任务列表重建，全摊在 ChatWindow 里。收拢后 ChatWindow
/// 只交数据，入口何时出现（dockEntries）是可单测的纯函数。

import { useEffect, useLayoutEffect, useMemo, useRef, useState, type MutableRefObject, type RefObject } from "react";
import { createPortal } from "react-dom";
import type { ChatItem, ChatHistory } from "../../api";
import { WorkGroups, workSummary, type SessionWork } from "../../features/delegation/WorkGroups";
import { WorkPage } from "../../features/delegation/WorkPage";
import { reassignWith } from "../../features/delegation/TasksPanel";
import type { SessionTasks } from "../../features/delegation/useSessionTasks";
import { useSubagentStepProbe } from "./subagentActivity";
import { buildTranscriptTodos, type TaskUpdateCache, type TranscriptTodo } from "../../chat/transcriptTodos";
import { pushEscLayer, topEscLayer } from "../../escLayers";
import { swallowDismissClick } from "../../dismissClick";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { latestPlan, latestPlanReviewed, PlanPanel } from "./PlanPanel";
import { collectBackgroundTasks, type BackgroundTask } from "./TasksPanel";
import { TodoListItems, type TodoRow } from "./TodoPanel";
import { LeadGateCard, LeadPanel, LeadPill, leadTaskTitle, useLeadTask, type LeadTaskState } from "./LeadPanel";
import { BottomSheet } from "./BottomSheet";
import { REMOTE_PHONE_QUERY, useRemotePhone } from "./useMediaQuery";
import { ASSUME_LIVE, type SessionLive } from "./toolState";
import type { PanelState } from "./panelTabs";
import { remoteUi } from "../../remoteMode";
import { Icon } from "../../icons/Icon";
import { icFlag, icFolderTree, icList } from "../../icons/glyphs.chat";
import { icPencil } from "../../icons/glyphs";

type Panel = "plan" | "todos" | "work" | "lead";

const NO_ITEMS: ChatItem[] = [];

/// 停靠栏要从时间线里读的几样：任务清单、后台任务与子代理、最近一份计划和它审没审过。
/// 终端会话由 ChatItem 算（chatDockTimeline）；对话会话由日志条目算（chatsession/journalFacts），交现成的进来。
export type DockFacts = {
  todos: TranscriptTodo[];
  backgroundTasks: { bash: BackgroundTask[]; subagents: BackgroundTask[] };
  /** 时间线里最近一份计划正文；没有为 null（后端兜底的计划由 dockEntries 补）。 */
  plan: string | null;
  planReviewed: boolean;
};

/// 终端会话：除任务清单外的几样（任务清单要带解析缓存，在 DockWork 里单独算）。
export function chatDockTimeline(items: ChatItem[], live: SessionLive = ASSUME_LIVE): Omit<DockFacts, "todos"> {
  return { backgroundTasks: collectBackgroundTasks(items, live), plan: latestPlan(items), planReviewed: latestPlanReviewed(items) };
}

/// 入口按需出现（对照 Kimi 的 ChatDock）：计划只在有计划、开着计划模式或正等计划审批时出；
/// 后台 Bash/子代理只在确实派过时出——常驻的空入口点开只有「暂无」，是噪音。
export function dockEntries({ items, facts, plan, planMode, planPending, live = ASSUME_LIVE }: {
  items?: ChatItem[];
  /** 对话会话给现成的（见 DockFacts），给了就不读 items。 */
  facts?: Omit<DockFacts, "todos">;
  plan: string | null | undefined;
  planMode: boolean;
  planPending: boolean;
  /** 会话此刻的活动态与存活：后台任务算不算「运行中」要看它（见 collectBackgroundTasks）。 */
  live?: SessionLive;
}) {
  const timeline = facts ?? chatDockTimeline(items ?? [], live);
  const backgroundTasks = timeline.backgroundTasks;
  // 时间线里没有时用后端保留的那份（历史窗口外的），同 latestPlan 的 fallback。
  const currentPlan = timeline.plan ?? (plan?.trim() ? plan : null);
  return {
    backgroundTasks,
    currentPlan,
    planReviewed: timeline.planReviewed,
    showPlan: currentPlan !== null || planMode || planPending,
  };
}

/// 停靠面板的可用高度：锚点上沿到标题栏下沿，留 8px 缝；量不出来（jsdom、主列隐藏）时给 0，
/// 由 CSS 的 min() 兜成不显示而不是越界。导出给单测。
export function dockPanelRoom(anchorTop: number, ceiling: number): number {
  return Math.max(0, Math.floor(anchorTop - ceiling - 8));
}

function TodosIcon({ className }: { className: string }) {
  return <Icon glyph={icList} size={16} className={className} />;
}

/// 侧边面板里 Lead 页签的状态，对话窗给；手机远程页没有右侧面板，不给（停靠区保持原样）。
export type LeadTabLink = {
  /** 这个会话的侧边面板里开着 Lead 页签（不论面板收没收起）。 */
  open: boolean;
  /** 页签此刻就在眼前：面板展开且当前页签是 Lead。 */
  shown: boolean;
  /** 新开或切到 Lead 页签，面板收起时先展开。 */
  onOpen: () => void;
};

function isCompactViewport(): boolean {
  return typeof window.matchMedia === "function" ? window.matchMedia(REMOTE_PHONE_QUERY).matches : true;
}

/// 由侧边面板的页签状态算出 LeadTabLink（对话窗和单测共用这一处）。仅手机紧凑视口返回 null，
/// 宽屏远程页（>880px）允许保留 Lead 页签入口（待 RemotePanel 补齐 lead 页签渲染）。
/// visible：面板此刻是否展开（对话窗里被新建页等盖住时算收起）。
export function leadTabLink(
  state: PanelState,
  visible: boolean,
  onOpen: () => void,
  remote = remoteUi(),
  phone = remote && isCompactViewport(),
): LeadTabLink | null {
  if (remote && phone) return null;
  const tab = state.tabs.find((item) => item.type === "lead");
  return { open: !!tab, shown: !!tab && visible && state.active === tab.key, onOpen };
}

export function DockWork({ sessionId, cwd, ccSessionId, items: givenItems, facts, history, loading, returnFocusTo, live, lead, leadTab, workers = null, onOpenWorker = null, onInsertPrompt }: {
  sessionId: number;
  /** 这个会话派出的执行者。 */
  workers?: SessionTasks | null;
  /** 在右侧面板打开执行者的详情。没有面板可用时为 null。 */
  onOpenWorker?: ((taskId: string) => void) | null;
  /** 把一句话写进输入框。 */
  onInsertPrompt?: (text: string) => void;
  /// 对话窗已经取好的 Lead 任务（和侧边面板的 Lead 页签共用一份）。不给就自己取（单测、旧调用）。
  lead?: LeadTaskState;
  leadTab?: LeadTabLink | null;
  /// 会话此刻的活动态与存活（对话窗给）：后台任务算不算「运行中」要看它。
  live?: SessionLive;
  /// 关卡卡片答完收起时焦点的去处（输入框）。
  returnFocusTo?: RefObject<HTMLElement | null>;
  /// 会话工作目录：Lead 入口据此读 `.lead/active`（为空时不显示 Lead）。
  cwd?: string | null;
  /// 会话的 cc_session_id：Lead 任务只给认领它的会话看。
  ccSessionId?: string | null;
  /** 终端会话：时间线 ChatItem，下面现算。 */
  items?: ChatItem[];
  /** 对话会话：由日志条目算好的（chatsession/journalFacts），给了就不读 items。 */
  facts?: DockFacts;
  history: Pick<ChatHistory, "plan" | "agentModes" | "pendingReview" | "todos" | "chatTaskStop"> | null;
  loading: boolean;
}) {
  const t = useT();
  const phone = useRemotePhone();
  const items = givenItems ?? NO_ITEMS;
  const [panel, setPanel] = useState<Panel | null>(null);
  const escOverrideRef: MutableRefObject<(() => void) | null> = useRef(null);
  const toggle = (next: Panel) => setPanel((current) => (current === next ? null : next));
  // 外面给了就不再自己轮询（cwd 传空，hook 不发请求）。
  const [ownTask, ownRefresh, ownFailure] = useLeadTask(lead ? null : cwd, ccSessionId);
  const leadTask = lead ? lead.task : ownTask;
  const refreshLead = lead ? lead.refresh : ownRefresh;
  const leadFailure = lead ? lead.failure : ownFailure;
  // Lead 已经在侧边面板的页签里开着：停靠区让位，只留入口。
  // 为什么不两边都放：关卡卡片两处各一张，在一处答了另一处要等下一拍轮询才收起，期间还能再答一次
  // （后端会以「已答过」拒掉，但用户看到的是一张报错的卡）；停靠浮层和页签内容也完全重复。
  const leadInPanel = !!leadTab?.open;
  // 从别处（面板的「+」菜单）开了页签时，停靠区那份 Lead 浮层一并收起：不然 panel 还记着 "lead"，
  // 浮层不画了，Esc 监听却还挂着，会把 Esc 吞掉。
  useEffect(() => {
    if (leadInPanel) setPanel((current) => (current === "lead" ? null : current));
  }, [leadInPanel]);

  // claude 新版任务列表(TaskCreate/TaskUpdate)从时间线累积重建:CC 对这类 harness
  // 内部工具**不触发 PostToolUse hook**(实测:reporter 手喂事件能落库,真调用不触发),
  // hook 快照/增量两条路都收不到,transcript 是唯一来源。编号在 TaskCreate 回执文本
  // `Task #N created successfully` 里;TaskUpdate 的摘要是 Rust 侧精简出的 JSON。
  // 「当前回合」分界:最后一条用户消息的位置。任务/子任务列表跨回合只增不减,长会话
  // 会把历史旧账全堆进面板(用户反馈)——已完成项只显示**这条分界之后**完成的;
  // 未完成的恒显示,无论多老,它们都是还没做完的活计划。
  const lastUserIdx = useMemo(
    () => items.reduce((acc, item, index) => (item.type === "user_text" ? index : acc), -1),
    [items],
  );
  // TaskUpdate 摘要的解析缓存。这条扫描是本页唯一昂贵的一处:实测 30000 条(三成是顶到
  // 800 字上限的 TaskUpdate)时,带 parse 的一遍要 5.5~6.4 ms,而同批数据上其余派生
  // 全在 1 ms 以下;流式 200ms 一批,6 ms 一次就吃掉小半帧。条目不可变(reducer 写时复制)、
  // 同 id 的 summary 永不变,按 id 缓存后降到 0.7~1.6 ms。换会话整只丢弃:id 不跨会话复用,
  // 也顺带封住无界增长。
  const taskUpdateCacheRef = useRef<TaskUpdateCache>(new Map());
  useEffect(() => { taskUpdateCacheRef.current = new Map(); }, [sessionId]);
  const transcriptTodos = useMemo(
    () => facts ? facts.todos : buildTranscriptTodos(items, lastUserIdx, taskUpdateCacheRef.current),
    [facts, items, lastUserIdx],
  );
  // DB 快照(旧版 TodoWrite/kimi 的 TodoList,hook 路线仍通)优先;空则用 transcript 重建的
  // (claude 新版唯一来源)。
  const todos: TodoRow[] = history?.todos?.length ? history.todos : transcriptTodos;

  const planMode = (history?.agentModes ?? []).some((mode) => mode.value === "plan");
  const planPending = history?.pendingReview === "plan";
  const { backgroundTasks, currentPlan, planReviewed, showPlan } = useMemo(
    () => dockEntries({ items, facts, plan: history?.plan, planMode, planPending, live }),
    // eslint-disable-next-line react-hooks/exhaustive-deps -- live 是每次渲染新建的对象，按它的两个字段比
    [items, facts, history?.plan, planMode, planPending, live?.activity, live?.alive],
  );
  // 对话里在跑的子任务行要显示它此刻在做的一步：这里统一探测一次（续上的子任务没有对应的子任务块，不探测）。
  const runningSubagentIds = useMemo(
    () => backgroundTasks.subagents.filter((task) => task.state === "run" && !task.resumed).map((task) => task.id),
    [backgroundTasks],
  );
  const work: SessionWork = {
    sessionId, workers: workers?.worker ? null : workers,
    subagents: backgroundTasks.subagents, commands: backgroundTasks.bash, stop: history?.chatTaskStop,
  };
  const summary = workSummary(work, t);
  // 手机没有右侧面板，列表和详情都在一整页里。
  const [page, setPage] = useState(false);
  const pill = useRef<HTMLButtonElement>(null);
  const closePage = () => { setPage(false); pill.current?.focus({ preventScroll: true }); };
  const workOpen = panel === "work" || page;
  // 子任务面板开着时它自己每 5 秒探测一次（要用量），顺带记下当前一步；这一路让给它，不两路同时读侧车。
  useSubagentStepProbe(sessionId, runningSubagentIds, workOpen && backgroundTasks.subagents.length > 0);

  // 开着的面板：Esc 关（走层栈，审批卡的 Esc 不抢）；点面板外关（对照 Kimi 的 ChatDock）。
  // 入口胶囊本身除外：它的 click 自己负责开合，若这里先在 pointerdown 关掉，随后的 click
  // 读到「已关」又会把面板重新打开。
  useEffect(() => {
    if (!panel) return;
    const token = Symbol("dock-work");
    const popLayer = pushEscLayer(token);
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      // 嵌套 BottomSheet / 模态框 / 菜单在顶层时让位，避免按 Esc 误关停靠面板并吞键。
      if (!topEscLayer(token)) return;
      if (document.querySelector(".chat-lightbox")) return; // 大图开着时 Esc 只关大图
      event.preventDefault();
      event.stopPropagation();
      if (panel === "lead" && escOverrideRef.current) {
        escOverrideRef.current();
        return;
      }
      setPanel(null);
    };
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target;
      // 面板里弹出、挂到 body 的层（手机上的底部面板、确认框、看大图、事项弹窗、菜单/下拉）也算面板里面。
      if (target instanceof Element && target.closest('.dock-work-panel, .dock-workbar .ui-pill, .chat-sheet, .chat-modal-overlay, .chat-lightbox, .item-modal-backdrop, [role="menu"], [role="listbox"]')) return;
      // 这一下只用来关面板：别让同一次点击再展开下面的折叠区、点开链接（见 dismissClick）。
      swallowDismissClick();
      setPanel(null);
    };
    window.addEventListener("keydown", onKey, true);
    document.addEventListener("pointerdown", onPointerDown, true);
    return () => {
      popLayer();
      window.removeEventListener("keydown", onKey, true);
      document.removeEventListener("pointerdown", onPointerDown, true);
    };
  }, [panel]);

  // 面板能占的高度 = 锚点（胶囊行上沿）到标题栏下沿。面板是绝对定位的浮层，CSS 自己量不出这段：
  // 原先挂在 dock 上沿、只按 min(300px, 50vh) 限高，dock 里有常驻的关卡卡片时 dock 上沿已经贴着
  // 标题栏，面板整块盖到标题栏上、还伸出窗口顶（做空实测 1200×760：面板 y=-94..96）。
  // 量的都是面板之外的东西（面板不占流），回写不会自激。
  const anchorRef = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const anchor = anchorRef.current;
    const main = anchor?.closest<HTMLElement>(".chat-main, .task-chat");
    if (!panel || !anchor || !main) return;
    const apply = () => {
      const bar = main.querySelector(":scope > .chat-bar");
      const ceiling = bar ? bar.getBoundingClientRect().bottom : main.getBoundingClientRect().top;
      anchor.style.setProperty("--dock-panel-room", `${dockPanelRoom(anchor.getBoundingClientRect().top, ceiling)}px`);
    };
    apply();
    if (typeof ResizeObserver === "undefined") return;
    const sizes = new ResizeObserver(apply);
    sizes.observe(main);
    if (anchor.parentElement) sizes.observe(anchor.parentElement);
    return () => sizes.disconnect();
  }, [panel]);

  const done = todos.filter((todo) => todo.status === "completed").length;
  const close = () => setPanel(null);
  // 桌面端统一从 Lead 页签进入，避免同一份任务同时有停靠浮层和右侧页签两套入口。
  // leadTab 为空时是手机远程页，或旧调用没有接入侧边面板，继续使用停靠面板兜底。
  const openLeadInPanel = leadTab ? () => { setPanel(null); leadTab.onOpen(); } : undefined;
  // 等作答的关卡收在 Lead 面板里、不在对话底部常驻（用户 2026-12-05：「lead 的验收卡能不能收到 lead 面板里」，
  // 此前常驻卡挡住正在读的对话，收起了又要记状态）。提醒靠胶囊上的「待拍板」。
  const gateCard = cwd && leadTask?.gate?.status === "pending"
    ? <LeadGateCard key={leadTask.gate.id} cwd={cwd} gate={leadTask.gate} onAnswered={refreshLead} onStale={refreshLead} returnFocusTo={returnFocusTo} escOverrideRef={escOverrideRef} />
    : null;
  const openPanel = panel === "lead" && leadTask && !leadInPanel ? <LeadPanel task={leadTask} onClose={close} onOpenInPanel={openLeadInPanel} gate={gateCard} />
    : panel === "plan" && showPlan ? <PlanPanel plan={currentPlan} pending={planPending} reviewed={planReviewed} onClose={close} />
    : panel === "todos" && todos.length > 0 ? (
      <div className="dock-work-panel panel-todos">
        <div className="dock-work-head">
          <span className="dock-work-title"><TodosIcon className="dock-work-title-icon" />{t.chat.todoStripProgress(done, todos.length)}</span>
        </div>
        <div className="dock-work-body"><TodoListItems todos={todos} /></div>
      </div>
    )
    : panel === "work" && summary ? (
      <div className="dock-work-panel panel-work" role="group" aria-label={t.delegation.work}>
        <div className="dock-work-body">
          <WorkGroups work={work} onOpened={close} onReassign={onInsertPrompt ? reassignWith((text) => { close(); onInsertPrompt(text); }, t) : null}
            onOpenWorker={(id) => {
              close();
              if (onOpenWorker) { onOpenWorker(id); return; }
              const child = workers?.all.find((task) => task.taskId === id)?.childId;
              if (child != null) workers?.onSelectSession(child);
            }} />
        </div>
      </div>
    )
    : null;
  // 手机不再把 Lead 挤在胶囊和输入框上方：可视区全高交给面板，正文独立滚动。
  // portal 到 body 避免输入框的 backdrop-filter 变成 fixed 包含块；Esc 仍由上面的 dock 层统一处理。
  const leadPhoneOpen = phone && panel === "lead" && !!leadTask && !leadInPanel;
  return (
    <>
      {/* 关卡卡片挪进了侧边面板的 Lead 页签：页签不在眼前（面板收起或在看别的页签）时，这里留一行
          提醒，点了切过去作答。页签就在眼前时不留，免得同一件事在相邻两处各说一遍。 */}
      {leadTask?.gate?.status === "pending" && leadTab && leadInPanel && !leadTab.shown && (
        <button type="button" className="lead-gate-moved" onClick={leadTab.onOpen}>
          <Icon glyph={icFlag} size={14} className="lead-gate-moved-icon" />
          <span className="lead-gate-moved-text">{t.chat.leadGateInPanel}</span>
          <span className="lead-gate-moved-go">{t.chat.leadGateInPanelGo}</span>
        </button>
      )}
      {/* 面板的锚点：零高、紧贴胶囊行上方（在关卡卡片之后），面板从这里向上弹，盖在关卡卡片上，
          而不是顶到关卡卡片上面去。 */}
      {panel && <div className="dock-work-anchor" ref={anchorRef}>{leadPhoneOpen ? null : openPanel}</div>}
      {leadPhoneOpen && createPortal(
        <BottomSheet className="lead-sheet" title={leadTaskTitle(leadTask)} onClose={close} ownsEscape={false}>
          {openPanel}
        </BottomSheet>,
        document.body,
      )}
      {page && summary && <WorkPage work={work} onClose={closePage} onInsertPrompt={(text) => onInsertPrompt?.(text)} />}
      {!loading && (
        <div className="dock-workbar">
          {leadTask && (leadTab
            ? <LeadPill task={leadTask} active={leadTab.shown} onClick={leadTab.onOpen} inPanel={leadInPanel} />
            : <LeadPill task={leadTask} active={panel === "lead"} onClick={() => toggle("lead")} />)}
          {/* 远程端没有桌面侧栏的错误出口（RemotePanel 尚未接 Lead 页签），快照偶发失败时继续后台轮询，
              不把「数据待更新」常驻在输入框上方（含宽屏 p2p.meowo.io）。 */}
          {!leadTask && leadFailure && !remoteUi() && <button type="button" className="ui-pill" onClick={refreshLead} data-tip={formatBackendError(leadFailure, t.locale)}>
            {t.chat.leadEntry}<span className="ui-pill-meta">{t.chat.leadDataIssue}</span>
          </button>}
          {showPlan && (
            <button type="button" className={"ui-pill" + (panel === "plan" ? " is-active" : "")} onClick={() => toggle("plan")}>
              <Icon glyph={icPencil} size={16} className="ui-pill-icon" />
              {t.chat.plan}
            </button>
          )}
          {todos.length > 0 && (
            <button type="button" className={"ui-pill" + (panel === "todos" ? " is-active" : "")} onClick={() => toggle("todos")}>
              <TodosIcon className="ui-pill-icon" />
              {t.chat.todoStripProgress(done, todos.length)}
            </button>
          )}
          {summary && (
            <button type="button" ref={pill} className={"ui-pill" + (workOpen ? " is-active" : "")} aria-expanded={workOpen}
              onClick={() => { if (phone) setPage(true); else toggle("work"); }}>
              {summary.active ? <span className="chat-task-spin" aria-hidden="true" /> : <Icon glyph={icFolderTree} size={16} className="ui-pill-icon" />}
              {summary.text}
              {summary.pending > 0 && <span className="ui-pill-pending">{t.delegation.pending(summary.pending)}</span>}
            </button>
          )}
        </div>
      )}
    </>
  );
}
