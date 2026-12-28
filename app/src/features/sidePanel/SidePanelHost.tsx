import { lazy, Suspense, useEffect, useState } from "react";
import { Lightbox } from "../../views/chat/Lightbox";
import { workspaceFileClient } from "../workspace/fileClient";
import { formatBackendError } from "../../i18n/errors";
import { useT } from "../../i18n";
import { remoteUi } from "../../remoteMode";
import { loadDiffModule } from "../../views/chat/lazyDiff";
import { SessionInfo } from "../../views/chat/SessionInfo";
import { SessionPrsContext } from "../../views/chat/sessionPrs";
import { DIFF_PANEL_MIN_WIDTH } from "../../views/chat/useDiffPanelWidth";
import type { SidePanelHostState } from "./useSidePanelHost";

// 改动面板懒加载：它独占 rehype-raw + rehype-sanitize（整套 HTML 解析器，约 193KB
// minified / 43KB brotli，见 chat/FileMarkdown.tsx），远程 UI 只在点开改动列表时才用到。
// 静态 import 时这 43KB 白白压在手机首屏 chunk 里——那是首屏 brotli 体积的四分之一。
// 桌面端在 ChatWindow 的预取 effect 里预取，点开无感；手机端点开时现取。
// 手机面板：外壳与「文件」「更改」的内容组件（GitDiffView，经 lazyDiff）一起拉，两份都到了才挂，
// 首开只等一轮，不出「面板头出来了、文件树还空着」的中间态（redteam-1 问题 1；拆分前它们同在一个 chunk）。
const RemotePanel = lazy(() => Promise.all([import("./RemotePanel"), loadDiffModule()]).then(([m]) => ({ default: m.RemotePanel })));
const SidePanel = lazy(() => import("../../views/chat/SidePanel").then((m) => ({ default: m.SidePanel })));

/** 弱网下先显示可关闭的加载层。关闭或切会话就丢弃请求结果，不把大图数据留在聊天列表里。 */
function RemoteImagePreview({ root, rel, cwd, onClose }: {
  root: string; rel: string; cwd: string; onClose: () => void;
}) {
  const t = useT();
  const [src, setSrc] = useState("");
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let active = true;
    void workspaceFileClient.readImage(root, rel, cwd).then((image) => {
      if (!active) return;
      if (image.dataUrl) setSrc(image.dataUrl);
      else setError(t.chat.imageErrors[image.tooLarge ? "too_large" : "unreadable"]);
    }).catch((cause) => {
      if (active) setError(formatBackendError(cause, t.locale));
    });
    return () => { active = false; };
  }, [root, rel, cwd, t.chat.imageErrors, t.locale]);
  const absPath = /^[a-zA-Z]:[\\/]|^\//.test(rel)
    ? rel
    : root.replace(/[\\/]+$/, "") + (root.includes("\\") ? "\\" : "/") + rel.replace(/^[\\/]+/, "").replace(/[\\/]+/g, root.includes("\\") ? "\\" : "/");
  return <Lightbox items={[{ name: rel.split("/").pop() || rel, src, path: absPath }]} loadError={error} onClose={onClose} />;
}

/**
 * 对话窗右侧一列：会话信息栏（面板收起时）、分栏柄、面板外壳（手机 RemotePanel / 桌面 SidePanel）。
 * 状态全来自 useSidePanelHost；这里只渲染。
 *
 * @param width 按 .chat-body 实测宽钳制过的面板宽（ChatWindow 的 fitPanes 结果）。
 * @param sessionPrUrls 「更改」面板里按仓库列出这个会话建过的 PR（见 chat/sessionPrs）。
 */
export function SidePanelHost({ host, width, sessionPrUrls }: {
  host: SidePanelHostState;
  width: number;
  sessionPrUrls: readonly string[];
}) {
  const t = useT();
  const { panel, panelState, shownPanelState, panelActions, info, diffResize, liveCwd, pageCovered, compact, effectiveSummary, panelModel, onRemoteTabChange } = host;
  return (
    <>
      {liveCwd && host.remoteImage && (
        <RemoteImagePreview key={host.remoteImage.root + "/" + host.remoteImage.rel} {...host.remoteImage}
          cwd={liveCwd} onClose={host.closeRemoteImage} />
      )}
      {/* 「查看改动」停靠面板：与 .chat-main 并列的右列，对话区收缩让位（非覆盖层）。
          折叠只加 is-collapsed（display:none）不卸载，面板状态原样保留。
          分栏柄落在两张卡之间的缝隙里，拖拽调宽（折叠/最大化时隐藏）。 */}
      {/* 会话信息栏：面板收起时露出来（同 Kimi Code）。够宽停靠，窄了从标题栏按钮弹浮层。 */}
      {!remoteUi() && liveCwd && !pageCovered && !panelState.visible && info.open && (
        <SessionInfo
          mode={info.infoWide ? "docked" : "floating"}
          state={panelState}
          actions={panelActions}
          shells={panel.shells}
          panes={panel.panes}
          summary={effectiveSummary}
          onClose={info.infoWide ? undefined : () => info.setInfoFloating(false)}
        />
      )}
      {liveCwd && (panelState.visible || panelState.tabs.length > 0) && (
        <>
          {!compact && <div
            className={"chat-diff-resizer" + (shownPanelState.visible && !panelState.expanded ? "" : " is-hidden")}
            role="separator"
            aria-orientation="vertical"
            aria-label={t.chat.diffResize}
            // 可聚焦：← 变宽、→ 变窄（见 useDiffPanelWidth）。
            tabIndex={0}
            aria-valuenow={Math.round(width)}
            aria-valuemin={DIFF_PANEL_MIN_WIDTH}
            onKeyDown={diffResize.onKeyDown}
            onPointerDown={diffResize.onPointerDown}
            onDoubleClick={diffResize.reset}
          />}
          {/* fallback=null:桌面端已在挂载时预取 chunk,点开即到;真等到的话面板位置
              短暂空着比塞一个骨架更安静(分栏柄已经先渲染出来占位了)。 */}
          {/* 「更改」面板里按仓库列出这个会话建过的 PR（见 chat/sessionPrs）。 */}
          <SessionPrsContext.Provider value={sessionPrUrls}>
          <Suspense fallback={null}>
          {remoteUi()
            ? (
              // 远程提供更改与文件（不给终端、浏览器）；手机紧凑态恒铺满，桌面浏览器可与对话并排。
              <RemotePanel
                model={panelModel}
                width={diffResize.width}
                collapsed={!shownPanelState.visible}
                maximized={panelState.expanded || compact}
                onCollapse={panelActions.hide}
                onToggleMaximize={panelActions.toggleExpanded}
                activeTab={panel.active?.type === "lead" ? "lead" : panel.active?.type === "item" ? "item" : panel.active?.type === "files" ? "files" : "changes"}
                onTabChange={onRemoteTabChange}
                reveal={panelState.reveal}
                onRevealed={panelActions.consumeReveal}
              />
            )
            : (
              <SidePanel
                model={panelModel}
                state={shownPanelState}
                actions={panelActions}
                shells={panel.shells}
                panes={panel.panes}
                width={width}
              />
            )}
          </Suspense>
          </SessionPrsContext.Provider>
        </>
      )}
    </>
  );
}
