import { memo, useMemo, useState } from "react";
import {
  itemSetDone,
  itemSetLedgerStatus,
  itemSplitLedger,
  liveSessionTone,
  type ItemDto,
  type ItemLedgerEntryDto,
  type LiveSession,
} from "../../api";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { folderName, pathKey } from "../../paths";
import { workspaceOf } from "../../workspaces";
import { ImageRef } from "../../views/chat/Message";
import { busyProps } from "../../busyButton";
import { Icon } from "../../icons/Icon";
import { icCheck, icChevronDown, icCircleCheck, icPlus } from "../../icons/glyphs";
import { ItemMergeModal } from "./ItemMergeModal";
import { formatItemProvider } from "./itemPrompt";

export type ItemProgressPanelActions = {
  /** 「提意见」：把引用与前缀塞进对话输入框并聚焦，用户敲完直接发给当前 Agent。 */
  onInsertComment: (text: string) => void;
  /** 「派子会话 / 接着做」：带着主线上下文与可选台账焦点打开新建会话页，并自动绑定为子会话。 */
  onSpawnChild: (item: ItemDto, entry?: ItemLedgerEntryDto | null) => void;
  /** 切到该事项下的任意会话（主线或子会话）。 */
  onSelectSession: (sessionId: number) => void;
  /** 切到另一条事项（如拆出独立事项、合并或完成后跳转下一条）。 */
  onOpenItem?: (itemId: number) => void;
  /** 合并完成后通知宿主立即刷新或选中合并后的主线事项。 */
  onMerged?: (merged: ItemDto) => void;
  /** 把当前子会话沉淀的结论回填到主线输入框。 */
  onInsertResultToParent?: (text: string) => void;
  /** 手动触发事项列表刷新。 */
  onRefresh?: () => void;
};

/**
 * 右侧面板「进展」页签（桌面 SidePanel 与手机 RemotePanel 共用）：
 * - 定位：AI 记账、人当导演。台账只提供状态符号（✓ / ● / ○ / —），绝不画给人勾选的 checkbox。
 * - 人可做的导演动作：对方案或某条台账「提意见」、派「子会话」、「拆成独立事项」、「不做了」、「合并事项」、「结束并收起」。
 */
export const ItemProgressPanel = memo(function ItemProgressPanel({
  item,
  allItems,
  currentSessionId,
  sessionMap,
  actions,
}: {
  item: ItemDto | null;
  allItems: readonly ItemDto[];
  currentSessionId: number | null;
  sessionMap: ReadonlyMap<number, LiveSession>;
  actions: ItemProgressPanelActions;
}) {
  const t = useT();
  const [contextOpen, setContextOpen] = useState(false);
  const [mergeOpen, setMergeOpen] = useState(false);
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [notice, setNotice] = useState<{ text: string; openItemId?: number; undo?: () => void } | null>(null);
  const [error, setError] = useState<string | null>(null);

  const mergeCandidates = useMemo(() => {
    if (!item) return [];
    const wsKey = pathKey(item.workspaceCwd);
    return allItems.filter((other) => other.id !== item.id && !other.done && pathKey(other.workspaceCwd) === wsKey);
  }, [allItems, item]);

  if (!item) {
    return <p className="side-panel-empty">{t.items.noItemForSession}</p>;
  }

  const virtualWs = workspaceOf(item.workspaceCwd);
  const wsName = folderName(item.workspaceCwd) || item.workspaceCwd;

  const setEntryStatus = async (entry: ItemLedgerEntryDto, nextStatus: "dropped" | "open") => {
    setBusyKey(`status:${entry.id}`);
    setError(null);
    try {
      await itemSetLedgerStatus(item.id, entry.id, nextStatus, null);
    } catch (err) {
      setError(formatBackendError(err, t.locale));
    } finally {
      setBusyKey(null);
    }
  };

  const splitEntry = async (entry: ItemLedgerEntryDto) => {
    setBusyKey(`split:${entry.id}`);
    setError(null);
    setNotice(null);
    try {
      const res = await itemSplitLedger(item.id, entry.id);
      setNotice({
        text: t.items.splitDoneNotice(res.created.title),
        openItemId: res.created.id,
      });
    } catch (err) {
      setError(formatBackendError(err, t.locale));
    } finally {
      setBusyKey(null);
    }
  };

  const undoDone = async (id: number, prevDone: boolean, conclusion: string | null) => {
    setBusyKey("done");
    setError(null);
    try {
      await itemSetDone(id, prevDone, conclusion);
      setNotice(null);
      actions.onRefresh?.();
    } catch (err) {
      setError(formatBackendError(err, t.locale));
    } finally {
      setBusyKey(null);
    }
  };

  const toggleDone = async () => {
    setBusyKey("done");
    setError(null);
    setNotice(null);
    const prevDone = item.done;
    const conclusion = item.conclusion || null;
    try {
      await itemSetDone(item.id, !prevDone, conclusion);
      const nextOpen = !prevDone
        ? (allItems.find((other) => other.id !== item.id && !other.done && pathKey(other.workspaceCwd) === pathKey(item.workspaceCwd))
          ?? allItems.find((other) => other.id !== item.id && !other.done))
        : undefined;
      setNotice({
        text: !prevDone ? t.items.eventFinished(item.title) : t.items.reopen,
        openItemId: nextOpen?.id,
        undo: () => void undoDone(item.id, prevDone, conclusion),
      });
      actions.onRefresh?.();
    } catch (err) {
      setError(formatBackendError(err, t.locale));
    } finally {
      setBusyKey(null);
    }
  };

  const statusGlyph = (status: string) => {
    if (status === "done") return "✓";
    if (status === "active") return "●";
    if (status === "dropped") return "—";
    return "○";
  };

  const statusLabel = (status: string) => {
    if (status === "done") return t.items.ledgerStatus.done;
    if (status === "active") return t.items.ledgerStatus.active;
    if (status === "dropped") return t.items.ledgerStatus.dropped;
    return t.items.ledgerStatus.open;
  };

  return (
    <div className="item-progress-panel" data-testid="item-progress-panel">
      <div className="item-progress-head">
        <div className="item-progress-title-row">
          <h3 className="item-progress-title">{item.title}</h3>
          {item.done && <span className="item-draft-pill is-done">{t.items.doneBadge}</span>}
        </div>
        <div className="item-progress-head-actions">
          <button
            type="button"
            className="item-mini-btn"
            onClick={() => actions.onSpawnChild(item, null)}
            data-testid="item-progress-spawn-child"
          >
            <Icon glyph={icPlus} size={12} />
            <span>{t.items.newChildSession}</span>
          </button>
          <button
            type="button"
            className="item-mini-btn"
            onClick={() => setMergeOpen(true)}
            disabled={mergeCandidates.length === 0}
            data-testid="item-progress-merge"
          >
            <span>{t.items.mergeAction}</span>
          </button>
          <button
            type="button"
            className="item-mini-btn"
            {...busyProps(busyKey === "done", () => void toggleDone())}
            data-testid="item-progress-toggle-done"
          >
            <Icon glyph={item.done ? icCheck : icCircleCheck} size={12} />
            <span>{item.done ? t.items.reopen : t.items.finishAction}</span>
          </button>
        </div>
      </div>

      {notice && (
        <div className="item-progress-notice" role="status">
          <span>{notice.text}</span>
          {notice.undo && (
            <button type="button" className="item-link-btn" onClick={notice.undo}>
              {t.admin.undo}
            </button>
          )}
          {notice.openItemId && actions.onOpenItem && (
            <button type="button" className="item-link-btn" onClick={() => actions.onOpenItem?.(notice.openItemId!)}>
              {t.items.eventOpen}
            </button>
          )}
        </div>
      )}
      {error && <div className="item-modal-error" role="alert">{error}</div>}

      {/* 可折叠的 AI 上下文区：工作区/挂载目录/来源/附件，给人备查但不抢主视觉 */}
      <section className="item-progress-section is-context">
        <button
          type="button"
          className={"item-context-toggle" + (contextOpen ? " is-open" : "")}
          aria-expanded={contextOpen}
          onClick={() => setContextOpen((v) => !v)}
        >
          <Icon glyph={icChevronDown} size={12} className="item-context-chev" />
          <span>{t.items.contextSection}</span>
          <span className="item-context-summary">{wsName}</span>
        </button>
        {contextOpen && (
          <div className="item-context-body">
            <div className="item-context-row">
              <span className="item-context-key">{t.items.contextWorkspace}</span>
              <span className="item-context-val">{wsName}</span>
            </div>
            {virtualWs && virtualWs.dirs.length > 0 && (
              <div className="item-context-row">
                <span className="item-context-key">{t.items.contextDirs}</span>
                <span className="item-context-val">{virtualWs.dirs.map((d) => folderName(d.path) || d.path).join(" · ")}</span>
              </div>
            )}
            {item.sourceLabel && (
              <div className="item-context-row">
                <span className="item-context-key">{t.items.contextSource}</span>
                <span className="item-context-val">{item.sourceLabel}</span>
              </div>
            )}
            {item.note.trim() && <p className="item-context-note">{item.note}</p>}
            {item.attachments.length > 0 && (
              <div className="item-attach-grid is-compact">
                {item.attachments.map((att) => (
                  <div className="item-attach-thumb" key={att.path}>
                    <ImageRef path={att.path} />
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </section>

      {/* 当前方案 */}
      <section className="item-progress-section">
        <div className="item-section-head">
          <h4>{t.items.planSection}</h4>
          {item.plan.trim() && (
            <button
              type="button"
              className="item-link-btn"
              onClick={() => actions.onInsertComment(t.items.commentOnPlan(item.plan))}
            >
              {t.items.commentAction}
            </button>
          )}
        </div>
        {item.plan.trim() ? (
          <div className="item-plan-box">{item.plan}</div>
        ) : (
          <p className="item-section-empty">{t.items.planEmpty}</p>
        )}
      </section>

      {item.conclusion.trim() && (
        <section className="item-progress-section">
          <div className="item-section-head">
            <h4>{t.items.conclusionSection}</h4>
            {actions.onInsertResultToParent && item.sessions.length > 1 && (
              <button
                type="button"
                className="item-link-btn"
                data-tip={t.items.conclusionSection}
                onClick={() => actions.onInsertResultToParent?.(item.conclusion.trim())}
              >
                {t.delegation.event.result}
              </button>
            )}
          </div>
          <div className="item-plan-box is-conclusion">{item.conclusion}</div>
        </section>
      )}

      {/* 进展台账（AI 记账、人做导演：无 checkbox） */}
      <section className="item-progress-section">
        <div className="item-section-head">
          <h4>{t.items.ledgerSection}</h4>
          {item.ledger.length > 0 && (
            <span className="item-section-count">
              {item.ledger.filter((e) => e.status === "done").length}/{item.ledger.filter((e) => e.status !== "dropped").length}
            </span>
          )}
        </div>
        {item.ledger.length === 0 ? (
          <p className="item-section-empty">{t.items.ledgerEmpty}</p>
        ) : (
          <ul className="item-ledger-list">
            {item.ledger.map((entry) => {
              const isDropped = entry.status === "dropped";
              const isDone = entry.status === "done";
              return (
                <li
                  key={entry.id}
                  className={"item-ledger-row is-" + entry.status}
                  data-testid="item-ledger-row"
                >
                  <span
                    className={"item-ledger-glyph is-" + entry.status}
                    role="img"
                    aria-label={statusLabel(entry.status)}
                    data-tip={statusLabel(entry.status)}
                  >
                    {statusGlyph(entry.status)}
                  </span>
                  <div className="item-ledger-body">
                    <div className="item-ledger-text">{entry.text}</div>
                    {entry.note && <div className="item-ledger-note">{entry.note}</div>}
                    <div className="item-ledger-actions">
                      <button
                        type="button"
                        className="item-ledger-act"
                        onClick={() => actions.onInsertComment(t.items.commentOnEntry(entry.text))}
                      >
                        {t.items.commentAction}
                      </button>
                      {!isDropped && !isDone && (
                        <>
                          <button
                            type="button"
                            className="item-ledger-act"
                            onClick={() => actions.onSpawnChild(item, entry)}
                          >
                            {t.items.spawnChildAction}
                          </button>
                          <button
                            type="button"
                            className="item-ledger-act"
                            {...busyProps(busyKey === `split:${entry.id}`, () => void splitEntry(entry))}
                          >
                            {t.items.splitAction}
                          </button>
                        </>
                      )}
                      {isDropped ? (
                        <button
                          type="button"
                          className="item-ledger-act"
                          {...busyProps(busyKey === `status:${entry.id}`, () => void setEntryStatus(entry, "open"))}
                        >
                          {t.items.restoreEntryAction}
                        </button>
                      ) : !isDone && (
                        <button
                          type="button"
                          className="item-ledger-act is-muted"
                          {...busyProps(busyKey === `status:${entry.id}`, () => void setEntryStatus(entry, "dropped"))}
                        >
                          {t.items.dropAction}
                        </button>
                      )}
                    </div>
                  </div>
                </li>
              );
            })}
          </ul>
        )}
      </section>

      {/* 关联会话（主线 + 子会话） */}
      <section className="item-progress-section">
        <div className="item-section-head">
          <h4>{t.items.sessionsSection}</h4>
          <span className="item-section-count">{item.sessions.length}</span>
        </div>
        <div className="item-session-links">
          {item.sessions.map((link) => {
            const sess = sessionMap.get(link.sessionId);
            const tone = sess ? liveSessionTone(sess) : null;
            const active = link.sessionId === currentSessionId;
            return (
              <button
                key={link.sessionId}
                type="button"
                className={"item-session-link" + (active ? " is-active" : "")}
                onClick={() => actions.onSelectSession(link.sessionId)}
              >
                {tone && tone !== "offline" && tone !== "ended" && (
                  <i className={"chat-sidebar-dot is-" + tone} aria-hidden="true" />
                )}
                <span className="item-session-role">
                  {link.role === "main" ? t.items.mainRoleTag : t.items.childRoleTag}
                </span>
                <span className="item-session-name">
                  {sess?.task_title || link.summary || t.sticker.waitingFirstInput}
                </span>
                {sess?.provider && <span className="item-session-provider">{formatItemProvider(sess.provider)}</span>}
              </button>
            );
          })}
        </div>
      </section>

      {mergeOpen && (
        <ItemMergeModal
          target={item}
          candidates={mergeCandidates}
          onMerged={(merged) => {
            setNotice({
              text: `${t.items.mergeConfirm} · ${merged.title}`,
              openItemId: merged.id !== item.id ? merged.id : undefined,
            });
            actions.onMerged?.(merged);
            actions.onRefresh?.();
          }}
          onClose={() => setMergeOpen(false)}
        />
      )}
    </div>
  );
});
