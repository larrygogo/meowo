import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { ChatItem } from "../../api";
import { FOLD_SESSION_LIMIT, foldScope, resetFoldMemory, revealItem, useRememberedOpen } from "./foldMemory";
import { Transcript } from "./Transcript";

afterEach(() => {
  cleanup();
  resetFoldMemory();
});

const thinking = (id: string): ChatItem[] => [{ type: "reasoning", id, timestamp: null, text: `想法 ${id}` }];

function openReasoning() {
  const details = document.querySelector("details.chat-reasoning") as HTMLDetailsElement;
  details.open = true;
  fireEvent(details, new Event("toggle"));
}

const reasoningOpen = () => (document.querySelector("details.chat-reasoning") as HTMLDetailsElement).open;

describe("foldMemory", () => {
  /// 对照 Kimi 的 history-state：切到别的会话看一眼再回来，刚展开的块原样还在。
  it("切走再回来，展开状态按会话还原", () => {
    const { rerender } = render(<Transcript sessionId={1} items={thinking("r1")} />);
    openReasoning();
    rerender(<Transcript sessionId={2} items={thinking("r2")} />);
    expect(reasoningOpen()).toBe(false);
    rerender(<Transcript sessionId={1} items={thinking("r1")} />);
    expect(reasoningOpen()).toBe(true);
  });

  it(`只记最近 ${FOLD_SESSION_LIMIT} 个会话，更早的淘汰`, () => {
    foldScope(1).set("fold:x", true);
    for (let id = 2; id <= FOLD_SESSION_LIMIT; id += 1) foldScope(id);
    // 再碰一次 1：它变成最近使用，下一个新会话挤掉的是 2。
    expect(foldScope(1).get("fold:x")).toBe(true);
    foldScope(FOLD_SESSION_LIMIT + 1);
    expect(foldScope(1).get("fold:x")).toBe(true);
    foldScope(2).set("fold:y", true);
    for (let id = 10; id < 10 + FOLD_SESSION_LIMIT; id += 1) foldScope(id);
    expect(foldScope(1).get("fold:x")).toBeUndefined();
  });
});

function Fold({ id, ids }: { id: string; ids: string[] }) {
  const [open] = useRememberedOpen(`fold:${id}`, false, (target) => ids.includes(target));
  return <div data-testid={id}>{open ? "open" : "closed"}</div>;
}

describe("跳到某一条（revealItem）", () => {
  it("已挂载的折叠：装着目标的展开，别的不动；按键名点到的也展开", () => {
    render(<><Fold id="a" ids={["t1"]} /><Fold id="b" ids={["t2"]} /><Fold id="c" ids={[]} /></>);
    act(() => revealItem("t1", ["fold:c"]));
    expect(screen.getByTestId("a").textContent).toBe("open");
    expect(screen.getByTestId("b").textContent).toBe("closed");
    expect(screen.getByTestId("c").textContent).toBe("open");
  });

  it("随后才挂载的内层折叠：挂载时认出目标就直接展开", () => {
    act(() => revealItem("t9", []));
    render(<Fold id="inner" ids={["t9"]} />);
    expect(screen.getByTestId("inner").textContent).toBe("open");
  });
});
