import { useState, type MutableRefObject } from "react";
import { ChatSidebar, SidebarHeaderSlot } from "../views/ChatSidebar";
import { openNewSessionWindow, type ItemDto } from "../api";
import type { ItemsStoreState } from "../features/items/useItems";
import { useT } from "../i18n";
import { RemoteSettingsScreen, type RemoteSettingsPage } from "./RemoteSettings";
import { RemoteTabBar, type RemoteTab } from "./RemoteTabBar";

/// 手机竖屏的首页：大标题 + 一屏内容 + 浮动胶囊底栏。底栏在「会话」「设置」两屏间切换，
/// 「新建」打开新建会话浮层。切到设置时会话列表只是藏起来不卸载：搜索词、页签、滚动位置
/// 都留着，切回来不用重新拉一遍。
export function RemoteSessionList({ hidden = false, activeId, activeItemId = null, itemsState, approvalAwaitingIds, visibleOrderRef, searchInputRef, onSelect, onSelectItem, onStartItem, onPrefetch }: {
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
  onStartItem?: (item: ItemDto) => void;
  onPrefetch?: (id: number) => void;
}) {
  const t = useT();
  const [tab, setTab] = useState<RemoteTab>("sessions");
  const settings = tab === "settings";
  // 设置里推进去的子页：盖住大标题和底栏（子页有自己的返回顶栏），切回会话页时收掉。
  const [settingsPage, setSettingsPage] = useState<RemoteSettingsPage | null>(null);
  // 列表小节的图标钮挂到大标题右边（见 SidebarHeaderSlot）。用 state 存元素：挂上后要重渲染一次才能 portal 进去。
  const [headerSlot, setHeaderSlot] = useState<HTMLDivElement | null>(null);
  return (
    <section hidden={hidden} className={"remote-session-list" + (settings ? " is-settings" : "")} aria-label={settings ? t.remote.settingsLabel : t.chat.sidebarTitle}>
      <header className="remote-session-list-head">
        <div>
          <h1>{settings ? t.remote.settingsLabel : t.remote.sessionListTitle}</h1>
        </div>
        <div className="remote-session-list-actions" ref={setHeaderSlot} hidden={settings} />
      </header>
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
          onStartItem={onStartItem}
          onPrefetch={onPrefetch}
          onCollapse={() => {}}
        />
        </SidebarHeaderSlot.Provider>
      </div>
      {settings && <RemoteSettingsScreen page={settingsPage} onPage={setSettingsPage} />}
      {!(settings && settingsPage) && <RemoteTabBar
        tab={tab}
        onTab={(next) => { setTab(next); setSettingsPage(null); }}
        onNew={() => void openNewSessionWindow().catch(() => {})}
      />}
    </section>
  );
}
