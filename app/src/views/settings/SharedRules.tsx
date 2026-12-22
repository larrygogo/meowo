import { useEffect, useState } from "react";
import { busyProps } from "../../busyButton";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { useWorkspaces } from "../../workspaces";

type Rules = { global: string; projects: Record<string, string> };
type FileState = "current" | "pending" | "edited" | "unknown";

/** 去掉纯空白项目规则，避免 rules.json 残留空壳键。 */
function cleanRules(rules: Rules): Rules {
  const projects: Record<string, string> = {};
  for (const [path, text] of Object.entries(rules.projects)) {
    if (text.trim()) projects[path] = text;
  }
  return { global: rules.global, projects };
}

/** 按内容而非对象键序比较两份规则，避免删掉再输回同一路径后永久误报 dirty。 */
function sameRules(a?: Rules, b?: Rules): boolean {
  if (!a || !b) return a === b;
  const left = cleanRules(a);
  const right = cleanRules(b);
  if (left.global !== right.global) return false;
  const leftKeys = Object.keys(left.projects);
  const rightKeys = Object.keys(right.projects);
  if (leftKeys.length !== rightKeys.length) return false;
  return leftKeys.every(key => left.projects[key] === right.projects[key]);
}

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
    invoke<Record<string, FileState>>("shared_rules_status")
      .then(result => {
        if (active) setStates(result ?? {});
      })
      .catch(() => {
        if (active) setStates({});
      });
    return () => {
      active = false;
    };
  }, [previous, workspaces, check]);

  useEffect(() => {
    let active = true;
    invoke<Rules>("shared_rules_load")
      .then(data => {
        if (!active) return;
        setPrevious(data);
        setDraft(data);
        setScope("");
        setError(undefined);
        setSaved(false);
      })
      .catch(reason => {
        if (active) setError(reason);
      })
      .finally(() => {
        if (active) setBusy(false);
      });
    return () => {
      active = false;
    };
  }, [revision]);

  const paths = new Set(workspaces.flatMap(workspace => workspace.dirs.map(dir => dir.path)));
  const registered = paths.has(scope);
  for (const path of Object.keys(previous?.projects ?? {})) paths.add(path);
  for (const path of Object.keys(draft?.projects ?? {})) paths.add(path);
  if (scope) paths.add(scope);
  const dirty = !sameRules(previous, draft);

  function edit(text: string) {
    if (!draft) return;
    setSaved(false);
    const projects = { ...draft.projects };
    if (scope && text.trim()) projects[scope] = text;
    else if (scope) delete projects[scope];
    setDraft({ global: scope ? draft.global : text, projects });
  }

  function pickFolder() {
    void open({ directory: true })
      .then(path => {
        if (typeof path === "string" && path) setScope(path);
      })
      .catch(setError);
  }

  async function save() {
    if (!previous || !draft) return;
    const next = cleanRules(draft);
    setBusy(true);
    try {
      await invoke("shared_rules_save", { previous, next });
      setPrevious(next);
      setDraft(next);
      if (!registered && !next.projects[scope]) setScope("");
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
          <div style={{ display: "flex", alignItems: "center", gap: 8, minWidth: 0 }}>
            <select
              className="ns-input"
              aria-label={labels.scope}
              value={scope}
              aria-disabled={busy || undefined}
              onChange={event => {
                if (busy) return;
                setScope(event.target.value);
              }}
            >
              <option value="">{labels.global}</option>
              {[...paths].map(path => <option key={path} value={path}>{path}</option>)}
            </select>
            {/* 独立按钮触发目录选择，避免放进 select 选项后用键盘上下键切换时误弹系统文件夹对话框。 */}
            <button type="button" className="sbtn" {...busyProps(busy, pickFolder)}>{labels.pick}</button>
          </div>
          <textarea
            aria-label={labels.title}
            rows={4}
            disabled={!draft}
            readOnly={busy}
            value={(scope ? draft?.projects[scope] : draft?.global) ?? ""}
            onChange={event => edit(event.target.value)}
            style={{
              resize: "vertical",
              minWidth: 0,
              boxSizing: "border-box",
              padding: "var(--sp-8) var(--sp-10)",
              font: "inherit",
              color: "var(--cc-text)",
              background: "var(--cc-panel-raised)",
              border: "var(--hairline) solid var(--cc-border)",
              borderRadius: "var(--radius-md)",
            }}
          />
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
