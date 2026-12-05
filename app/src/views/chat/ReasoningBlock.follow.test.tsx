import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { cleanup, fireEvent, render } from "@testing-library/react";
import { ReasoningBlock } from "./Message";

afterEach(cleanup);

/// jsdom 不排版：框的内容高度、可视高度由测试按需钉上。
function sizeBox(el: HTMLElement, scrollHeight: number, clientHeight = 320) {
  Object.defineProperty(el, "scrollHeight", { configurable: true, get: () => scrollHeight });
  Object.defineProperty(el, "clientHeight", { configurable: true, get: () => clientHeight });
}

function openBlock(text: string, live: boolean) {
  const view = render(<ReasoningBlock id="r1" text={text} timestamp={null} live={live} />);
  const details = view.container.querySelector("details")!;
  details.open = true;
  fireEvent(details, new Event("toggle"));
  const body = view.container.querySelector<HTMLElement>(".chat-reasoning .chat-md")!;
  return { ...view, body };
}

describe("展开的思考过程", () => {
  it("限高 320px、框内滚动", () => {
    const css = readFileSync(resolve(__dirname, "../../styles.css"), "utf8");
    const rule = css.split(/\r?\n/).find((line) => line.startsWith(".chat-reasoning[open] .chat-md {")) ?? "";
    expect(rule).toContain("max-height: 320px");
    expect(rule).toContain("overflow-y: auto");
  });

  it("还在想时，新写的字到了框里也跟到最底下", () => {
    const { body, rerender } = openBlock("第一行", true);
    sizeBox(body, 900);
    rerender(<ReasoningBlock id="r1" text={"第一行\n第二行"} timestamp={null} live />);
    expect(body.scrollTop).toBe(900);
  });

  it("在框里往上翻过就不再拽回去，翻回框底接着跟", () => {
    const { body, rerender } = openBlock("a", true);
    sizeBox(body, 900);
    body.scrollTop = 100;
    fireEvent.scroll(body);
    rerender(<ReasoningBlock id="r1" text={"a\nb"} timestamp={null} live />);
    expect(body.scrollTop).toBe(100);
    body.scrollTop = 900 - 320;
    fireEvent.scroll(body);
    sizeBox(body, 1200);
    rerender(<ReasoningBlock id="r1" text={"a\nb\nc"} timestamp={null} live />);
    expect(body.scrollTop).toBe(1200);
  });

  it("想完的思考展开后停在开头，不往下拽", () => {
    const { body, rerender } = openBlock("done", false);
    sizeBox(body, 900);
    rerender(<ReasoningBlock id="r1" text={"done\nmore"} timestamp={null} live={false} />);
    expect(body.scrollTop).toBe(0);
  });
});
