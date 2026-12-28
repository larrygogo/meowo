import { memo, useEffect, useRef, useState } from "react";
import { useHistoryLayer } from "../../hooks/useHistoryLayer";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icChevronLeft, icCollapse, icExpand, icGitBranch, icList, icSidebarRight } from "../../icons/glyphs.chat";
import { icFolder } from "../../icons/glyphs";
import { useRemotePhone } from "../../views/chat/useMediaQuery";
import { ItemProgressPanel } from "../items/ItemProgressPanel";
import { LeadPanelTab } from "../../views/chat/LeadPanel";
import type { PanelReveal } from "../../views/chat/panelTabs";
import { changeReposOf, hasChanges, useSessionFileRoots, type SessionPanelModel } from "./model";
import { ChangesTab, FilesTab, SessionPanelProviders } from "./tabs";
import { usePanelEsc } from "./usePanelEsc";

export type RemotePanelTab = "changes" | "files" | "item" | "lead";

/**
 * 手机远程页（含宽屏桌面浏览器）的右侧面板：只有「文件」「更改」两页（不给终端、浏览器）。
 * 手机紧凑态恒铺满、头部是返回箭头 + 短文字分段切换（只有一页时显示标题）；宽屏是可与对话并排的右列，带分段页签和最大化/收起。
 * 页签内容与桌面 SidePanel 共用（features/sidePanel/tabs），这里只管外壳。
 *
 * memo：折叠只是 display:none 不卸载，不隔断的话 ChatWindow 每次击键都要对面板里
 * 可能上千行的文件 DOM 做全量 reconcile；model 由 useSessionPanelModel 稳住引用。
 */
export const RemotePanel = memo(function RemotePanel({ model, width, collapsed, maximized, onCollapse, onToggleMaximize, activeTab, onTabChange, reveal, onRevealed }: {
  model: SessionPanelModel;
  /** 停靠宽度（px）；最大化时忽略（面板占满整宽）。 */
  width: number;
  /** 折叠 = 整面板 display:none（不卸载，内部状态全保留）。 */
  collapsed: boolean;
  /** 最大化 = 隐藏对话卡，面板占满整宽。 */
  maximized: boolean;
  onCollapse: () => void;
  onToggleMaximize: () => void;
  /** ChatWindow 顶栏直达入口需要受控切页；独立使用时保留内部状态。 */
  activeTab?: RemotePanelTab;
  onTabChange?: (tab: RemotePanelTab) => void;
  reveal?: PanelReveal | null;
  onRevealed?: (nonce: number) => void;
}) {
  const t = useT();
  const phone = useRemotePhone();
  const panelRef = useRef<HTMLElement>(null);
  const changesAvailable = hasChanges(model);
  const itemAvailable = !!model.itemData;
  const leadAvailable = !phone && !!model.lead?.task;
  const [internalTab, setInternalTab] = useState<RemotePanelTab | null>(null);
  const tab = activeTab ?? internalTab ?? (itemAvailable ? "item" : changesAvailable ? "changes" : "files");
  const showingLead = tab === "lead" && leadAvailable;
  const showingItem = !showingLead && tab === "item" && itemAvailable;
  const showingChanges = !showingLead && !showingItem && tab === "changes" && changesAvailable;
  const selectTab = (next: RemotePanelTab) => {
    setInternalTab(next);
    onTabChange?.(next);
  };
  const escOverrideRef = usePanelEsc(collapsed, onCollapse);
  const files = useSessionFileRoots(model);
  const repos = changeReposOf(model);

  // 手机端二级文件详情（ChangesTab/FilesTab 内带 .chat-diff-filehead .chat-diff-back）接返回栈：
  // 侧滑/返回键先退出文件详情回到列表，不直接关闭整张面板。
  const [detailOpen, setDetailOpen] = useState(false);
  useEffect(() => {
    if (!phone || collapsed) {
      setDetailOpen(false);
      return;
    }
    const root = panelRef.current;
    if (!root) return;
    const sync = () => setDetailOpen(Boolean(root.querySelector(".chat-diff-filehead .chat-diff-back")));
    sync();
    const observer = new MutationObserver(sync);
    observer.observe(root, { childList: true, subtree: true });
    return () => observer.disconnect();
  }, [phone, collapsed, showingItem, showingChanges]);
  useHistoryLayer(detailOpen, () => {
    panelRef.current?.querySelector<HTMLButtonElement>(".chat-diff-filehead .chat-diff-back")?.click();
  }, phone && !collapsed);

  const phoneTitle = showingItem ? t.items.tabLabel : showingChanges ? t.chat.diffChangesTab : t.chat.filesTab;
  const tabCount = (itemAvailable ? 1 : 0) + (changesAvailable ? 1 : 0) + 1;

  return (
    <aside
      ref={panelRef}
      className={"chat-diff-panel" + (collapsed ? " is-collapsed" : "")}
      style={maximized ? undefined : { width }}
      aria-label={t.chat.diff}
    >
      {/* 仅宽屏（桌面/最大化）标拖拽区；手机浏览器无窗口拖拽概念，不输出无意义属性。 */}
      <header className="chat-diff-head" data-tauri-drag-region={phone ? undefined : ""}>
        {phone && (
          <>
            <button type="button" className="chat-diff-back" aria-label={t.chat.diffBack} onClick={onCollapse}>
              <Icon glyph={icChevronLeft} size={16} />
            </button>
            {tabCount > 1 ? (
              <div className="chat-diff-tabs is-phone" role="tablist" aria-label={t.chat.diff}>
                {itemAvailable && (
                  <button
                    type="button"
                    role="tab"
                    aria-selected={showingItem}
                    className={showingItem ? "is-active" : ""}
                    onClick={() => selectTab("item")}
                  >
                    {t.items.tabLabel}
                  </button>
                )}
                {changesAvailable && (
                  <button
                    type="button"
                    role="tab"
                    aria-selected={showingChanges}
                    className={showingChanges ? "is-active" : ""}
                    onClick={() => selectTab("changes")}
                  >
                    {t.chat.diffChangesTab}
                  </button>
                )}
                <button
                  type="button"
                  role="tab"
                  aria-selected={!showingItem && !showingChanges}
                  className={!showingItem && !showingChanges ? "is-active" : ""}
                  onClick={() => selectTab("files")}
                >
                  {t.chat.filesTab}
                </button>
              </div>
            ) : (
              <span className="chat-diff-title">{phoneTitle}</span>
            )}
          </>
        )}
        {!phone && (
          <div className="chat-diff-tabs">
            {itemAvailable && (
              <button type="button" className={showingItem ? "is-active" : ""} onClick={() => selectTab("item")}>
                <Icon glyph={icList} size={12} />
                {t.items.tabLabel}
              </button>
            )}
            {leadAvailable && (
              <button type="button" className={showingLead ? "is-active" : ""} onClick={() => selectTab("lead")}>
                {t.chat.leadEntry}
              </button>
            )}
            <button type="button" className={!showingLead && !showingItem && !showingChanges ? "is-active" : ""} onClick={() => selectTab("files")}>
              <Icon glyph={icFolder} size={12} />
              {t.chat.filesTab}
            </button>
            {changesAvailable && (
              <button type="button" className={showingChanges ? "is-active" : ""} onClick={() => selectTab("changes")}>
                <Icon glyph={icGitBranch} size={12} />
                {t.chat.diffChangesTab}
              </button>
            )}
          </div>
        )}
        {/* 分支名刻意不显示：长分支名（feat/xxx-日期-作者）会把头行挤到换行。 */}
        <span className="chat-diff-spacer" />
        {/* 最大化/还原：隐藏对话卡让面板占满整宽。图标走对角箭头——展开时两角向外，
            最大化后两角向内（还原）。手机紧凑态面板恒占满全屏，不给这颗钮。 */}
        {!phone && <button
          type="button"
          className="chat-diff-action"
          data-tip={maximized ? t.chat.diffRestore : t.chat.diffMaximize}
          aria-label={maximized ? t.chat.diffRestore : t.chat.diffMaximize}
          onClick={onToggleMaximize}
        >
          <Icon glyph={maximized ? icCollapse : icExpand} size={14} />
        </button>}
        {/* 折叠：面板收成隐藏（不卸载，状态保留）。图标与侧栏开关同款「面板+分隔线」，
            镜像到右缘（面板在右侧，线靠右）。 */}
        {!phone && <button type="button" className="chat-diff-action" data-tip={t.chat.diffCollapse} aria-label={t.chat.diffCollapse} onClick={onCollapse}>
          <Icon glyph={icSidebarRight} size={14} />
        </button>}
      </header>
      <SessionPanelProviders model={model}>
        {showingLead && model.lead
          ? <LeadPanelTab cwd={model.cwd} lead={model.lead} escOverrideRef={escOverrideRef} />
          : showingItem && model.itemData
          ? (
            <ItemProgressPanel
              item={model.itemData.item}
              allItems={model.itemData.allItems}
              currentSessionId={model.sessionId}
              sessionMap={model.itemData.sessionMap}
              actions={model.itemData.actions}
            />
          )
          : showingChanges && repos
          ? <ChangesTab model={model} repos={repos} escOverrideRef={escOverrideRef} visible={!collapsed} />
          : <FilesTab model={model} files={files} live={!collapsed} reveal={reveal} onRevealed={onRevealed} />}
      </SessionPanelProviders>
    </aside>
  );
});
