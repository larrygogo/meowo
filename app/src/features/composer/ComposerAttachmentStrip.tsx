import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icFile } from "../../icons/glyphs.chat";
import { icPencil } from "../../icons/glyphs";
import { formatBytes, type Attachment } from "../../views/chat/drafts";
import { ImageRef } from "../../views/chat/Message";

/**
 * 终端会话对话页输入框上方的附件条与附件提示（超上限、落盘失败）。没有附件、没有提示时什么都不渲染。
 * DOM 与 className 原样搬自 ChatWindow。
 */
export function ComposerAttachmentStrip({ attachments, notice, onRemove, onAnnotate }: {
  attachments: Attachment[];
  notice: string;
  /** 移除：button 是被点的「×」（焦点交给下一个）。 */
  onRemove: (button: HTMLElement, path: string) => void;
  onAnnotate: (path: string) => void;
}) {
  const t = useT();
  return (
    <>
      {attachments.length > 0 && <div className="chat-attachments">
        {attachments.map((file) => file.image ? (
          /* 图片附件给真缩略图（点开进灯箱，与 transcript 图片同一套 ImageRef）；
             拖进来、对话框选的任意目录不在 asset 白名单里：ImageRef 第一次读失败时请宿主只放行这一张再重试，
             仍读不到才回退成文件名 chip（这时不给标注按钮，见样式表）。 */
          <div className="chat-attachment is-image" key={file.path} data-annotation={file.annotation?.label} data-tip={file.path}>
            <ImageRef path={file.path} />
            <button type="button" data-attachment-remove="" aria-label={`${t.chat.removeAttachment} ${file.name}`} onClick={(event) => onRemove(event.currentTarget, file.path)}>×</button>
            {/* 已有的图也能补标注(粘贴进来的截图最常见):标完换成带框的那张。 */}
            <button type="button" className="chat-attachment-annotate" aria-label={`${t.chat.annotate} ${file.name}`} data-tip={t.chat.annotate} onClick={() => onAnnotate(file.path)}>
              <Icon glyph={icPencil} size={12} />
            </button>
          </div>
        ) : (
          <div className="chat-attachment" key={file.path} data-tip={file.path}>
            <span className="chat-file-icon" role="img" aria-label={t.chat.attachmentFile}>
              <Icon glyph={icFile} size={16} />
            </span>
            {/* 两行：文件名 + 「扩展名 · 大小」（大小仅粘贴来源有，见 Attachment.size）。 */}
            <span className="chat-file-info">
              <span className="chat-file-name">{file.name}</span>
              <span className="chat-file-meta">
                {[
                  file.name.includes(".") ? file.name.split(".").pop()!.toUpperCase() : t.chat.attachmentFile,
                  file.size != null ? formatBytes(file.size) : null,
                ].filter(Boolean).join(" · ")}
              </span>
            </span>
            <button type="button" data-attachment-remove="" aria-label={`${t.chat.removeAttachment} ${file.name}`} onClick={(event) => onRemove(event.currentTarget, file.path)}>×</button>
          </div>
        ))}
      </div>}
      {notice && <div className="chat-send-error" role="status"><span>{notice}</span></div>}
    </>
  );
}
