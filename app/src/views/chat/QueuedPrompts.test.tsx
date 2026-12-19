import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { QueuedPromptDto } from "../../api";
import { promptQueueCancel, promptQueueEdit, promptQueueFinish, promptQueueRelease, promptQueueReorder, savePastedAttachment } from "../../api";
import { open } from "@tauri-apps/plugin-dialog";
import { QueuedPrompts } from "./QueuedPrompts";

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
// 附件缩略图按路径走 asset 协议（ImageRef）；测试环境没有 Tauri 注入的全局。
vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/core")>()),
  convertFileSrc: (path: string) => `asset://localhost/${encodeURIComponent(path)}`,
}));

vi.mock("../../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../api")>()),
  promptQueueEdit: vi.fn(),
  promptQueueCancel: vi.fn(),
  promptQueueFinish: vi.fn(),
  promptQueueReorder: vi.fn(),
  promptQueueRelease: vi.fn(),
  savePastedAttachment: vi.fn(),
}));

const item = (over: Partial<QueuedPromptDto> = {}): QueuedPromptDto => ({
  id: 1,
  sessionId: 42,
  draft: { prompt: "继续", attachments: [] },
  state: "held",
  createdAt: 100,
  updatedAt: 100,
  ...over,
});

function renderQueue(entry: QueuedPromptDto | QueuedPromptDto[] = item(), extra: { deliverLabel?: string | null; heldByStop?: boolean } = {}) {
  const props = {
    sessionId: 42,
    items: Array.isArray(entry) ? entry : [entry],
    ...extra,
    busy: false,
    onDeliver: vi.fn(),
    onRetry: vi.fn(),
    onRestore: vi.fn(),
    onChanged: vi.fn(),
    onError: vi.fn(),
  };
  render(<QueuedPrompts {...props} />);
  return props;
}

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  vi.restoreAllMocks();
});

const three = () => [
  item({ id: 1, draft: { prompt: "一", attachments: [] } }),
  item({ id: 2, draft: { prompt: "二", attachments: [] } }),
  item({ id: 3, draft: { prompt: "三", attachments: [] } }),
];
const grips = () => screen.getAllByRole("button", { name: "拖拽排序，或按上下方向键调整" });

describe("排队消息拖拽排序（对照 Kimi Code 客户端）", () => {
  function touchEvent(element: HTMLElement, type: string, y: number, pointerType = "touch", button = 0) {
    const event = new MouseEvent(type, { bubbles: true, clientX: 20, clientY: y, button });
    Object.defineProperties(event, { pointerId: { value: 1 }, pointerType: { value: pointerType }, isPrimary: { value: true } });
    fireEvent(element, event);
  }

  // Windows 上对话窗接管了系统拖放（文件拖入），网页内的 HTML 拖放不触发：鼠标也必须走指针事件。
  it("鼠标把第 3 条拖到第 1 条上方：按新顺序整批提交，拖动中标出落点", async () => {
    const props = renderQueue(three());
    vi.mocked(promptQueueReorder).mockResolvedValue(true);
    const handles = touchRows();
    expect(handles[2].getAttribute("draggable")).toBeNull();
    touchEvent(handles[2], "pointerdown", 250, "mouse");
    touchEvent(handles[2], "pointermove", 20, "mouse");
    expect(document.querySelectorAll(".chat-queue-row")[0].classList.contains("drop-before")).toBe(true);
    touchEvent(handles[2], "pointerup", 20, "mouse");
    await waitFor(() => expect(promptQueueReorder).toHaveBeenCalledWith(42, [3, 1, 2]));
    expect(props.onChanged).toHaveBeenCalled();
    expect(props.onError).not.toHaveBeenCalled();
  });

  it("鼠标右键按住拖不算排序", () => {
    renderQueue(three());
    const handles = touchRows();
    touchEvent(handles[2], "pointerdown", 250, "mouse", 2);
    touchEvent(handles[2], "pointermove", 20, "mouse", 2);
    touchEvent(handles[2], "pointerup", 20, "mouse", 2);
    expect(promptQueueReorder).not.toHaveBeenCalled();
  });

  // U7：松手即按新顺序摆好，不等后端回执再跳；排序被拒时撤回原顺序。
  const order = () => [...document.querySelectorAll(".chat-queue-body")].map((el) => el.textContent);
  it("松手后不等后端回执，当帧就按新顺序摆放（无拖尾、不弹回）", async () => {
    let settle: (ok: boolean) => void = () => {};
    vi.mocked(promptQueueReorder).mockReturnValue(new Promise<boolean>((resolve) => { settle = resolve; }));
    renderQueue(three());
    const handles = touchRows();
    touchEvent(handles[2], "pointerdown", 250, "mouse");
    touchEvent(handles[2], "pointermove", 20, "mouse");
    touchEvent(handles[2], "pointerup", 20, "mouse");
    expect(order()).toEqual(["三", "一", "二"]);
    settle(true);
    await waitFor(() => expect(promptQueueReorder).toHaveBeenCalledWith(42, [3, 1, 2]));
    expect(order()).toEqual(["三", "一", "二"]);
  });
  it("排序被拒时撤回乐观顺序", async () => {
    vi.mocked(promptQueueReorder).mockResolvedValue(false);
    const props = renderQueue(three());
    const handles = touchRows();
    touchEvent(handles[2], "pointerdown", 250, "mouse");
    touchEvent(handles[2], "pointermove", 20, "mouse");
    touchEvent(handles[2], "pointerup", 20, "mouse");
    await waitFor(() => expect(props.onError).toHaveBeenCalledWith("queue/not_reorderable"));
    expect(order()).toEqual(["一", "二", "三"]);
  });

  function touchRows() {
    const handles = grips();
    for (const handle of handles) Object.defineProperty(handle, "setPointerCapture", { value: vi.fn(), configurable: true });
    const stack = document.querySelector(".chat-prompt-queue")!;
    vi.spyOn(stack, "getBoundingClientRect").mockReturnValue({ left: 0, right: 300, top: 0, bottom: 300 } as DOMRect);
    document.querySelectorAll(".chat-queue-row").forEach((row, index) => {
      vi.spyOn(row, "getBoundingClientRect").mockReturnValue({ top: index * 100, bottom: (index + 1) * 100, height: 100 } as DOMRect);
    });
    return handles;
  }

  it("触摸手柄拖动提交新顺序，不依赖 HTML 拖放", async () => {
    renderQueue(three());
    vi.mocked(promptQueueReorder).mockResolvedValue(true);
    const handles = touchRows();
    touchEvent(handles[2], "pointerdown", 250);
    touchEvent(handles[2], "pointermove", 20);
    touchEvent(handles[2], "pointerup", 20);
    await waitFor(() => expect(promptQueueReorder).toHaveBeenCalledWith(42, [3, 1, 2]));
  });

  it.each(["pointercancel", "lostpointercapture"])("轻触或 %s 不改变队列", (cancelEvent) => {
    renderQueue(three());
    const handles = touchRows();
    touchEvent(handles[0], "pointerdown", 20);
    touchEvent(handles[0], "pointerup", 20);
    touchEvent(handles[0], "pointerdown", 20);
    touchEvent(handles[0], "pointermove", 250);
    touchEvent(handles[0], cancelEvent, 250);
    touchEvent(handles[0], "pointerup", 250);
    expect(promptQueueReorder).not.toHaveBeenCalled();
    expect(document.querySelector(".is-dragging")).toBeNull();
  });

  it.each([-20, 320])("拖出队列纵向边界 %i 后松手不提交", (endY) => {
    renderQueue(three());
    const handles = touchRows();
    touchEvent(handles[1], "pointerdown", 150);
    touchEvent(handles[1], "pointermove", 20);
    touchEvent(handles[1], "pointerup", endY);
    expect(promptQueueReorder).not.toHaveBeenCalled();
    expect(document.querySelector(".is-dragging")).toBeNull();
  });

  it("拖动期间队列被领取或切换会话时取消旧手势", () => {
    const props = {
      sessionId: 42, items: three(), busy: false,
      onDeliver: vi.fn(), onRetry: vi.fn(), onRestore: vi.fn(), onChanged: vi.fn(), onError: vi.fn(),
    };
    const { rerender } = render(<QueuedPrompts {...props} />);
    const handles = touchRows();
    touchEvent(handles[0], "pointerdown", 20);
    touchEvent(handles[0], "pointermove", 250);
    rerender(<QueuedPrompts {...props} sessionId={43} items={three().slice(0, 2)} />);
    touchEvent(handles[0], "pointerup", 250);
    expect(promptQueueReorder).not.toHaveBeenCalled();
    expect(document.querySelector(".is-dragging")).toBeNull();
  });

  it("忙碌时触摸或键盘都不排序", () => {
    render(<QueuedPrompts sessionId={42} items={three()} busy onDeliver={() => {}} onRetry={() => {}} onRestore={() => {}} onChanged={() => {}} onError={() => {}} />);
    const handles = touchRows();
    touchEvent(handles[0], "pointerdown", 20);
    touchEvent(handles[0], "pointermove", 250);
    touchEvent(handles[0], "pointerup", 250);
    fireEvent.keyDown(handles[0], { key: "ArrowDown" });
    expect(promptQueueReorder).not.toHaveBeenCalled();
  });

  it("键盘：手柄上按上方向键挪一格", async () => {
    renderQueue(three());
    vi.mocked(promptQueueReorder).mockResolvedValue(true);
    fireEvent.keyDown(grips()[1], { key: "ArrowUp" });
    await waitFor(() => expect(promptQueueReorder).toHaveBeenCalledWith(42, [2, 1, 3]));
    vi.mocked(promptQueueReorder).mockClear();
    // 已在队尾再往下：不动。
    fireEvent.keyDown(grips()[2], { key: "ArrowDown" });
    expect(promptQueueReorder).not.toHaveBeenCalled();
  });

  it("有一条刚被领走：顺序没调成，如实报错", async () => {
    const props = renderQueue(three());
    vi.mocked(promptQueueReorder).mockResolvedValue(false);
    fireEvent.keyDown(grips()[2], { key: "ArrowUp" });
    await waitFor(() => expect(props.onError).toHaveBeenCalledWith("queue/not_reorderable"));
  });

  it("只有一条在等、或正在投递的消息：没有手柄", () => {
    renderQueue([item({ id: 1 }), item({ id: 2, state: "delivering" })]);
    expect(screen.queryByRole("button", { name: "拖拽排序，或按上下方向键调整" })).toBeNull();
  });
});

describe("队首发送钮按这家 CLI 的处理方式说", () => {
  it("下一步就读到：写「立即插入当前回合」", () => {
    renderQueue(item(), { deliverLabel: "立即插入当前回合" });
    expect(screen.getByRole("button", { name: "立即插入当前回合" })).toBeTruthy();
  });

  it("运行中不收输入：不给发送钮", () => {
    renderQueue(item(), { deliverLabel: null });
    expect(screen.queryByRole("button", { name: "立即发送" })).toBeNull();
    expect(screen.queryByRole("button", { name: "立即插入当前回合" })).toBeNull();
  });
});

describe("持久排队消息", () => {
  it("保存正文与附件编辑后的唯一版本", async () => {
    const props = renderQueue(item({
      draft: {
        prompt: "旧正文",
        attachments: [{ path: "C:/a.png", name: "a.png", image: true }],
      },
    }));
    vi.mocked(promptQueueEdit).mockResolvedValue(true);
    fireEvent.click(screen.getByRole("button", { name: "编辑" }));
    fireEvent.change(screen.getByRole("textbox", { name: "编辑排队消息" }), { target: { value: "新正文" } });
    fireEvent.click(screen.getByRole("button", { name: "移除附件 a.png" }));
    fireEvent.click(screen.getByRole("button", { name: "保存" }));
    await waitFor(() => expect(promptQueueEdit).toHaveBeenCalledWith(42, 1, { prompt: "新正文", attachments: [] }));
    expect(props.onError).not.toHaveBeenCalled();
  });

  it("排着时附件在正文下面一行：图片小缩略图、文件写名字，不再只写「N 个附件」", () => {
    renderQueue(item({
      draft: {
        prompt: "看这两个",
        attachments: [{ path: "C:/shot.png", name: "shot.png", image: true }, { path: "C:/spec.pdf", name: "spec.pdf", image: false }],
      },
    }));
    expect(document.querySelector(".chat-queue-thumb img")).not.toBeNull();
    expect(screen.getByText("spec.pdf")).toBeTruthy();
    expect(screen.queryByText(/个附件/)).toBeNull();
    // 只读：排着时不在这一行直接删附件，删要进编辑。
    expect(screen.queryByRole("button", { name: /移除附件/ })).toBeNull();
  });

  it("编辑时可以选文件加附件，保存的是加上之后的版本", async () => {
    renderQueue(item({ draft: { prompt: "旧正文", attachments: [{ path: "C:/a.png", name: "a.png", image: true }] } }));
    vi.mocked(open).mockResolvedValue(["C:/b.log"] as never);
    vi.mocked(promptQueueEdit).mockResolvedValue(true);
    fireEvent.click(screen.getByRole("button", { name: "编辑" }));
    fireEvent.click(screen.getByRole("button", { name: "添加图片或文件" }));
    await waitFor(() => expect(screen.getByText("b.log")).toBeTruthy());
    fireEvent.click(screen.getByRole("button", { name: "保存" }));
    await waitFor(() => expect(promptQueueEdit).toHaveBeenCalledWith(42, 1, {
      prompt: "旧正文",
      attachments: [{ path: "C:/a.png", name: "a.png", image: true }, { path: "C:/b.log", name: "b.log", image: false }],
    }));
  });

  it("编辑时往框里粘贴截图就加成附件，正文不变", async () => {
    renderQueue(item({ draft: { prompt: "旧正文", attachments: [] } }));
    vi.mocked(savePastedAttachment).mockResolvedValue("C:/tmp/image.png");
    vi.mocked(promptQueueEdit).mockResolvedValue(true);
    fireEvent.click(screen.getByRole("button", { name: "编辑" }));
    const box = screen.getByRole("textbox", { name: "编辑排队消息" });
    const file = new File([new Uint8Array([1, 2, 3])], "image.png", { type: "image/png" });
    fireEvent.paste(box, { clipboardData: { files: [file], getData: () => "" } });
    await waitFor(() => expect(document.querySelector(".chat-attachment.is-image")).not.toBeNull());
    fireEvent.click(screen.getByRole("button", { name: "保存" }));
    await waitFor(() => expect(promptQueueEdit).toHaveBeenCalledWith(42, 1, {
      prompt: "旧正文",
      attachments: [{ path: "C:/tmp/image.png", name: "image.png", image: true, size: 3 }],
    }));
  });

  it("取消已被领取的消息时如实报错", async () => {
    const props = renderQueue();
    vi.mocked(promptQueueCancel).mockResolvedValue(false);
    fireEvent.click(screen.getByRole("button", { name: "取消排队" }));
    await waitFor(() => expect(props.onError).toHaveBeenCalledWith("queue/not_cancellable"));
  });

  it("正在投递时不给编辑和取消排队入口，但发送卡死时仍可仅隐藏", async () => {
    const props = renderQueue(item({ state: "delivering" }));
    expect(screen.queryByRole("button", { name: "编辑" })).toBeNull();
    expect(screen.queryByRole("button", { name: "取消排队" })).toBeNull();
    expect(screen.queryByRole("button", { name: "立即发送" })).toBeNull();
    expect(props.onDeliver).not.toHaveBeenCalled();

    vi.mocked(promptQueueFinish).mockResolvedValue(true);
    vi.mocked(promptQueueCancel).mockResolvedValue(true);
    fireEvent.click(screen.getByRole("button", { name: "隐藏" }));
    await waitFor(() => expect(promptQueueCancel).toHaveBeenCalledWith(42, 1));
    expect(promptQueueFinish).toHaveBeenCalledWith(42, 1, false, 100);
    expect(props.onError).not.toHaveBeenCalled();
  });

  it("卡住的消息可放回输入框，但不自动重发", async () => {
    const props = renderQueue(item({ state: "delivering" }));
    vi.mocked(promptQueueFinish).mockResolvedValue(true);
    vi.mocked(promptQueueCancel).mockResolvedValue(true);
    fireEvent.click(screen.getByRole("button", { name: "放回输入框" }));
    await waitFor(() => expect(props.onRestore).toHaveBeenCalledWith(expect.objectContaining({ id: 1 })));
    expect(promptQueueFinish).toHaveBeenCalledWith(42, 1, false, 100);
    expect(props.onRetry).not.toHaveBeenCalled();
    expect(props.onDeliver).not.toHaveBeenCalled();
  });

  it("投递失败可清理，不必先重发", async () => {
    const props = renderQueue(item({ state: "failed" }));
    vi.mocked(promptQueueCancel).mockResolvedValue(true);
    fireEvent.click(screen.getByRole("button", { name: "隐藏" }));
    await waitFor(() => expect(promptQueueCancel).toHaveBeenCalledWith(42, 1));
    expect(promptQueueFinish).not.toHaveBeenCalled();
    expect(props.onRetry).not.toHaveBeenCalled();
    expect(props.onError).not.toHaveBeenCalled();
  });
});

describe("排队标题行：折叠、全部继续、全部清空", () => {
  const paused = (): QueuedPromptDto[] => three().map((entry) => ({ ...entry, state: "paused" }));

  it("点标题行收起整块，再点展开", () => {
    renderQueue(three());
    const fold = screen.getByRole("button", { name: /待发送/ });
    expect(fold.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(fold);
    expect(fold.getAttribute("aria-expanded")).toBe("false");
    expect((screen.getByText("二").closest("ul") as HTMLUListElement).hidden).toBe(true);
    expect(fold.textContent).toContain("3");
    fireEvent.click(fold);
    expect((screen.getByText("二").closest("ul") as HTMLUListElement).hidden).toBe(false);
  });

  it("标题写状态和条数，旁边一句说明何时发出", () => {
    renderQueue(item());
    expect(screen.getByRole("button", { name: /待发送/ }).textContent).toContain("1");
    expect(screen.getByText("当前回合结束后按顺序发出")).toBeTruthy();
  });

  it("没按停止时不给全部继续、全部清空", () => {
    renderQueue(three());
    expect(screen.queryByRole("button", { name: "全部继续" })).toBeNull();
    expect(screen.queryByRole("button", { name: "全部清空" })).toBeNull();
  });

  it("全部继续走单条发送的路径，只交队首，其余留给自动续发按序发出", () => {
    const props = renderQueue(paused(), { heldByStop: true });
    fireEvent.click(screen.getByRole("button", { name: "全部继续" }));
    expect(props.onDeliver).toHaveBeenCalledTimes(1);
    expect(props.onDeliver).toHaveBeenCalledWith(expect.objectContaining({ id: 1 }));
    expect(promptQueueRelease).not.toHaveBeenCalled();
  });

  it("队首已放回、后面还有扣下的：先整批放回再交队首", async () => {
    const entries = paused();
    entries[0] = { ...entries[0], state: "held" };
    vi.mocked(promptQueueRelease).mockResolvedValue();
    const props = renderQueue(entries, { heldByStop: true });
    fireEvent.click(screen.getByRole("button", { name: "全部继续" }));
    await waitFor(() => expect(props.onDeliver).toHaveBeenCalledWith(expect.objectContaining({ id: 1 })));
    expect(promptQueueRelease).toHaveBeenCalledWith(42);
  });

  it("全部清空逐条取消还在等的，不弹确认", async () => {
    vi.mocked(promptQueueCancel).mockResolvedValue(true);
    const entries = [...paused(), item({ id: 4, state: "failed", draft: { prompt: "四", attachments: [] } })];
    const props = renderQueue(entries, { heldByStop: true });
    fireEvent.click(screen.getByRole("button", { name: "全部清空" }));
    await waitFor(() => expect(props.onChanged).toHaveBeenCalled());
    expect(vi.mocked(promptQueueCancel).mock.calls).toEqual([[42, 1], [42, 2], [42, 3]]);
    expect(props.onError).not.toHaveBeenCalled();
  });

  it("全部清空有被拒的报错，但其余照样清掉", async () => {
    vi.mocked(promptQueueCancel).mockResolvedValueOnce(true).mockResolvedValueOnce(false).mockResolvedValueOnce(true);
    const props = renderQueue(paused(), { heldByStop: true });
    fireEvent.click(screen.getByRole("button", { name: "全部清空" }));
    await waitFor(() => expect(props.onError).toHaveBeenCalledWith("queue/not_cancellable"));
    expect(promptQueueCancel).toHaveBeenCalledTimes(3);
  });
});
