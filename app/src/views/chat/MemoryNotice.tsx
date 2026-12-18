import { busyProps } from "../../busyButton";
import { lazy, Suspense, useEffect, useId, useState } from "react";
import { createPortal } from "react-dom";
import { invoke } from "@tauri-apps/api/core";
import { useT } from "../../i18n";
import { AppModal } from "../AppModal";
import type { Memory } from "../settings/SharedMemory";
import { formatBackendError } from "../../i18n/errors";

const SharedMemory = lazy(async () => ({ default: (await import("../settings/SharedMemory")).SharedMemory }));

type Recall = [number, string, string, number, string];

function folderName(path: string): string {
  const parts = path.split(/[\\/]+/).filter(Boolean);
  return parts.at(-1) ?? path;
}

export function MemoryNotice({ sessionId }: { sessionId?: number }) {
  const t = useT();
  const labels = t.settings.sharedMemory;
  const impactId = useId();
  const [recalled, setRecalled] = useState<Recall[]>([]);
  const [showRecalled, setShowRecalled] = useState(false);
  const [draft, setDraft] = useState<{ id: number; text: string | null }>();
  const [count, setCount] = useState(0);
  const [items, setItems] = useState<Memory[]>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (items || showRecalled) return;
    let active = true;
    const refresh = async () => {
      if (document.hidden) return;
      try {
        const total = await invoke<number>("pending_memory_count");
        if (active) setCount(total);
        if (sessionId && sessionId > 0) {
          const rows = await invoke<Recall[]>("recalled_memories", { session: sessionId });
          if (active && Array.isArray(rows)) setRecalled(rows);
        }
      } catch { /* 远程窗口可能没有公共记忆接口。 */ }
    };
    void refresh();
    const timer = window.setInterval(refresh, 60000);
    window.addEventListener("focus", refresh);
    return () => {
      active = false;
      window.clearInterval(timer);
      window.removeEventListener("focus", refresh);
    };
  }, [items, sessionId, showRecalled]);

  async function reactTo(id: number, reaction: string) {
    setBusy(true);
    try {
      await invoke("memory_reaction", { session: sessionId, id, reaction });
      setRecalled(current => current.map(row => row[0] === id ? [id, row[1], reaction, row[3], row[4]] : row));
    } catch (reason) {
      setError(formatBackendError(reason, t.locale));
    } finally {
      setBusy(false);
    }
  }

  async function applyEdit(id: number, version: number, text: string | null) {
    setBusy(true);
    try {
      const saved = await invoke<number>("edit_recalled_memory", { id, session: sessionId, version, text });
      if (text === null) setRecalled(rows => rows.filter(row => row[0] !== id));
      else setRecalled(rows => rows.map(row => row[0] === id ? [id, text, row[2], saved, row[4]] : row));
      setDraft(undefined);
    } catch (reason) {
      setError(formatBackendError(reason, t.locale));
    } finally {
      setBusy(false);
    }
  }

  async function review() {
    setBusy(true);
    try {
      setItems(await invoke<Memory[]>("shared_memory_list"));
    } catch (reason) {
      setError(formatBackendError(reason, t.locale));
    } finally {
      setBusy(false);
    }
  }

  function close() {
    setError("");
    setShowRecalled(false);
    setDraft(undefined);
    setItems(undefined);
  }

  function describeScope(scope: string) {
    if (!scope) return { label: labels.global, sessions: labels.globalSessions };
    if (scope.startsWith("workspace:")) {
      const name = folderName(scope.slice("workspace:".length));
      return { label: `${labels.workspace} · ${name}`, sessions: labels.workspaceSessions(name) };
    }
    const name = folderName(scope);
    return { label: `${labels.repository} · ${name}`, sessions: labels.repositorySessions(name) };
  }

  function renderMemory([id, text, choice, version, scope]: Recall) {
    const { label, sessions } = describeScope(scope);
    const active = draft?.id === id;
    const deleting = active && draft.text === null;
    return (
      <div key={id} className="row row-col memory-review-item" role="listitem">
        <div className="memory-review-body">
          {active && draft.text !== null ? (
            <textarea rows={3} className="ns-input sm-edit-input" autoFocus readOnly={busy}
              aria-label={labels.editMemory} aria-describedby={impactId} value={draft.text}
              onChange={event => setDraft({ id, text: event.target.value.replace(/[\r\n]+/g, " ") })} />
          ) : <div className="row-label sm-item-body">{text}</div>}
          <span className="memory-review-scope">{label}</span>
        </div>
        {active ? <>
          <div id={impactId} className="memory-review-note">
            {deleting && <strong>{labels.deleteQuestion}</strong>}
            {deleting ? labels.deleteImpact(sessions) : labels.editImpact(sessions)}
          </div>
          <div className="sm-toolbar sm-find">
            <button type="button" className="sbtn sr-btn-sm" autoFocus={deleting} aria-describedby={impactId}
              {...busyProps(busy, () => setDraft(undefined))}>{labels.cancel}</button>
            <button type="button" className={"sbtn sr-btn-sm" + (deleting ? " sm-btn-danger" : " btn-primary")}
              aria-describedby={impactId} disabled={draft.text !== null && !draft.text.trim()}
              {...busyProps(busy, () => applyEdit(id, version, draft.text?.trim() ?? null))}>
              {deleting ? labels.confirmDelete : labels.approve}
            </button>
          </div>
        </> : (
          <div className="sm-toolbar sm-find memory-review-actions">
            <div className="sm-toolbar sm-find" role="group" aria-label={labels.rateMemory}>
              <span role="status">{choice ? labels.rated : labels.rate}</span>
              {(["helpful", "irrelevant", "outdated"] as const).map(reaction => (
                <button type="button" key={reaction} aria-pressed={reaction === choice}
                  className={"sbtn sr-btn-sm" + (reaction === choice ? "" : " btn-ghost")}
                  {...busyProps(busy, () => reactTo(id, reaction))}>
                  {labels.reactions[reaction]}
                </button>
              ))}
            </div>
            <div className="sm-toolbar sm-find">
              <button type="button" className="sbtn sr-btn-sm" disabled={!!draft}
                onClick={() => setDraft({ id, text })}>{labels.editMemory}</button>
              <button type="button" className="sbtn sr-btn-sm btn-ghost sm-btn-forget" disabled={!!draft}
                onClick={() => setDraft({ id, text: null })}>{labels.deleteMemory}</button>
            </div>
          </div>
        )}
      </div>
    );
  }

  if (!showRecalled && !count && !items && !error && !recalled.length) return null;
  const title = showRecalled ? labels.provided : labels.pendingTitle;
  return <>
    {recalled.length > 0 && <button type="button" className="ou-trigger" onClick={() => setShowRecalled(true)}>
      {labels.provided} <span className="sr-count">{recalled.length}</span>
    </button>}
    {count > 0 && <button type="button" className="ou-trigger ou-update" {...busyProps(busy, review)}>
      {labels.pendingTitle} <span className="sr-count">{count}</span>
    </button>}
    {(items || showRecalled || error) && createPortal(
      <AppModal label={title} onClose={close} className="memory-review-modal">
        <div className="memory-review-content settings">
          <div className="row memory-review-head"><strong className="row-text">{title}</strong>
            <button type="button" className="sbtn" onClick={close}>{t.chat.close}</button>
          </div>
          {error ? <div role="alert">{error}</div> : showRecalled ? (
            recalled.length ? <>
              <div className="memory-review-note memory-review-hint">{labels.providedHint}</div>
              <div className="memory-review-list" role="list">{recalled.map(renderMemory)}</div>
            </> : <div className="sm-empty">{labels.empty}</div>
          ) : <Suspense fallback={null}><SharedMemory pendingItems={items} /></Suspense>}
        </div>
      </AppModal>, document.body)}
  </>;
}
