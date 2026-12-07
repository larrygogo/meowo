import { memo, useEffect, useState } from "react";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icChevronLeft, icCollapse, icExpand, icGitBranch, icSidebarRight } from "../../icons/glyphs.chat";
import { icFolder } from "../../icons/glyphs";
import { loadDiffModule } from "../../views/chat/lazyDiff";
import { useRemotePhone } from "../../views/chat/useMediaQuery";
import { changeReposOf, hasChanges, type SessionPanelModel } from "./model";
import { ChangesTab, FilesTab, SessionPanelProviders, useSessionFileRoots } from "./tabs";
import { usePanelEsc } from "./usePanelEsc";

export type RemotePanelTab = "changes" | "files";

/**
 * 手机远程页（含宽屏桌面浏览器）的右侧面板：只有「文件」「更改」两页（不给终端、浏览器）。
 * 手机紧凑态恒铺满、头部是返回箭头 + 当前页标题；宽屏是可与对话并排的右列，带分段页签和最大化/收起。
 * 页签内容与桌面 SidePanel 共用（features/sidePanel/tabs），这里只管外壳。
 *
 * memo：折叠只是 display:none 不卸载，不隔断的话 ChatWindow 每次击键都要对面板里
 * 可能上千行的文件 DOM 做全量 reconcile；model 由 useSessionPanelModel 稳住引用。
 */
export const RemotePanel = memo(function RemotePanel({ model, width, collapsed, maximized, onCollapse, onToggleMaximize, activeTab, onTabChange }: {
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
}) {
  const t = useT();
  const phone = useRemotePhone();
  // 面板外壳从 GitDiffView 拆出后，「文件」「更改」的内容组件改走 lazyDiff 懒加载：外壳一挂上就开始拉，
  // 用户点开面板时多半已经到了（原来它们和外壳同在一个 chunk 里）。
  useEffect(() => { void loadDiffModule().catch(() => {}); }, []);
  const changesAvailable = hasChanges(model);
  const [internalTab, setInternalTab] = useState<RemotePanelTab | null>(null);
  const tab = activeTab ?? internalTab ?? (changesAvailable ? "changes" : "files");
  const showingChanges = tab === "changes" && changesAvailable;
  const selectTab = (next: RemotePanelTab) => {
    setInternalTab(next);
    onTabChange?.(next);
  };
  const escOverrideRef = usePanelEsc(collapsed, onCollapse);
  const files = useSessionFileRoots(model);
  const repos = changeReposOf(model);

  return (
    <aside
      className={"chat-diff-panel" + (collapsed ? " is-collapsed" : "")}
      style={maximized ? undefined : { width }}
      aria-label={t.chat.diff}
    >
      {/* 最大化时对话卡（含承载窗口拖拽区的 .chat-bar）整体隐藏，
          面板头行因此也要是拖拽区；行内按钮不带该属性，点击不受影响（同 .chat-bar 约定）。 */}
      <header className="chat-diff-head" data-tauri-drag-region>
        {/* 手机保留返回箭头和当前页标题；有 Git 改动时可再切到更改，没有时直接显示文件。 */}
        {phone && (
          <>
            <button type="button" className="chat-diff-back" aria-label={t.chat.diffBack} onClick={onCollapse}>
              <Icon glyph={icChevronLeft} size={16} />
            </button>
            <span className="chat-diff-title">{showingChanges ? t.chat.diffChangesTab : t.chat.filesTab}</span>
          </>
        )}
        {!phone && (
          <div className="chat-diff-tabs">
            <button type="button" className={!showingChanges ? "is-active" : ""} onClick={() => selectTab("files")}>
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
        {phone && changesAvailable && (
          <button
            type="button"
            className="chat-diff-action"
            aria-label={showingChanges ? t.chat.filesTab : t.chat.diffChangesTab}
            onClick={() => selectTab(showingChanges ? "files" : "changes")}
          >
            <Icon glyph={showingChanges ? icFolder : icGitBranch} size={14} />
          </button>
        )}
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
        {showingChanges && repos
          ? <ChangesTab model={model} repos={repos} escOverrideRef={escOverrideRef} visible={!collapsed} />
          : <FilesTab model={model} files={files} live={!collapsed} />}
      </SessionPanelProviders>
    </aside>
  );
});
