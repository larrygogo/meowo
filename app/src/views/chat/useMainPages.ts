/// 对话窗内的三张全页（从 ChatWindow.tsx 拆出）：新建会话页、会话管理页、应用内设置页。
/// 它们盖在对话主区上面（对话工作区不卸载只藏起来），返回时会话、滚动位置、草稿与终端都完整保留。
///
/// 入口：窗内窗外的「新建会话」经后端发 chat-new-session；设置页「已完成会话」直接调 openAdminDone
/// 或经后端发 chat-open-admin；打开设置经同窗 OPEN_SETTINGS_EVENT、快捷键 Ctrl+, 或后端 chat-open-settings
/// （未开窗时分别带 ?newSession=1 / ?admin=done / ?settings=… 开窗）；侧栏菜单直接调 openAdmin / openSettingsPage。
import { useCallback, useEffect, useRef, useState } from "react";
import { useTauriEvent } from "../../hooks/useTauriEvent";
import { NEW_SESSION_EVENT, remoteUi, SELECT_SESSION_EVENT } from "../../remoteMode";
import { useHistoryLayer } from "../../hooks/useHistoryLayer";
import { OPEN_SETTINGS_EVENT } from "../../settingsNav";

import type { Attachment } from "./drafts";

export type NewSessionPrefill = {
  cwd?: string | null;
  provider?: string | null;
  /** 从未开始事项「交给 Agent」或从主线「派子会话」进来时的预填字段。 */
  itemId?: number | null;
  itemRole?: "main" | "child" | null;
  itemTitle?: string | null;
  initialPrompt?: string | null;
  initialAttachments?: Attachment[] | null;
};
type AdminStatus = "all" | "open" | "done";
export type SettingsPageRequest = { section: string | null; nonce: number };

/** 后端带 ?newSession=1 开窗（贴纸等窗外入口的「新建会话」）时首屏直接是新建会话页。 */
function initialNewSession(): (NewSessionPrefill & { nonce: number }) | null {
  const query = new URLSearchParams(window.location.search);
  if (query.get("newSession") !== "1") return null;
  return { cwd: query.get("cwd"), provider: query.get("provider"), nonce: 0 };
}

const initialAdminDone = () => new URLSearchParams(window.location.search).get("admin") === "done";

/** 后端带 ?settings=1 或 ?settings=<section> 开窗时首屏直接是应用内设置页。 */
function initialSettings(): SettingsPageRequest | null {
  if (remoteUi()) return null;
  const raw = new URLSearchParams(window.location.search).get("settings");
  if (raw === null) return null;
  return { section: raw === "1" || raw === "" ? null : raw, nonce: 0 };
}

export function useMainPages({ resetTo, closeOverlay, onBeforeOpenSettings }: {
  /** 切到某条会话（ChatWindow 的 resetTo）。 */
  resetTo: (id: number) => void;
  /** 收起窄窗的浮层侧栏（从浮层里选会话 / 开页面时）。 */
  closeOverlay: () => void;
  /** 切入应用内设置页前调用（主工作区即将隐藏：抢先记录滚动位置并收起聊天浮层）。 */
  onBeforeOpenSettings?: () => void;
}) {
  // 会话管理页（对照 Kimi Code）：从侧栏菜单打开，在侧栏或管理页里选任何会话都回到对话。
  // 设置页「已完成会话」入口经后端开窗带 ?admin=done：首屏就是会话管理页、筛在已完成。
  const [adminOpen, setAdminOpen] = useState(initialAdminDone);
  const [adminStatus, setAdminStatus] = useState<AdminStatus>(() => (initialAdminDone() ? "done" : "all"));
  // 管理页打开时预选的工作区：新建页「最近会话 · 查看更多」带进来；侧栏菜单进来的不预选。
  const [adminWorkspaces, setAdminWorkspaces] = useState<string[]>([]);
  // 新建会话页（对照 Kimi：不弹窗，主区就地换成新建页）。nonce 让再点一次「新建会话」
  // 带上新的预填；未启动的输入与选择由新建页草稿恢复，切去看别的会话不会丢。
  const [newSessionOpen, setNewSessionOpen] = useState(initialNewSession);
  // 未开始事项的草稿页（点击侧栏里的未开始事项时就地打开，不跑任何 CLI 进程）。
  const [activeItemId, setActiveItemId] = useState<number | null>(null);
  // 应用内设置页：覆盖整窗内容区，主工作区隐藏不卸载。
  const [settingsRequest, setSettingsRequest] = useState<SettingsPageRequest | null>(initialSettings);
  const [settingsOpen, setSettingsOpen] = useState(() => initialSettings() !== null);
  const settingsOpenRef = useRef(settingsOpen);
  settingsOpenRef.current = settingsOpen;
  const settingsNonceRef = useRef(0);
  const onBeforeOpenSettingsRef = useRef(onBeforeOpenSettings);
  onBeforeOpenSettingsRef.current = onBeforeOpenSettings;
  // 新建页开着时拖进窗口的文件夹（交给新建页设为工作区）。拖拽订阅只挂一次，经 ref 读开合。
  const [newSessionDrop, setNewSessionDrop] = useState<{ paths: string[]; nonce: number } | null>(null);
  const newSessionOpenRef = useRef(false);
  newSessionOpenRef.current = newSessionOpen != null;

  const openSettingsPage = useCallback((section?: string | null) => {
    if (remoteUi()) return;
    if (!settingsOpenRef.current) onBeforeOpenSettingsRef.current?.();
    closeOverlay();
    settingsNonceRef.current += 1;
    setSettingsRequest({ section: section ?? null, nonce: settingsNonceRef.current });
    setSettingsOpen(true);
  }, [closeOverlay]);

  const closeSettingsPage = useCallback(() => {
    setSettingsOpen(false);
  }, []);

  const showAdmin = useCallback((status: AdminStatus, workspaces: string[]) => {
    setSettingsOpen(false);
    setNewSessionOpen(null);
    setActiveItemId(null);
    setAdminWorkspaces(workspaces);
    setAdminStatus(status);
    setAdminOpen(true);
  }, []);
  /** 被带去某个会话（点卡片、通知、快速切换…）时几张全页都让位。 */
  const leavePages = useCallback(() => {
    setSettingsOpen(false);
    setNewSessionOpen(null);
    setAdminOpen(false);
    setActiveItemId(null);
  }, []);

  const openItemPage = useCallback((itemId: number) => {
    closeOverlay();
    setSettingsOpen(false);
    setNewSessionOpen(null);
    setAdminOpen(false);
    setActiveItemId(itemId);
  }, [closeOverlay]);

  const closeItemPage = useCallback(() => setActiveItemId(null), []);

  const openNewSessionForItem = useCallback((prefill: NewSessionPrefill) => {
    closeOverlay();
    setSettingsOpen(false);
    setAdminOpen(false);
    setActiveItemId(null);
    setNewSessionDrop(null);
    setNewSessionOpen({ ...prefill, nonce: Date.now() });
  }, [closeOverlay]);

  const openAdmin = useCallback(() => showAdmin("all", []), [showAdmin]);
  const openAdminDone = useCallback(() => showAdmin("done", []), [showAdmin]);
  const openAdminFromOverlay = useCallback(() => {
    closeOverlay();
    setSettingsOpen(false);
    setNewSessionOpen(null);
    setAdminOpen(true);
  }, [closeOverlay]);
  /** 新建页「最近会话 · 查看更多」：预选那个工作区。 */
  const openAdminFor = useCallback((dir: string) => showAdmin("all", [dir]), [showAdmin]);
  const closeAdmin = useCallback(() => setAdminOpen(false), []);
  // 窗口已开时，设置页的入口经后端发 chat-open-admin 到这里。
  useTauriEvent<string>("chat-open-admin", () => {
    closeOverlay();
    showAdmin("done", []);
  });
  // 窗外入口（托盘菜单、灵动岛、引导页、macOS 主菜单 Cmd+,）经后端发 chat-open-settings 到这里。
  useTauriEvent<string | null>("chat-open-settings", (event) => {
    openSettingsPage(typeof event.payload === "string" ? event.payload : null);
  });
  // 同窗口内所有设置入口（侧栏「去安装」、消息出错卡「去登录」、ForgeBar「添加账号」、新建页「去安装」等）
  // 走 OPEN_SETTINGS_EVENT 直接原地切页，不绕后端。
  useEffect(() => {
    if (remoteUi()) return;
    const onOpen = (e: Event) => {
      e.preventDefault();
      const detail = (e as CustomEvent<{ section?: string }>).detail;
      openSettingsPage(detail?.section ?? null);
    };
    window.addEventListener(OPEN_SETTINGS_EVENT, onOpen);
    return () => window.removeEventListener(OPEN_SETTINGS_EVENT, onOpen);
  }, [openSettingsPage]);

  const selectSession = useCallback((id: number) => {
    leavePages();
    resetTo(id);
  }, [leavePages, resetTo]);
  const selectFromOverlay = useCallback((id: number) => {
    closeOverlay();
    leavePages();
    resetTo(id);
  }, [closeOverlay, leavePages, resetTo]);

  // 窗内窗外的「新建会话」都经后端发 chat-new-session 到这里（侧栏按钮、Ctrl+N、贴纸…）。
  useTauriEvent<NewSessionPrefill>("chat-new-session", (event) => {
    closeOverlay();
    setSettingsOpen(false);
    setAdminOpen(false);
    setActiveItemId(null);
    setNewSessionDrop(null);
    setNewSessionOpen({ cwd: event.payload?.cwd, provider: event.payload?.provider, nonce: Date.now() });
  });
  // 手机远程页：open_new_session_window 被桥转成页内事件（transport.ts），这里同样打开新建页。
  // 2026-12-04 起手机不再叠旧的表单浮层，和桌面用同一张「写第一句话就开聊」的页。
  useEffect(() => {
    if (!remoteUi()) return;
    const open = (event: Event) => {
      const detail = (event as CustomEvent<NewSessionPrefill | undefined>).detail;
      closeOverlay();
      setAdminOpen(false);
      setActiveItemId(null);
      setNewSessionDrop(null);
      setNewSessionOpen({ cwd: detail?.cwd, provider: detail?.provider, nonce: Date.now() });
    };
    window.addEventListener(NEW_SESSION_EVENT, open);
    return () => window.removeEventListener(NEW_SESSION_EVENT, open);
  }, [closeOverlay]);
  // 手机上新建页压一条历史（走查 M-2 同理）：右滑 / 返回键关新建页回列表，而不是离开 Meowo 页面。
  const { handOffToChat } = useHistoryLayer(newSessionOpen != null, () => setNewSessionOpen(null), remoteUi());
  const closeNewSession = useCallback(() => setNewSessionOpen(null), []);
  /** 新建页开着时拖进窗口的路径（文件夹还是文件由新建页去核实）。 */
  const dropPaths = useCallback((paths: string[]) => setNewSessionDrop({ paths, nonce: Date.now() }), []);

  // 远程页内选中某条会话(SELECT_SESSION_EVENT,见 remoteMode.ts):选中走侧栏点选同一条 resetTo 通道;
  // 负 id 由 ChatWindow 的 binding 轮询(managed_terminal_binding 在远程白名单内)在认领后原地重绑成真 id。
  // 原派发方是手机旧表单浮层,已删;手机新建页启动成功走 onLaunched,不经这里。桌面此事件永不派发。
  useEffect(() => {
    const select = (e: Event) => {
      const id = (e as CustomEvent<unknown>).detail;
      if (typeof id === "number") selectFromOverlay(id);
    };
    window.addEventListener(SELECT_SESSION_EVENT, select);
    return () => window.removeEventListener(SELECT_SESSION_EVENT, select);
  }, [selectFromOverlay]);

  return {
    adminOpen, adminStatus, adminWorkspaces, newSessionOpen, newSessionDrop, newSessionOpenRef,
    activeItemId, openItemPage, closeItemPage, openNewSessionForItem,
    settingsOpen, settingsRequest, settingsOpenRef, openSettingsPage, closeSettingsPage,
    openAdmin, openAdminDone, openAdminFromOverlay, openAdminFor, closeAdmin, leavePages, selectSession, selectFromOverlay, dropPaths,
    closeNewSession, handOffToChat,
  };
}
