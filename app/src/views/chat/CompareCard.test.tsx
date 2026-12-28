import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ChatItem } from "../../api";
import { zh } from "../../i18n/zh";
import { focusShift, parseCompareReceipt } from "./CompareCard";
import { ToolActivity } from "./ToolActivity";
import { TurnLiveContext } from "./toolState";
import { Transcript } from "./Transcript";

vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/core")>()),
  convertFileSrc: (path: string) => `asset://local/${path}`,
}));

afterEach(cleanup);

const DIR = "C:\\Users\\me\\.meowo\\images\\sent\\";
const call = (id: string): Extract<ChatItem, { type: "tool_use" }> =>
  ({ type: "tool_use", id, timestamp: null, name: "mcp__meowo__compare_images", kind: "other", summary: "" } as Extract<ChatItem, { type: "tool_use" }>);
const result = (id: string, text: string, isError = false): Extract<ChatItem, { type: "tool_result" }> =>
  ({ type: "tool_result", id: `r-${id}`, timestamp: null, tool_use_id: id, text, is_error: isError });
const receipt = (summary: Record<string, unknown>, diff = true) => [
  "对照已发给用户……",
  "变化：0.80%（40 / 5000 像素）",
  `[Image: source: ${DIR}before.png]`,
  `[Image: source: ${DIR}after.png]`,
  ...(diff ? [`[Image: source: ${DIR}diff.png]`] : []),
  `[Image compare: ${JSON.stringify(summary)}]`,
].join("\n");
const CHANGED = { changed: "0.80%", before: [100, 50], after: [100, 50], bounds: [30, 20, 10, 4], caption: "按钮换成蓝色] 加高" };

describe("对照回执", () => {
  it("取出改前、改后、差异和摘要；说明里有 ] 也不截断", () => {
    const parsed = parseCompareReceipt(receipt(CHANGED))!;
    expect(parsed.before).toBe(`${DIR}before.png`);
    expect(parsed.after).toBe(`${DIR}after.png`);
    expect(parsed.diff).toBe(`${DIR}diff.png`);
    expect(parsed.summary).toEqual({ changed: "0.80%", before: [100, 50], after: [100, 50], bounds: [30, 20, 10, 4], caption: "按钮换成蓝色] 加高" });
  });

  it("没有变化时没有差异图；不是对照回执或摘要坏了返回 null", () => {
    const same = parseCompareReceipt(receipt({ changed: "0%", before: [20, 20], after: [20, 20], bounds: null, caption: null }, false))!;
    expect(same.diff).toBeNull();
    expect(same.summary?.bounds).toBeNull();
    expect(parseCompareReceipt(`[Image: source: ${DIR}a.png]`)).toBeNull();
    // 摘要坏了或丢了：照样给两张图，摘要为 null（Codex 转义输出时只还原了引用行）。
    expect(parseCompareReceipt(`[Image: source: ${DIR}a.png]\n[Image: source: ${DIR}b.png]\n[Image compare: {坏了]`)?.summary).toBeNull();
  });

  it("对照回执里的解析代码不会产生图片引用", () => {
    const text = [
      `let path = text.split("[Image: source: ").nth(1).and_then((rest) => rest.strip_suffix(']'));`,
      `[Image compare: ${JSON.stringify(CHANGED)}]`,
    ].join("\n");
    expect(parseCompareReceipt(text)).toBeNull();
  });
});

describe("对照卡", () => {
  const loadAll = () => document.querySelectorAll(".chat-compare img").forEach((img) => {
    Object.defineProperty(img, "naturalWidth", { value: 100 });
    Object.defineProperty(img, "naturalHeight", { value: 50 });
    fireEvent.load(img);
  });

  it("按统一工具名显示成对照卡：改前改后叠放、红框圈出变化范围、变化比例和说明", () => {
    render(<ToolActivity item={call("c1")} result={result("c1", receipt(CHANGED))} />);
    const imgs = [...document.querySelectorAll(".chat-compare-img")].map((img) => img.getAttribute("src"));
    expect(imgs).toEqual([`asset://local/${DIR}before.png`, `asset://local/${DIR}after.png`]);
    const box = document.querySelector(".chat-compare-box") as HTMLElement;
    expect(box.style.left).toBe("30%");
    expect(box.style.top).toBe("40%");
    expect(box.style.width).toBe("10%");
    expect(screen.getByText("变化 0.80%")).toBeTruthy();
    expect(screen.getByText("范围 10×4")).toBeTruthy();
    expect(screen.getByText("按钮换成蓝色] 加高")).toBeTruthy();
    expect(document.querySelector("details.chat-tool")).toBeNull();
  });

  it("键盘左右移动把手；切到差异显示差异图", () => {
    render(<ToolActivity item={call("c2")} result={result("c2", receipt(CHANGED))} />);
    const slider = screen.getByRole("slider");
    expect(slider.getAttribute("aria-valuenow")).toBe("50");
    fireEvent.keyDown(slider, { key: "ArrowLeft", shiftKey: true });
    expect(slider.getAttribute("aria-valuenow")).toBe("40");
    expect((document.querySelector(".chat-compare-after") as HTMLElement).style.clipPath).toBe("inset(0 0 0 40%)");
    fireEvent.click(screen.getByRole("button", { name: "差异" }));
    expect(document.querySelector(".chat-compare-img")?.getAttribute("src")).toBe(`asset://local/${DIR}diff.png`);
  });

  it("点击左右侧切换整图，双击打开大图", () => {
    render(<ToolActivity item={call("c3")} result={result("c3", receipt(CHANGED))} />);
    loadAll();
    const stage = document.querySelector(".chat-compare-stage")!;
    Object.defineProperty(stage, "getBoundingClientRect", { value: () => ({ left: 0, width: 100 }) });
    fireEvent.pointerDown(stage, { button: 0, pointerId: 1, clientX: 10 });
    fireEvent.pointerUp(stage, { pointerId: 1, clientX: 10 });
    expect(screen.getByRole("slider").getAttribute("aria-valuenow")).toBe("100");
    expect((document.querySelector(".chat-compare-after") as HTMLElement).style.clipPath).toBe("inset(0 0 0 100%)");
    fireEvent.pointerDown(stage, { button: 0, pointerId: 2, clientX: 90 });
    fireEvent.pointerUp(stage, { pointerId: 2, clientX: 90 });
    expect(screen.getByRole("slider").getAttribute("aria-valuenow")).toBe("0");
    expect((document.querySelector(".chat-compare-after") as HTMLElement).style.clipPath).toBe("inset(0 0 0 0%)");
    fireEvent.pointerDown(stage, { button: 0, pointerId: 3, clientX: 10 });
    fireEvent.pointerUp(stage, { pointerId: 3, clientX: 10 });
    expect(screen.getByRole("slider").getAttribute("aria-valuenow")).toBe("100");
    fireEvent.doubleClick(stage);
    expect(document.querySelector(".chat-lightbox")).toBeTruthy();
    expect(document.querySelector(".chat-lightbox-count")?.textContent).toBe("1 / 3");
    expect(document.querySelector(".chat-lightbox-caption")?.textContent).toBe("改前");
  });

  it("拖动后不被浏览器随后派发的点击改成整图", () => {
    render(<ToolActivity item={call("c11")} result={result("c11", receipt(CHANGED))} />);
    const stage = document.querySelector(".chat-compare-stage")!;
    Object.defineProperty(stage, "getBoundingClientRect", { value: () => ({ left: 0, width: 100 }) });
    fireEvent.pointerDown(stage, { button: 0, pointerId: 1, clientX: 50 });
    fireEvent.pointerMove(stage, { pointerId: 1, clientX: 60 });
    fireEvent.pointerUp(stage, { pointerId: 1, clientX: 60 });
    fireEvent.click(stage, { clientX: 60 });
    expect(screen.getByRole("slider").getAttribute("aria-valuenow")).toBe("60");
  });

  it("没有变化：写「没有变化」，不给差异切换和红框", () => {
    render(<ToolActivity item={call("c4")} result={result("c4", receipt({ changed: "0%", before: [20, 20], after: [20, 20], bounds: null, caption: null }, false))} />);
    expect(screen.getByText("没有变化")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "差异" })).toBeNull();
    expect(document.querySelector(".chat-compare-box")).toBeNull();
  });

  it("回执里没有摘要行（Codex 转义输出）：照样显示改前改后，不判失败、不写变化比例", () => {
    const text = [`[Image: source: ${DIR}before.png]`, `[Image: source: ${DIR}after.png]`].join("\n");
    render(<ToolActivity item={call("c8")} result={result("c8", text)} />);
    expect(document.querySelectorAll(".chat-compare-img")).toHaveLength(2);
    expect(screen.queryByText("对比图发送失败")).toBeNull();
    expect(document.querySelector(".chat-compare-stat")).toBeNull();
  });

  it("差异视图里按回车开的是差异图；差异图读不出来时退回滑动、去掉切换", () => {
    render(<ToolActivity item={call("c9")} result={result("c9", receipt(CHANGED))} />);
    loadAll();
    fireEvent.click(screen.getByRole("button", { name: "差异" }));
    fireEvent.keyDown(screen.getByRole("button", { name: zh.chat.compareSlider }), { key: "Enter" });
    expect(document.querySelector(".chat-lightbox-caption")?.textContent).toBe("差异");
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.error(document.querySelector(".chat-compare-img")!);
    expect(screen.queryByRole("button", { name: "差异" })).toBeNull();
    expect(document.querySelectorAll(".chat-compare-img")).toHaveLength(2);
  });

  it("长图的变化在下半截：画布上移让红框露出来；不是长图或没有变化时不动", () => {
    expect(focusShift(true, [20, 2340, 350, 220], 2600)).toBe("translateY(min(0px, max(calc(var(--compare-max) - 100%), calc(var(--compare-max) / 2 - 94.231%))))");
    expect(focusShift(false, [20, 2340, 350, 220], 2600)).toBeUndefined();
    expect(focusShift(true, null, 2600)).toBeUndefined();
  });

  it("整页长截图：标「长图」，舞台限高", () => {
    render(<ToolActivity item={call("c10")} result={result("c10", receipt({ ...CHANGED, before: [390, 2600], after: [390, 2600], bounds: [0, 0, 10, 10] }))} />);
    expect(document.querySelector(".chat-compare")?.getAttribute("data-tall")).toBe("true");
    expect(screen.getByText("长图")).toBeTruthy();
  });

  it("失败回执按原因给人话；没有回执时是正在对比", () => {
    const { unmount } = render(<ToolActivity item={call("c5")} result={result("c5", "[Image error: not_found] 找不到文件：C:\\a.png", true)} />);
    expect(screen.getByText("对比图发送失败")).toBeTruthy();
    unmount();
    render(<TurnLiveContext.Provider value="running"><ToolActivity item={call("c6")} /></TurnLiveContext.Provider>);
    expect(screen.getByText("正在对比图片…")).toBeTruthy();
  });

  it("排在正文里，不收进过程块", () => {
    const items: ChatItem[] = [
      { type: "user_text", id: "u", timestamp: null, text: "改按钮" },
      { type: "tool_use", id: "b1", timestamp: null, name: "Bash", kind: "run", summary: "npm run build" } as ChatItem,
      result("b1", "ok"),
      call("c7"), result("c7", receipt(CHANGED)),
      { type: "assistant_text", id: "a", timestamp: null, text: "好了" },
    ];
    render(<Transcript sessionId={1} items={items} />);
    const card = document.querySelector(".chat-compare")!;
    expect(card).toBeTruthy();
    expect(card.closest(".turn-fold-body, details")).toBeNull();
  });
});
