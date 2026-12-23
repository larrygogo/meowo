import { useEffect, useState, type ReactNode } from "react";
import { gitBranches, gitBranchAction, type BranchAction } from "../../api";
import type { GitBranchDto } from "../../generated/contracts/GitBranchDto";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { AppModal } from "../AppModal";
import { ContextMenu, type ContextMenuItem } from "../ContextMenu";
import { folderName } from "../../paths";
import { Icon } from "../../icons/Icon";
import { icCheck, icChevronDown, icDownload, icMore, icPencil, icPlus, icTrash } from "../../icons/glyphs";
import { icChevronRight, icGitBranch } from "../../icons/glyphs.chat";
import { moveAmongRows } from "./listKeys";
import { GitMore, GitSearch, GitToolHeader } from "./GitToolPanel";

type Request = { action: BranchAction; branch: GitBranchDto };

function BranchDialog({ cwd, request: { action, branch }, label, onClose, onDone }: {
  cwd: string; request: Request; label: string; onClose: () => void; onDone: (name: string) => void;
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
      onDone(naming ? name : branch.name);
    } catch (e) {
      setBusy(false);
      setError(formatBackendError(e, t.locale));
    }
  };
  return (
    <AppModal label={label} onClose={close}>
      <div className="chat-modal-title">{label}</div>
      <div className="git-dialog-target">
        <div data-tip={cwd}>{folderName(cwd)}</div>
        <div className="workspace-path"><Icon glyph={icGitBranch} size={14} />{branch.name}</div>
        {action === "pull" && <div className="workspace-path">{t.chat.gitUpstream} · {branch.upstream}</div>}
      </div>
      {hint && <div className={action === "delete" ? "scm-discard-note" : "git-dialog-hint"}>{hint}</div>}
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

type BranchMenu = { branch: GitBranchDto; x: number; y: number };
type PickAction = (action: BranchAction, branch: GitBranchDto) => void;

function BranchRow({ branch, pick, menu, setMenu }: {
  branch: GitBranchDto; pick: PickAction; menu: BranchMenu | null; setMenu: (menu: BranchMenu) => void;
}) {
  const t = useT();
  const { current, occupied, upstream, name, remote } = branch;
  const active = menu?.branch === branch;
  return (
    <div role="group" aria-label={name} className={"git-branch-row" + (current ? " is-current" : "") + (active ? " is-active" : "")}
      onContextMenu={(event) => {
        if (remote) return;
        event.preventDefault();
        setMenu({ branch, x: event.clientX, y: event.clientY });
      }}>
      <Icon glyph={current ? icCheck : icGitBranch} size={14} />
      <div className="git-branch-info">
        <div className="git-branch-title">
          <span data-tip={name}>{name}</span>
          {current && <span className="git-active-label">{t.chat.gitBranchCurrent}</span>}
        </div>
        {upstream && <span className="git-upstream" data-tip={t.chat.gitUpstream + " · " + upstream}>{upstream}</span>}
      </div>
      {occupied && <span className="git-busy-label" data-tip={t.chat.gitBranchOther}>{t.chat.gitBranchOccupied}</span>}
      {current && upstream && <button type="button" className="git-tool-action git-secondary" onClick={() => pick("pull", branch)}>
        <Icon glyph={icDownload} size={14} />{t.chat.gitBranchPull}
      </button>}
      {!occupied && !current && <button type="button" className="git-tool-action git-switch" onClick={() => pick(remote ? "track" : "switch", branch)}>
        {remote ? t.chat.gitBranchTrack : t.chat.gitBranchSwitch}
      </button>}
      {!remote && <button type="button" className="scm-icon-btn" aria-label={name + " · " + t.chat.gitBranchMore}
        aria-haspopup="menu" aria-expanded={active} data-tip={t.chat.gitBranchMore}
        onClick={(event) => {
          const { left, bottom } = event.currentTarget.getBoundingClientRect();
          setMenu({ branch, x: left, y: bottom });
        }}><Icon glyph={icMore} size={16} /></button>}
    </div>
  );
}

function BranchGroup({ rows, remote, filtering, renderRow }: {
  rows: GitBranchDto[]; remote: boolean; filtering: boolean; renderRow: (branch: GitBranchDto) => ReactNode;
}) {
  const t = useT();
  const [collapsed, setCollapsed] = useState(false);
  const [limit, setLimit] = useState(120);
  if (!rows.length) return null;
  const open = filtering || !collapsed;
  const title = remote ? t.chat.gitBranchRemote : t.chat.gitBranchLocal;
  return (
    <section className="git-branch-group">
      <div className="scm-group-head">
        <button type="button" className="scm-group-toggle" aria-expanded={open} aria-disabled={filtering || undefined}
          onClick={() => { if (!filtering) setCollapsed(!collapsed); }}>
          <Icon glyph={open ? icChevronDown : icChevronRight} size={12} />
          <span>{title}</span><span className="scm-count">{rows.length}</span>
        </button>
      </div>
      {open && rows.slice(0, limit).map(renderRow)}
      {open && rows.length > limit && <GitMore onClick={() => setLimit((n) => n + 120)} />}
    </section>
  );
}

export function GitBranches({ cwd, onClose, onChanged }: { cwd: string; onClose: () => void; onChanged: () => void }) {
  const t = useT();
  const [branches, setBranches] = useState<GitBranchDto[] | null>(null);
  const [search, setSearch] = useState("");
  const [menu, setMenu] = useState<BranchMenu | null>(null);
  const [request, setRequest] = useState<Request | null>(null);
  const [revision, setRevision] = useState(0);
  const [error, setError] = useState("");
  const [done, setDone] = useState("");
  const [loading, setLoading] = useState(true);
  const labels = {
    create: t.chat.gitBranchCreate, rename: t.chat.filesRename, switch: t.chat.gitBranchSwitch,
    track: t.chat.gitBranchTrack, pull: t.chat.gitBranchPull, delete: t.chat.gitBranchDelete,
  };
  useEffect(() => {
    let current = true;
    setError("");
    setLoading(true);
    setBranches(null);
    gitBranches(cwd).then(
      (items) => { if (current) setBranches(items); },
      (e) => { if (current) setError(formatBackendError(e, t.locale)); },
    ).finally(() => { if (current) setLoading(false); });
    return () => { current = false; };
  }, [cwd, revision, t.locale]);
  const refresh = () => setRevision((r) => r + 1);
  const pick: PickAction = (action, branch) => {
    setDone("");
    setRequest({ branch, action });
  };
  const menuItems = (branch: GitBranchDto): (ContextMenuItem | "sep")[] => {
    const items: (ContextMenuItem | "sep")[] = [
      { key: "create", label: t.chat.gitBranchFrom, icon: <Icon glyph={icPlus} size={14} />, onSelect: () => pick("create", branch) },
    ];
    if (!branch.occupied) {
      items.push({ key: "rename", label: labels.rename, icon: <Icon glyph={icPencil} size={14} />, onSelect: () => pick("rename", branch) });
      if (!branch.current) items.push("sep", {
        key: "delete", label: labels.delete, icon: <Icon glyph={icTrash} size={14} />, onSelect: () => pick("delete", branch),
      });
    }
    return items;
  };
  const current = branches?.find((branch) => branch.current);
  const needle = search.trim().toLowerCase();
  const matches = (branches ?? []).filter((branch) => branch.name.toLowerCase().includes(needle));
  const renderRow = (branch: GitBranchDto) => <BranchRow key={branch.name} branch={branch} pick={pick} menu={menu} setMenu={setMenu} />;
  return (
    <div className="git-panel">
      <GitToolHeader title={t.chat.gitBranches} context={folderName(cwd)} onBack={onClose} refresh={refresh} busy={loading} />
      {!!branches?.length && <GitSearch label={t.chat.gitBranchSearch} value={search} onChange={setSearch}>
        {current && <button type="button" className="git-tool-action git-secondary" onClick={() => pick("create", current)}
          aria-label={labels.create} data-tip={labels.create + " · " + current.name}>
          <Icon glyph={icPlus} size={14} /><span>{labels.create}</span>
        </button>}
      </GitSearch>}
      {done && <div role="status" className="git-branch-done"><Icon glyph={icCheck} size={14} /><span data-tip={done}>{done}</span></div>}
      <div className="git-tool-list" aria-busy={loading}
        onKeyDown={(e) => moveAmongRows(e, ".scm-group-toggle, .git-branch-row > button:first-of-type")}>
        {error && <div role="alert" className="scm-empty is-error">{error}</div>}
        {loading && <div role="status" className="scm-empty">{t.chat.gitLoading}</div>}
        {!loading && !error && !matches.length && <div className="scm-empty is-clean">{needle ? t.chat.gitBranchSearchEmpty : t.chat.gitBranchNone}</div>}
        {current && matches.includes(current) && renderRow(current)}
        <BranchGroup rows={matches.filter((b) => !b.remote && !b.current)} remote={false} filtering={!!needle} renderRow={renderRow} />
        <BranchGroup rows={matches.filter((b) => b.remote)} remote filtering={!!needle} renderRow={renderRow} />
      </div>
      {menu && <ContextMenu x={menu.x} y={menu.y} items={menuItems(menu.branch)} onClose={() => setMenu(null)} />}
      {request && <BranchDialog cwd={cwd} request={request} label={labels[request.action]} onClose={() => setRequest(null)}
        onDone={(name) => {
          setDone(t.chat.gitBranchDone[request.action] + " " + name);
          setRequest(null);
          setSearch("");
          refresh();
          onChanged();
        }} />}
    </div>
  );
}
