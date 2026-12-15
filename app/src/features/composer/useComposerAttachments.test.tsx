// 输入框附件（useComposerAttachments / useAttachmentDrop）：文件选择器（桌面对话框 / 手机 input）、粘贴、
// 上限提示、切走后晚到的结果、认领后的归属、图片标注、残图拦截、拖放的三种落点、附件条渲染。
import { act, cleanup, fireEvent, render, renderHook, screen } from "@testing-library/react";
import type { MutableRefObject } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { zh } from "../../i18n/zh";
import type { Attachment } from "../../views/chat/drafts";

const remote = vi.hoisted(() => ({ on: false }));
vi.mock("../../remoteMode", async (importActual) => ({
  ...(await importActual<typeof import("../../remoteMode")>()),
  remoteUi: () => remote.on,
}));
const api = vi.hoisted(() => ({ savePastedAttachment: vi.fn() }));
vi.mock("../../api", async (importActual) => ({
  ...(await importActual<typeof import("../../api")>()),
  savePastedAttachment: api.savePastedAttachment,
}));
const dialog = vi.hoisted(() => ({ open: vi.fn() }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: dialog.open }));
const picker = vi.hoisted(() => ({ pickFilesViaInput: vi.fn() }));
vi.mock("../../views/chat/pickFiles", () => ({ pickFilesViaInput: picker.pickFilesViaInput }));
const upload = vi.hoisted(() => ({ prepare: vi.fn((file: File) => Promise.resolve(file)) }));
vi.mock("../../views/chat/prepareUpload", async (importActual) => ({
  ...(await importActual<typeof import("../../views/chat/prepareUpload")>()),
  prepareUploadQueued: upload.prepare,
}));
type DropHandler = (event: { payload: { type: string; paths?: string[] } }) => void;
const win = vi.hoisted(() => ({ handler: null as DropHandler | null, unlisten: vi.fn() }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    onDragDropEvent: (handler: DropHandler) => { win.handler = handler; return Promise.resolve(win.unlisten); },
  }),
}));
// ImageRef 要走 asset 协议读图，这里只看附件条的结构。
vi.mock("../../views/chat/Message", () => ({ ImageRef: ({ path }: { path: string }) => <img alt={path} /> }));

const { useComposerDraft } = await import("./useComposerDraft");
const { ATTACHMENT_LIMIT, terminalDropText, useAttachmentDrop, useComposerAttachments } = await import("./useComposerAttachments");
const { ComposerAttachmentStrip } = await import("./ComposerAttachmentStrip");
const { UploadPrepareError } = await import("../../views/chat/prepareUpload");

const photo = (name: string, size = 10) => new File([new Uint8Array(size)], name, { type: "image/png" });

function setup(options: { current?: () => boolean } = {}) {
  const input = document.createElement("textarea");
  document.body.appendChild(input);
  const env = {
    input,
    current: options.current ?? (() => true),
    claimedRef: { current: null } as MutableRefObject<{ from: number; to: number } | null>,
    mountedRef: { current: true },
    activeSessionRef: { current: 5 },
    partialImageDraftsRef: { current: new Set<number>([5]) },
  };
  const hook = renderHook(() => {
    const draft = useComposerDraft({ sessionId: 5, items: [], mention: false, t: zh, promptInputRef: { current: env.input } });
    const files = useComposerAttachments({
      sessionId: 5, t: zh,
      setAttachments: draft.setAttachments, attachmentsRef: draft.attachmentsRef,
      promptRef: draft.promptRef, setPrompt: draft.setPrompt, promptInputRef: draft.promptInputRef,
      isCurrentOperation: () => env.current(), claimedRef: env.claimedRef, mountedRef: env.mountedRef,
      activeSessionRef: env.activeSessionRef, partialImageDraftsRef: env.partialImageDraftsRef,
    });
    return { draft, files };
  });
  return { ...hook, env };
}
const paths = (attachments: Attachment[]) => attachments.map((file) => file.path);

beforeEach(() => {
  remote.on = false;
  localStorage.clear();
  let n = 0;
  api.savePastedAttachment.mockReset().mockImplementation(async (name: string) => `C:/paste/${++n}/${name}`);
  dialog.open.mockReset();
  picker.pickFilesViaInput.mockReset();
  upload.prepare.mockClear();
  win.handler = null;
});
afterEach(() => {
  cleanup();
  document.body.innerHTML = "";
});

describe("文件选择器", () => {
  it("桌面：系统对话框选的路径去重后追加，超上限截断并提示", async () => {
    const { result } = setup();
    dialog.open.mockResolvedValueOnce(["C:/a.txt", "C:/b.png"]);
    await act(() => result.current.files.chooseAttachments());
    expect(paths(result.current.draft.attachments)).toEqual(["C:/a.txt", "C:/b.png"]);
    expect(result.current.draft.attachments[1].image).toBe(true);
    expect(result.current.files.attachmentNotice).toBe("");
    dialog.open.mockResolvedValueOnce(Array.from({ length: 12 }, (_, i) => (i === 0 ? "C:/a.txt" : `C:/f${i}.txt`)));
    await act(() => result.current.files.chooseAttachments());
    expect(result.current.draft.attachments).toHaveLength(ATTACHMENT_LIMIT);
    expect(result.current.files.attachmentNotice).toBe(zh.chat.attachmentLimit(12));
    expect(picker.pickFilesViaInput).not.toHaveBeenCalled();
  });

  it("桌面：单选返回字符串、取消返回 null 都认", async () => {
    const { result } = setup();
    dialog.open.mockResolvedValueOnce("C:/one.md");
    await act(() => result.current.files.chooseAttachments());
    dialog.open.mockResolvedValueOnce(null);
    await act(() => result.current.files.chooseAttachments());
    expect(paths(result.current.draft.attachments)).toEqual(["C:/one.md"]);
  });

  it("对话框回来时人已切走：什么都不加", async () => {
    let current = true;
    const { result } = setup({ current: () => current });
    dialog.open.mockImplementationOnce(async () => { current = false; return ["C:/late.txt"]; });
    await act(() => result.current.files.chooseAttachments());
    expect(result.current.draft.attachments).toEqual([]);
  });

  it("手机：走 <input type=file> 取 File，先压缩再落盘，不碰系统对话框", async () => {
    remote.on = true;
    const { result } = setup();
    picker.pickFilesViaInput.mockResolvedValueOnce([photo("IMG_1.png", 33)]);
    await act(() => result.current.files.chooseAttachments());
    expect(dialog.open).not.toHaveBeenCalled();
    expect(upload.prepare).toHaveBeenCalledTimes(1);
    expect(api.savePastedAttachment).toHaveBeenCalledWith("IMG_1.png", expect.any(String));
    expect(result.current.draft.attachments).toEqual([{ path: "C:/paste/1/IMG_1.png", name: "IMG_1.png", image: true, size: 33 }]);
  });

  it("手机：没选（取消）不落盘", async () => {
    remote.on = true;
    const { result } = setup();
    picker.pickFilesViaInput.mockResolvedValueOnce([]);
    await act(() => result.current.files.chooseAttachments());
    expect(api.savePastedAttachment).not.toHaveBeenCalled();
  });
});

describe("粘贴", () => {
  it("落成临时文件后按路径加进来，带上大小；桌面不压缩", async () => {
    const { result } = setup();
    await act(() => result.current.files.pasteAttachments([photo("", 5)]));
    expect(api.savePastedAttachment).toHaveBeenCalledWith("pasted.png", expect.any(String));
    expect(result.current.draft.attachments).toEqual([{ path: "C:/paste/1/pasted.png", name: "pasted.png", image: true, size: 5 }]);
    expect(upload.prepare).not.toHaveBeenCalled();
  });

  it("超过上限的不处理也不上传，并提示", async () => {
    const { result } = setup();
    await act(() => result.current.files.pasteAttachments(Array.from({ length: 14 }, (_, i) => photo(`p${i}.png`))));
    expect(api.savePastedAttachment).toHaveBeenCalledTimes(12);
    expect(result.current.draft.attachments).toHaveLength(12);
    expect(result.current.files.attachmentNotice).toBe(zh.chat.attachmentLimit(12));
  });

  it("落盘失败的原因写进提示，成功的照样加；HEIC 转不了说 HEIC", async () => {
    const { result } = setup();
    api.savePastedAttachment.mockResolvedValueOnce("C:/paste/ok.png").mockRejectedValueOnce(new Error("disk full"));
    await act(() => result.current.files.pasteAttachments([photo("ok.png"), photo("bad.png")]));
    expect(paths(result.current.draft.attachments)).toEqual(["C:/paste/ok.png"]);
    expect(result.current.files.attachmentNotice).not.toBe("");
    remote.on = true;
    upload.prepare.mockRejectedValueOnce(new UploadPrepareError("heic_unsupported"));
    await act(() => result.current.files.pasteAttachments([photo("IMG.HEIC")]));
    expect(result.current.files.attachmentNotice).toBe(zh.chat.photoHeicUnsupported);
  });

  it("落盘回来时人已切走：丢弃；但本会话刚被认领成真 id 的，结果仍归它", async () => {
    let current = true;
    const { result, env } = setup({ current: () => current });
    api.savePastedAttachment.mockImplementationOnce(async () => { current = false; return "C:/paste/gone.png"; });
    await act(() => result.current.files.pasteAttachments([photo("gone.png")]));
    expect(result.current.draft.attachments).toEqual([]);
    api.savePastedAttachment.mockImplementationOnce(async () => {
      current = false;
      env.claimedRef.current = { from: 5, to: 42 };
      env.activeSessionRef.current = 42;
      return "C:/paste/kept.png";
    });
    await act(() => result.current.files.pasteAttachments([photo("kept.png")]));
    expect(paths(result.current.draft.attachments)).toEqual(["C:/paste/kept.png"]);
  });
});

describe("图片标注", () => {
  it("附件已满时保留标注并拦住孤立说明", async () => {
    const { result } = setup();
    act(() => result.current.files.addPaths(Array.from({ length: ATTACHMENT_LIMIT }, (_, index) => `${index}.png`), ""));
    act(() => result.current.files.replyWithImage("other.png"));
    const before = result.current.draft.prompt;
    await act(() => result.current.files.finishAnnotation({ png: null, notes: ["说明"] }));
    expect(result.current.draft.prompt).toBe(before);
    expect(result.current.files.attachmentNotice).toBe(zh.chat.attachmentLimit(ATTACHMENT_LIMIT));
  });
  it("附件卡上的标注：标完换成带框的那张，红框说明接在正文后面，焦点回输入框", async () => {
    const { result, env: { input } } = setup();
    act(() => {
      result.current.draft.setAttachments([{ path: "C:/shot.png", name: "shot.png", image: true }]);
      result.current.draft.setPrompt("看这里 ");
    });
    act(() => result.current.files.annotate("C:/shot.png"));
    expect(result.current.files.annotating).toEqual({ path: "C:/shot.png", replace: "C:/shot.png", label: "A" });
    await act(() => result.current.files.finishAnnotation({ png: new Blob(["x"]), notes: ["按钮歪了", "", "颜色不对"] }));
    expect(result.current.files.annotating).toBeNull();
    expect(paths(result.current.draft.attachments)).toEqual(["C:/paste/1/screenshot-A.png"]);
    expect(result.current.draft.prompt).toBe(`看这里\n\n${zh.chat.annotateNotesIntro("A")}\nA1. 按钮歪了\nA3. 颜色不对`);
    await act(() => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())));
    expect(document.activeElement).toBe(input);
  });

  it("同名多图的说明按图片区分，移除附件只清理对应的自动说明", async () => {
    const { result } = setup();
    for (const name of ["first", "second"]) {
      act(() => result.current.files.replyWithImage("C:/" + name + "/shot.png"));
      await act(() => result.current.files.finishAnnotation({ png: new Blob(["x"]), notes: [name] }));
    }
    expect(result.current.draft.prompt).toContain("A1. first");
    expect(result.current.draft.prompt).toContain("B1. second");
    const [first, second] = result.current.draft.attachments;
    expect(first.name).not.toBe(second.name);
    act(() => result.current.files.removeAttachment(document.createElement("button"), first.path));
    expect(result.current.draft.prompt).not.toContain("A1. first");
    expect(result.current.draft.prompt).toContain("B1. second");
    act(() => result.current.files.annotate(second.path));
    await act(() => result.current.files.finishAnnotation({ png: new Blob(["x"]), notes: ["updated"] }));
    expect(result.current.draft.prompt).not.toContain("B1. second");
    expect(result.current.draft.prompt).toContain("B1. updated");
  });

  it("大图里的「圈出来回复」：作为新附件加进来，不替换；没画框就用原图", async () => {
    const { result } = setup();
    const first = result.current.files.replyWithImage;
    act(() => result.current.files.replyWithImage("C:/big.png"));
    expect(result.current.files.replyWithImage).toBe(first);
    await act(() => result.current.files.finishAnnotation({ png: null, notes: [] }));
    expect(paths(result.current.draft.attachments)).toEqual(["C:/big.png"]);
    expect(api.savePastedAttachment).not.toHaveBeenCalled();
  });

  it("落盘失败：提示原因，不加附件；关掉标注不落任何东西", async () => {
    const { result } = setup();
    act(() => result.current.files.replyWithImage("C:/big.png"));
    api.savePastedAttachment.mockRejectedValueOnce(new Error("disk full"));
    await act(() => result.current.files.finishAnnotation({ png: new Blob(["x"]), notes: [] }));
    expect(result.current.draft.attachments).toEqual([]);
    expect(result.current.files.attachmentNotice).not.toBe("");
    act(() => result.current.files.replyWithImage("C:/big.png"));
    act(() => result.current.files.closeAnnotation());
    expect(result.current.files.annotating).toBeNull();
  });
});

describe("移除与残图拦截", () => {
  it("移除一个附件后焦点交给下一个「×」", async () => {
    type Harnessed = { draft: ReturnType<typeof useComposerDraft>; files: ReturnType<typeof useComposerAttachments> };
    let api_: Harnessed | null = null;
    const inputRef = { current: document.createElement("textarea") };
    function useHarness(): Harnessed {
      const draft = useComposerDraft({ sessionId: 5, items: [], mention: false, t: zh, promptInputRef: inputRef });
      const files = useComposerAttachments({
        sessionId: 5, t: zh, setAttachments: draft.setAttachments, attachmentsRef: draft.attachmentsRef,
        promptRef: draft.promptRef, setPrompt: draft.setPrompt, promptInputRef: draft.promptInputRef,
        isCurrentOperation: () => true, claimedRef: { current: null }, mountedRef: { current: true },
        activeSessionRef: { current: 5 }, partialImageDraftsRef: { current: new Set<number>() },
      });
      api_ = { draft, files };
      return api_;
    }
    function Harness() {
      const { draft, files } = useHarness();
      return <ComposerAttachmentStrip attachments={draft.attachments} notice="" onRemove={files.removeAttachment} onAnnotate={vi.fn()} />;
    }
    render(<Harness />);
    act(() => api_!.draft.setAttachments([
      { path: "C:/a.txt", name: "a.txt", image: false },
      { path: "C:/b.txt", name: "b.txt", image: false },
    ]));
    const first = screen.getByRole("button", { name: `${zh.chat.removeAttachment} a.txt` });
    first.focus();
    fireEvent.click(first);
    await act(() => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())));
    expect(paths(api_!.draft.attachments)).toEqual(["C:/b.txt"]);
    expect(document.activeElement).toBe(screen.getByRole("button", { name: `${zh.chat.removeAttachment} b.txt` }));
  });

  it("「已清理」解除残图拦截并忘掉这个会话的残图", () => {
    const { result, env } = setup();
    act(() => result.current.files.setImageDraftBlocked(true));
    act(() => result.current.files.clearImageDraftBlock());
    expect(result.current.files.imageDraftBlocked).toBe(false);
    expect(env.partialImageDraftsRef.current.has(5)).toBe(false);
  });
});

describe("附件条", () => {
  it("图片给缩略图和标注钮，文件给扩展名与大小；有提示时挂一行提示", () => {
    const onAnnotate = vi.fn();
    const { container } = render(<ComposerAttachmentStrip
      attachments={[{ path: "C:/s.png", name: "s.png", image: true }, { path: "C:/r.md", name: "r.md", image: false, size: 2048 }]}
      notice="超了"
      onRemove={vi.fn()}
      onAnnotate={onAnnotate}
    />);
    expect(container.querySelectorAll(".chat-attachment")).toHaveLength(2);
    expect(container.querySelector(".chat-attachment.is-image img")?.getAttribute("alt")).toBe("C:/s.png");
    expect(container.querySelector(".chat-file-meta")?.textContent).toBe("MD · 2.0 KB");
    fireEvent.click(screen.getByRole("button", { name: `${zh.chat.annotate} s.png` }));
    expect(onAnnotate).toHaveBeenCalledWith("C:/s.png");
    expect(screen.getByRole("status").textContent).toBe("超了");
  });

  it("没附件没提示时什么都不渲染", () => {
    const { container } = render(<ComposerAttachmentStrip attachments={[]} notice="" onRemove={vi.fn()} onAnnotate={vi.fn()} />);
    expect(container.innerHTML).toBe("");
  });
});

describe("拖放", () => {
  function setupDrop(view: "chat" | "terminal" = "chat", newSession = false) {
    const base = setup();
    const toNewSession = vi.fn();
    const toTerminal = vi.fn();
    const viewRef = { current: view as string };
    const newSessionOpenRef = { current: newSession };
    const drop = renderHook(() => {
      const out = useAttachmentDrop({
        addPaths: base.result.current.files.addPaths, newSessionOpenRef, dropToNewSession: toNewSession, viewRef, tRef: { current: zh },
      });
      out.dropToTerminalRef.current = toTerminal;
      return out;
    });
    const fire = (type: string, list?: string[]) => act(() => win.handler!({ payload: { type, paths: list } }));
    return { ...base, drop, fire, toNewSession, toTerminal, viewRef, newSessionOpenRef };
  }

  it("对话页：悬停给遮罩，松开加为附件（去重、上限同粘贴）", async () => {
    const { result, drop, fire } = setupDrop();
    await act(async () => {});
    fire("enter");
    expect(drop.result.current.dragHover).toBe(true);
    fire("over");
    expect(drop.result.current.dragHover).toBe(true);
    fire("drop", ["C:/d.txt"]);
    expect(drop.result.current.dragHover).toBe(false);
    fire("drop", ["C:/d.txt", "C:/e.txt"]);
    expect(paths(result.current.draft.attachments)).toEqual(["C:/d.txt", "C:/e.txt"]);
    fire("leave");
    expect(drop.result.current.dragHover).toBe(false);
    fire("drop", Array.from({ length: 12 }, (_, i) => `C:/m${i}.txt`));
    expect(result.current.draft.attachments).toHaveLength(12);
    expect(result.current.files.attachmentNotice).toBe(zh.chat.attachmentLimit(12));
  });

  it("新建会话页开着：交给新建页，不挂到旧会话的附件上", async () => {
    const { result, fire, toNewSession, drop } = setupDrop("chat", true);
    await act(async () => {});
    fire("enter");
    expect(drop.result.current.dragHover).toBe(true);
    fire("drop", ["C:/proj"]);
    expect(toNewSession).toHaveBeenCalledWith(["C:/proj"]);
    expect(result.current.draft.attachments).toEqual([]);
  });

  it("终端页：路径交给终端落点，不加附件；空投放不动", async () => {
    const { result, fire, toTerminal } = setupDrop("terminal");
    await act(async () => {});
    fire("drop", []);
    expect(toTerminal).not.toHaveBeenCalled();
    fire("drop", ["C:/my file.txt", "C:/b.txt"]);
    expect(toTerminal).toHaveBeenCalledWith(["C:/my file.txt", "C:/b.txt"]);
    expect(result.current.draft.attachments).toEqual([]);
    expect(terminalDropText(["C:/my file.txt", "C:/b.txt"])).toBe('"C:/my file.txt" C:/b.txt');
  });

  it("只订阅一次，卸载时退订", async () => {
    const { drop } = setupDrop();
    await act(async () => {});
    drop.rerender();
    drop.unmount();
    expect(win.unlisten).toHaveBeenCalled();
  });
});
