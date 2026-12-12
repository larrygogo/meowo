import { useEffect, useState } from "react";
import {
  itemDelete,
  itemSaveImage,
  itemSetDone,
  itemUpdate,
  type ItemAttachmentDto,
  type ItemDto,
} from "../../api";
import { appConfirm } from "../../confirm";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { folderName } from "../../paths";
import { remoteUi } from "../../remoteMode";
import { base64OfBuffer } from "../../views/chat/drafts";
import { ImageRef } from "../../views/chat/Message";
import { pickFilesViaInput } from "../../views/chat/pickFiles";
import { prepareUploadQueued, UploadPrepareError } from "../../views/chat/prepareUpload";
import { busyProps } from "../../busyButton";
import { Icon } from "../../icons/Icon";
import { icChevronLeft } from "../../icons/glyphs.chat";
import { icCheck, icCircleCheck, icClose, icPlus } from "../../icons/glyphs";

/**
 * 未开始事项的主区草稿页：轻笔记形态（标题、说明、截图、来源、工作区），
 * 不起任何 CLI 进程。点「交给 Agent」即带着标题、说明与截图进入新建会话页并自动绑定为主线。
 */
export function ItemDraftPage({
  item,
  onStartWithAgent,
  onOpenSession,
  onBack,
  onDeleted,
  onUpdated,
  phone = false,
}: {
  item: ItemDto;
  onStartWithAgent: (item: ItemDto) => void;
  onOpenSession: (sessionId: number) => void;
  onBack?: () => void;
  onDeleted: () => void;
  onUpdated?: (next: ItemDto) => void;
  phone?: boolean;
}) {
  const t = useT();
  const [title, setTitle] = useState(item.title);
  const [note, setNote] = useState(item.note);
  const [attachments, setAttachments] = useState<ItemAttachmentDto[]>(item.attachments);
  const [saving, setSaving] = useState(false);
  const [savedFlash, setSavedFlash] = useState(false);
  const [uploading, setUploading] = useState(0);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setTitle(item.title);
    setNote(item.note);
    setAttachments(item.attachments);
    setError(null);
  }, [item.id, item.updatedAt, item.title, item.note, item.attachments]);

  const dirty =
    title.trim() !== item.title.trim()
    || note.trim() !== item.note.trim()
    || attachments.length !== item.attachments.length
    || attachments.some((a, i) => a.path !== item.attachments[i]?.path);

  const saveDraft = async (): Promise<ItemDto | null> => {
    if (!dirty) return item;
    if (!title.trim()) {
      setError(formatBackendError("item/title_empty", t.locale));
      return null;
    }
    setSaving(true);
    setError(null);
    try {
      const updated = await itemUpdate(item.id, {
        title: title.trim(),
        note: note.trim(),
        attachments,
      });
      onUpdated?.(updated);
      setSavedFlash(true);
      window.setTimeout(() => setSavedFlash(false), 1800);
      return updated;
    } catch (err) {
      setError(formatBackendError(err, t.locale));
      return null;
    } finally {
      setSaving(false);
    }
  };

  const handleStart = async () => {
    const latest = dirty ? await saveDraft() : item;
    if (!latest) return;
    onStartWithAgent(latest);
  };

  const handleToggleDone = async () => {
    setSaving(true);
    setError(null);
    try {
      const updated = await itemSetDone(item.id, !item.done, null);
      onUpdated?.(updated);
    } catch (err) {
      setError(formatBackendError(err, t.locale));
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async () => {
    const ok = await appConfirm(t.items.deleteConfirmBody, {
      title: t.items.deleteConfirmTitle,
      danger: true,
      confirmLabel: t.items.deleteItem,
    });
    if (!ok) return;
    try {
      await itemDelete(item.id);
      onDeleted();
    } catch (err) {
      setError(formatBackendError(err, t.locale));
    }
  };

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

  const wsName = folderName(item.workspaceCwd) || item.workspaceCwd;
  const mainSession = item.sessions.find((s) => s.role === "main") ?? item.sessions[0] ?? null;

  return (
    <div
      className={"item-draft-page" + (phone ? " is-phone" : "")}
      data-testid="item-draft-page"
      onPaste={(e) => {
        const files = Array.from(e.clipboardData?.files ?? []).filter((f) => f.type.startsWith("image/"));
        if (files.length === 0) return;
        e.preventDefault();
        void uploadFiles(files);
      }}
    >
      <header className="item-draft-bar" data-tauri-drag-region>
        {onBack && (
          <button type="button" className="item-draft-back" onClick={onBack} aria-label={t.remote.backToSessions}>
            <Icon glyph={icChevronLeft} size={16} />
          </button>
        )}
        <span className="item-draft-pill">{wsName}</span>
        <span className={"item-draft-pill" + (item.done ? " is-done" : "")}>
          {item.done ? t.items.doneBadge : t.items.draftBadge}
        </span>
        {item.sourceLabel && (
          <span className="item-draft-source" title={item.sourceLabel}>
            {t.items.sourceLabel(item.sourceLabel)}
          </span>
        )}
        <span className="item-draft-spacer" data-tauri-drag-region />
        {dirty && (
          <button
            type="button"
            className="item-btn"
            {...busyProps(saving, () => void saveDraft())}
          >
            {t.items.saveChanges}
          </button>
        )}
        {savedFlash && !dirty && <span className="item-saved-hint">{t.items.savedHint}</span>}
        <button
          type="button"
          className="item-btn"
          {...busyProps(saving, () => void handleToggleDone())}
          data-testid="item-draft-toggle-done"
        >
          <Icon glyph={item.done ? icCheck : icCircleCheck} size={14} />
          <span>{item.done ? t.items.reopen : t.items.markDone}</span>
        </button>
        <button
          type="button"
          className="item-btn is-danger"
          {...busyProps(saving, () => void handleDelete())}
          aria-label={t.items.deleteItem}
          data-testid="item-draft-delete"
        >
          <Icon glyph={icClose} size={14} />
        </button>
      </header>

      <div className="item-draft-body">
        <div className="item-draft-card">
          <input
            type="text"
            className="item-draft-title"
            value={title}
            placeholder={t.items.createTitlePlaceholder}
            onChange={(e) => setTitle(e.target.value)}
            onBlur={() => { if (dirty) void saveDraft(); }}
            data-testid="item-draft-title"
          />

          <textarea
            className="item-draft-note"
            rows={6}
            value={note}
            placeholder={t.items.createNotePlaceholder}
            onChange={(e) => setNote(e.target.value)}
            onBlur={() => { if (dirty) void saveDraft(); }}
            data-testid="item-draft-note"
          />

          <div className="item-draft-attach-section">
            <div className="item-draft-section-head">
              <span>{t.items.attachmentsTitle}</span>
              <button
                type="button"
                className="item-mini-btn"
                {...busyProps(uploading > 0, () => void pickFilesViaInput("image/*").then(uploadFiles))}
                data-testid="item-draft-add-image"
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

          {item.conclusion.trim() && (
            <div className="item-draft-conclusion">
              <div className="item-draft-section-head">{t.items.conclusionSection}</div>
              <p>{item.conclusion}</p>
            </div>
          )}

          {error && <div className="item-modal-error" role="alert">{error}</div>}

          <div className="item-draft-actions">
            {mainSession ? (
              <button
                type="button"
                className="item-btn btn-primary"
                onClick={() => onOpenSession(mainSession.sessionId)}
              >
                {t.items.continueAction}
              </button>
            ) : (
              <button
                type="button"
                className="item-btn btn-primary"
                {...busyProps(saving || uploading > 0, () => void handleStart())}
                data-testid="item-draft-start-agent"
              >
                {t.items.startWithAgent}
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
