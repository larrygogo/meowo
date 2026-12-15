import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { createRef } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { findQuoteSource, joinComposerQuotes, pickQuote, quoteBlock, QuoteSelection, splitComposerQuotes, splitUserQuotes } from "./QuoteSelection";

afterEach(() => {
  vi.unstubAllGlobals();
  cleanup();
  window.getSelection()?.removeAllRanges();
});

describe("引用块", () => {
  it("每行加 > ，空行留 >，多余空行收成一个", () => {
    expect(quoteBlock("第一行\n\n\n\n第二行\r\n第三行")).toBe("> 第一行\n>\n> 第二行\n> 第三行");
  });

  it("引用小框拼进发出去的原文：引用块在前、各段空一行；没有引用时正文原样", () => {
    expect(joinComposerQuotes([], "  原样  ")).toBe("  原样  ");
    expect(joinComposerQuotes(["第一段\n\n第二行", "另一句"], "会漏吗？")).toBe("> 第一段\n>\n> 第二行\n\n> 另一句\n\n会漏吗？");
    expect(joinComposerQuotes(["只有引用"], "  ")).toBe("> 只有引用\n\n");
  });

  it("原文装回输入框：引用行回到小框，其余进正文；拼了再拆得回原样", () => {
    expect(splitComposerQuotes("a > b\n没有引用")).toEqual({ quotes: [], own: "a > b\n没有引用" });
    const quotes = ["第一段\n\n第二行", "另一句"];
    expect(splitComposerQuotes(joinComposerQuotes(quotes, "会漏吗？"))).toEqual({ quotes, own: "会漏吗？" });
    expect(splitComposerQuotes(joinComposerQuotes(quotes, ""))).toEqual({ quotes, own: "" });
  });

  it("太长的引用截断并加省略号", () => {
    expect(quoteBlock("字".repeat(2100)).length).toBeLessThan(2010);
  });
});

describe("用户气泡拆出引用段", () => {
  it("引用块与正文交错的原文拆回引用段与正文段，引用前后的空行去掉", () => {
    const body = "> 第一段\n>\n> 第二行\n\n这句改哪？\n\n> 另一句\n\n会漏吗？";
    expect(splitUserQuotes(body)).toEqual([
      { quote: true, text: "第一段\n\n第二行" },
      { quote: false, text: "这句改哪？" },
      { quote: true, text: "另一句" },
      { quote: false, text: "会漏吗？" },
    ]);
  });

  it("缩进后的 > 和行内 > 不算引用", () => {
    expect(splitUserQuotes("if a > b\n  > 不是引用\n>不带空格也不是")).toEqual([
      { quote: false, text: "if a > b\n  > 不是引用\n>不带空格也不是" },
    ]);
  });
});

describe("引用小框找回原文", () => {
  afterEach(() => { document.body.innerHTML = ""; });

  function mount(html: string) {
    document.body.innerHTML = html;
    return document.getElementById("from")!;
  }

  it("忽略空白差异找到原文，从近往远找，只找这条消息之前的回复", () => {
    const from = mount(`
      <article class="chat-message is-assistant"><div class="chat-text" id="old"><p>规则都收进了 <code>login.ts</code></p></div></article>
      <article class="chat-message is-assistant"><div class="chat-text" id="near"><p>规则都收进了</p><p><code>login.ts</code>，删掉了重复判断</p></div></article>
      <article class="chat-message is-user"><button id="from">引用</button></article>
      <article class="chat-message is-assistant"><div class="chat-text"><p>规则都收进了 login.ts</p></div></article>`);
    const range = findQuoteSource(from, "规则都收进了\nlogin.ts")!;
    expect(range.toString().replace(/\s+/g, "")).toBe("规则都收进了login.ts");
    expect(document.getElementById("near")!.contains(range.startContainer)).toBe(true);
  });

  it("超长被截断的引用退回按开头定位；原文不在页面上返回 null", () => {
    const from = mount(`
      <article class="chat-message is-assistant"><div class="chat-text"><p>${"甲".repeat(50)}乙</p></div></article>
      <article class="chat-message is-user"><button id="from">引用</button></article>`);
    expect(findQuoteSource(from, `${"甲".repeat(50)}丙…`)).not.toBeNull();
    expect(findQuoteSource(from, "页面上没有的话")).toBeNull();
  });
});

describe("选中 AI 正文浮出「引用」", () => {
  beforeEach(() => {
    // jsdom 的 Range 没有布局：给个固定位置。
    Range.prototype.getBoundingClientRect = () => ({ top: 200, bottom: 220, left: 100, right: 300, width: 200, height: 20, x: 100, y: 200, toJSON: () => ({}) });
    vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => { cb(0); return 0; });
  });

  function mount(onQuote = vi.fn()) {
    const root = createRef<HTMLDivElement>();
    render(
      <div ref={root}>
        <article className="chat-message is-assistant"><div className="chat-text"><p id="a">另外我顺手把全局按钮圆角从 6 改成 8。</p></div></article>
        <article className="chat-message is-user"><div className="chat-text"><p id="u">我自己说的话</p></div></article>
        <article className="chat-message is-assistant"><div className="chat-text"><p id="b">另一条回复</p></div></article>
        <QuoteSelection root={root} onQuote={onQuote} />
      </div>,
    );
    return onQuote;
  }
  const select = (id: string, from = 0, to?: number) => {
    const node = document.getElementById(id)!.firstChild!;
    const range = document.createRange();
    range.setStart(node, from);
    range.setEnd(node, to ?? node.textContent!.length);
    const selection = window.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
    act(() => { document.dispatchEvent(new Event("selectionchange")); });
  };

  it("选中 AI 回复的一段：出现「引用」，点了把选中的字交出去并清掉选区", () => {
    const onQuote = mount();
    select("a", 3);
    const button = screen.getByRole("button", { name: "引用" });
    // 按下不清选区。
    expect(fireEvent.mouseDown(button)).toBe(false);
    fireEvent.click(button);
    expect(onQuote).toHaveBeenCalledWith("顺手把全局按钮圆角从 6 改成 8。");
    expect(window.getSelection()!.isCollapsed).toBe(true);
    expect(screen.queryByRole("button", { name: "引用" })).toBeNull();
  });

  it.each([700, 280])("触屏视口高度 %i 时给上下可能出现的系统菜单留空间", (height) => {
    vi.stubGlobal("matchMedia", () => ({ matches: true }));
    vi.stubGlobal("innerHeight", height);
    mount();
    select("a");
    const top = parseFloat(screen.getByRole("button", { name: "引用" }).style.top);
    expect(top).toBeGreaterThanOrEqual(8);
    expect(top + 36).toBeLessThanOrEqual(height - 8);
    expect(Math.max(top - 220, 200 - top - 36)).toBeGreaterThanOrEqual(72);
  });

  it("选的是用户自己的消息、或选区为空：不出按钮", () => {
    mount();
    select("u");
    expect(screen.queryByRole("button", { name: "引用" })).toBeNull();
    window.getSelection()!.removeAllRanges();
    act(() => { document.dispatchEvent(new Event("selectionchange")); });
    expect(screen.queryByRole("button", { name: "引用" })).toBeNull();
  });

  it("从一条回复拖选到另一条：不出按钮（中间夹着用户消息）", () => {
    mount();
    const range = document.createRange();
    range.setStart(document.getElementById("a")!.firstChild!, 2);
    range.setEnd(document.getElementById("b")!.firstChild!, 2);
    const selection = window.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
    act(() => { document.dispatchEvent(new Event("selectionchange")); });
    expect(screen.queryByRole("button", { name: "引用" })).toBeNull();
  });

  it("选区滚出对话区：按钮收起", () => {
    mount();
    const root = document.getElementById("a")!.closest("div")!.parentElement!.parentElement!;
    root.getBoundingClientRect = () => ({ top: 400, bottom: 900, left: 0, right: 800, width: 800, height: 500, x: 0, y: 400, toJSON: () => ({}) });
    select("a");
    expect(screen.queryByRole("button", { name: "引用" })).toBeNull();
  });

  it("pickQuote 只认传入的根节点里的正文", () => {
    mount();
    select("a");
    expect(pickQuote(document.createElement("div"))).toBeNull();
  });
});
