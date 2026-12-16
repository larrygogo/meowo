import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { MemoryAutomation } from "./MemoryAutomation";
import { busyProps } from "../../busyButton";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { SearchHint } from "./InfoTip";
import { Icon } from "../../icons/Icon";
import { icAlert, icChevronDown, icClose, icRefresh, icSearch } from "../../icons/glyphs";

export type Memory = { id: number; scope: string; text: string; session: number; last_session?: number | null; archived?: boolean; pending: boolean; expired: boolean };

function folderName(path: string): string {
  const parts = path.split(/[\\/]+/).filter(Boolean);
  return parts.at(-1) ?? path;
}

export function SharedMemory({ pendingItems }: { pendingItems?: Memory[] }) {
  const t = useT();
  const labels = t.settings.sharedMemory;
  const [open, setOpen] = useState(!!pendingItems);
  const [items, setItems] = useState<Memory[] | undefined>(pendingItems);
  const [query, setQuery] = useState("");
  const [confirm, setConfirm] = useState<number>();
  const [draft, setDraft] = useState<Memory>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function refresh(remove?: number, update?: Memory) {
    if (busy) return;
    setBusy(true);
    setError("");
    setConfirm(undefined);
    try {
      if (update) {
        await invoke("shared_memory_approve", { id: update.id, text: update.text });
        setDraft(undefined);
      }
      if (remove !== undefined) {
        await invoke("shared_memory_forget", { id: remove });
        setItems(current => current?.filter(item => item.id !== remove));
      }
      setItems(await invoke<Memory[]>("shared_memory_list"));
    } catch (reason) {
      setError(formatBackendError(reason, t.locale));
    } finally {
      setBusy(false);
    }
  }

  function toggle() {
    const next = !open;
    setOpen(next);
    if (next) void refresh();
  }

  const visible = pendingItems ? items?.filter(item => item.pending && !item.archived) : items;
  const matches = visible?.filter(item => `${item.text} ${item.scope}`.toLowerCase().includes(query.trim().toLowerCase()));

  return (
    <div className="row-card sm-card">
      {!pendingItems && <button
        type="button"
        className="row sm-head"
        aria-expanded={open}
        onClick={toggle}
      >
        <span className="row-text">
          <span className="row-label">{labels.title}</span>
          <SearchHint text={labels.hint} />
        </span>
        <span className="sr-disclosure-meta">
          {items !== undefined && <span className="sr-count">{items.length}</span>}
          <Icon glyph={icChevronDown} size={14} className={"sr-chev" + (open ? " is-open" : "")} />
        </span>
      </button>}

      {open && <>
        {!pendingItems && <MemoryAutomation />}
        <div className="row row-col sm-controls">
          <div className="sm-toolbar">
            <div className="sm-search">
              <Icon glyph={icSearch} size={14} className="sm-search-ico" />
              <input
                type="search"
                className="sm-search-input"
                aria-label={labels.search}
                placeholder={labels.search}
                value={query}
                onChange={event => { setQuery(event.target.value); setConfirm(undefined); }}
              />
              {query && (
                <button
                  type="button"
                  className="sm-search-clear"
                  aria-label={t.settings.searchClear}
                  data-tip={t.settings.searchClear}
                  onClick={() => { setQuery(""); setConfirm(undefined); }}
                >
                  <Icon glyph={icClose} size={12} />
                </button>
              )}
            </div>
            <button type="button" className="sbtn sm-refresh" {...busyProps(busy, () => refresh())}>
              <Icon glyph={icRefresh} size={14} className={busy ? "sm-spin" : undefined} />
              <span>{labels.refresh}</span>
            </button>
          </div>
          {!pendingItems && <div className="row-desc is-full sm-hint">{labels.hint}</div>}
          {error && (
            <div role="alert" className="sr-alert">
              <Icon glyph={icAlert} size={14} className="sr-alert-ico" />
              <span className="sr-alert-text">{error}</span>
            </div>
          )}
        </div>

        {!busy && !error && matches?.length === 0 && (
          <div className="sm-empty">{labels.empty}</div>
        )}

        {matches?.map(item => {
          const editing = draft?.id === item.id;
          const confirming = confirm === item.id;
          return (
            <div className="row sm-item" key={item.id}>
              <div className="row-text sm-item-text">
                {editing ? (
                  <input
                    className="ns-input sm-edit-input"
                    value={draft.text}
                    aria-label={labels.edit}
                    readOnly={busy}
                    autoFocus
                    onKeyDown={event => {
                      if (event.key === "Enter" && !busy && draft.text.trim()) void refresh(undefined, draft);
                      else if (event.key === "Escape" && !busy) setDraft(undefined);
                    }}
                    onChange={event => setDraft({ ...draft, text: event.target.value })}
                  />
                ) : (
                  <div className="row-label sm-item-body">{item.text}</div>
                )}
                <div className="sm-meta">
                  <span className="sm-scope-tag" title={item.scope || labels.global}>
                    {item.scope.startsWith("workspace:") ? labels.workspace + " · " + folderName(item.scope) : item.scope ? folderName(item.scope) : labels.global}
                  </span>
                  <span aria-hidden="true">·</span>
                  <span>{labels.session} #{item.session}</span>
                  {item.last_session != null && <span>{labels.recalled} #{item.last_session}</span>}
                </div>
              </div>

              <div className="sm-item-actions">
                {editing ? <>
                  <button type="button" className="sbtn sr-btn-sm" {...busyProps(busy, () => setDraft(undefined))}>
                    {labels.cancel}
                  </button>
                  <button
                    type="button"
                    className="sbtn btn-primary sr-btn-sm"
                    disabled={!draft.text.trim()}
                    {...busyProps(busy, () => refresh(undefined, draft))}
                  >
                    {labels.approve}
                  </button>
                </> : confirming ? <>
                  <button type="button" className="sbtn sr-btn-sm" onClick={() => setConfirm(undefined)}>
                    {labels.cancel}
                  </button>
                  <button
                    type="button"
                    className="sbtn sr-btn-sm sm-btn-danger"
                    {...busyProps(busy, () => void refresh(item.id))}
                  >
                    {labels.confirm}
                  </button>
                </> : <>
                  <button
                    type="button"
                    className={"sbtn sr-btn-sm" + (item.expired || item.pending ? " sm-btn-warn" : "")}
                    disabled={!!draft}
                    {...busyProps(busy, () => setDraft(item))}
                  >
                    {item.archived ? labels.archived : item.expired ? labels.expired : item.pending ? labels.review : labels.edit}
                  </button>
                  <button
                    type="button"
                    className="sbtn btn-ghost sr-btn-sm sm-btn-forget"
                    {...busyProps(busy, () => setConfirm(item.id))}
                  >
                    {labels.forget}
                  </button>
                </>}
              </div>
            </div>
          );
        })}
      </>}
    </div>
  );
}
