import { useState } from "react";
import { busyProps } from "../../busyButton";
import { invoke } from "@tauri-apps/api/core";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";

type Memory = { id: number; scope: string; text: string; session: number; pending: boolean; expired: boolean };

export function SharedMemory() {
  const t = useT();
  const labels = t.settings.sharedMemory;
  const [items, setItems] = useState<Memory[]>();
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
  const matches = items?.filter(item => `${item.text} ${item.scope}`.toLowerCase().includes(query.trim().toLowerCase()));
  return <details className="row-card" onToggle={event => {
    if (event.currentTarget.open) void refresh();
  }}>
    <summary className="row" style={{ cursor: "pointer" }}>{labels.title}</summary>
    <div className="row">
      <div className="row-text">
        <div className="row-desc">{labels.hint}</div>
        <input type="search" aria-label={labels.search} placeholder={labels.search} value={query}
          onChange={event => { setQuery(event.target.value); setConfirm(undefined); }} />
        <button type="button" className="sbtn" {...busyProps(busy, () => refresh())}>{labels.refresh}</button>
        {error && <div role="alert" className="row-desc is-error">{error}</div>}
        {!busy && !error && matches?.length === 0 && <div className="row-desc">{labels.empty}</div>}
      </div>
    </div>
    {matches?.map(item => <div className="row" key={item.id}>
      <div className="row-text" style={{ overflowWrap: "anywhere" }}>
        {draft?.id === item.id ? <input value={draft.text} aria-label={labels.edit} readOnly={busy}
          onChange={event => setDraft({ ...draft, text: event.target.value })} /> : <div className="row-label">{item.text}</div>}
        <div className="row-desc">{item.scope || labels.global} · {labels.session} #{item.session}</div>
      </div>
      {draft?.id === item.id ? <>
        <button type="button" className="sbtn" {...busyProps(busy, () => setDraft(undefined))}>{labels.cancel}</button>
        <button type="button" className="sbtn" disabled={!draft.text.trim()} {...busyProps(busy, () => refresh(undefined, draft))}>{labels.approve}</button>
      </> : <>
      {confirm === item.id && <button type="button" className="sbtn" onClick={() => setConfirm(undefined)}>{labels.cancel}</button>}
      <button type="button" className="sbtn" {...busyProps(busy, () => {
        if (confirm === item.id) void refresh(item.id);
        else setConfirm(item.id);
      })}>{confirm === item.id ? labels.confirm : labels.forget}</button>
      {confirm !== item.id && <button type="button" className="sbtn" disabled={!!draft} {...busyProps(busy, () => setDraft(item))}>{item.expired ? labels.expired : item.pending ? labels.review : labels.edit}</button>}
      </>}
    </div>)}
  </details>;
}
