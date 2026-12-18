import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icPencil } from "../../icons/glyphs";
import type { Attachment } from "../../views/chat/drafts";
import { AttachmentTiles } from "../../views/chat/AttachmentTiles";

export function ComposerAttachmentStrip({ attachments, notice, onRemove, onAnnotate }: {
  attachments: Attachment[];
  notice: string;
  onRemove: (button: HTMLElement, path: string) => void;
  onAnnotate: (path: string) => void;
}) {
  const t = useT();
  return (
    <>
      <AttachmentTiles
        files={attachments}
        onRemove={(event, file) => onRemove(event.currentTarget, file.path)}
        imageExtra={(file) => (
          <button type="button" className="chat-attachment-annotate" aria-label={t.chat.annotate + " " + file.name}
            data-tip={t.chat.annotate} onClick={() => onAnnotate(file.path)}>
            <Icon glyph={icPencil} size={12} />
          </button>
        )}
      />
      {notice && <div className="chat-send-error" role="status"><span>{notice}</span></div>}
    </>
  );
}
