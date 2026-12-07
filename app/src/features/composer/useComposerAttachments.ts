import { useCallback, useEffect, useRef, useState, type Dispatch, type MutableRefObject, type RefObject, type SetStateAction } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open } from "@tauri-apps/plugin-dialog";
import { savePastedAttachment } from "../../api";
import type { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { remoteUi } from "../../remoteMode";
import { attachmentOf, base64OfBuffer, type Attachment } from "../../views/chat/drafts";
import { focusAfterRemoval } from "../../views/chat/focusAfterRemoval";
import { pickFilesViaInput } from "../../views/chat/pickFiles";
import { prepareUploadQueued, UploadPrepareError } from "../../views/chat/prepareUpload";
import { NO_SESSION_SCOPE, useSessionState, type SessionScope } from "../../views/chat/sessionScope";

type T = ReturnType<typeof useT>;

/** 输入框一次最多带几个附件（文件选择器、粘贴、拖放、标注同一个上限）。 */
export const ATTACHMENT_LIMIT = 12;

export type ComposerAttachmentsDeps = {
  sessionId: number;
  t: T;
  /** 草稿里的附件（状态归 useComposerDraft，按会话存取）。 */
  setAttachments: Dispatch<SetStateAction<Attachment[]>>;
  attachmentsRef: MutableRefObject<Attachment[]>;
  promptRef: MutableRefObject<string>;
  setPrompt: Dispatch<SetStateAction<string>>;
  promptInputRef: RefObject<HTMLTextAreaElement>;
  /** 发起这次操作的会话仍在眼前（按回调执行那一刻判）：切走了，晚到的结果不落到别的会话上。 */
  isCurrentOperation: () => boolean;
  /** 最近一次认领（临时 id → 真 id）。在途的粘贴落盘回来时，本会话若已被认领，结果仍归它。 */
  claimedRef: MutableRefObject<{ from: number; to: number } | null>;
  mountedRef: MutableRefObject<boolean>;
  activeSessionRef: MutableRefObject<number>;
  /** 终端输入框里留着贴了一半的图的会话（发送管线写入）。 */
  partialImageDraftsRef: MutableRefObject<Set<number>>;
  /** 会话级状态的归零登记处：附件提示换会话即清。 */
  scope?: SessionScope;
};

export type ComposerAttachments = ReturnType<typeof useComposerAttachments>;

/**
 * 输入框附件：文件选择器（手机走 `<input type=file>`）、粘贴、图片标注、附件超上限的提示、
 * 终端输入框里的残图拦截。附件本身在草稿里（useComposerDraft），这里只管怎么加进来、怎么拿掉。
 * 拖放见同文件的 useAttachmentDrop（在装配层原来的位置注册，订阅先后不变）。
 */
export function useComposerAttachments({
  sessionId, t, setAttachments, attachmentsRef, promptRef, setPrompt, promptInputRef,
  isCurrentOperation, claimedRef, mountedRef, activeSessionRef, partialImageDraftsRef, scope = NO_SESSION_SCOPE,
}: ComposerAttachmentsDeps) {
  // 附件超上限被截断时给用户的可见提示（此前 .slice(0, 12) 静默丢弃）。换会话归零。
  const [attachmentNotice, setAttachmentNotice] = useSessionState(scope, "");
  // 终端输入框里有 Meowo 认不出、清不掉的残图：发送先拦下，等用户在终端清完点「已清理」。
  const [imageDraftBlocked, setImageDraftBlocked] = useState(false);
  /// 图片标注：path 是要标的附件；replace 非空时标完替换掉这张附件。
  const [annotating, setAnnotating] = useState<{ path: string; replace: string | null } | null>(null);

  /// 按路径加附件（文件选择器、拖放）：去重、截到上限，超了给提示。
  /// 提示按 ref 里的当前值预判；updater 内不做副作用。
  const addPaths = useCallback((paths: string[], limitNotice: string) => {
    const fresh = (current: Attachment[]) => {
      const known = new Set(current.map((file) => file.path));
      return paths.filter((path) => !known.has(path)).map(attachmentOf);
    };
    // 超上限必须让用户看见——此前 .slice(0, 12) 之外的部分无声消失，用户以为全发出去了。
    setAttachmentNotice(attachmentsRef.current.length + fresh(attachmentsRef.current).length > ATTACHMENT_LIMIT ? limitNotice : "");
    setAttachments((current) => [...current, ...fresh(current)].slice(0, ATTACHMENT_LIMIT));
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 会话级状态（sessionScope 的 useSessionState / useSessionRef）的 setter 与 ref 引用稳定，依赖同原来
  }, [attachmentsRef, setAttachments]);

  /// 移除一个附件。焦点交给下一个附件的「×」，没有了回输入框（走查 C-10）。
  const removeAttachment = (button: HTMLElement, path: string) => {
    focusAfterRemoval(button, { list: ".chat-attachments", item: "[data-attachment-remove]", fallback: () => promptInputRef.current });
    setAttachments((items) => items.filter((item) => item.path !== path));
  };
  /// 粘贴文件/图片：webview 的剪贴板只给 File 内容、拿不到源路径，而附件协议是「路径列表
  /// 交给 CLI 自己读」——先经宿主落成临时文件拿到路径，再走与文件选择器完全相同的流程。
  /// 截图（剪贴板位图）与资源管理器里复制的文件都会出现在 clipboardData.files 里。
  const pasteAttachments = async (files: File[]) => {
    // 超过上限的那些不处理也不上传（之前先全部解码再截，多选的照片白白吃内存）。
    const results = await Promise.allSettled(files.slice(0, ATTACHMENT_LIMIT).map(async (picked) => {
      // 手机上：大照片先缩到 2048、HEIC 转 JPEG（prepareUpload.ts），模型收得下、传得动。
      const file = remoteUi() ? await prepareUploadQueued(picked) : picked;
      const data = base64OfBuffer(await file.arrayBuffer());
      // 剪贴板截图统一叫 image.png；名字进的是带时间戳的独立子目录，不会互踩。
      const path = await savePastedAttachment(file.name || "pasted.png", data);
      // 缩略图不留 data: URL 副本：粘贴目录在 asset 协议作用域内（tauri.conf.json），
      // ImageRef 按路径回读即可——base64 常驻 state 是每图 1.33 倍体积的白付内存（评审）。
      return { ...attachmentOf(path), size: file.size };
    }));
    const claimed = claimedRef.current;
    const claimedSelf = mountedRef.current && claimed?.from === sessionId && activeSessionRef.current === claimed.to;
    if (!isCurrentOperation() && !claimedSelf) return;
    const fresh = results
      .filter((entry): entry is PromiseFulfilledResult<Attachment & { size: number }> => entry.status === "fulfilled")
      .map((entry) => entry.value);
    const failed = results.find((entry) => entry.status === "rejected") as PromiseRejectedResult | undefined;
    // 失败原因（超限/落盘失败）必须可见；没失败再按数量上限给提示，与文件选择器同一套。
    // formatBackendError 与其余错误路径同一口径——String(reason) 会把英文技术串原样上屏。
    setAttachmentNotice(failed
      ? failed.reason instanceof UploadPrepareError ? t.chat.photoHeicUnsupported : formatBackendError(failed.reason, t.locale)
      : attachmentsRef.current.length + fresh.length > ATTACHMENT_LIMIT || files.length > ATTACHMENT_LIMIT ? t.chat.attachmentLimit(ATTACHMENT_LIMIT) : "");
    setAttachments((current) => [...current, ...fresh].slice(0, ATTACHMENT_LIMIT));
  };
  const chooseAttachments = async () => {
    if (remoteUi()) {
      // 手机没有系统文件对话框(plugin-dialog 也拿不到源路径):用原生 <input type=file> 取 File,
      // 再走与粘贴完全相同的 base64→savePastedAttachment 落盘通道(该 command 已在远程白名单)。
      const files = await pickFilesViaInput();
      if (files.length && isCurrentOperation()) await pasteAttachments(files);
      return;
    }
    const selected = await open({ multiple: true, directory: false, title: t.chat.chooseAttachments });
    if (!isCurrentOperation()) return;
    const paths = selected == null ? [] : Array.isArray(selected) ? selected : [selected];
    addPaths(paths, t.chat.attachmentLimit(ATTACHMENT_LIMIT));
  };
  /// 附件卡上的「标注」：标完换成带框的那张。
  const annotate = (path: string) => setAnnotating({ path, replace: path });
  // 大图里的「圈出来回复」（imageReply.ts）：标好的图作为新附件，不替换已有附件。
  const replyWithImage = useCallback((path: string) => setAnnotating({ path, replace: null }), []);
  const closeAnnotation = () => setAnnotating(null);
  const finishAnnotation = async ({ png, notes }: { png: Blob | null; notes: string[] }) => {
    const target = annotating;
    setAnnotating(null);
    if (!target) return;
    let path = target.path;
    if (png) {
      try {
        path = await savePastedAttachment("screenshot-annotated.png", base64OfBuffer(await png.arrayBuffer()));
      } catch (error) {
        setAttachmentNotice(formatBackendError(error, t.locale));
        return;
      }
    }
    if (!isCurrentOperation()) return;
    const next = attachmentOf(path);
    setAttachments((current) => {
      if (target.replace) return current.map((file) => (file.path === target.replace ? next : file));
      if (current.some((file) => file.path === path)) return current;
      return [...current, next].slice(0, ATTACHMENT_LIMIT);
    });
    // 编号与图上的红框一一对应;没写字的框不出现在文字里,但编号不重排。
    const lines = notes.map((note, index) => (note ? `${index + 1}. ${note}` : "")).filter(Boolean);
    if (lines.length > 0) {
      const block = `${t.chat.annotateNotesIntro}\n${lines.join("\n")}`;
      const current = promptRef.current.trimEnd();
      setPrompt(current ? `${current}\n\n${block}` : block);
    }
    requestAnimationFrame(() => promptInputRef.current?.focus());
  };
  /// 残图拦截的「已清理」：用户在终端里清掉了，解除拦截。
  const clearImageDraftBlock = () => {
    partialImageDraftsRef.current.delete(sessionId);
    setImageDraftBlocked(false);
  };

  return {
    attachmentNotice, setAttachmentNotice,
    imageDraftBlocked, setImageDraftBlocked, clearImageDraftBlock,
    annotating, annotate, replyWithImage, closeAnnotation, finishAnnotation,
    addPaths, removeAttachment, pasteAttachments, chooseAttachments,
  };
}

/**
 * 文件拖入。Tauri 拦截了 webview 的原生 drop(DOM 拿不到 File),它的 drag-drop 事件反而直接带
 * **源路径**,无需像粘贴那样先落临时文件。订阅一次(文案经 tRef 取新鲜值)。落点按页面分流：
 * 新建会话页开着 → 交给新建页（文件夹当工作区、文件当附件）；终端页 → 路径写进终端输入行；
 * 其余 → 加为附件（与粘贴/文件选择器同一条流程、同一个上限）。
 * 终端页的落点动作经返回的 dropToTerminalRef 取新鲜闭包，装配层在门卡算出之后赋值。
 */
export function useAttachmentDrop({ addPaths, newSessionOpenRef, dropToNewSession, viewRef, tRef }: {
  addPaths: ComposerAttachments["addPaths"];
  newSessionOpenRef: MutableRefObject<boolean>;
  dropToNewSession: (paths: string[]) => void;
  viewRef: MutableRefObject<string>;
  tRef: MutableRefObject<T>;
}) {
  const [dragHover, setDragHover] = useState(false);
  const dropToTerminalRef = useRef<(paths: string[]) => void>(() => {});
  useEffect(() => {
    let un: (() => void) | undefined;
    let cancelled = false;
    // 非 Tauri 环境(测试/浏览器)下 getCurrentWindow 会抛错,吞掉即可(同 setTitle 的写法)。
    // 挂在窗口上而不是 webview 上：面板开了浏览器页签后 chat 窗口里有两个 webview，
    // Tauri 就把拖放事件改发给窗口（tauri 2.12.5 manager/window.rs 的 emit_to_window），
    // webview 上的监听收不到。窗口上的监听在只有一个 webview 时也照样收得到。
    let webview: ReturnType<typeof getCurrentWindow>;
    try { webview = getCurrentWindow(); } catch { return; }
    webview.onDragDropEvent((event) => {
      if (event.payload.type === "over") return;
      // 新建页开着时对话主区是藏起来的：拖进来的东西不能暗挂到旧会话的 composer 上。
      // 对照 Kimi，拖文件夹进来就是选它当工作区；拖文件进来加为新建页的附件（类型由新建页去核实）。
      if (newSessionOpenRef.current) {
        if (event.payload.type === "drop") {
          setDragHover(false);
          const paths = event.payload.paths ?? [];
          if (paths.length > 0) dropToNewSession(paths);
          return;
        }
        setDragHover(event.payload.type === "enter");
        return;
      }
      // 终端页没有附件概念:拖入文件按终端惯例把**路径**打进输入行(含空白的加引号、
      // 多个以空格分隔),不把文件暗挂到对话页的 composer 上。遮罩文案随页面切换。
      if (viewRef.current === "terminal") {
        if (event.payload.type === "drop") {
          setDragHover(false);
          const paths = event.payload.paths ?? [];
          if (paths.length > 0) dropToTerminalRef.current(paths);
          return;
        }
        setDragHover(event.payload.type === "enter");
        return;
      }
      if (event.payload.type === "drop") {
        setDragHover(false);
        const paths = event.payload.paths ?? [];
        if (paths.length === 0) return;
        addPaths(paths, tRef.current.chat.attachmentLimit(ATTACHMENT_LIMIT));
        return;
      }
      setDragHover(event.payload.type === "enter");
    }).then((fn) => { if (cancelled) fn(); else un = fn; }).catch(() => {});
    return () => { cancelled = true; un?.(); };
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 只订阅一次：依赖都是 ref、useCallback 出来的稳定引用
  }, []);
  return { dragHover, dropToTerminalRef };
}

/** 终端页拖入文件写进输入行的文本：含空白的路径加引号，多个以空格分隔。 */
export function terminalDropText(paths: string[]): string {
  return paths.map((path) => (/\s/.test(path) ? `"${path}"` : path)).join(" ");
}
