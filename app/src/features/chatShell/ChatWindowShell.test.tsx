import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { createRef } from "react";
import { zh } from "../../i18n/zh";
import type { ChatWindowShellProps } from "./ChatWindowShell";

vi.mock("../../views/ChatSidebar", () => ({ ChatSidebar: () => <div data-testid="sidebar" /> }));
vi.mock("../../views/WindowControls", () => ({ WindowControls: () => <div data-testid="window-controls" /> }));
vi.mock("../../views/DevBadge", () => ({ DevBadge: () => null }));
vi.mock("../../mobile/RemoteSettings", () => ({ RemoteSettings: () => null }));
vi.mock("../../mobile/RemoteSessionList", () => ({ RemoteSessionList: ({ hidden }: { hidden: boolean }) => <div data-testid="remote-list" hidden={hidden} /> }));
vi.mock("../../views/chat/WindowModals", () => ({ tipWithKeys: (text: string) => text }));

import { ChatSidebarToggle, ChatWindowShell } from "./ChatWindowShell";

const setRemote = (on: boolean) => { (globalThis as Record<string, unknown>).__MEOWO_REMOTE__ = on || undefined; };
afterEach(() => { cleanup(); setRemote(false); });

function setup(narrow = false) {
  const props: ChatWindowShellProps = {
    layout: {
      narrow, sidebarCollapsed: false, sidebarVisible: true, overlaySidebar: false, drawerMounted: false,
      sidebarWidth: 280, sidebarMinWidth: 200, setOverlaySidebar: vi.fn(), startSidebarResize: vi.fn(),
      nudgeSidebarWidth: vi.fn(), resetSidebarWidth: vi.fn(), chatBodyRef: createRef<HTMLDivElement>(),
      compactChrome: narrow, remoteListMode: narrow,
    } as never,
    panes: { dockedSidebar: !narrow, shownSidebarWidth: 260, shownPanelWidth: 480 },
    view: "chat", t: zh as never, onClose: vi.fn(), sidebarToggle: <span data-testid="sidebar-toggle" />,
    remoteSessions: narrow ? { hidden: false } as never : null,
    sidebar: {} as never,
    onSelectDocked: vi.fn(), onSelectOverlay: vi.fn(), onCollapseDocked: vi.fn(), closeOverlay: vi.fn(),
    onOpenAdminDocked: vi.fn(), onOpenAdminOverlay: vi.fn(), settingsOpen: false, diffMax: false,
    settingsContent: null, pages: null, dragHover: false, newSessionOpen: false,
    mainRef: createRef<HTMLDivElement>(), mainHidden: false,
    panel: <div data-testid="panel" />, statusBar: <div data-testid="status" />, dialogs: <div data-testid="dialogs" />,
    children: <div data-testid="conversation" />,
  };
  return render(<ChatWindowShell {...props} />);
}

describe("页面骨架", () => {
  it("桌面摆停靠侧栏、宽度和窗口控件，主内容/面板/状态/弹窗各归其位", () => {
    const { container } = setup();
    expect(screen.getAllByTestId("sidebar")).toHaveLength(1);
    expect(screen.getByTestId("window-controls")).toBeTruthy();
    expect(screen.queryByTestId("remote-list")).toBeNull();
    expect(screen.getByRole("separator").getAttribute("aria-valuenow")).toBe("260");
    expect(container.querySelector(".chat-body")?.getAttribute("style")).toContain("--docked-sidebar-w: 260px");
    for (const id of ["conversation", "panel", "status", "dialogs"]) expect(screen.getByTestId(id)).toBeTruthy();
  });

  it("手机列表不摆桌面窗控，返回按钮走列表回调", () => {
    setRemote(true);
    setup(true);
    expect(screen.getByTestId("remote-list")).toBeTruthy();
    expect(screen.queryByTestId("window-controls")).toBeNull();
    const onBack = vi.fn();
    render(<ChatSidebarToggle remoteBackMode sidebarVisible={false} onBack={onBack} onToggle={vi.fn()} t={zh as never} />);
    fireEvent.click(screen.getByRole("button", { name: zh.remote.backToSessions }));
    expect(onBack).toHaveBeenCalledTimes(1);
  });
});
