import { useEffect, useRef, useState } from "react";
import { itemCreate, itemSaveImage, type ItemAttachmentDto, type ItemDto } from "../../api";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { useDismissable } from "../../hooks/useDismissable";
import { folderName } from "../../paths";
import { base64OfBuffer } from "../../views/chat/drafts";
import { ImageRef } from "../../views/chat/Message";
import { pickFilesViaInput } from "../../views/chat/pickFiles";
import { prepareUploadQueued, UploadPrepareError } from "../../views/chat/prepareUpload";
import { remoteUi } from "../../remoteMode";
import { busyProps } from "../../busyButton";
import { Icon } from "../../icons/Icon";
import { icClose, icPlus } from "../../icons/glyphs";

export function ItemCreateModal({
  defaultWorkspace,
  workspaces,
  onCreated,
  onStartNow,
  onClose,
}: {
  defaultWorkspace: string | null;
  workspaces: readonly { value: string; label: string }[];
  onCreated: (item: ItemDto) => void;
  onStartNow: (item: ItemDto) => void;
  onClose: () => void;
}) {
  const t = useT();
  const dialogRef = useRef<HTMLDivElement | null>(null);
  const titleRef = useRef<HTMLInputElement | null>(null);
  useDismissable(dialogRef, { open: true, onClose, outsideEvent: "pointerdown" });

  const [workspaceCwd, setWorkspaceCwd] = useState(
    () => defaultWorkspace || workspaces[0]?.value || "",
  );
  const [title, setTitle] = useState("");
  const [note, setNote] = useState("");
  const [attachments, setAttachments] = useState<ItemAttachmentDto[]>([]);
  const [saving, setSaving] = useState(false);
  const [uploading, setUploading] = useState(0);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    titleRef.current?.focus();
  }, []);

  const uploadFiles = async (files: File[]) => {
    if (files.length === 0) return;
    setUploading((n) => n + 1);
    setError(null);
    const results = await Promise.allSettled(
      files.slice(0, 12).map(async (picked) => {
        const file = remoteUi() ? await prepareUploadQueued(picked) : picked;
        const b64 = base64OfBuffer(await file.arrayBuffer());
        return itemSaveImage(file.name || "screenshot.png", b64);
      }),
    );
    setUploading((n) => n - 1);
    const saved = results.flatMap((r) => (r.status === "fulfilled" ? [r.value] : []));
    const failed = results.find((r): r is PromiseRejectedResult => r.status === "rejected");
    if (failed) {
      setError(
        failed.reason instanceof UploadPrepareError
          ? t.chat.photoHeicUnsupported
          : formatBackendError(failed.reason, t.locale),
      );
    }
    if (saved.length > 0) {
      setAttachments((prev) => {
        const seen = new Set(prev.map((a) => a.path));
        return [...prev, ...saved.filter((a) => !seen.has(a.path))].slice(0, 12);
      });
    }
  };

  const pickImages = async () => {
    const files = await pickFilesViaInput("image/*");
    await uploadFiles(files);
  };

  const submit = async (startImmediately: boolean) => {
    if (saving || uploading > 0) return;
    const ws = workspaceCwd.trim();
    const cleanTitle = title.trim();
    if (!ws) {
      setError(formatBackendError("item/workspace_required", t.locale));
      return;
    }
    if (!cleanTitle) {
      setError(formatBackendError("item/title_empty", t.locale));
      titleRef.current?.focus();
      return;
    }
    setSaving(true);
    setError(null);
    try {
      const created = await itemCreate(ws, cleanTitle, note.trim() || null, attachments.length > 0 ? attachments : null);
      if (startImmediately) onStartNow(created);
      else onCreated(created);
      onClose();
    } catch (err) {
      setError(formatBackendError(err, t.locale));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="item-modal-backdrop" role="presentation">
      <div
        ref={dialogRef}
        className="item-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="item-create-title"
        data-testid="item-create-modal"
        onPaste={(e) => {
          const files = Array.from(e.clipboardData?.files ?? []).filter((f) => f.type.startsWith("image/"));
          if (files.length === 0) return;
          e.preventDefault();
          void uploadFiles(files);
        }}
      >
        <header className="item-modal-head">
          <h2 id="item-create-title">{t.items.createTitle}</h2>
          <button type="button" className="item-modal-close" aria-label={t.chat.close} onClick={onClose}>
            <Icon glyph={icClose} size={16} />
          </button>
        </header>
        <div className="item-modal-body">
          <label className="item-field">
            <span>{t.items.createWorkspace}</span>
            <select
              value={workspaceCwd}
              onChange={(e) => setWorkspaceCwd(e.target.value)}
              data-testid="item-create-workspace"
            >
              {workspaces.map((ws) => (
                <option key={ws.value} value={ws.value}>
                  {ws.label || folderName(ws.value) || ws.value}
                </option>
              ))}
              {workspaceCwd && !workspaces.some((w) => w.value === workspaceCwd) && (
                <option value={workspaceCwd}>{folderName(workspaceCwd) || workspaceCwd}</option>
              )}
            </select>
          </label>
          <label className="item-field">
            <span>{t.items.createTitleLabel}</span>
            <input
              ref={titleRef}
              type="text"
              value={title}
              placeholder={t.items.createTitlePlaceholder}
              onChange={(e) => setTitle(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey && (e.ctrlKey || e.metaKey)) {
                  e.preventDefault();
                  void submit(false);
                }
              }}
              data-testid="item-create-title-input"
            />
          </label>
          <label className="item-field">
            <span>{t.items.createNoteLabel}</span>
            <textarea
              rows={4}
              value={note}
              placeholder={t.items.createNotePlaceholder}
              onChange={(e) => setNote(e.target.value)}
              data-testid="item-create-note-input"
            />
          </label>
          <div className="item-field">
            <div className="item-field-head">
              <span>{t.items.createImages}</span>
              <button
                type="button"
                className="item-mini-btn"
                {...busyProps(uploading > 0, () => void pickImages())}
                data-testid="item-create-add-image"
              >
                <Icon glyph={icPlus} size={12} />
                <span>{t.items.createAddImage}</span>
              </button>
            </div>
            {attachments.length > 0 && (
              <div className="item-attach-grid">
                {attachments.map((att) => (
                  <div className="item-attach-thumb" key={att.path}>
                    <ImageRef path={att.path} />
                    <button
                      type="button"
                      className="item-attach-remove"
                      aria-label={t.chat.removeAttachment}
                      onClick={() => setAttachments((prev) => prev.filter((a) => a.path !== att.path))}
                    >
                      ×
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>
          {error && <div className="item-modal-error" role="alert">{error}</div>}
        </div>
        <footer className="item-modal-foot">
          <button type="button" className="item-btn" onClick={onClose}>
            {t.dialog.cancel}
          </button>
          <button
            type="button"
            className="item-btn"
            {...busyProps(saving || uploading > 0, () => void submit(false))}
            data-testid="item-create-save-draft"
          >
            {saving ? t.items.createSaving : t.items.createSaveDraft}
          </button>
          <button
            type="button"
            className="item-btn btn-primary"
            {...busyProps(saving || uploading > 0, () => void submit(true))}
            data-testid="item-create-start-now"
          >
            {t.items.createStartNow}
          </button>
        </footer>
      </div>
    </div>
  );
}
