import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render } from "@testing-library/react";
import { useEffect, useRef } from "react";
import type { ChatItem } from "../../api";
import { unseenKind, useStickToBottom } from "./useStickToBottom";

afterEach(cleanup);

/// jsdom 不做布局：滚动区与内层容器的几何量由测试给。
function geometry(el: HTMLElement, values: { scrollHeight: number; clientHeight: number; scrollTop?: number }) {
  Object.defineProperty(el, "scrollHeight", { configurable: true, value: values.scrollHeight });
  Object.defineProperty(el, "clientHeight", { configurable: true, value: values.clientHeight });
  if (values.scrollTop !== undefined) el.scrollTop = values.scrollTop;
}

const say = (id: string): ChatItem => ({ type: "assistant_text", id, timestamp: null, text: id });
const ask = (id: string): ChatItem => ({ type: "user_text", id, timestamp: null, text: id });
const viewOf = (items: ChatItem[]) => ({ items, idOf: (item: ChatItem) => item.id, kind: unseenKind });

let api: ReturnType<typeof useStickToBottom>;
function Harness({ items }: { items: ChatItem[] }) {
  const scrollRef = useRef<HTMLDivElement>(null);
  api = useStickToBottom({ scrollRef, visible: true, view: viewOf(items) });
  return (
    <div ref={scrollRef} data-testid="scroll" onScroll={api.onScroll}>
      <pre data-testid="inner" style={{ overflowY: "auto" }}>长输出</pre>
      {!api.atBottom && <button type="button">回到最新{api.unseenCount > 0 ? ` ${api.unseenCount}` : ""}</button>}
    </div>
  );
}

describe("useStickToBottom", () => {
  it("滚轮落在内层滚动区后来了新内容：不再吸底，但「回到最新」和未读数会出现", () => {
    const view = render(<Harness items={[say("a1")]} />);
    const scroll = view.getByTestId("scroll");
    const inner = view.getByTestId("inner");
    // 主区贴着底；内层 pre 自己有滚动余量。
    geometry(scroll, { scrollHeight: 1000, clientHeight: 400, scrollTop: 600 });
    geometry(inner, { scrollHeight: 900, clientHeight: 200, scrollTop: 0 });
    act(() => { inner.dispatchEvent(new WheelEvent("wheel", { deltaY: 40, bubbles: true })); });
    expect(api.followRef.current).toBe(false);
    // 此刻主区还在底部，钮不出现。
    expect(view.queryByRole("button")).toBeNull();

    // 新内容到达，主区内容长高了 500px，没有任何主区滚动事件。
    geometry(scroll, { scrollHeight: 1500, clientHeight: 400 });
    view.rerender(<Harness items={[say("a1"), ask("u2"), say("a3")]} />);
    // 没被拽到底……
    expect(scroll.scrollTop).toBe(600);
    // ……但有出口，且数得出新来了两条。此前这里什么都不出现。
    expect(view.getByRole("button").textContent).toBe("回到最新 2");

    act(() => { api.jumpToLatest(); });
    expect(view.queryByRole("button")).toBeNull();
    expect(api.followRef.current).toBe(true);
  });

  it("主区向上滚轮后、scroll 事件前来了新内容：不抢回底部", () => {
    const view = render(<Harness items={[say("a1"), say("a2")]} />);
    const scroll = view.getByTestId("scroll");
    geometry(scroll, { scrollHeight: 1000, clientHeight: 400, scrollTop: 600 });

    act(() => { scroll.dispatchEvent(new WheelEvent("wheel", { deltaY: -120, bubbles: true })); });
    expect(api.followRef.current).toBe(false);
    // 浏览器已经改变滚动位置，但异步 scroll 事件尚未派发；运行中的下一批内容此时到达。
    scroll.scrollTop = 480;
    geometry(scroll, { scrollHeight: 1100, clientHeight: 400 });
    view.rerender(<Harness items={[say("a1"), say("a2"), say("a3")]} />);

    expect(scroll.scrollTop).toBe(480);
    expect(view.getByRole("button").textContent).toBe("回到最新 1");
  });

  it("连续小幅上滚时，运行条刷新和新消息都不会把前几步拉回去，滚回末尾后继续跟随", async () => {
    const view = render(<Harness items={[say("a1")]} />);
    const scroll = view.getByTestId("scroll");
    geometry(scroll, { scrollHeight: 1000, clientHeight: 400, scrollTop: 600 });
    fireEvent.scroll(scroll);
    // Chromium 实测：每次只上滚 20px，下一次运行条转圈的文本变化就把 580 写回 600。
    for (const top of [580, 560]) {
      fireEvent.wheel(scroll, { deltaY: -20 });
      scroll.scrollTop -= 20;
      fireEvent.scroll(scroll);
      view.getByTestId("inner").textContent = String(top);
      await act(async () => { await Promise.resolve(); await new Promise(requestAnimationFrame); });
      expect(scroll.scrollTop).toBe(top);
    }

    geometry(scroll, { scrollHeight: 1100, clientHeight: 400 });
    view.rerender(<Harness items={[say("a1"), say("a2")]} />);
    expect(scroll.scrollTop).toBe(560);
    expect(view.getByRole("button").textContent).toBe("回到最新 1");

    scroll.scrollTop = 699.5;
    fireEvent.scroll(scroll);
    geometry(scroll, { scrollHeight: 1200, clientHeight: 400 });
    view.rerender(<Harness items={[say("a1"), say("a2"), say("a3")]} />);
    expect(scroll.scrollTop).toBe(1200);
    expect(view.queryByRole("button")).toBeNull();
  });

  it("上滚再等量滚回，按钮收起后刚好到底，即使没有第二次 scroll 也恢复跟随", () => {
    const view = render(<Harness items={[say("a1")]} />);
    const scroll = view.getByTestId("scroll");
    geometry(scroll, { scrollHeight: 1000, clientHeight: 400, scrollTop: 600 });
    // Chromium 实测：悬浮钮参与排版，滚回原位时量到距底 28px，收起后才是 0。
    Object.defineProperty(scroll, "scrollHeight", { get: () => scroll.querySelector("button") ? 1028 : 1000 });
    fireEvent.scroll(scroll);
    scroll.scrollTop -= 120;
    fireEvent.scroll(scroll);
    expect(scroll.scrollHeight).toBe(1028);
    scroll.scrollTop += 120;
    fireEvent.scroll(scroll);
    expect(scroll.scrollHeight).toBe(1000);
    expect(api.followRef.current).toBe(true);
  });

  it("触摸小幅上滑，惯性结束时仍保留阅读位置", () => {
    vi.useFakeTimers();
    try {
      const view = render(<Harness items={[say("a1")]} />);
      const scroll = view.getByTestId("scroll");
      geometry(scroll, { scrollHeight: 1000, clientHeight: 400, scrollTop: 600 });
      fireEvent.scroll(scroll);
      fireEvent.touchStart(scroll);
      scroll.scrollTop = 575;
      fireEvent.scroll(scroll);
      fireEvent.touchEnd(scroll);
      act(() => { vi.advanceTimersByTime(250); });
      expect(api.touchingRef.current).toBe(false);
      geometry(scroll, { scrollHeight: 1100, clientHeight: 400 });
      view.rerender(<Harness items={[say("a1"), say("a2")]} />);
      expect(scroll.scrollTop).toBe(575);
      expect(view.getByRole("button").textContent).toBe("回到最新 1");
    } finally {
      vi.useRealTimers();
    }
  });

  it("贴底时 Ctrl/⌘+向上滚轮（调字号）：主区没滚，不释放跟随，字号变大后照旧吸底", () => {
    const view = render(<Harness items={[say("a1")]} />);
    const scroll = view.getByTestId("scroll");
    const inner = view.getByTestId("inner");
    geometry(scroll, { scrollHeight: 1000, clientHeight: 400, scrollTop: 600 });
    geometry(inner, { scrollHeight: 900, clientHeight: 200, scrollTop: 300 });

    act(() => { scroll.dispatchEvent(new WheelEvent("wheel", { deltaY: -120, ctrlKey: true, bubbles: true })); });
    act(() => { scroll.dispatchEvent(new WheelEvent("wheel", { deltaY: -120, metaKey: true, bubbles: true })); });
    act(() => { inner.dispatchEvent(new WheelEvent("wheel", { deltaY: -120, ctrlKey: true, bubbles: true })); });
    expect(api.followRef.current).toBe(true);

    // 字号放大，内容长高 300px；没有主区滚动事件（真实环境由 ResizeObserver 触发吸底，这里借新内容那条路）。
    geometry(scroll, { scrollHeight: 1300, clientHeight: 400 });
    view.rerender(<Harness items={[say("a1"), say("a2")]} />);
    expect(scroll.scrollTop).toBe(1300);
    expect(view.queryByRole("button")).toBeNull();
  });

  it("向上滚轮落在已到顶的 contain 内层盒上：滚轮传不到主区，不释放跟随；不设 contain 时照旧释放", () => {
    const view = render(<Harness items={[say("a1")]} />);
    const scroll = view.getByTestId("scroll");
    const inner = view.getByTestId("inner");
    geometry(scroll, { scrollHeight: 1000, clientHeight: 400, scrollTop: 600 });
    geometry(inner, { scrollHeight: 900, clientHeight: 200, scrollTop: 0 });

    // jsdom 不展开 overscroll-behavior 简写，这里直接给纵向长写（浏览器里 .chat-compact-summary 的简写会算出同值）。
    inner.style.setProperty("overscroll-behavior-y", "contain");
    act(() => { inner.dispatchEvent(new WheelEvent("wheel", { deltaY: -120, bubbles: true })); });
    expect(api.followRef.current).toBe(true);

    inner.style.removeProperty("overscroll-behavior-y");
    act(() => { inner.dispatchEvent(new WheelEvent("wheel", { deltaY: -120, bubbles: true })); });
    expect(api.followRef.current).toBe(false);
  });

  it("主区不足一屏时向上滚轮：没有真实滚动，不释放跟随", () => {
    const view = render(<Harness items={[say("a1")]} />);
    const scroll = view.getByTestId("scroll");
    geometry(scroll, { scrollHeight: 300, clientHeight: 400, scrollTop: 0 });

    act(() => { scroll.dispatchEvent(new WheelEvent("wheel", { deltaY: -120, bubbles: true })); });
    expect(api.followRef.current).toBe(true);
  });

  it("换会话时「回到最新」一并收掉：新会话不足一屏、没有滚动事件也不残留", () => {
    const view = render(<Harness items={[say("a1"), say("a2")]} />);
    const scroll = view.getByTestId("scroll");
    // 旧会话滚到了最顶上。
    geometry(scroll, { scrollHeight: 2000, clientHeight: 400, scrollTop: 0 });
    act(() => { scroll.dispatchEvent(new Event("scroll", { bubbles: true })); });
    expect(view.getByRole("button")).toBeTruthy();

    // 切到一个内容不足一屏的会话：scrollTop 仍是 0，不会再有滚动事件。
    geometry(scroll, { scrollHeight: 300, clientHeight: 400, scrollTop: 0 });
    act(() => { api.resetForSession(); });
    view.rerender(<Harness items={[say("b1")]} />);
    expect(view.queryByRole("button")).toBeNull();
  });
});

// 2026-12-09 用户：「回到最新」上的数字不准。
describe("未读数", () => {
  const tool = (id: string): ChatItem => ({ type: "tool_use", id, timestamp: null, name: "Bash", input: {} } as unknown as ChatItem);
  const scrollUp = (scroll: HTMLElement) => {
    geometry(scroll, { scrollHeight: 2000, clientHeight: 400, scrollTop: 300 });
    act(() => { scroll.dispatchEvent(new Event("scroll", { bubbles: true })); });
  };

  it("上翻后往前插更早的历史（加载更早、接续会话的前序段）：没有新消息就不出数字", () => {
    const view = render(<Harness items={[ask("u3"), say("a3")]} />);
    scrollUp(view.getByTestId("scroll"));
    expect(view.getByRole("button").textContent).toBe("回到最新");
    view.rerender(<Harness items={[ask("u1"), say("a1"), ask("u2"), say("a2"), ask("u3"), say("a3")]} />);
    expect(view.getByRole("button").textContent).toBe("回到最新");
    // 前插之后真来了新回复：照常数出来。
    view.rerender(<Harness items={[ask("u1"), say("a1"), ask("u2"), say("a2"), ask("u3"), say("a3"), ask("u4"), say("a4")]} />);
    expect(view.getByRole("button").textContent).toBe("回到最新 2");
  });

  it("Agent 一个回合里连说几段（中间夹工具调用）只算一条回复", () => {
    const view = render(<Harness items={[ask("u1")]} />);
    scrollUp(view.getByTestId("scroll"));
    view.rerender(<Harness items={[ask("u1"), say("a1"), tool("t1"), say("a2"), tool("t2"), say("a3")]} />);
    expect(view.getByRole("button").textContent).toBe("回到最新 1");
    view.rerender(<Harness items={[ask("u1"), say("a1"), tool("t1"), say("a2"), tool("t2"), say("a3"), ask("u2"), say("b1")]} />);
    expect(view.getByRole("button").textContent).toBe("回到最新 3");
  });

  it("读到的那条不在了（乐观回显换成真消息）：退回按总数差值算", () => {
    const view = render(<Harness items={[say("a1"), ask("echo")]} />);
    scrollUp(view.getByTestId("scroll"));
    view.rerender(<Harness items={[say("a1"), ask("u1"), say("a2")]} />);
    expect(view.getByRole("button").textContent).toBe("回到最新 1");
  });
});

// 2026-12-04 用户：对话模式下一滚动就马上回到末尾。对话会话页按 [sessionId, resetForSession] 重置，
// resetForSession 原先每次渲染都是新函数：上翻 → 「回到最新」出现引起重渲染 → 又被重置成跟随、钉回底部。
function SessionHarness({ items, sessionId }: { items: ChatItem[]; sessionId: number }) {
  const scrollRef = useRef<HTMLDivElement>(null);
  api = useStickToBottom({ scrollRef, visible: true, view: viewOf(items) });
  const { resetForSession } = api;
  useEffect(() => { resetForSession(); }, [sessionId, resetForSession]);
  return (
    <div ref={scrollRef} data-testid="scroll" onScroll={api.onScroll}>
      {!api.atBottom && <button type="button">回到最新</button>}
    </div>
  );
}

describe("对话会话页的换会话重置", () => {
  it("往上滚之后不会被重渲染拉回底部；只有真换了会话才重置", () => {
    const view = render(<SessionHarness items={[say("a1"), say("a2")]} sessionId={1} />);
    const scroll = view.getByTestId("scroll");
    geometry(scroll, { scrollHeight: 2000, clientHeight: 400, scrollTop: 1600 });
    const reset = api.resetForSession;
    act(() => { scroll.scrollTop = 300; scroll.dispatchEvent(new Event("scroll")); });
    expect(api.resetForSession).toBe(reset);
    expect(api.followRef.current).toBe(false);
    expect(view.getByRole("button").textContent).toBe("回到最新");
    // 运行中新内容不断到达（每次都重渲染）：仍停在原处。
    view.rerender(<SessionHarness items={[say("a1"), say("a2"), say("a3")]} sessionId={1} />);
    expect(scroll.scrollTop).toBe(300);
    expect(api.followRef.current).toBe(false);
    view.rerender(<SessionHarness items={[say("b1")]} sessionId={2} />);
    expect(api.followRef.current).toBe(true);
  });
});

// 回到会话停在「新消息」分隔线（newRows.tsx）：revealAt 只带原本跟着最新消息的人。
describe("revealAt：停到新消息分隔线", () => {
  const marker = (scroll: HTMLElement, top: number) => {
    const el = document.createElement("div");
    scroll.appendChild(el);
    el.getBoundingClientRect = () => ({ top, bottom: top + 20, left: 0, right: 0, width: 0, height: 20, x: 0, y: top, toJSON: () => ({}) });
    scroll.getBoundingClientRect = () => ({ top: 0, bottom: 400, left: 0, right: 0, width: 0, height: 400, x: 0, y: 0, toJSON: () => ({}) });
    return el;
  };

  it("跟着最新消息：停到线上方一点，「回到最新」出现、未读数是线下面的条数", () => {
    const view = render(<Harness items={[say("a1"), ask("u2"), say("a3"), ask("u4")]} />);
    const scroll = view.getByTestId("scroll");
    geometry(scroll, { scrollHeight: 3000, clientHeight: 400, scrollTop: 0 });
    const line = marker(scroll, 1200);
    act(() => { api.revealAt(line, "u2"); });
    expect(scroll.scrollTop).toBe(1188);
    expect(api.followRef.current).toBe(false);
    expect(view.getByRole("button").textContent).toBe("回到最新 3");
  });

  it("新内容一屏放得下（线离底部很近）：照旧停在底部", () => {
    const view = render(<Harness items={[say("a1")]} />);
    const scroll = view.getByTestId("scroll");
    geometry(scroll, { scrollHeight: 1000, clientHeight: 400, scrollTop: 600 });
    const line = marker(scroll, 650 - 600);
    act(() => { api.revealAt(line, "a1"); });
    expect(scroll.scrollTop).toBe(600);
    expect(api.followRef.current).toBe(true);
  });

  it("已经上翻在看别处：不动", () => {
    const view = render(<Harness items={[say("a1")]} />);
    const scroll = view.getByTestId("scroll");
    geometry(scroll, { scrollHeight: 3000, clientHeight: 400, scrollTop: 100 });
    act(() => { scroll.dispatchEvent(new Event("scroll", { bubbles: true })); });
    expect(api.followRef.current).toBe(false);
    const line = marker(scroll, 1500);
    act(() => { api.revealAt(line, "a1"); });
    expect(scroll.scrollTop).toBe(100);
  });
});
