import type { ComponentProps, CSSProperties, ReactNode, RefObject } from "react";
import appLogoUrl from "../../../src-tauri/icons/64x64.png";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icChevronLeft, icSidebarLeft } from "../../icons/glyphs.chat";
import { isMac } from "../../platform";
import { remoteUi } from "../../remoteMode";
import { RemoteSessionList } from "../../mobile/RemoteSessionList";
import { RemoteSettings } from "../../mobile/RemoteSettings";
import { ChatSidebar } from "../../views/ChatSidebar";
import { DevBadge } from "../../views/DevBadge";
import { WindowControls } from "../../views/WindowControls";
import { tipWithKeys } from "../../views/chat/WindowModals";
import type { resolveChatPanes, useChatShellLayout } from "./useChatShell";

type T = ReturnType<typeof useT>;
type SidebarProps = Omit<ComponentProps<typeof ChatSidebar>, "width" | "remoteSettings" | "onSelect" | "onCollapse" | "onOpenAdmin">;

export function ChatSidebarToggle({ remoteBackMode, sidebarVisible, onBack, onToggle, t }: {
  remoteBackMode: boolean;
  sidebarVisible: boolean;
  onBack: () => void;
  onToggle: () => void;
  t: T;
}) {
  return <button
    type="button"
    className={"chat-sidebar-open" + (remoteBackMode ? " is-back" : "")}
    aria-label={remoteBackMode ? t.remote.backToSessions : sidebarVisible ? t.chat.sidebarCollapse : t.chat.sidebarExpand}
    data-tip={remoteBackMode ? undefined : remoteUi() ? (sidebarVisible ? t.chat.sidebarCollapse : t.chat.sidebarExpand) : tipWithKeys(sidebarVisible ? t.chat.sidebarCollapse : t.chat.sidebarExpand, "Ctrl+B")}
    aria-expanded={remoteBackMode ? undefined : sidebarVisible}
    onClick={remoteBackMode ? onBack : onToggle}
  >
    <Icon glyph={remoteBackMode ? icChevronLeft : icSidebarLeft} size={16} />
  </button>;
}

export type ChatWindowShellProps = {
  layout: ReturnType<typeof useChatShellLayout>;
  panes: ReturnType<typeof resolveChatPanes>;
  view: "chat" | "terminal";
  t: T;
  onClose: () => void;
  sidebarToggle: ReactNode;
  remoteSessions: ComponentProps<typeof RemoteSessionList> | null;
  sidebar: SidebarProps;
  onSelectDocked: ComponentProps<typeof ChatSidebar>["onSelect"];
  onSelectOverlay: ComponentProps<typeof ChatSidebar>["onSelect"];
  onCollapseDocked: () => void;
  closeOverlay: () => void;
  onOpenAdminDocked: ComponentProps<typeof ChatSidebar>["onOpenAdmin"];
  onOpenAdminOverlay: ComponentProps<typeof ChatSidebar>["onOpenAdmin"];
  settingsOpen: boolean;
  diffMax: boolean;
  settingsContent: ReactNode;
  pages: ReactNode;
  dragHover: boolean;
  newSessionOpen: boolean;
  mainRef: RefObject<HTMLDivElement>;
  mainHidden: boolean;
  panel: ReactNode;
  statusBar: ReactNode;
  dialogs: ReactNode;
  children: ReactNode;
};

export function ChatWindowShell(props: ChatWindowShellProps) {
  const {
    layout, panes, view, t, onClose, sidebarToggle, remoteSessions, sidebar,
    onSelectDocked, onSelectOverlay, onCollapseDocked, closeOverlay, onOpenAdminDocked, onOpenAdminOverlay,
    settingsOpen, settingsContent, pages, dragHover, newSessionOpen, mainRef, mainHidden,
    panel, statusBar, dialogs, children,
  } = props;
  const {
    narrow, sidebarCollapsed, sidebarVisible, overlaySidebar, drawerMounted, sidebarWidth, sidebarMinWidth,
    setOverlaySidebar, startSidebarResize, nudgeSidebarWidth, resetSidebarWidth, chatBodyRef,
    compactChrome, remoteListMode,
  } = layout;
  const appLogo = <img className="chat-app-logo" src={appLogoUrl} width={18} height={18} alt="" draggable={false} data-tauri-drag-region />;
  return <div className={"chat-window" + (view === "terminal" ? " is-terminal" : "") + (compactChrome ? " is-remote-compact" : "") + (remoteListMode ? " is-remote-list" : "") + (narrow || sidebarCollapsed ? " is-sidebar-undocked" : "")}>
    <DevBadge />
    {dragHover && !settingsOpen && (
      <div className="chat-drop-overlay" aria-hidden="true">
        <span>{newSessionOpen ? t.newSession.dropToWorkspace : view === "terminal" ? t.chat.dropToTerminal : t.chat.dropToAttach}</span>
      </div>
    )}
    {remoteSessions && <RemoteSessionList {...remoteSessions} />}
    {!isMac() && !compactChrome && !remoteListMode && (
      <header className={"chat-topbar" + (settingsOpen ? " is-settings" : "")} data-tauri-drag-region>
        {appLogo}
        {!settingsOpen && sidebarToggle}
        {remoteUi() && sidebarCollapsed && !settingsOpen && <RemoteSettings />}
        {!remoteUi() && <WindowControls onClose={onClose} layoutKey={settingsOpen ? "settings" : "main"} />}
      </header>
    )}
    {isMac() && !compactChrome && !remoteListMode && settingsOpen && (
      <header className="chat-topbar is-settings is-mac" data-tauri-drag-region />
    )}
    {narrow && drawerMounted && !settingsOpen && (
      <>
        <div className="chat-sidebar-scrim" hidden={!overlaySidebar} onClick={() => setOverlaySidebar(false)} />
        <div className="chat-sidebar-overlay" hidden={!overlaySidebar} style={{ "--sidebar-w": `${Math.round(sidebarWidth)}px` } as CSSProperties}>
          <div className="chat-sidebar-overlay-head">{appLogo}{sidebarToggle}</div>
          <ChatSidebar
            {...sidebar}
            onSelect={onSelectOverlay}
            onCollapse={closeOverlay}
            onOpenAdmin={onOpenAdminOverlay}
          />
        </div>
      </>
    )}
    {settingsOpen && <div className="chat-settings-page">{settingsContent}</div>}
    <div
      ref={chatBodyRef}
      className={"chat-body" + (props.diffMax ? " is-diff-max" : "")}
      hidden={settingsOpen}
      style={panes.dockedSidebar ? { "--docked-sidebar-w": `${Math.round(panes.shownSidebarWidth)}px` } as CSSProperties : undefined}
    >
      {panes.dockedSidebar && <>
        <ChatSidebar
          {...sidebar}
          width={panes.shownSidebarWidth}
          remoteSettings={remoteUi()}
          onSelect={onSelectDocked}
          onCollapse={onCollapseDocked}
          onOpenAdmin={onOpenAdminDocked}
        />
        <div
          className="chat-sidebar-resizer"
          role="separator"
          aria-orientation="vertical"
          aria-label={t.chat.diffResize}
          tabIndex={0}
          aria-valuenow={Math.round(panes.shownSidebarWidth)}
          aria-valuemin={sidebarMinWidth}
          onKeyDown={nudgeSidebarWidth}
          onPointerDown={startSidebarResize}
          onDoubleClick={resetSidebarWidth}
        />
      </>}
      <div className="chat-surface">
        {pages}
        <div ref={mainRef} className="chat-main" hidden={mainHidden}>{children}</div>
        {panel}
      </div>
    </div>
    {statusBar}
    {dialogs}
  </div>;
}
