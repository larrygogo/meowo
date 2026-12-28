import { useEffect, useRef, useState, type MutableRefObject } from "react";
import { ChatSidebar, SidebarHeaderSlot } from "../views/ChatSidebar";
import { openNewSessionWindow } from "../api";
import { consumeFirstPairPending } from "../direct/client";
import type { ItemsStoreState } from "../features/items/useItems";
import { useHistoryLayer } from "../hooks/useHistoryLayer";
import { useT } from "../i18n";
import { RemoteSettingsScreen, type RemoteSettingsPage } from "./RemoteSettings";
import { RemoteTabBar, type RemoteTab } from "./RemoteTabBar";

const UPDATED_MARKER_KEY = "meowo.remote.updated";

function consumeUpdatedMarker(): string | null {
  try {
    const raw = sessionStorage.getItem(UPDATED_MARKER_KEY);
    if (!raw) return null;
    sessionStorage.removeItem(UPDATED_MARKER_KEY);
    const parsed = JSON.parse(raw) as { updatedTo?: unknown };
    return typeof parsed.updatedTo === "string" && parsed.updatedTo ? parsed.updatedTo : null;
  } catch {
    return null;
  }
}

/// 手机竖屏的首页：大标题 + 一屏内容 + 浮动胶囊底栏。底栏在「会话」「设置」两屏间切换，
/// 「新建」打开新建会话浮层。切到设置时会话列表只是藏起来不卸载：搜索词、页签、滚动位置
/// 都留着，切回来不用重新拉一遍。
export function RemoteSessionList({ hidden = false, activeId, activeItemId = null, itemsState, approvalAwaitingIds, visibleOrderRef, searchInputRef, onSelect, onSelectItem, onPrefetch, onReturnToSession }: {
  /** 在对话页时藏起来（不卸载，M-1）：返回列表时状态原样。 */
  hidden?: boolean;
  activeId: number;
  activeItemId?: number | null;
  itemsState?: ItemsStoreState;
  approvalAwaitingIds: ReadonlySet<number>;
  visibleOrderRef?: MutableRefObject<number[]>;
  searchInputRef?: MutableRefObject<HTMLInputElement | null>;
  onSelect: (id: number) => void;
  onSelectItem?: (itemId: number) => void;
  onPrefetch?: (id: number) => void;
  /** 从对话跳进设置（例如切换账号）后提供的返回出口。 */
  onReturnToSession?: () => void;
}) {
  const t = useT();
  const [tab, setTab] = useState<RemoteTab>("sessions");
  const settings = tab === "settings";
  // 设置里推进去的子页：盖住大标题和底栏（子页有自己的返回顶栏），切回会话页时收掉。
  const [settingsPage, setSettingsPage] = useState<RemoteSettingsPage | null>(null);
  // 列表小节的图标钮挂到大标题右边（见 SidebarHeaderSlot）。用 state 存元素：挂上后要重渲染一次才能 portal 进去。
  const [headerSlot, setHeaderSlot] = useState<HTMLDivElement | null>(null);
  const [updatedTo, setUpdatedTo] = useState<string | null>(() => consumeUpdatedMarker());
  const firstPairPendingRef = useRef<boolean | null>(null);
  if (firstPairPendingRef.current === null) firstPairPendingRef.current = consumeFirstPairPending();

  // 设置页接入返回栈：侧滑/返回键先退回「会话」而不是直接离开应用。
  useHistoryLayer(settings, () => {
    setSettingsPage(null);
    setTab("sessions");
  });

  // 首次配对落地且待批准恰好 1 条时，直接带用户进那条会话处理，省去多点一次。
  useEffect(() => {
    if (!firstPairPendingRef.current || approvalAwaitingIds.size === 0) return;
    firstPairPendingRef.current = false;
    if (approvalAwaitingIds.size === 1) {
      const only = approvalAwaitingIds.values().next().value;
      if (typeof only === "number") onSelect(only);
    }
  }, [approvalAwaitingIds, onSelect]);

  // 更新重启重载后给一条一次性轻提示，4 秒自动收起。
  useEffect(() => {
    if (!updatedTo) return;
    const timer = window.setTimeout(() => setUpdatedTo(null), 4000);
    return () => window.clearTimeout(timer);
  }, [updatedTo]);

  const jumpFirstApproval = () => {
    const first = approvalAwaitingIds.values().next().value;
    if (typeof first === "number") onSelect(first);
  };

  return (
    <section hidden={hidden} className={"remote-session-list" + (settings ? " is-settings" : "")} aria-label={settings ? t.remote.settingsLabel : t.chat.sidebarTitle}>
      <header className="remote-session-list-head">
        <div>
          <h1>{settings ? t.remote.settingsLabel : t.remote.sessionListTitle}</h1>
        </div>
        <div className="remote-session-list-actions" ref={setHeaderSlot} hidden={settings} />
      </header>
      {updatedTo && (
        <button type="button" className="remote-update-toast" role="status" onClick={() => setUpdatedTo(null)}>
          {t.remote.updateDone(updatedTo)}
        </button>
      )}
      {!settings && approvalAwaitingIds.size > 0 && (
        <button type="button" className="remote-approval-banner" onClick={jumpFirstApproval}>
          <span>{t.remote.pendingApprovalsJump(approvalAwaitingIds.size)}</span>
        </button>
      )}
      <div className="remote-session-list-pane" hidden={settings}>
        <SidebarHeaderSlot.Provider value={headerSlot}>
        <ChatSidebar
          activeId={activeId}
          activeItemId={activeItemId}
          itemsState={itemsState}
          approvalAwaitingIds={approvalAwaitingIds}
          visibleOrderRef={visibleOrderRef}
          searchInputRef={searchInputRef}
          onSelect={onSelect}
          onSelectItem={onSelectItem}
          onPrefetch={onPrefetch}
          onCollapse={() => {}}
        />
        </SidebarHeaderSlot.Provider>
      </div>
      {settings && <RemoteSettingsScreen page={settingsPage} onPage={setSettingsPage} onReturnToSession={onReturnToSession} />}
      {!(settings && settingsPage) && <RemoteTabBar
        tab={tab}
        onTab={(next) => { setTab(next); setSettingsPage(null); }}
        onNew={() => void openNewSessionWindow().catch(() => {})}
      />}
    </section>
  );
}
