import { memo, useState } from "react";
import { liveSessionTone, type ItemDto, type LiveSession } from "../../api";
import { useT } from "../../i18n";
import { sessionStatusLabel } from "../../i18n/statusVocab";
import { Icon } from "../../icons/Icon";
import { icCheck, icChevronDown } from "../../icons/glyphs";
import { deriveItemStatus } from "./useItems";

/**
 * 侧栏中单个工作区组内的「事项」条目渲染：
 * - 未开始的事项（无关联会话）：轻量笔记行，点击打开草稿页（不跑任何进程）。
 * - 已启动的事项（有关联主线会话）：与主线会话合一，如果有子会话则在主线下缩进展示主从树。
 * - 已完成事项：归档到「已完成」标签或在当前工作区折叠收起。
 */
export const SidebarWorkspaceItems = memo(function SidebarWorkspaceItems({
  items,
  archivedView,
  activeItemId,
  activeSessionId,
  sessionMap,
  approvalAwaitingIds,
  onSelectItem,
  onSelectSession,
}: {
  items: readonly ItemDto[];
  archivedView: boolean;
  activeItemId: number | null;
  activeSessionId: number;
  sessionMap: ReadonlyMap<number, LiveSession>;
  approvalAwaitingIds: ReadonlySet<number>;
  onSelectItem: (itemId: number) => void;
  onSelectSession: (sessionId: number) => void;
}) {
  const t = useT();
  const [doneOpen, setDoneOpen] = useState(false);

  const openItems = items.filter((item) => !item.done);
  const doneItems = items.filter((item) => item.done);

  // 已归档视图：只显示已完成事项；进行中视图：显示未开始的草稿事项（已绑定主线的由会话行承接其子会话树）与可折叠的已完成事项。
  const draftItems = archivedView
    ? doneItems
    : openItems.filter((item) => item.sessions.length === 0);

  if (draftItems.length === 0 && (archivedView || doneItems.length === 0)) {
    return null;
  }

  const renderDraftRow = (item: ItemDto) => {
    const active = activeItemId === item.id;
    const status = deriveItemStatus(item, sessionMap, approvalAwaitingIds);
    const hasMain = status.mainSessionId !== null;
    return (
      <div
        key={`item-${item.id}`}
        role="button"
        tabIndex={0}
        data-item-id={item.id}
        data-testid="sidebar-item-draft"
        className={"chat-sidebar-item chat-sidebar-draft-item" + (active ? " is-active" : "") + (item.done ? " is-done" : "")}
        aria-current={active ? "true" : undefined}
        onClick={() => {
          if (hasMain && !item.done) onSelectSession(status.mainSessionId!);
          else onSelectItem(item.id);
        }}
        onKeyDown={(e) => {
          if (e.key !== "Enter" && e.key !== " ") return;
          e.preventDefault();
          if (hasMain && !item.done) onSelectSession(status.mainSessionId!);
          else onSelectItem(item.id);
        }}
      >
        <span className="chat-sidebar-lead">
          {item.done ? (
            <span className="chat-sidebar-item-done-mark" aria-hidden="true">
              <Icon glyph={icCheck} size={12} />
            </span>
          ) : (
            <span className="chat-sidebar-item-draft-mark" aria-hidden="true" />
          )}
        </span>
        <span className="chat-sidebar-text">
          <span className="chat-sidebar-name">
            <span className="chat-sidebar-name-text" data-tip={item.title}>
              <span className="chat-sidebar-name-inner">{item.title}</span>
            </span>
          </span>
          {item.sourceLabel && (
            <span className="chat-sidebar-metaline">
              <span className="chat-sidebar-meta">{t.items.sourceLabel(item.sourceLabel)}</span>
            </span>
          )}
        </span>
        <span className="chat-sidebar-act">
          <span className="chat-sidebar-item-tag">
            {item.done ? t.items.doneBadge : t.items.draftBadge}
          </span>
        </span>
      </div>
    );
  };

  return (
    <>
      {draftItems.map(renderDraftRow)}
      {!archivedView && doneItems.length > 0 && (
        <div className="chat-sidebar-done-items">
          <button
            type="button"
            className={"chat-sidebar-done-toggle" + (doneOpen ? " is-open" : "")}
            aria-expanded={doneOpen}
            onClick={() => setDoneOpen((v) => !v)}
          >
            <Icon glyph={icChevronDown} size={12} className="chat-sidebar-done-chev" />
            <span>{t.items.completedFold(doneItems.length)}</span>
          </button>
          {doneOpen && doneItems.map((item) => {
            const main = item.sessions.find((s) => s.role === "main") ?? item.sessions[0] ?? null;
            const active = activeItemId === item.id || (main != null && activeSessionId === main.sessionId);
            return (
              <div
                key={`done-item-${item.id}`}
                role="button"
                tabIndex={0}
                className={"chat-sidebar-item chat-sidebar-draft-item is-done" + (active ? " is-active" : "")}
                onClick={() => {
                  if (main) onSelectSession(main.sessionId);
                  else onSelectItem(item.id);
                }}
                onKeyDown={(e) => {
                  if (e.key !== "Enter" && e.key !== " ") return;
                  e.preventDefault();
                  if (main) onSelectSession(main.sessionId);
                  else onSelectItem(item.id);
                }}
              >
                <span className="chat-sidebar-lead">
                  <span className="chat-sidebar-item-done-mark" aria-hidden="true">
                    <Icon glyph={icCheck} size={12} />
                  </span>
                </span>
                <span className="chat-sidebar-text">
                  <span className="chat-sidebar-name">
                    <span className="chat-sidebar-name-text" data-tip={item.title}>
                      <span className="chat-sidebar-name-inner">{item.title}</span>
                    </span>
                  </span>
                </span>
              </div>
            );
          })}
        </div>
      )}
    </>
  );
});

/**
 * 在主线会话行下方缩进渲染其派生子会话树（清晰主从关系，不与主线平级）。
 */
export const SidebarChildSessions = memo(function SidebarChildSessions({
  item,
  mainSessionId,
  activeSessionId,
  sessionMap,
  approvalAwaitingIds,
  onSelectSession,
}: {
  item: ItemDto;
  mainSessionId: number;
  activeSessionId: number;
  sessionMap: ReadonlyMap<number, LiveSession>;
  approvalAwaitingIds: ReadonlySet<number>;
  onSelectSession: (sessionId: number) => void;
}) {
  const t = useT();
  const children = item.sessions.filter((link) => link.sessionId !== mainSessionId);
  if (children.length === 0) return null;

  return (
    <div className="chat-sidebar-children" data-testid="sidebar-item-children">
      {children.map((link) => {
        const sess = sessionMap.get(link.sessionId);
        const tone = sess ? liveSessionTone(sess) : null;
        const awaiting = approvalAwaitingIds.has(link.sessionId);
        const showDot = tone && tone !== "offline" && tone !== "ended";
        const active = link.sessionId === activeSessionId;
        const label = sess?.task_title || link.summary || `#${link.sessionId}`;
        return (
          <div
            key={link.sessionId}
            role="button"
            tabIndex={0}
            data-session-id={link.sessionId}
            data-testid="sidebar-child-session"
            className={"chat-sidebar-item chat-sidebar-child-item" + (active ? " is-active" : "")}
            aria-current={active ? "true" : undefined}
            onClick={() => onSelectSession(link.sessionId)}
            onKeyDown={(e) => {
              if (e.key !== "Enter" && e.key !== " ") return;
              e.preventDefault();
              onSelectSession(link.sessionId);
            }}
          >
            <span className="chat-sidebar-child-branch" aria-hidden="true" />
            <span className="chat-sidebar-lead">
              {awaiting ? (
                <i className="chat-sidebar-dot is-approval" role="img" aria-label={t.vocab.request.approval} />
              ) : showDot ? (
                <i className={`chat-sidebar-dot is-${tone}`} role="img" aria-label={sessionStatusLabel(t, tone)} />
              ) : null}
            </span>
            <span className="chat-sidebar-text">
              <span className="chat-sidebar-name">
                <span className="chat-sidebar-name-text" data-tip={label}>
                  <span className="chat-sidebar-name-inner">{label}</span>
                </span>
              </span>
            </span>
            {sess?.provider && (
              <span className="chat-sidebar-child-provider">{sess.provider}</span>
            )}
          </div>
        );
      })}
    </div>
  );
});
