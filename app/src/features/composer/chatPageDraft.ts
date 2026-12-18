import type { ChatPageDraft } from "../../views/chatsession/ChatSessionPage";
import type { ComposerAttachments } from "./useComposerAttachments";
import type { ComposerDraft } from "./useComposerDraft";

/**
 * 对话会话页的输入框读写的是同一份草稿（引用、面板「添加到对话」、审查评论都写这里）：
 * 把草稿与附件两个模块拼成 ChatSessionPage 要的形状。每次渲染现拼（同原来的对象字面量）。
 */
export function chatPageDraftOf(draft: ComposerDraft, files: ComposerAttachments): ChatPageDraft {
  return {
    prompt: draft.prompt,
    uploading: files.uploading,
    setPrompt: draft.setPrompt,
    quotes: draft.quotes,
    removeQuote: draft.removeQuote,
    outgoing: draft.outgoing,
    setOutgoing: draft.setOutgoing,
    attachments: draft.attachments,
    inputRef: draft.promptInputRef,
    notice: files.attachmentNotice,
    pasteFiles: (picked) => void files.pasteAttachments(picked),
    chooseFiles: () => void files.chooseAttachments(),
    removeAttachment: files.removeAttachment,
    annotate: files.annotate,
    clearSent: (sent) => {
      // 发送期间仍可编辑：只清掉本次提交的快照，不吞掉用户后来输入的新内容。
      draft.clearSent(sent);
      files.setAttachmentNotice("");
    },
    restore: draft.restoreDraft,
    quote: draft.quoteIntoPrompt,
    fill: draft.fillPromptText,
  };
}
