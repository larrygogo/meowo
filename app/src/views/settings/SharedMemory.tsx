import { useState, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { MemoryAutomation } from "./MemoryAutomation";
import { busyProps } from "../../busyButton";
import { Dropdown } from "../menu";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { SearchHint } from "./InfoTip";
import { SettingsError } from "./widgets";
import { Icon } from "../../icons/Icon";
import { icChevronDown, icClose, icRefresh, icSearch } from "../../icons/glyphs";

export type Memory = {
  kind?: "decision" | "preference" | "correction" | "fact" | "lesson" | "task";
  suggestion?: "outdated" | "duplicate" | "forget";
  reference?: number;
  topic?: string;
  keywords?: string;
  version?: number;
  previous?: number;
  conflict?: boolean;
  feedback?: "irrelevant" | "helpful" | "outdated";
  id: number; scope: string; text: string; session: number; last_session?: number | null; archived?: boolean; pending: boolean; expired: boolean };

function folderName(path: string): string {
  const parts = path.split(/[\\/]+/).filter(Boolean);
  return parts.at(-1) ?? path;
}

export function SharedMemory({ pendingItems, expanded = false, searchActive = false }: { pendingItems?: Memory[]; expanded?: boolean; searchActive?: boolean }) {
  const t = useT();
  const labels = t.settings.sharedMemory;
  const [open, setOpen] = useState(!!pendingItems || expanded);
  const [filter, setFilter] = useState<"all" | "active" | "conflicts" | "tasks" | "history" | "pendingTitle" | "cleanup">("all");
  const [historyId, setHistoryId] = useState<number>();
  // 搜索态自动展开、退出搜索时恢复原状但不卸载重挂，避免丢失草稿或筛选条件。
  const effectiveOpen = open || searchActive;
  useEffect(() => {
    if (!expanded && !searchActive) return;
    let active = true;
    invoke<Memory[]>("shared_memory_list").then(
      result => { if (active && Array.isArray(result)) setItems(result); },
      reason => { if (active) setError(formatBackendError(reason, t.locale)); },
    );
    return () => { active = false; };
  }, [expanded, searchActive, t.locale]);
  const [items, setItems] = useState<Memory[] | undefined>(pendingItems);
  const [scope, setScope] = useState("*");
  const [bulk, setBulk] = useState(false);
  const [selection, setSelection] = useState<number[]>([]);
  const [forgetting, setForgetting] = useState(false);
  // 独立「记忆」页默认展开整理设置，自动化开关直接可见。
  const [options, setOptions] = useState(true);
  const [query, setQuery] = useState("");
  const [confirm, setConfirm] = useState<number>();
  const [draft, setDraft] = useState<Memory>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  function resetSelection() {
    setConfirm(undefined);
    setSelection([]);
    setForgetting(false);
  }

  async function refresh(remove?: number, update?: Memory, action?: "approve" | "forget" | "keep" | "archive", target?: Memory) {
    if (busy) return;
    setBusy(true);
    setError("");
    setConfirm(undefined);
    try {
      if (action) {
        const targets = target ? [target] : action === "approve" ? approvable : action === "archive" ? toArchive : selected;
        await invoke("shared_memory_batch", {
          action, entries: targets.map(({ id, version }) => ({ id, version: version ?? 1 })),
        });
      }
      if (update) {
        await invoke("shared_memory_approve", { id: update.id, text: update.text });
        setDraft(undefined);
      }
      if (remove !== undefined) {
        await invoke("shared_memory_forget", { id: remove });
        setItems(current => current?.filter(item => item.id !== remove));
      }
      resetSelection();
      const updated = await invoke<Memory[]>("shared_memory_list");
      setItems(updated);
      if (scope !== "*" && !updated.some(entry => entry.scope === scope)) setScope("*");
    } catch (reason) {
      if (action && reason === "memory/changed") {
        resetSelection();
        setBulk(false);
        const current = await invoke<Memory[]>("shared_memory_list").catch(() => undefined);
        if (current) setItems(current);
      }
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

  const matches = items?.filter(item => {
    if (pendingItems && (!(item.pending || item.suggestion) || item.archived)) return false;
    if (scope !== "*" && scope !== item.scope) return false;
    switch (filter) {
      case "active": if (item.archived || item.pending || item.expired) return false; break;
      case "conflicts": if (!item.conflict || item.archived) return false; break;
      case "tasks": if (item.kind !== "task") return false; break;
      case "pendingTitle": if (!(item.pending || item.suggestion) || item.archived) return false; break;
      case "cleanup": if (!item.suggestion) return false; break;
      case "history": if (!item.archived) return false; break;
    }
    return [item.text, item.scope, item.topic, item.keywords].join(" ").toLowerCase().includes(query.trim().toLowerCase());
  });

  const selected = matches?.filter(item => selection.includes(item.id)) ?? [];
  const toArchive = selected.filter(item => item.suggestion && item.suggestion !== "forget");
  const approvable = selected.filter(item => item.pending && !item.archived && !item.conflict && !item.previous);
  const scopes = Array.from(new Set(items?.filter(item => !pendingItems || ((item.pending || item.suggestion) && !item.archived)).map(item => item.scope)));
  const scopeOptions = [{ value: "*", label: labels.allScopes }, ...scopes.map(value => ({
    value, label: value.startsWith("workspace:") ? labels.workspace + " · " + folderName(value) : folderName(value) || labels.global,
    sub: value || undefined,
  }))];

  return (
    <div className="row-card sm-card">
      {!pendingItems && !expanded && <button
        type="button"
        className="row sm-head"
        aria-expanded={effectiveOpen}
        onClick={toggle}
      >
        <span className="row-text">
          <span className="row-label">{labels.title}</span>
          <SearchHint text={labels.hint} />
        </span>
        <span className="sr-disclosure-meta">
          {items !== undefined && <span className="sr-count">{items.length}</span>}
          <Icon glyph={icChevronDown} size={14} className={"sr-chev" + (effectiveOpen ? " is-open" : "")} />
        </span>
      </button>}

      {effectiveOpen && <>
        {!pendingItems && <MemoryAutomation />}
        <div className="row row-col sm-controls">
          {!pendingItems && <div className="sm-toolbar" style={{ flexWrap: "wrap" }}>
            {(["all", "active", "pendingTitle", "cleanup", "conflicts", "tasks", "history"] as const).map(key => (
              <button
                key={key}
                type="button"
                className={"sbtn sr-btn-sm" + (filter === key ? "" : " btn-ghost")}
                aria-pressed={filter === key}
                disabled={!!draft}
                onClick={() => { setFilter(key); resetSelection(); }}
              >{labels[key]}</button>
            ))}
          </div>}
          <div className="sm-toolbar sm-find">
            {scopes.length > 1 && <Dropdown label={labels.allScopes} value={scope}
              options={scopeOptions} disabled={!!draft} busy={busy}
              onChange={value => { setScope(value); resetSelection(); }} />}
            <div className="sm-search">
              <Icon glyph={icSearch} size={14} className="sm-search-ico" />
              <input
                type="search"
                className="sm-search-input"
                aria-label={labels.search}
                placeholder={labels.search}
                readOnly={!!draft || busy}
                value={query}
                onChange={event => { setQuery(event.target.value); resetSelection(); }}
              />
              {query && !draft && (
                <button
                  type="button"
                  className="sm-search-clear"
                  aria-label={t.settings.searchClear}
                  data-tip={t.settings.searchClear}
                  onClick={() => { setQuery(""); resetSelection(); }}
                >
                  <Icon glyph={icClose} size={12} />
                </button>
              )}
            </div>
            <button type="button" className="sbtn" disabled={!!draft}
              {...busyProps(busy, () => { resetSelection(); setBulk(!bulk); })}>
              {bulk ? labels.cancel : labels.bulk}
            </button>
            <button type="button" className="sbtn sm-refresh" aria-label={labels.refresh} disabled={!!draft} {...busyProps(busy, () => refresh())}>
              <Icon glyph={icRefresh} size={14} className={busy ? "sm-spin" : undefined} />

            </button>
          </div>
          {bulk && <div className="sm-toolbar sm-batch">
            <button type="button" className="sbtn sr-btn-sm" {...busyProps(busy, () => {
              setSelection(selected.length ? [] : matches?.map(item => item.id) ?? []);
              setForgetting(false);
            })}>{selected.length ? labels.deselect : labels.selectResults}</button>
            <span role="status">{labels.chosen(selected.length)}</span>
            {approvable.length > 0 && !forgetting &&
              <button type="button" className="sbtn sr-btn-sm" {...busyProps(busy, () => refresh(undefined, undefined, "approve"))}>
                {labels.acceptCount(approvable.length)}
              </button>}
            {toArchive.length > 0 && !forgetting &&
              <button type="button" className="sbtn sr-btn-sm" {...busyProps(busy, () => refresh(undefined, undefined, "archive"))}>
                {labels.archive} {toArchive.length}
              </button>}
            {selected.length > 0 && <button type="button" className="sbtn sr-btn-sm sm-btn-danger"
              {...busyProps(busy, () => forgetting ? refresh(undefined, undefined, "forget") : setForgetting(true))}>
              {forgetting ? labels.confirmCount(selected.length) : labels.removeCount(selected.length)}
            </button>}
            {selected.some(item => item.conflict) && <span>{labels.manualConflict}</span>}
          </div>}
          {expanded && <button type="button" className="sbtn btn-ghost sr-btn-sm sm-options" aria-expanded={options || searchActive}
            onClick={() => setOptions(!options)}>{labels.options}
            <Icon glyph={icChevronDown} size={14} className={"sr-chev" + (options || searchActive ? " is-open" : "")} />
          </button>}
          <SettingsError preformatted error={error || null} onDismiss={() => setError("")} />
        </div>

        {expanded && (options || searchActive) && (
          <div className="row"><div className="row-desc sm-hint">{labels.hint}</div></div>
        )}
        {!busy && !error && matches?.length === 0 && (
          <div className="sm-empty">{labels.empty}</div>
        )}

        {matches?.map(item => {
          const reference = item.reference && items?.find(entry => entry.id === item.reference);
          const previous = item.previous && items?.find(entry => entry.id === item.previous);
          const editing = draft?.id === item.id;
          const confirming = confirm === item.id;
          return (
            <div className="row sm-item" key={item.id}>
              {bulk && <input type="checkbox" className="sm-checkbox" aria-label={item.text}
                checked={selection.includes(item.id)} onChange={event => {
                  if (busy) return;
                  setForgetting(false);
                  setSelection(event.target.checked ? [...selection, item.id] : selection.filter(id => id !== item.id));
                }} />}
              <div className="row-text sm-item-text">
                {editing ? (
                  <textarea
                    rows={3}
                    className="ns-input sm-edit-input"
                    value={draft.text}
                    aria-label={labels.edit}
                    readOnly={busy}
                    autoFocus
                    onKeyDown={event => {
                      if (event.nativeEvent.isComposing || event.keyCode === 229) return;
                      if (event.key === "Enter") {
                        event.preventDefault();
                        if (!busy && draft.text.trim()) void refresh(undefined, draft);
                      } else if (event.key === "Escape" && !busy) {
                        event.stopPropagation();
                        setDraft(undefined);
                      }
                    }}
                    onChange={event => setDraft({ ...draft, text: event.target.value.replace(/[\r\n]+/g, " ") })}
                  />
                ) : (
                  <div className="row-label sm-item-body">{item.text}</div>
                )}
                <div className="sm-meta">
                  <span className="sm-scope-tag" data-tip={item.scope || labels.global}>
                    {item.scope.startsWith("workspace:") ? labels.workspace + " · " + folderName(item.scope) : item.scope ? folderName(item.scope) : labels.global}
                  </span>
                  <span aria-hidden="true">·</span>
                  <button type="button" className="sbtn btn-ghost sr-btn-sm" onClick={() => {
                    void invoke("open_chat_window", { sessionId: item.session }).catch(reason => setError(formatBackendError(reason, t.locale)));
                  }}>{labels.session} #{item.session}</button>
                  {item.pending && !item.archived && <span className="sm-state">{item.conflict ? labels.conflicts : labels.review}</span>}
                  {item.kind && <span>{labels.types[item.kind]}</span>}
                  {item.feedback && <span>{labels.reactions[item.feedback]}</span>}
                  {item.last_session != null && <span>{labels.recalled} #{item.last_session}</span>}
                  {previous && !item.conflict && (
                    <button type="button" className="sbtn btn-ghost sr-btn-sm"
                      aria-expanded={historyId === item.id}
                      onClick={() => setHistoryId(historyId === item.id ? undefined : item.id)}>
                      {labels.history} · v{item.version}
                    </button>
                  )}
                </div>
                {item.suggestion && <div className="row-desc">
                  <span className="sm-state">{labels.reasons[item.suggestion]}</span>
                  {reference && <div>{reference.text}</div>}
                </div>}
                {previous && (item.conflict || historyId === item.id) && (
                  <div className="row-desc">
                    <span>{item.conflict ? labels.replacing : labels.previous} · #{previous.session}</span>
                    <div>{previous.text}</div>
                  </div>
                )}
              </div>

              {!bulk && <div className="sm-item-actions">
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
                  {item.suggestion && <>
                    <button type="button" className="sbtn sr-btn-sm" disabled={!!draft}
                      {...busyProps(busy, () => refresh(undefined, undefined, "keep", item))}>{labels.keep}</button>
                    {item.suggestion !== "forget" && <button type="button" className="sbtn sr-btn-sm" disabled={!!draft}
                      {...busyProps(busy, () => refresh(undefined, undefined, "archive", item))}>{labels.archive}</button>}
                  </>}
                  {item.pending && !item.archived && !item.conflict && !item.previous &&
                    <button type="button" className="sbtn sr-btn-sm" disabled={!!draft}
                      {...busyProps(busy, () => refresh(undefined, item))}>{labels.quick}</button>}
                  <button
                    type="button"
                    className={"sbtn sr-btn-sm" + (item.expired || item.pending ? " sm-btn-warn" : "")}
                    disabled={!!draft}
                    {...busyProps(busy, () => setDraft(item))}
                  >
                    {item.archived ? labels.archived : item.expired ? labels.expired : item.conflict ? labels.review : labels.edit}
                  </button>
                  <button
                    type="button"
                    className="sbtn btn-ghost sr-btn-sm sm-btn-forget"
                    disabled={!!draft}
                    {...busyProps(busy, () => setConfirm(item.id))}
                  >
                    {labels.forget}
                  </button>
                </>}
              </div>}
            </div>
          );
        })}
      </>}
    </div>
  );
}
