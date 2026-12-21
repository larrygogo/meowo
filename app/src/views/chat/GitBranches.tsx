import { useEffect, useState } from "react";
import { gitBranches, gitBranchAction, type BranchAction } from "../../api";
import type { GitBranchDto } from "../../generated/contracts/GitBranchDto";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { AppModal } from "../AppModal";
import { GitToolHeader, useGitList } from "./GitHistory";

type Request = { action: BranchAction; branch: GitBranchDto };

function BranchDialog({ cwd, request: { action, branch }, label, onClose, onDone }: {
  cwd: string; request: Request; label: string; onClose: () => void; onDone: () => void;
}) {
  const t = useT();
  const [name, setName] = useState(action === "rename" ? branch.name : action === "track" ? branch.name.slice(branch.name.indexOf("/") + 1) : "");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const naming = action === "create" || action === "track" || action === "rename";
  const blocked = busy || (naming && !name.trim());
  const hint = {
    create: t.chat.gitBranchCreatedHint, rename: "", switch: t.chat.gitBranchSwitchHint,
    track: t.chat.gitBranchSwitchHint, pull: t.chat.gitBranchPullHint, delete: t.chat.gitBranchDeleteHint,
  }[action];
  const close = () => { if (!busy) onClose(); };
  const submit = async () => {
    if (blocked) return;
    setBusy(true);
    setError("");
    try {
      await gitBranchAction(cwd, action, branch.name, name);
      onDone();
    } catch (e) {
      setBusy(false);
      setError(formatBackendError(e, t.locale));
    }
  };
  return (
    <AppModal label={label} onClose={close}>
      <div className="chat-modal-title">{label}</div>
      <div className="workspace-path">{cwd}</div>
      <div className="workspace-path">{branch.name}{action === "pull" && " ← " + branch.upstream}</div>
      {hint && <div className="scm-discard-note">{hint}</div>}
      {naming && <label className="ns-field">
        <span className="ns-label">{t.chat.gitBranchName}</span>
        <input className="ns-input" autoFocus value={name} readOnly={busy} onChange={(e) => setName(e.target.value)}
          onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) void submit(); }} />
      </label>}
      {error && <div role="alert" className="scm-empty is-error">{error}</div>}
      <div className="chat-modal-actions">
        <button type="button" className="ns-btn" autoFocus={!naming} aria-disabled={busy || undefined} onClick={close}>{t.newSession.cancel}</button>
        <button type="button" className={action === "delete" ? "ns-btn is-danger" : "ns-btn btn-primary"}
          aria-busy={busy} aria-disabled={blocked || undefined} onClick={() => void submit()}>{busy && action === "pull" ? t.forge.pulling : label}</button>
      </div>
    </AppModal>
  );
}

export function GitBranches({ cwd, onClose, onChanged }: { cwd: string; onClose: () => void; onChanged: () => void }) {
  const t = useT();
  const [branches, setBranches] = useState<GitBranchDto[] | null>(null);
  const list = useGitList(branches, (branch) => branch.name, t.chat.gitBranchSearch);
  const [request, setRequest] = useState<Request | null>(null);
  const [revision, setRevision] = useState(0);
  const [error, setError] = useState("");
  const [done, setDone] = useState(false);
  const labels = {
    create: t.chat.gitBranchCreate, rename: t.chat.filesRename, switch: t.chat.gitBranchSwitch,
    track: t.chat.gitBranchTrack, pull: t.chat.gitBranchPull, delete: t.chat.gitBranchDelete,
  };
  useEffect(() => {
    let current = true;
    setError("");
    setBranches(null);
    gitBranches(cwd).then(
      (items) => { if (current) setBranches([...items].sort((a, b) => Number(b.current) - Number(a.current))); },
      (e) => { if (current) setError(formatBackendError(e, t.locale)); },
    );
    return () => { current = false; };
  }, [cwd, revision, t.locale]);
  const refresh = () => setRevision((r) => r + 1);
  const group = (remote: boolean) => {
    const rows = list.rows?.filter((b) => b.remote === remote);
    if (!rows?.length) return null;
    return (
      <section>
        <div className="scm-section-title">{remote ? t.chat.gitBranchRemote : t.chat.gitBranchLocal}</div>
        {rows.map((branch) => {
          const button = (action: BranchAction) => (
            <button type="button" className="chat-user-action" onClick={() => { setDone(false); setRequest({ branch, action }); }}>{labels[action]}</button>
          );
          return (
            <div key={branch.name} className="workspace-branch">
              <div className="workspace-path">{branch.name}</div>
              {branch.current && <span>{t.chat.gitBranchCurrent}</span>}
              {branch.occupied && <span>{t.chat.gitBranchOther}</span>}
              {branch.upstream && <span className="workspace-path">↑ {branch.upstream}</span>}
              <div className="workspace-actions">
                {remote ? button("track") : <>
                  {branch.current && branch.upstream && button("pull")}
                  {!branch.current && !branch.occupied && button("switch")}
                  {button("create")}
                  {!branch.occupied && button("rename")}
                  {!branch.occupied && !branch.current && button("delete")}
                </>}
              </div>
            </div>
          );
        })}
      </section>
    );
  };
  return (
    <div className="workspace-panel">
      <GitToolHeader title={t.chat.gitBranches} onBack={onClose} refresh={refresh} />
      {list.searchBox}
      <div className="workspace-list">
        {done && <div role="status" className="scm-empty">{t.chat.gitBranchDone}</div>}
        {error ? <div role="alert" className="scm-empty is-error">{error}</div> : !branches?.length &&
          <div className="scm-empty">{branches ? t.chat.gitBranchNone : t.chat.gitLoading}</div>}
        {group(false)}
        {group(true)}
        {list.footer}
      </div>
      {request && <BranchDialog cwd={cwd} request={request} label={labels[request.action]} onClose={() => setRequest(null)}
        onDone={() => { setRequest(null); setDone(true); refresh(); onChanged(); }} />}
    </div>
  );
}
