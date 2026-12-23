import { useState } from "react";
import { openPathWith, revealPathInFileManager, workspaceEntry, type WorkspaceAction } from "../../api";
import { busyProps } from "../../busyButton";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { normalizePath } from "../../paths";
import type { Dict } from "../../i18n/zh";
import { Icon } from "../../icons/Icon";
import { icClock, icFilePlus, icFileText, icFolderPlus } from "../../icons/glyphs.chat";
import { icExternal, icFolder, icFolderOpen, icPencil, icTrash } from "../../icons/glyphs";
import { AppModal } from "../AppModal";
import { fileKindIcon } from "./FileCard";
import { extKeyOf, joinAbsPath, type PathMenuItem } from "./pathMenu";
import "./workspaceTools.css";

export type EntryRequest = { action: WorkspaceAction; rel: string; isDir: boolean };
export type HistoryRequest = { path: string; blame: boolean };

/** 对话里的链接文字可能隐藏扩展名。先显示实际文件，再由用户明确交给系统打开。 */
export function WorkspaceSelection({ cwd, rel, isDir = false, unavailable = false }: {
  cwd: string; rel: string; isDir?: boolean; unavailable?: boolean;
}) {
  const t = useT();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const slash = rel.lastIndexOf("/");
  const name = rel.slice(slash + 1);
  const parent = normalizePath(slash < 0 ? cwd : joinAbsPath(cwd, rel.slice(0, slash)));
  const run = !isDir && extKeyOf(rel) === "exe";
  const act = async (show: boolean) => {
    setError("");
    setBusy(true);
    try {
      if (show) await revealPathInFileManager(cwd, rel);
      else await openPathWith(cwd, rel, "default");
    } catch (e) {
      setError(formatBackendError(e, t.locale));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="workspace-selection">
      <div className="workspace-selection-info" role="status">
        <Icon glyph={isDir ? icFolder : fileKindIcon(name)} size={20} />
        <strong dir="ltr">{name}</strong>
        <span dir="ltr">{parent}</span>
        {unavailable && <span>{t.chat.previewUnavailable}</span>}
      </div>
      <div className="workspace-selection-actions">
        <button type="button" className="ns-btn" {...busyProps(busy, () => void act(false))}>
          <Icon glyph={icExternal} size={14} />{run ? t.chat.fileRun : t.chat.fileOpen}
        </button>
        <button type="button" className="ns-btn" {...busyProps(busy, () => void act(true))}>
          <Icon glyph={icFolderOpen} size={14} />{t.chat.fileReveal}
        </button>
      </div>
      {error && <div role="alert">{error}</div>}
    </div>
  );
}

export function workspaceMenu(t: Dict, { rel, isDir }: { rel: string; isDir: boolean },
  request: (entry: EntryRequest) => void, history: (request: HistoryRequest) => void): (PathMenuItem | "sep")[] {
  const change = (action: WorkspaceAction) => () => request({ action, rel, isDir });
  return [
    ...(isDir ? [
      { key: "file", label: t.chat.filesNewFile, icon: <Icon glyph={icFilePlus} size={14} />, onSelect: change("file") },
      { key: "folder", label: t.chat.filesNewFolder, icon: <Icon glyph={icFolderPlus} size={14} />, onSelect: change("folder") },
    ] : [
      { key: "history", label: t.chat.gitFileHistory, icon: <Icon glyph={icClock} size={14} />, onSelect: () => history({ path: rel, blame: false }) },
      { key: "blame", label: t.chat.gitBlame, icon: <Icon glyph={icFileText} size={14} />, onSelect: () => history({ path: rel, blame: true }) },
    ]),
    { key: "rename", label: t.chat.filesRename, icon: <Icon glyph={icPencil} size={14} />, onSelect: change("rename") },
    { key: "trash", label: t.chat.filesTrash, icon: <Icon glyph={icTrash} size={14} />, onSelect: change("trash") },
    "sep",
  ];
}

export function EntryDialog({ cwd, request: { action, rel, isDir }, onClose, onDone }: {
  cwd: string; request: EntryRequest; onClose: () => void; onDone: (name: string) => void;
}) {
  const t = useT();
  const [name, setName] = useState(action === "rename" ? rel.split("/").pop() ?? "" : "");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const label = { file: t.chat.filesNewFile, folder: t.chat.filesNewFolder, rename: t.chat.filesRename, trash: t.chat.filesTrash }[action];
  const trash = action === "trash";
  const blocked = busy || (!trash && !name.trim());
  const close = () => { if (!busy) onClose(); };
  const submit = async () => {
    if (blocked) return;
    setBusy(true);
    setError("");
    try {
      await workspaceEntry(cwd, action, rel, name);
      onDone(name);
    } catch (e) {
      setError(formatBackendError(e, t.locale));
      setBusy(false);
    }
  };
  return (
    <AppModal label={label} onClose={close}>
      <div className="chat-modal-title">{label}</div>
      <div className="workspace-path">{rel || cwd}</div>
      {trash ? isDir && <div className="scm-discard-note">{t.chat.filesTrashHint}</div> : (
        <label className="ns-field">
          <span className="ns-label">{t.chat.filesName}</span>
          <input className="ns-input" autoFocus value={name} readOnly={busy} onChange={(e) => setName(e.target.value)}
            onFocus={(e) => e.target.select()} onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) void submit(); }} />
        </label>
      )}
      {error && <div role="alert" className="scm-empty is-error">{error}</div>}
      <div className="chat-modal-actions">
        <button type="button" className="ns-btn" autoFocus={trash} aria-disabled={busy || undefined} onClick={close}>{t.newSession.cancel}</button>
        <button type="button" className={trash ? "ns-btn is-danger" : "ns-btn btn-primary"} aria-disabled={blocked || undefined}
          onClick={() => void submit()}>{action === "file" || action === "folder" ? t.chat.filesCreate : label}</button>
      </div>
    </AppModal>
  );
}
