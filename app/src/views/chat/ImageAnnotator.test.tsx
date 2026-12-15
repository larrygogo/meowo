import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { ImageAnnotator, pointToImage } from "./ImageAnnotator";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
  convertFileSrc: (path: string) => `asset://localhost/${encodeURIComponent(path)}`,
}));

beforeEach(() => {
  // jsdom 没有图片解码和 canvas:给一张 100×50 的假图,画布上下文为 null(画的那步跳过)。
  vi.stubGlobal("fetch", vi.fn(async () => ({ ok: true, blob: async () => new Blob() })));
  vi.stubGlobal("createImageBitmap", vi.fn(async () => ({ width: 100, height: 50, close: vi.fn() })));
  HTMLElement.prototype.setPointerCapture = () => {};
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("ImageAnnotator", () => {
  it("网络共享路径不读（不 fetch asset 协议），直接显示读取失败", async () => {
    render(<ImageAnnotator path="//attacker/s/x.png" onDone={() => {}} onClose={() => {}} />);
    await waitFor(() => expect(document.body.textContent).toContain("图片读取失败"));
    expect(fetch).not.toHaveBeenCalled();
  });

  it("没画框时按钮是「附上原图」,点了原样交回", async () => {
    const onDone = vi.fn();
    render(<ImageAnnotator path="C:\\tmp\\a.png" onDone={onDone} onClose={() => {}} />);
    const skip = await screen.findByRole("button", { name: "附上原图" });
    await waitFor(() => expect((skip as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(skip);
    expect(onDone).toHaveBeenCalledWith({ png: null, notes: [] });
  });

  it("框选后就地编辑，Enter 收起，点编号可改，Esc 先收起说明", async () => {
    const onClose = vi.fn();
    render(<ImageAnnotator path="C:/tmp/a.png" onDone={() => {}} onClose={onClose} />);
    const canvas = screen.getByLabelText("标注截图", { selector: "canvas" });
    await waitFor(() => expect(canvas.getAttribute("width")).toBe("100"));
    const draw = (x: number) => {
      fireEvent.pointerDown(canvas, { button: 0, clientX: x, clientY: 5, pointerId: 1 });
      fireEvent.pointerUp(canvas, { clientX: x + 30, clientY: 42, pointerId: 1 });
    };
    draw(2);
    const note = screen.getByRole("textbox");
    expect(note.closest(".chat-annotator-stage")).toBeTruthy();
    expect(document.activeElement).toBe(note);
    fireEvent.change(note, { target: { value: "第一处" } });
    fireEvent.keyDown(note, { key: "Enter", isComposing: true });
    expect(screen.getByRole("textbox")).toBe(note);
    fireEvent.keyDown(note, { key: "Enter" });
    expect(screen.queryByRole("textbox")).toBeNull();
    draw(55);
    expect(screen.getAllByRole("textbox")).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: /第一处/ }));
    expect(screen.getByDisplayValue("第一处")).toBeTruthy();
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Escape" });
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(onClose).not.toHaveBeenCalled();
  });

  it("高分屏按物理像素预览，放大时保留原图画布", async () => {
    vi.stubGlobal("devicePixelRatio", 2);
    render(<ImageAnnotator path="C:/tmp/a.png" onDone={() => {}} onClose={() => {}} />);
    const canvas = screen.getByLabelText("标注截图", { selector: "canvas" });
    await waitFor(() => expect(canvas.getAttribute("width")).toBe("100"));
    expect(canvas.style.width).toBe("50px");
    fireEvent.click(screen.getByRole("button", { name: "放大" }));
    expect(canvas.style.width).toBe("62.5px");
    expect(canvas.getAttribute("width")).toBe("100");
  });

  it("滚轮连续缩放，临时拖动与双指捏合都不会多画框", async () => {
    render(<ImageAnnotator path="C:/tmp/a.png" onDone={() => {}} onClose={() => {}} />);
    const canvas = screen.getByLabelText("标注截图", { selector: "canvas" });
    await waitFor(() => expect(canvas.getAttribute("width")).toBe("100"));
    fireEvent.wheel(canvas, { deltaY: -50, clientX: 30, clientY: 20 });
    const width = parseFloat(canvas.style.width);
    expect(width).toBeGreaterThan(100);
    expect(width).toBeLessThan(125);
    const down = (pointerId: number, x: number) => {
      fireEvent.pointerDown(canvas, { pointerId, pointerType: "touch", button: 0, clientX: x, clientY: 10 });
    };
    const up = (pointerId: number) => fireEvent.pointerUp(canvas, { pointerId, clientX: 80, clientY: 40 });
    down(1, 10);
    down(2, 40);
    fireEvent.pointerMove(canvas, { pointerId: 2, clientX: 70, clientY: 10 });
    up(2);
    up(1);
    expect(parseFloat(canvas.style.width)).toBeCloseTo(width * 2, 2);
    expect(screen.queryByRole("textbox")).toBeNull();
    fireEvent.keyDown(window, { code: "Space", key: " " });
    fireEvent.pointerDown(canvas, { pointerId: 3, pointerType: "mouse", button: 0, clientX: 1, clientY: 1 });
    up(3);
    fireEvent.keyUp(window, { code: "Space", key: " " });
    expect(screen.queryByRole("textbox")).toBeNull();
    fireEvent.pointerDown(canvas, { pointerId: 4, button: 0, clientX: 1, clientY: 1 });
    up(4);
    expect(screen.getByRole("textbox")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "撤销" }));
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.getByRole("button", { name: "附上原图" })).toBeTruthy();
  });

  it("太小的拖动不算，删除框同时收起说明", async () => {
    render(<ImageAnnotator path="C:\\tmp\\a.png" onDone={() => {}} onClose={() => {}} />);
    const canvas = screen.getByLabelText("标注截图", { selector: "canvas" });
    await waitFor(() => expect((screen.getByRole("button", { name: "附上原图" }) as HTMLButtonElement).disabled).toBe(false));
    fireEvent.pointerDown(canvas, { button: 0, clientX: 10, clientY: 10, pointerId: 1 });
    fireEvent.pointerUp(canvas, { clientX: 12, clientY: 12, pointerId: 1 });
    expect(screen.queryByPlaceholderText("添加说明（可选）")).toBeNull();

    fireEvent.pointerDown(canvas, { button: 0, clientX: 10, clientY: 10, pointerId: 1 });
    fireEvent.pointerMove(canvas, { clientX: 40, clientY: 30, pointerId: 1 });
    fireEvent.pointerUp(canvas, { clientX: 60, clientY: 40, pointerId: 1 });
    expect(screen.getByPlaceholderText("添加说明（可选）")).toBeTruthy();
    expect(screen.getByRole("button", { name: "附上" })).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "删除框" }));
    expect(screen.queryByPlaceholderText("添加说明（可选）")).toBeNull();
  });

  it("图读不出来时给提示,不留一块空画布", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => ({ ok: false, status: 404 })));
    render(<ImageAnnotator path="C:\\tmp\\gone.png" onDone={() => {}} onClose={() => {}} />);
    expect(await screen.findByText("图片读取失败，无法标注")).toBeTruthy();
  });

  it("手机上画布被缩到屏幕宽：按显示大小换算，框落在手指下；图外的点贴边", () => {
    // 原图 1000×500，按 380×190 显示。
    const rect = { left: 10, top: 20, width: 380, height: 190 };
    const image = { width: 1000, height: 500 };
    expect(pointToImage(rect, image, { x: 10 + 190, y: 20 + 95 })).toEqual({ x: 500, y: 250 });
    expect(pointToImage(rect, image, { x: 0, y: 999 })).toEqual({ x: 0, y: 500 });
  });
});
