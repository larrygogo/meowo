import { afterEach, describe, expect, it } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useRef, useState } from "react";
import { enterIntent, enterKeyHint, useHistoryRecall, type EnterIntent } from "./promptKeys";

const setRemote = (on: boolean) => { (globalThis as Record<string, unknown>).__MEOWO_REMOTE__ = on || undefined; };
const realMatchMedia = window.matchMedia;
const touch = (coarse: boolean) => {
  window.matchMedia = ((query: string) => ({ matches: coarse && query === "(pointer: coarse)" })) as never;
};
afterEach(() => { cleanup(); setRemote(false); window.matchMedia = realMatchMedia; });

function intentOf(init: KeyboardEventInit & { keyCode?: number }): EnterIntent {
  let got: EnterIntent = null;
  render(<textarea data-testid="box" onKeyDown={(event) => { got = enterIntent(event); }} />);
  fireEvent.keyDown(screen.getByTestId("box"), init);
  cleanup();
  return got;
}

describe("enterIntent", () => {
  it("桌面：裸回车发送，Shift+Enter 换行，Ctrl/⌘+Enter 是带修饰的发送", () => {
    expect(intentOf({ key: "Enter" })).toBe("send");
    expect(intentOf({ key: "Enter", shiftKey: true })).toBeNull();
    expect(intentOf({ key: "Enter", ctrlKey: true })).toBe("modSend");
    expect(intentOf({ key: "Enter", metaKey: true })).toBe("modSend");
    expect(intentOf({ key: "a" })).toBeNull();
    expect(enterKeyHint()).toBe("send");
  });

  it("输入法选词的回车不算（isComposing 与 WebKit 的 keyCode 229）", () => {
    expect(intentOf({ key: "Enter", isComposing: true })).toBeNull();
    expect(intentOf({ key: "Enter", keyCode: 229 })).toBeNull();
    expect(intentOf({ key: "Enter", ctrlKey: true, isComposing: true })).toBeNull();
  });

  it("手机触屏：裸回车换行，Ctrl/⌘+Enter 仍发送", () => {
    setRemote(true);
    touch(true);
    expect(intentOf({ key: "Enter" })).toBeNull();
    expect(intentOf({ key: "Enter", ctrlKey: true })).toBe("modSend");
    expect(enterKeyHint()).toBe("enter");
  });

  it("电脑浏览器打开远程页（精确指针）：照旧回车发送", () => {
    setRemote(true);
    touch(false);
    expect(intentOf({ key: "Enter" })).toBe("send");
  });
});

function RecallBox({ history }: { history: string[] }) {
  const [text, setText] = useState("");
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const { recallKey, leaveRecall } = useHistoryRecall({ history, idle: !text.trim(), apply: setText, inputRef });
  return <textarea data-testid="box" ref={inputRef} value={text}
    onChange={(event) => { setText(event.target.value); leaveRecall(); }}
    onKeyDown={(event) => { recallKey(event); }} />;
}

describe("useHistoryRecall", () => {
  it("空框 ↑ 往前翻、↓ 往回，翻过最新回到空框", () => {
    render(<RecallBox history={["一", "二"]} />);
    const box = screen.getByTestId("box") as HTMLTextAreaElement;
    fireEvent.keyDown(box, { key: "ArrowUp" });
    expect(box.value).toBe("二");
    fireEvent.keyDown(box, { key: "ArrowUp" });
    expect(box.value).toBe("一");
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(box.value).toBe("二");
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(box.value).toBe("");
  });

  it("有草稿时 ↑ 不抢光标；手动编辑退出浏览态", () => {
    render(<RecallBox history={["一"]} />);
    const box = screen.getByTestId("box") as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "草稿" } });
    fireEvent.keyDown(box, { key: "ArrowUp" });
    expect(box.value).toBe("草稿");
  });
});
