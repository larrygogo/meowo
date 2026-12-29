import type { Attachment } from "../../views/chat/drafts";
import { AttachmentTiles } from "../../views/chat/AttachmentTiles";

export function ComposerAttachmentStrip({ attachments, notice, onRemove, onAnnotate }: {
  attachments: Attachment[];
  notice: string;
  onRemove: (button: HTMLElement, path: string) => void;
  onAnnotate?: (path: string) => void;
}) {
  return (
    <>
      <AttachmentTiles
        files={attachments}
        onRemove={(event, file) => onRemove(event.currentTarget, file.path)}
        onAnnotate={onAnnotate}
      />
      {notice && <div className="chat-send-error" role="status"><span>{notice}</span></div>}
    </>
  );
}
