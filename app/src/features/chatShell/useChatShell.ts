import { useCallback, useEffect, useRef, type MutableRefObject } from "react";
import { useHistoryLayer } from "../../hooks/useHistoryLayer";
import { remoteUi } from "../../remoteMode";
import { clearRestoredSession, REMOTE_LAST_SESSION_KEY } from "../timeline/restoredSession";
import { fitPanes, surfaceGutter, useElementWidth } from "../../views/chat/paneLayout";
import { useSidebarLayout } from "../../views/chat/useSidebarLayout";

export function useChatShellLayout({ sessionId, resetToRef }: {
  sessionId: number;
  resetToRef: MutableRefObject<(id: number, claim?: boolean) => void>;
}) {
  const layout = useSidebarLayout();
  const {
    narrow, sidebarCollapsed, sidebarWidth, setOverlaySidebar,
  } = layout;
  const chatBodyRef = useRef<HTMLDivElement>(null);
  const chatBodyWidth = useElementWidth(chatBodyRef);
  const toggleSidebar = () => {
    if (narrow && remoteUi()) {
      clearRestoredSession();
      try { localStorage.removeItem(REMOTE_LAST_SESSION_KEY); } catch { /* 隐私模式退化为每次手选 */ }
      resetToRef.current(0);
      return;
    }
    layout.toggleDocked();
  };
  const compactChrome = remoteUi() && narrow;
  const remoteListMode = remoteUi() && narrow && sessionId === 0;
  const remoteBackMode = remoteUi() && narrow && sessionId !== 0;
  const showRemoteSessions = useCallback(() => {
    clearRestoredSession();
    try { localStorage.removeItem(REMOTE_LAST_SESSION_KEY); } catch { /* 隐私模式退化为每次手选 */ }
    setOverlaySidebar(false);
    resetToRef.current(0);
  }, [resetToRef, setOverlaySidebar]);
  return {
    ...layout, chatBodyRef, chatBodyWidth, toggleSidebar,
    compactChrome, remoteListMode, remoteBackMode, showRemoteSessions,
  };
}

export function useRemoteSessionHistory({ remoteListMode, remoteBackMode, showRemoteSessions, panelVisible, onHidePanel }: {
  remoteListMode: boolean;
  remoteBackMode: boolean;
  showRemoteSessions: () => void;
  panelVisible: boolean;
  onHidePanel: () => void;
}) {
  useEffect(() => {
    if (!remoteBackMode) return;
    const marked = (window.history.state as { meowoChat?: boolean } | null)?.meowoChat === true;
    if (!marked) {
      try { window.history.pushState({ ...(window.history.state ?? {}), meowoChat: true }, ""); } catch { /* 沙箱化环境拿不到历史：退化为只有返回钮 */ }
    }
    const onPop = (event: PopStateEvent) => {
      if ((event.state as { meowoChat?: boolean } | null)?.meowoChat === true) return;
      showRemoteSessions();
    };
    window.addEventListener("popstate", onPop);
    return () => window.removeEventListener("popstate", onPop);
  }, [remoteBackMode, showRemoteSessions]);
  useEffect(() => {
    if (!remoteListMode) return;
    if ((window.history.state as { meowoChat?: boolean } | null)?.meowoChat === true) window.history.back();
  }, [remoteListMode]);
  useHistoryLayer(remoteBackMode && panelVisible, onHidePanel);
  return useCallback(() => {
    const state = window.history.state as { meowoChat?: boolean; meowoLayer?: string } | null;
    if (state?.meowoChat === true && !state.meowoLayer) window.history.back();
    else showRemoteSessions();
  }, [showRemoteSessions]);
}

export function resolveChatPanes(layout: ReturnType<typeof useChatShellLayout>, dockedPanelWidth: number | null, panelResizeWidth: number) {
  const dockedSidebar = !layout.narrow && !layout.sidebarCollapsed;
  const panes = fitPanes({
    body: layout.chatBodyWidth,
    sidebar: dockedSidebar ? layout.sidebarWidth : null,
    panel: dockedPanelWidth,
    ui: layout.uiScale,
    gutter: remoteUi() ? 0 : surfaceGutter(dockedSidebar),
  });
  return {
    dockedSidebar,
    shownSidebarWidth: panes.sidebar ?? layout.sidebarWidth,
    shownPanelWidth: panes.panel ?? panelResizeWidth,
  };
}
