import { memo, useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type PointerEvent as ReactPointerEvent } from "react";
import type { BrowserPaneInfo, ShellTerminalInfo } from "../../api";
import { useT } from "../../i18n";
import { BrowserPane } from "./BrowserPane";
import { LeadPanelTab, type LeadTaskState } from "./LeadPanel";
import { TasksPanel } from "../../features/delegation/TasksPanel";
import { ItemProgressPanel } from "../../features/items/ItemProgressPanel";
import { PathMenu, type PathMenuItem } from "./pathMenu";
import type { ScmReveal } from "./SourceControl";
import { filesTarget, locateChange } from "./panelReveal";
import type { PanelState, PanelTab } from "./panelTabs";
import { PANEL_ICONS as ICONS, PANEL_SHORTCUTS, shortcutLabel as mod } from "./panelIcons";
import { ShellTerminal } from "./ShellTerminal";
import { tabTitle, type PanelActions } from "./usePanel";
import { Icon } from "../../icons/Icon";
import { icCollapse, icExpand, icSidebarRight } from "../../icons/glyphs.chat";
import { icChevronDown, icClose, icPlus } from "../../icons/glyphs";
import { changeReposOf, hasChanges, useSessionFileRoots, type SessionPanelModel } from "../../features/sidePanel/model";
import { ChangesTab, FilesTab, SessionPanelProviders } from "../../features/sidePanel/tabs";
import { usePanelEsc } from "../../features/sidePanel/usePanelEsc";

const CLOSE_ICON = <Icon glyph={icClose} size={12} />;

type Props = {
  /** 会话数据与动作（features/sidePanel/model）；桌面与手机面板共用同一个对象。 */
  model: SessionPanelModel;
  state: PanelState;
  actions: PanelActions;
  shells: ReadonlyMap<number, ShellTerminalInfo>;
  panes: ReadonlyMap<number, BrowserPaneInfo>;
  width: number;
};

const NO_LEAD: LeadTaskState = { task: null, refresh: () => {}, failure: null };

/**
 * 对话窗右侧面板：改动、文件、终端、浏览器同在一排页签里，照 Kimi Code 1.3.1 的面板做
 * （用户要求「整个侧栏的架构和交互参考 Kimi Code」）。模型和规则见 panelTabs.ts / usePanel.ts。
 *
 * 收起只是 display:none，页签内容都不卸载：终端屏幕、文件树展开、diff 缓存再展开原样回来。
 */
export const SidePanel = memo(function SidePanel(props: Props) {
  const { model, state, actions, shells, panes, width } = props;
  const { cwd, summary } = model;
  const t = useT();
  const collapsed = !state.visible;
  const active = state.tabs.find((tab) => tab.key === state.active) ?? null;
  const isRepo = hasChanges(model);
  // 评论框开着时 Esc 只关评论框；其余让位规则见 usePanelEsc（与手机面板同一份）。
  const escOverrideRef = usePanelEsc(collapsed, actions.hide);

  const changeRepos = changeReposOf(model);
  // 文件目录由 Workspace 功能统一解释：虚拟工作区默认打开第一个实体目录，非 Git 与 Git 使用同一套切换。
  const files = useSessionFileRoots(model);

  // 对话里点过来的定位请求（panelReveal.ts）。交给对应的页签处理；处理不了的在这里收尾，不留着以后乱跳。
  const reveal = state.reveal ?? null;
  const target = reveal?.tab === "diff" ? filesTarget(reveal.path, files) : null;
  const notRepo = !changeRepos && summary !== null && !summary.isRepo;
  useEffect(() => {
    if (!reveal) return;
    // 用户已经切去别的页签（请求还没轮到处理）：作废，不然回到那个页签时会突然跳一下。
    if (active?.type !== reveal.tab) { actions.consumeReveal(reveal.nonce); return; }
    if (reveal.tab === "files") return; // 两端由 FilesTab 统一切目录、定位。
    // 会话目录不是 git 仓库、也没有别的仓库可列：「更改」页本身就写着「不在 git 仓库中」，没有 diff 可看，
    // 能在「文件」里打开就直接过去，不能就停在这句说明上。
    if (notRepo) {
      if (target) actions.revealFile(reveal.path);
      else actions.consumeReveal(reveal.nonce);
    }
    // 仓库清单还没到：先留着，到了由 SourceControl 处理。
  });
  const scmReveal: ScmReveal | null = reveal?.tab === "diff" && active?.type === "diff" && changeRepos
    ? {
      nonce: reveal.nonce,
      target: locateChange(changeRepos, reveal.path),
      openInFiles: target ? () => actions.revealFile(reveal.path) : null,
    }
    : null;

  const [overflowing, setOverflowing] = useState(false);
  const [menu, setMenu] = useState<{ source: "all" | "new" | "tab"; x: number; y: number; items: (PathMenuItem | "sep")[] } | null>(null);
  const launchItems = (): PathMenuItem[] => {
    const open = new Set(state.tabs.map((tab) => tab.type));
    const items: PathMenuItem[] = [];
    // 改动和文件同时只开一个，开着的就不再列（Kimi 同样如此）；改动只在 git 仓库里有。
    if (isRepo && !open.has("diff")) items.push({ key: "diff", label: t.chat.diffChangesTab, icon: ICONS.diff, hint: mod(PANEL_SHORTCUTS.diff), onSelect: actions.openDiff });
    items.push({ key: "browser", label: t.chat.browserNew, icon: ICONS.browser, hint: mod(PANEL_SHORTCUTS.browser), onSelect: () => actions.newBrowser() });
    items.push({ key: "term", label: t.chat.shellNew, icon: ICONS.term, hint: mod(PANEL_SHORTCUTS.term), onSelect: actions.newTerminal });
    if (!open.has("files")) items.push({ key: "files", label: t.chat.filesTab, icon: ICONS.files, hint: mod(PANEL_SHORTCUTS.files), onSelect: actions.openFiles });
    // Lead 只在这个会话确实有任务时列：没任务的会话开出来只有一句「没有任务」。
    if (model.lead?.task && !open.has("lead")) items.push({ key: "lead", label: t.chat.leadEntry, icon: ICONS.lead, onSelect: actions.openLead });
    if (model.itemData && !open.has("item")) items.push({ key: "item", label: t.items.tabLabel, icon: ICONS.item, onSelect: actions.openItem });
    if (model.tasks && !open.has("tasks")) items.push({ key: "tasks", label: t.delegation.title, icon: ICONS.tasks, onSelect: actions.openTasks });
    return items;
  };
  const tabMenu = (tab: PanelTab, x: number, y: number) => {
    const items: (PathMenuItem | "sep")[] = [];
    const info = tab.type === "browser" && tab.paneId !== null ? panes.get(tab.paneId) : undefined;
    if (tab.type === "browser" && info && info.url !== "about:blank") {
      items.push({ key: "copy-url", label: t.chat.browserCopyUrl, icon: null, onSelect: () => void navigator.clipboard?.writeText(info.url).catch(() => {}) });
      items.push("sep");
    }
    items.push(
      { key: "close", label: t.chat.tabClose, icon: null, onSelect: () => actions.close(tab.key) },
      { key: "others", label: t.chat.tabCloseOthers, icon: null, onSelect: () => actions.close(tab.key, "others") },
      { key: "right", label: t.chat.tabCloseRight, icon: null, onSelect: () => actions.close(tab.key, "right") },
      { key: "all", label: t.chat.tabCloseAll, icon: null, onSelect: () => actions.close(tab.key, "all") },
    );
    setMenu({ source: "tab", x, y, items });
  };

  return (
    <aside
      className={"chat-diff-panel side-panel" + (collapsed ? " is-collapsed" : "")}
      style={state.expanded ? undefined : { width }}
      aria-label={t.chat.panelLabel}
    >
      <header className="chat-diff-head" data-tauri-drag-region>
        <TabBar
          state={state}
          actions={actions}
          title={(tab) => tabTitle(tab, shells, panes, t)}
          onContextMenu={tabMenu}
          closeLabel={t.chat.tabClose}
          agentBusy={(tab) => tab.type === "browser" && tab.paneId !== null && !!panes.get(tab.paneId)?.agentActive}
          agentLabel={t.chat.browserAgentActive}
          waiting={(tab) => {
            if (tab.type === "tasks") return model.tasks && model.tasks.groups.pending.length > 0 ? t.delegation.pendingTip : null;
            return tab.type === "browser" && tab.paneId !== null && panes.get(tab.paneId)?.permission ? t.chat.browserPermissionWaiting : null;
          }}
          onOverflow={setOverflowing}
        />
        <span className="chat-diff-spacer" data-tauri-drag-region />
        {/* 页签放不下时：列出全部页签，点哪个跳到哪个。 */}
        {overflowing && (
          <button
            type="button"
            className="chat-diff-action"
            data-tip={t.chat.panelAllTabs}
            aria-label={t.chat.panelAllTabs}
            aria-haspopup="menu"
            aria-expanded={menu?.source === "all"}
            onClick={(event) => {
              const rect = event.currentTarget.getBoundingClientRect();
              setMenu(menu?.source === "all" ? null : {
                source: "all",
                x: rect.right - 240,
                y: rect.bottom + 4,
                items: state.tabs.map((tab) => ({
                  key: tab.key,
                  label: tabTitle(tab, shells, panes, t),
                  icon: ICONS[tab.type],
                  hint: tab.key === state.active ? t.chat.panelCurrentTab : undefined,
                  onSelect: () => actions.activate(tab.key),
                })),
              });
            }}
          >
            <Icon glyph={icChevronDown} size={14} />
          </button>
        )}
        <button
          type="button"
          className="chat-diff-action"
          data-tip={t.chat.panelNewTab}
          aria-label={t.chat.panelNewTab}
          aria-haspopup="menu"
          aria-expanded={menu?.source === "new"}
          onClick={(event) => {
            const rect = event.currentTarget.getBoundingClientRect();
            setMenu(menu?.source === "new" ? null : { source: "new", x: rect.right - 220, y: rect.bottom + 4, items: launchItems() });
          }}
        >
          <Icon glyph={icPlus} size={14} />
        </button>
        {state.tabs.length > 0 && (
          <button
            type="button"
            className="chat-diff-action"
            data-tip={state.expanded ? t.chat.diffRestore : t.chat.diffMaximize}
            aria-label={state.expanded ? t.chat.diffRestore : t.chat.diffMaximize}
            onClick={actions.toggleExpanded}
          >
            {state.expanded ? (
              <Icon glyph={icCollapse} size={14} />
            ) : (
              <Icon glyph={icExpand} size={14} />
            )}
          </button>
        )}
        <button type="button" className="chat-diff-action" data-tip={t.chat.diffCollapse} aria-label={t.chat.diffCollapse} onClick={actions.hide}>
          <Icon glyph={icSidebarRight} size={14} />
        </button>
      </header>
      {menu && <PathMenu x={Math.max(4, menu.x)} y={menu.y} items={menu.items} onClose={() => setMenu(null)} />}

      {state.tabs.length === 0 && (
        <nav className="side-panel-launcher" aria-label={t.chat.panelLaunch}>
          <p>{t.chat.panelLaunch}</p>
          {launchItems().map((item) => (
            <button key={item.key} type="button" onClick={item.onSelect}>
              {item.icon}
              <span>{item.label}</span>
              {item.hint && <kbd>{item.hint}</kbd>}
            </button>
          ))}
        </nav>
      )}

      {/* 终端、浏览器常驻挂载只切显隐：切走再回来，屏幕、滚动位置、网页都还在。 */}
      {state.tabs.map((tab) => {
        const visible = !collapsed && tab.key === state.active;
        if (tab.type === "term") {
          return tab.shellId !== null && shells.has(tab.shellId)
            // key 带上进程号：「重启」换了新进程，退出码、红字这些组件状态跟着清掉（walkthrough P-13）。
            ? <ShellTerminal key={`${tab.key}:${tab.shellId}`} id={tab.shellId} visible={visible} onRestart={() => actions.restartTerminal(tab.key)} />
            : visible ? <div key={tab.key} className="side-panel-pending" /> : null;
        }
        if (tab.type === "browser") {
          const info = tab.paneId !== null ? panes.get(tab.paneId) : undefined;
          return info
            ? <BrowserPane key={tab.key} info={info} visible={visible} suggestions={model.browserSuggestions} />
            : visible ? <div key={tab.key} className="side-panel-pending" /> : null;
        }
        return null;
      })}
      <SessionPanelProviders model={model}>
      {active?.type === "diff" && (changeRepos
        ? (
          <ChangesTab
            model={model}
            repos={changeRepos}
            escOverrideRef={escOverrideRef}
            live={!collapsed}
            visible={!collapsed}
            reveal={scmReveal}
            onRevealed={actions.consumeReveal}
          />
        )
        : <p className="side-panel-empty">{t.chat.diffNoRepo}</p>)}
      {active?.type === "lead" && !collapsed && <LeadPanelTab cwd={cwd} lead={model.lead ?? NO_LEAD} escOverrideRef={escOverrideRef} />}
      {active?.type === "item" && !collapsed && model.itemData && (
        <ItemProgressPanel
          item={model.itemData.item}
          allItems={model.itemData.allItems}
          currentSessionId={model.sessionId}
          sessionMap={model.itemData.sessionMap}
          actions={model.itemData.actions}
        />
      )}
      {active?.type === "tasks" && !collapsed && (
        <TasksPanel key={model.sessionId} tasks={model.tasks ?? null} selected={active.task ?? null}
          onSelect={actions.selectTask} onInsertPrompt={model.onInsertPrompt} />
      )}
      {active?.type === "files" && (
        <FilesTab
          key={model.sessionId}
          model={model}
          files={files}
          live={!collapsed}
          reveal={reveal?.tab === "files" ? reveal : null}
          onRevealed={actions.consumeReveal}
        />
      )}
      </SessionPanelProviders>
    </aside>
  );
});

/**
 * 页签栏：点击切换，叉或中键关闭，右键菜单（关闭 / 关闭其他 / 关闭右侧 / 关闭所有），
 * 拖动排序，键盘 ←/→/Home/End 切换、Alt+←/→ 挪位置（同 Kimi Code）。
 *
 * 拖动用 pointer 事件自己做：对话窗开着 Tauri 的文件拖放，WebView2 上 HTML5 拖放会被它截走。
 */
/// 页签栏要不要收成只留图标：面板头宽度装不下「每个页签 96px（图标 + 三四个字 + 关闭叉）+ 右侧
/// 操作钮约 150px」就收。数值按 100% 缩放计，乘界面缩放。量不出宽度（jsdom、面板隐藏）时不收。
/// 只读面板头宽度：页签自己变窄、「更多」钮出没都不改变结果，收放不会自激。
export function tabsCompact(headWidth: number, tabs: number, ui: number): boolean {
  if (headWidth <= 0 || tabs <= 0) return false;
  return headWidth < (tabs * 96 + 150) * ui;
}

function TabBar({ state, actions, title, onContextMenu, closeLabel, agentBusy, agentLabel, waiting, onOverflow }: {
  state: PanelState;
  actions: PanelActions;
  title: (tab: PanelTab) => string;
  onContextMenu: (tab: PanelTab, x: number, y: number) => void;
  closeLabel: string;
  /** 这个页签此刻是不是 agent 在操作（浏览器页签上亮一个点）。 */
  agentBusy: (tab: PanelTab) => boolean;
  agentLabel: string;
  /** 页签里有东西在等用户处理（网页的权限请求、子任务）：返回说明，没有为 null。 */
  waiting: (tab: PanelTab) => string | null;
  /** 页签放不下（需要横向滚动）时通知外面，好显示「全部页签」按钮。 */
  onOverflow: (overflowing: boolean) => void;
}) {
  const barRef = useRef<HTMLDivElement | null>(null);
  /** 拖动中：被拖的页签、落点下标、指示线位置（相对页签栏内容的坐标，随横向滚动走）。 */
  const [drag, setDrag] = useState<{ key: string; index: number; x: number; top: number; height: number } | null>(null);
  const dragRef = useRef<{ key: string; startX: number; moved: boolean; pointerId: number } | null>(null);

  // 放不下时：两端渐隐提示还有内容；竖向滚轮转成横向滚动（之前滚动条隐藏、滚轮又只会
  // 上下滚，后面的页签根本看不到，实拍反馈）。
  const [edges, setEdges] = useState({ left: false, right: false });
  // 面板头放不下「每个页签都带名字」时收成只留图标（名字进悬停提示与无障碍名）：否则页签被压到
  // 72px 下限，名字只剩一个字加省略号，还滚到面板操作钮底下（做空审查：620 宽开面板，名字可视宽
  // 14～21px）。判据见 tabsCompact：只看面板头宽度，不看页签自身，收放不会来回跳。
  const [compact, setCompact] = useState(false);
  const onOverflowRef = useRef(onOverflow);
  onOverflowRef.current = onOverflow;
  useEffect(() => {
    const bar = barRef.current;
    if (!bar) return;
    const measure = () => {
      const left = bar.scrollLeft > 1;
      const right = bar.scrollLeft + bar.clientWidth < bar.scrollWidth - 1;
      setEdges((prev) => (prev.left === left && prev.right === right ? prev : { left, right }));
      onOverflowRef.current(left || right);
      const head = bar.parentElement;
      if (head) {
        const ui = parseFloat(getComputedStyle(head).getPropertyValue("--cc-ui")) || 1;
        setCompact(tabsCompact(head.clientWidth, state.tabs.length, ui));
      }
    };
    const wheel = (event: WheelEvent) => {
      if (bar.scrollWidth <= bar.clientWidth || Math.abs(event.deltaX) > Math.abs(event.deltaY)) return;
      event.preventDefault();
      bar.scrollLeft += event.deltaY;
    };
    measure();
    const resize = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    resize?.observe(bar);
    if (bar.parentElement) resize?.observe(bar.parentElement);
    bar.addEventListener("scroll", measure);
    bar.addEventListener("wheel", wheel, { passive: false });
    return () => {
      resize?.disconnect();
      bar.removeEventListener("scroll", measure);
      bar.removeEventListener("wheel", wheel);
    };
  }, [state.tabs]);

  // 当前页签滚进可见区域（页签多到横向滚动时）。
  useEffect(() => {
    barRef.current?.querySelector<HTMLElement>(".side-panel-tab.is-active")?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  }, [state.active]);

  const dropIndex = (clientX: number): number => {
    const nodes = Array.from(barRef.current?.querySelectorAll<HTMLElement>(".side-panel-tab") ?? []);
    const at = nodes.findIndex((node) => {
      const rect = node.getBoundingClientRect();
      return clientX < rect.left + rect.width / 2;
    });
    return at < 0 ? nodes.length : at;
  };
  // 指示线落在两个页签的缝正中；首尾两端贴着页签外沿，再往里收 1px，不被滚动容器裁掉
  // （实拍：插到第一个位置时线画在容器外看不见，插到末尾时线飘在叉号空位外面）。
  const dropLine = (index: number) => {
    const bar = barRef.current;
    const nodes = Array.from(bar?.querySelectorAll<HTMLElement>(".side-panel-tab") ?? []);
    const ref = nodes[Math.min(index, nodes.length - 1)];
    if (!bar || !ref) return { index, x: 0, top: 0, height: 0 };
    let x: number;
    if (index <= 0) x = ref.offsetLeft + 1;
    else if (index >= nodes.length) x = ref.offsetLeft + ref.offsetWidth - 1;
    else {
      const prev = nodes[index - 1];
      x = (prev.offsetLeft + prev.offsetWidth + ref.offsetLeft) / 2;
    }
    return { index, x: Math.max(1, Math.min(x, bar.scrollWidth - 1)), top: ref.offsetTop + 4, height: ref.offsetHeight - 8 };
  };
  const onPointerDown = (tab: PanelTab) => (event: ReactPointerEvent<HTMLButtonElement>) => {
    if (event.button !== 0) return;
    dragRef.current = { key: tab.key, startX: event.clientX, moved: false, pointerId: event.pointerId };
  };
  const onPointerMove = (event: ReactPointerEvent<HTMLButtonElement>) => {
    const current = dragRef.current;
    if (!current) return;
    if (!current.moved && Math.abs(event.clientX - current.startX) < 5) return;
    if (!current.moved) {
      current.moved = true;
      event.currentTarget.setPointerCapture(current.pointerId);
    }
    setDrag({ key: current.key, ...dropLine(dropIndex(event.clientX)) });
  };
  const onPointerUp = (event: ReactPointerEvent<HTMLButtonElement>) => {
    const current = dragRef.current;
    dragRef.current = null;
    if (!current?.moved) return;
    const index = dropIndex(event.clientX);
    const from = state.tabs.findIndex((tab) => tab.key === current.key);
    // 落点下标是「插到第 index 个之前」，挪走自己后右侧下标要减一。
    actions.move(current.key, index > from ? index - 1 : index);
    setDrag(null);
  };
  const onKeyDown = (tab: PanelTab, index: number) => (event: ReactKeyboardEvent) => {
    const last = state.tabs.length - 1;
    if (event.altKey && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
      event.preventDefault();
      actions.move(tab.key, index + (event.key === "ArrowLeft" ? -1 : 1));
      return;
    }
    const target = event.key === "ArrowLeft" ? index - 1 : event.key === "ArrowRight" ? index + 1 : event.key === "Home" ? 0 : event.key === "End" ? last : null;
    if (target === null || event.altKey || event.ctrlKey || event.metaKey) return;
    event.preventDefault();
    const next = state.tabs[Math.max(0, Math.min(target, last))];
    actions.activate(next.key);
    barRef.current?.querySelectorAll<HTMLElement>(".side-panel-tab")[state.tabs.indexOf(next)]?.focus();
  };

  return (
    <div ref={barRef} className={"side-panel-tabs" + (edges.left ? " has-left" : "") + (edges.right ? " has-right" : "") + (compact ? " is-compact" : "")} role="tablist">
      {state.tabs.map((tab, index) => {
        const isActive = tab.key === state.active;
        const name = title(tab);
        const waitingLabel = waiting(tab);
        return (
          <button
            key={tab.key}
            type="button"
            role="tab"
            aria-selected={isActive}
            tabIndex={isActive ? 0 : -1}
            className={"side-panel-tab" + (isActive ? " is-active" : "") + (drag?.key === tab.key ? " is-dragging" : "")}
            // 只留图标时名字不可见：无障碍名显式给，悬停走应用内提示（data-tip），不再叠一个原生 title。
            aria-label={name}
            data-tip={compact ? name : tab.type === "browser" ? tab.url : name}
            onClick={() => { if (!dragRef.current?.moved) actions.activate(tab.key); }}
            onAuxClick={(event) => { if (event.button === 1) { event.preventDefault(); actions.close(tab.key); } }}
            onContextMenu={(event) => { event.preventDefault(); onContextMenu(tab, event.clientX, event.clientY); }}
            onPointerDown={onPointerDown(tab)}
            onPointerMove={onPointerMove}
            onPointerUp={onPointerUp}
            onPointerCancel={() => { dragRef.current = null; setDrag(null); }}
            onKeyDown={onKeyDown(tab, index)}
          >
            {ICONS[tab.type]}
            <span className="side-panel-tab-name">{name}</span>
            {waitingLabel
              ? <span className="side-panel-tab-waiting" data-tip={waitingLabel} aria-label={waitingLabel} />
              : agentBusy(tab) && <span className="side-panel-tab-agent" data-tip={agentLabel} aria-label={agentLabel} />}
            {/* 关闭叉在页签按钮里面：按钮的子元素对读屏是「纯展示」，嵌套的 role=button 本来就
                读不到（axe nested-interactive）。读屏/键盘关页签走右键菜单（菜单键同样触发）。 */}
            <span
              aria-hidden="true"
              className="side-panel-tab-close"
              onPointerDown={(event) => event.stopPropagation()}
              onClick={(event) => { event.stopPropagation(); actions.close(tab.key); }}
            >
              {CLOSE_ICON}
            </span>
          </button>
        );
      })}
      {drag && <span className="side-panel-drop-line" style={{ left: drag.x - 1, top: drag.top, height: drag.height }} />}
    </div>
  );
}
