import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { busyProps } from "../../busyButton";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { pathKey } from "../../paths";
import { useWorkspaces } from "../../workspaces";
import { Dropdown } from "../menu";
import { InfoTip } from "./InfoTip";
import { SettingsError } from "./widgets";
import { Icon } from "../../icons/Icon";
import { icChevronDown, icFolder, icGlobe, icRefresh } from "../../icons/glyphs";

export type DirtyGuardHandle = { isDirty: () => boolean; hold?: () => void };
export type RegisterDirtyGuard = (id: string, guard: DirtyGuardHandle) => () => void;

type Rules = { global: string; projects: Record<string, string> };
type FileState = "current" | "pending" | "edited" | "unknown";

// 菜单里的「选择文件夹…」哨兵值：含空字符，不会与真实路径冲突。
const PICK_SCOPE = "\0pick";

function folderName(path: string): string {
  const parts = path.split(/[\\/]+/).filter(Boolean);
  return parts.at(-1) ?? path;
}

export function SharedRules({ registerDirtyGuard }: { registerDirtyGuard?: RegisterDirtyGuard } = {}) {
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
  const [filesOpen, setFilesOpen] = useState(false);
  const editorRef = useRef<HTMLTextAreaElement>(null);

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

  // 文件夹选择器可能返回不同盘符大小写或斜杠。沿用已存的键，避免保存出第二份规则。
  const rulePaths = new Set([...Object.keys(previous?.projects ?? {}), ...Object.keys(draft?.projects ?? {})]);
  const byPath = new Map([...rulePaths].map(path => [pathKey(path), path]));
  const rulePath = (path: string) => rulePaths.has(path) ? path : byPath.get(pathKey(path)) ?? path;
  const paths = new Set(workspaces.flatMap(workspace => workspace.dirs.map(dir => rulePath(dir.path))));
  const registered = paths.has(scope);
  for (const path of rulePaths) paths.add(path);
  if (scope) paths.add(scope);
  // 删掉再输回同一路径会改变键的顺序，草稿内容一致时不应提示用户放弃修改。
  const dirty = !!previous && !!draft && (
    previous.global !== draft.global ||
    Object.keys(previous.projects).length !== Object.keys(draft.projects).length ||
    Object.entries(previous.projects).some(([path, text]) => draft.projects[path] !== text)
  );
  const dirtyRef = useRef(dirty);
  dirtyRef.current = dirty;
  useEffect(() => {
    if (!registerDirtyGuard) return;
    return registerDirtyGuard("shared-rules", {
      isDirty: () => dirtyRef.current,
      hold: () => editorRef.current?.focus(),
    });
  }, [registerDirtyGuard]);
  const isScopeDirty = (target: string) => {
    if (!previous || !draft) return false;
    return target === ""
      ? previous.global !== draft.global
      : (previous.projects[target] ?? "") !== (draft.projects[target] ?? "");
  };
  const unsavedLabel = t.settings.unsaved;

  function edit(text: string) {
    if (!draft) return;
    setSaved(false);
    const projects = { ...draft.projects };
    if (scope && text) projects[scope] = text;
    else if (scope) delete projects[scope];
    setDraft({ global: scope ? draft.global : text, projects });
  }

  function changeScope(value: string) {
    if (busy) return;
    if (value !== PICK_SCOPE) return setScope(value);
    void open({ directory: true }).then(path => {
      if (typeof path === "string" && path) setScope(rulePath(path));
    }).catch(setError);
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

  const scopeOptions = [
    {
      value: "",
      label: labels.global,
      sub: isScopeDirty("") ? `● ${unsavedLabel}` : undefined,
      icon: <Icon glyph={icGlobe} size={14} />,
      section: 0,
    },
    ...[...paths].map(path => {
      const changed = isScopeDirty(path);
      return {
        value: path,
        label: folderName(path),
        sub: changed ? `● ${unsavedLabel} · ${path}` : path,
        icon: <Icon glyph={icFolder} size={14} />,
        section: 1,
      };
    }),
    { value: PICK_SCOPE, label: labels.pick, section: 2 },
  ];

  return <>
    <div className="sec-caption">{labels.title}</div>
    <div className="row-card sr-card">
      <div className="row sr-scope-row">
        <div className="row-text">
          <div className="row-label">
            {labels.scope}
            <InfoTip tip={labels.hint} />
          </div>
          {scope && <div className="row-desc sr-scope-path" data-tip={scope}>{scope}</div>}
        </div>
        <Dropdown
          label={labels.scope}
          value={scope}
          busy={busy}
          options={scopeOptions}
          onChange={changeScope}
        />
      </div>

      <div className="row row-col sr-editor-row">
        <textarea
          ref={editorRef}
          className="ns-input sr-textarea"
          aria-label={labels.title}
          placeholder={labels.placeholder}
          rows={5}
          disabled={!draft}
          readOnly={busy}
          value={(scope ? draft?.projects[scope] : draft?.global) ?? ""}
          onChange={event => edit(event.target.value)}
        />
        <SettingsError
          preformatted
          error={error != null ? formatBackendError(error, t.locale) : null}
          onDismiss={() => setError(undefined)}
        />
        <div className="sr-actions">
          <span role="status" className="settings-saved">{saved ? labels.saved : ""}</span>
          <div className="sr-actions-right">
            {error != null && (
              <button
                type="button"
                className="sbtn"
                {...busyProps(busy, () => { setBusy(true); setRevision(value => value + 1); })}
              >
                {dirty ? labels.reset : labels.reload}
              </button>
            )}
            <button className="sbtn btn-primary" type="button" disabled={!dirty} {...busyProps(busy, save)}>
              {labels.save}
            </button>
          </div>
        </div>
      </div>

      {workspaces.length > 0 && <>
        <button
          type="button"
          className="row sr-disclosure"
          aria-expanded={filesOpen}
          onClick={() => setFilesOpen(value => !value)}
        >
          <span className="row-text">
            <span className="row-label">{labels.files}</span>
          </span>
          <span className="sr-disclosure-meta">
            <span className="sr-count">{workspaces.length}</span>
            <Icon glyph={icChevronDown} size={14} className={"sr-chev" + (filesOpen ? " is-open" : "")} />
          </span>
        </button>
        {filesOpen && (
          <div className="sr-files-panel">
            {workspaces.map(workspace => {
              const st = states[workspace.hub] ?? "unknown";
              return (
                <div className="sr-file-row" key={workspace.hub}>
                  <span className="sr-file-name" data-tip={workspace.hub}>{workspace.name}</span>
                  <span className={`sr-file-state is-${st}`}>
                    <span className="sr-state-dot" aria-hidden="true" />
                    {labels[st]}
                  </span>
                </div>
              );
            })}
            <div className="sr-files-foot">
              <button type="button" className="sbtn sr-btn-sm" onClick={() => setCheck(value => value + 1)}>
                <Icon glyph={icRefresh} size={12} />
                <span>{labels.check}</span>
              </button>
            </div>
          </div>
        )}
      </>}
    </div>
  </>;
}
