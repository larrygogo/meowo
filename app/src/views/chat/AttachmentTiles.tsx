import type { MouseEvent } from "react";
import { busyProps } from "../../busyButton";
import { Icon } from "../../icons/Icon";
import { icPencil } from "../../icons/glyphs";
import { icFile } from "../../icons/glyphs.chat";
import { useT } from "../../i18n";
import { formatBytes, type Attachment } from "./drafts";
import { ImageRef } from "./Message";

/**
 * 附件的长相：图片是缩略图，其余是「图标 + 文件名 + 类型 · 大小」的卡片。输入框和排队消息共用，
 * 排进队列的消息与刚才输入框里看到的是同一副样子（此前排队卡片只写「N 个附件」，看不出是哪几张图）。
 * 不给 onRemove 就是只读。
 */
export function AttachmentTiles({ files, onRemove, onAnnotate, className, testId, busy = false }: {
  files: readonly Attachment[];
  onRemove?: (event: MouseEvent<HTMLButtonElement>, file: Attachment) => void;
  /** 图片缩略图上的「标注」。两个输入框都要给；排队消息不给。 */
  onAnnotate?: (path: string) => void;
  className?: string;
  testId?: string;
  busy?: boolean;
}) {
  const t = useT();
  if (files.length === 0) return null;
  const remove = (file: Attachment) => onRemove && (
    <button type="button" data-attachment-remove="" aria-label={`${t.chat.removeAttachment} ${file.name}`} {...busyProps(busy, (event: MouseEvent<HTMLButtonElement>) => onRemove(event, file))}>×</button>
  );
  return <div data-testid={testId} className={"chat-attachments" + (className ? ` ${className}` : "")}>
    {files.map((file) => file.image ? (
      <div className="chat-attachment is-image" key={file.path} data-annotation={file.annotation?.label} data-tip={file.path}>
        <ImageRef path={file.path} />
        {remove(file)}
        {onAnnotate && (
          <button type="button" className="chat-attachment-annotate" aria-label={t.chat.annotate + " " + file.name}
            data-tip={t.chat.annotate} {...busyProps(busy, () => onAnnotate(file.path))}>
            <Icon glyph={icPencil} size={12} />
          </button>
        )}
      </div>
    ) : (
      <div className="chat-attachment" key={file.path} data-tip={file.path}>
        <span className="chat-file-icon" role="img" aria-label={t.chat.attachmentFile}><Icon glyph={icFile} size={16} /></span>
        <span className="chat-file-info">
          <span className="chat-file-name">{file.name}</span>
          <span className="chat-file-meta">
            {[file.name.includes(".") ? file.name.split(".").pop()!.toUpperCase() : t.chat.attachmentFile, file.size != null ? formatBytes(file.size) : null].filter(Boolean).join(" · ")}
          </span>
        </span>
        {remove(file)}
      </div>
    ))}
  </div>;
}
