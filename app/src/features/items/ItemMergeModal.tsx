import { useRef, useState } from "react";
import { itemMerge, type ItemDto } from "../../api";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { useDismissable } from "../../hooks/useDismissable";
import { busyProps } from "../../busyButton";
import { Icon } from "../../icons/Icon";
import { icClose } from "../../icons/glyphs";

export function ItemMergeModal({
  target,
  candidates,
  onMerged,
  onClose,
}: {
  target: ItemDto;
  candidates: readonly ItemDto[];
  onMerged: (merged: ItemDto) => void;
  onClose: () => void;
}) {
  const t = useT();
  const dialogRef = useRef<HTMLDivElement | null>(null);
  useDismissable(dialogRef, { open: true, onClose, outsideEvent: "pointerdown" });

  const [sourceId, setSourceId] = useState<number>(() => candidates[0]?.id ?? 0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const confirm = async () => {
    if (!sourceId || busy) return;
    setBusy(true);
    setError(null);
    try {
      const merged = await itemMerge(target.id, sourceId);
      onMerged(merged);
      onClose();
    } catch (err) {
      setError(formatBackendError(err, t.locale));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="item-modal-backdrop" role="presentation">
      <div
        ref={dialogRef}
        className="item-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="item-merge-title"
        data-testid="item-merge-modal"
      >
        <header className="item-modal-head">
          <h2 id="item-merge-title">{t.items.mergeTitle}</h2>
          <button type="button" className="item-modal-close" aria-label={t.chat.close} onClick={onClose}>
            <Icon glyph={icClose} size={16} />
          </button>
        </header>
        <div className="item-modal-body">
          <p className="item-modal-hint">{t.items.mergeHint}</p>
          <div className="item-field">
            <span>{t.items.mergeTarget}</span>
            <div className="item-merge-fixed">{target.title}</div>
          </div>
          {candidates.length === 0 ? (
            <div className="item-modal-empty">{t.items.mergeNoCandidates}</div>
          ) : (
            <label className="item-field">
              <span>{t.items.mergeSource}</span>
              <select
                value={sourceId}
                onChange={(e) => setSourceId(Number(e.target.value))}
                data-testid="item-merge-source-select"
              >
                {candidates.map((cand) => (
                  <option key={cand.id} value={cand.id}>
                    {cand.title}
                  </option>
                ))}
              </select>
            </label>
          )}
          {error && <div className="item-modal-error" role="alert">{error}</div>}
        </div>
        <footer className="item-modal-foot">
          <button type="button" className="item-btn" onClick={onClose}>
            {t.dialog.cancel}
          </button>
          <button
            type="button"
            className="item-btn btn-primary"
            disabled={candidates.length === 0 || !sourceId}
            {...busyProps(busy, () => void confirm())}
            data-testid="item-merge-confirm"
          >
            {t.items.mergeConfirm}
          </button>
        </footer>
      </div>
    </div>
  );
}
