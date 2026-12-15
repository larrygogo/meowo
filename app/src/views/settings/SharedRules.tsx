import { useEffect, useState } from "react";
import { busyProps } from "../../busyButton";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { useWorkspaces } from "../../workspaces";

type Rules = { global: string; projects: Record<string, string> };
type FileState = "current" | "pending" | "edited" | "unknown";

export function SharedRules() {
  const t = useT();
  const labels = t.settings.sharedRules;
  const workspaces = useWorkspaces();
  const [previous, setPrevious] = useState<Rules>();
  const [draft, setDraft] = useState<Rules>();
  const [scope, setScope] = useState("");
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState<unknown>();
  const [saved, setSaved] = useState(false);
  const [revision, setRevision] = useState(0);
  const [states, setStates] = useState<Record<string, FileState>>({});
  const [check, setCheck] = useState(0);
  useEffect(() => {
    if (!previous || !workspaces.length) return;
    let active = true;
    invoke<Record<string, FileState>>("shared_rules_status").then(result => {
      if (active) setStates(result ?? {});
    }).catch(() => { if (active) setStates({}); });
    return () => { active = false; };
  }, [previous, workspaces, check]);
  useEffect(() => {
    let active = true;
    invoke<Rules>("shared_rules_load").then(data => {
      if (!active) return;
      setPrevious(data);
      setDraft(data);
      setScope("");
      setError(undefined);
      setSaved(false);
    }).catch(reason => { if (active) setError(reason); })
      .finally(() => { if (active) setBusy(false); });
    return () => { active = false; };
  }, [revision]);

  const paths = new Set(workspaces.flatMap(workspace => workspace.dirs.map(dir => dir.path)));
  const registered = paths.has(scope);
  for (const path of Object.keys(previous?.projects ?? {})) paths.add(path);
  for (const path of Object.keys(draft?.projects ?? {})) paths.add(path);
  if (scope) paths.add(scope);
  const dirty = JSON.stringify(previous) !== JSON.stringify(draft);
  function edit(text: string) {
    if (!draft) return;
    setSaved(false);
    const projects = { ...draft.projects };
    if (scope && text) projects[scope] = text;
    else if (scope) delete projects[scope];
    setDraft({ global: scope ? draft.global : text, projects });
  }
  async function save() {
    setBusy(true);
    try {
      await invoke("shared_rules_save", { previous, next: draft });
      setPrevious(draft);
      if (!registered && !draft?.projects[scope]) setScope("");
      setSaved(true);
      setError(undefined);
    } catch (reason) {
      setError(reason);
    } finally {
      setBusy(false);
    }
  }
  return <>
    <div className="sec-caption">{labels.title}</div>
    <div className="row-card">
      <div className="row">
        <div className="row-text" style={{ minWidth: 0, display: "grid", gap: 8 }}>
          <div className="row-desc">{labels.hint}</div>
          <select aria-label={labels.scope} value={scope} aria-disabled={busy} onChange={event => {
            if (busy) return;
            const value = event.target.value;
            if (value !== "pick") return setScope(value);
            void open({ directory: true }).then(path => {
              if (path) setScope(path);
            }).catch(setError);
          }} style={{ minWidth: 0, color: "inherit", background: "var(--bg)" }}>
            <option value="">{labels.global}</option>
            <option value="pick">{labels.pick}</option>
            {[...paths].map(path => <option key={path} value={path}>{path}</option>)}
          </select>
          <textarea aria-label={labels.title} rows={4} disabled={!draft} readOnly={busy} value={(scope ? draft?.projects[scope] : draft?.global) ?? ""}
            onChange={event => edit(event.target.value)} style={{ resize: "vertical", minWidth: 0, padding: 8, font: "inherit", color: "inherit", background: "var(--bg)", borderRadius: 6 }} />
          {error != null && <div role="alert" className="row-desc is-error">{formatBackendError(error, t.locale)}</div>}
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <button className="sbtn btn-primary" type="button" disabled={!dirty} {...busyProps(busy, save)}>{labels.save}</button>
            {saved && <span role="status" className="row-desc">{labels.saved}</span>}
            {error != null && <button type="button" className="sbtn" {...busyProps(busy, () => { setBusy(true); setRevision(value => value + 1); })}>{dirty ? labels.reset : labels.reload}</button>}
          </div>
          {workspaces.length > 0 && <details>
            <summary className="row-desc" style={{ cursor: "pointer" }}>{labels.files}</summary>
            {workspaces.map(workspace => <div className="row-desc" key={workspace.hub}>
              {workspace.name} · {labels[states[workspace.hub] ?? "unknown"]}
            </div>)}
            <button type="button" className="sbtn" onClick={() => setCheck(value => value + 1)}>{labels.check}</button>
          </details>}
        </div>
      </div>
    </div>
  </>;
}
