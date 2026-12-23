// 输入框加附件的共用流水线：对话页 / 终端会话（useComposerAttachments）与新建页（NewSessionPage）共用。
// 以前新建页照着对话页另写一份，上限、手机照片压缩、失败提示各修各的。
// 这里只放与会话无关的纯步骤；「结果晚到时会话已经换了」之类的判断留在各自的调用方。

import { open } from "@tauri-apps/plugin-dialog";
import { savePastedAttachment } from "../../api";
import { directCanBinaryUpload, directMode, directUpload } from "../../direct/client";
import type { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { remoteUi } from "../../remoteMode";
import { attachmentOf, base64OfBuffer, type Attachment } from "../../views/chat/drafts";
import { pickFilesViaInput } from "../../views/chat/pickFiles";
import { prepareUploadQueued, UploadPrepareError } from "../../views/chat/prepareUpload";

type T = ReturnType<typeof useT>;

/** 输入框一次最多带几个附件（文件选择器、粘贴、拖放、标注同一个上限）。 */
export const ATTACHMENT_LIMIT = 12;

export type UploadedAttachment = Attachment & { size: number };

/**
 * 粘贴、手机选图拿到的是 File：webview 拿不到源路径，而附件协议是「路径列表交给 CLI 自己读」，
 * 所以先经宿主落成临时文件拿到路径。超过上限的那些不处理也不上传（先全解码再截，多选的照片白吃内存）。
 * 手机上大照片先缩到 2048、HEIC 转 JPEG（prepareUpload.ts），模型收得下、传得动。
 * 剪贴板截图统一叫 image.png；名字进带时间戳的独立子目录，不会互踩。缩略图不留 data: URL 副本，
 * ImageRef 按路径回读（base64 常驻 state 是每图 1.33 倍体积的白付内存）。
 */
export async function uploadFiles(files: File[]): Promise<{ fresh: UploadedAttachment[]; failed: unknown; overLimit: boolean }> {
  const selected = files.slice(0, ATTACHMENT_LIMIT);
  const limit = 32 * 1024 * 1024;
  if (selected.some(file => file.size > limit) || selected.reduce((sum, file) => sum + file.size, 0) > 3 * limit) {
    return { fresh: [], failed: "attachment/size", overLimit: false };
  }
  const results: PromiseSettledResult<UploadedAttachment>[] = [];
  const upload = async (picked: File) => {
    const file = remoteUi() ? await prepareUploadQueued(picked) : picked;
    if (file.size > limit) throw new Error("attachment/size");
    const fileName = file.name || "pasted.png";
    const buffer = await file.arrayBuffer();
    let path: string;
    if (directMode && directCanBinaryUpload()) {
      const res = await directUpload(fileName, new Uint8Array(buffer));
      const text = await res.text();
      if (!res.ok) {
        let msg = "";
        try {
          const parsed = JSON.parse(text);
          if (typeof parsed === "string") msg = parsed;
        } catch {
          /* 落回状态码提示 */
        }
        throw new Error(msg || `remote/http_${res.status}`);
      }
      path = JSON.parse(text) as string;
    } else {
      path = await savePastedAttachment(fileName, base64OfBuffer(buffer));
    }
    return { ...attachmentOf(path), size: file.size };
  };
  for (let offset = 0; offset < selected.length; offset += 2) {
    results.push(...await Promise.allSettled(selected.slice(offset, offset + 2).map(upload)));
  }
  const fresh = results.flatMap((entry) => (entry.status === "fulfilled" ? [entry.value] : []));
  const failed = results.find((entry): entry is PromiseRejectedResult => entry.status === "rejected")?.reason;
  return { fresh, failed, overLimit: files.length > ATTACHMENT_LIMIT };
}

/** 落盘失败给用户看的原因。与其余错误路径同一口径（String(reason) 会把英文技术串原样上屏）。 */
export function uploadFailureText(t: T, reason: unknown): string {
  if (reason === "attachment/size" || (reason instanceof Error && reason.message === "attachment/size")) return t.chat.uploadTooBig;
  return reason instanceof UploadPrepareError ? t.chat.photoHeicUnsupported : formatBackendError(reason, t.locale);
}

/** 把新附件并进已有的：按路径去重、截到上限。overflow = 有东西被截掉了，调用方必须让用户看见。 */
export function mergeAttachments<A extends Attachment>(current: readonly A[], added: readonly A[]): { next: A[]; overflow: boolean } {
  const known = new Set(current.map((file) => file.path));
  const unique = added.filter((file) => !known.has(file.path));
  return { next: [...current, ...unique].slice(0, ATTACHMENT_LIMIT), overflow: current.length + unique.length > ATTACHMENT_LIMIT };
}

/**
 * 输入框的「+ 添加文件」：电脑上弹系统文件对话框，直接拿到路径；手机没有系统对话框
 * （plugin-dialog 拿不到源路径），用原生 <input type=file> 取 File，交给 uploadFiles 落盘。
 */
export async function pickAttachments(t: T): Promise<{ paths: string[] } | { files: File[] }> {
  if (remoteUi()) return { files: await pickFilesViaInput() };
  const selected = await open({ multiple: true, directory: false, title: t.chat.chooseAttachments });
  return { paths: selected == null ? [] : Array.isArray(selected) ? selected : [selected] };
}
