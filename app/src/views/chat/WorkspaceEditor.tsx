// 新建 / 编辑虚拟工作区（任务 20261205-virtual-workspace）：名字 + 一个或多个文件夹。
// 文件夹「一项一块」：灰底圆角块、行尾明确的移除钮、底部整条「添加文件夹」（taste I18：要经常改的
// 结构化条目，每项要有边界、操作要看得见）。保存只改登记，从不动磁盘上的文件夹。
import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { open } from "@tauri-apps/plugin-dialog";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { folderName, pathKey, tildePath } from "../../paths";
import { AppModal } from "../AppModal";
import { remoteUi } from "../../remoteMode";
import { useRemotePhone } from "./useMediaQuery";
import { DirBrowseSheet } from "./NewSessionPhone";
import { Icon } from "../../icons/Icon";
import { icFolder } from "../../icons/glyphs";
import { icFolderPlus } from "../../icons/glyphs.chat";
import {
  closeWorkspaceEditor,
  createWorkspace,
  refreshWorkspaces,
  updateWorkspace,
  useWorkspaceEditor,
  useWorkspaces,
  type EditorRequest,
} from "../../workspaces";

type Row = { path: string; missing: boolean };

/** 逐级浏览的起点：最后加的那个文件夹的上一级（多个仓库通常放在一起），没有就从磁盘列表开始。 */
function browseStart(rows: readonly Row[]): string {
  const last = rows[rows.length - 1]?.path.replace(/[\\/]+$/, "") ?? "";
  const cut = Math.max(last.lastIndexOf("/"), last.lastIndexOf("\\"));
  return cut > 0 ? last.slice(0, cut) : "";
}

function WorkspaceEditor({ req }: { req: EditorRequest }) {
  const t = useT();
  const isPhone = useRemotePhone();
  const workspaces = useWorkspaces();
  const editing = req.hub ? workspaces.find((ws) => pathKey(ws.hub) === pathKey(req.hub!)) ?? null : null;
  const [name, setName] = useState(editing?.name ?? "");
  const [rows, setRows] = useState<Row[]>(() => editing?.dirs.map((d) => ({ path: d.path, missing: !d.exists })) ?? []);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // 名册晚于弹窗到（窗口刚开就点了编辑）：到了再填一次，用户还没动过才填。
  const [seeded, setSeeded] = useState(!!editing || !req.hub);
  useEffect(() => {
    if (seeded || !editing) return;
    setName(editing.name);
    setRows(editing.dirs.map((d) => ({ path: d.path, missing: !d.exists })));
    setSeeded(true);
  }, [editing, seeded]);
  // 名册里的「在不在」可能是很久以前拉的：打开时重拉一次，到了只更新已有行的标记，不动用户的增删。
  useEffect(() => { if (req.hub) void refreshWorkspaces(); }, [req.hub]);
  useEffect(() => {
    if (!editing) return;
    const exists = new Map(editing.dirs.map((d) => [pathKey(d.path), d.exists]));
    setRows((prev) => prev.map((r) => {
      const known = exists.get(pathKey(r.path));
      return known === undefined || known === !r.missing ? r : { ...r, missing: !known };
    }));
  }, [editing]);

  // 手机弹不出系统目录框：用新建会话页同一个逐级浏览面板，选一个加一个（2026-12-06 用户在手机上找不到新建）。
  const [browsing, setBrowsing] = useState(false);
  const addFolders = async () => {
    if (remoteUi()) { setBrowsing(true); return; }
    const picked = await open({ directory: true, multiple: true }).catch(() => null);
    addPaths(Array.isArray(picked) ? picked : typeof picked === "string" ? [picked] : []);
  };
  const addPaths = (list: readonly string[]) => {
    if (list.length === 0) return;
    setRows((prev) => {
      const seen = new Set(prev.map((r) => pathKey(r.path)));
      const next = [...prev];
      for (const path of list) {
        if (seen.has(pathKey(path))) continue;
        seen.add(pathKey(path));
        next.push({ path, missing: false });
      }
      return next;
    });
    // 新建时名字还空着：拿第一个文件夹名先填上，用户可以再改。
    if (!name.trim()) setName(folderName(list[0]));
    setError(null);
  };
  const remove = (path: string) => setRows((prev) => prev.filter((r) => r.path !== path));
  const ready = !!name.trim() && rows.length > 0;
  const save = async () => {
    // 保存中不用 disabled：按钮正拿着焦点，disabled 会把焦点踢到 body（同 IdentityDialog）。
    if (saving || !ready) return;
    setSaving(true);
    setError(null);
    try {
      const dirs = rows.map((r) => r.path);
      const ws = req.hub ? await updateWorkspace(req.hub, name, dirs) : await createWorkspace(name, dirs);
      closeWorkspaceEditor();
      req.onSaved?.(ws);
    } catch (e) {
      setError(formatBackendError(e, t.locale));
      setSaving(false);
    }
  };
  const title = req.hub ? t.chat.wsEditorEditTitle : t.chat.wsEditorNewTitle;
  const close = () => { if (!saving) closeWorkspaceEditor(); };
  return (
    <>
    <AppModal label={title} className="ws-editor" onClose={close}>
      <div className="chat-modal-title">{title}</div>
      <label className="ns-field">
        <span className="ns-label">{t.chat.wsEditorName}</span>
        <input
          className="ns-input"
          value={name}
          autoFocus={!isPhone}
          maxLength={60}
          placeholder={t.chat.wsEditorNamePlaceholder}
          data-testid="ws-editor-name"
          onChange={(e) => setName(e.target.value)}
          onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) { e.preventDefault(); void save(); } }}
        />
      </label>
      <div className="ns-field">
        <span className="ns-label">{t.chat.wsEditorFolders}</span>
        <div className="ws-editor-list">
          {rows.map((row) => (
            <div key={row.path} className={"ws-editor-row" + (row.missing ? " is-missing" : "")}>
              <Icon glyph={icFolder} size={16} className="ws-editor-icon" />
              <div className="ws-editor-text">
                <span className="ws-editor-name">{folderName(row.path)}</span>
                <span className="ws-editor-path path-tail" data-tip={row.path}>
                  {row.missing ? t.chat.wsEditorMissing : <bdi>{tildePath(row.path)}</bdi>}
                </span>
              </div>
              <button
                type="button"
                className="ws-editor-remove"
                aria-label={t.chat.wsEditorRemoveFolder(folderName(row.path))}
                data-tip={t.chat.wsEditorRemoveFolder(folderName(row.path))}
                onClick={() => remove(row.path)}
              >
                <span aria-hidden="true">−</span>
              </button>
            </div>
          ))}
          <button type="button" className="ws-editor-add" data-testid="ws-editor-add" onClick={() => void addFolders()}>
            <Icon glyph={icFolderPlus} size={16} />
            <span>{t.chat.wsEditorAddFolder}</span>
          </button>
        </div>
      </div>
      {/* 移除是这里唯一可能让人担心的动作：后果只在编辑时、真有文件夹可移除时说一句。 */}
      {req.hub && <div className="scm-discard-repo">{t.chat.wsEditorRemoveNote}</div>}
      {error && <div className="scm-error" role="alert">{error}</div>}
      <div className="chat-modal-actions">
        <button type="button" className="ns-btn" aria-disabled={saving || undefined} onClick={close}>{t.newSession.cancel}</button>
        <button type="button" className="ns-btn btn-primary" data-testid="ws-editor-save" aria-disabled={saving || !ready || undefined} onClick={() => void save()}>
          {saving ? t.chat.wsEditorSaving : req.hub ? t.chat.wsEditorSave : t.chat.wsEditorCreate}
        </button>
      </div>
    </AppModal>
    {/* 挂到 body：AppModal 同样 portal 到 body 并给兄弟节点（含 #root）加 inert，不 portal 的话手机目录面板会被锁成不可点。 */}
    {browsing && createPortal(
      <DirBrowseSheet aboveModal start={browseStart(rows)} onPick={(dir) => addPaths([dir])} onClose={() => setBrowsing(false)} />,
      document.body,
    )}
    </>
  );
}

/** 窗口里唯一的弹窗宿主：openWorkspaceEditor 从哪里叫都由它渲染。 */
export function WorkspaceEditorHost() {
  const req = useWorkspaceEditor();
  // key：换了要编辑的工作区就整个重建，不沿用上一个的草稿。
  return req ? <WorkspaceEditor key={req.hub ?? "new"} req={req} /> : null;
}
