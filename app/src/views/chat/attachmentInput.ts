/**
 * 选文件、粘贴文件变成附件（路径）。附件协议是「路径列表交给 CLI 自己读」：电脑上选的文件本来就有路径；
 * 粘贴的、手机上选的只拿得到内容，先经宿主落成临时文件再拿路径（savePastedAttachment）。
 * 排队消息的编辑框用它加附件，与输入框同一条通路（ChatWindow.chooseAttachments / NewSessionPage 同款）。
 */
import { open } from "@tauri-apps/plugin-dialog";
import { savePastedAttachment } from "../../api";
import { remoteUi } from "../../remoteMode";
import { type Attachment, attachmentOf, base64OfBuffer } from "./drafts";
import { pickFilesViaInput } from "./pickFiles";
import { prepareUploadQueued } from "./prepareUpload";

/** 与输入框一致的上限。 */
export const ATTACHMENT_LIMIT = 12;

export type SavedFiles = { added: Attachment[]; error: unknown };

/** 粘贴或手机上选的文件：落盘拿路径。失败的跳过，第一个错误交给调用方提示。 */
export async function saveFiles(files: File[]): Promise<SavedFiles> {
  const results = await Promise.allSettled(files.slice(0, ATTACHMENT_LIMIT).map(async (picked) => {
    // 手机上大照片缩到 2048、HEIC 转 JPEG（prepareUpload.ts），与输入框同一套。
    const file = remoteUi() ? await prepareUploadQueued(picked) : picked;
    const path = await savePastedAttachment(file.name || "pasted.png", base64OfBuffer(await file.arrayBuffer()));
    return { ...attachmentOf(path), size: file.size };
  }));
  const failed = results.find((entry): entry is PromiseRejectedResult => entry.status === "rejected");
  return {
    added: results.flatMap((entry) => (entry.status === "fulfilled" ? [entry.value] : [])),
    error: failed ? failed.reason : null,
  };
}

/** 「+」选文件：电脑上走系统对话框直接拿路径，手机上没有对话框，取内容后落盘。 */
export async function chooseFiles(title: string): Promise<SavedFiles> {
  if (remoteUi()) return saveFiles(await pickFilesViaInput());
  const selected = await open({ multiple: true, directory: false, title });
  const paths = selected == null ? [] : Array.isArray(selected) ? selected : [selected];
  return { added: paths.map(attachmentOf), error: null };
}

/** 并进已有附件：同一路径不重复，超出上限的截掉并告诉调用方。 */
export function mergeAttachments(current: readonly Attachment[], added: readonly Attachment[]): { next: Attachment[]; truncated: boolean } {
  const known = new Set(current.map((file) => file.path));
  const all = [...current, ...added.filter((file) => !known.has(file.path))];
  return { next: all.slice(0, ATTACHMENT_LIMIT), truncated: all.length > ATTACHMENT_LIMIT };
}
