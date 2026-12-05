import { cleanup, fireEvent, render } from "@testing-library/react";
import { useRef } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { useDismissKeyboardOnDrag } from "./useDismissKeyboardOnDrag";

afterEach(cleanup);

function Page() {
  const scrollRef = useRef<HTMLElement>(null);
  useDismissKeyboardOnDrag(scrollRef);
  return (
    <>
      <main ref={scrollRef} data-testid="scroll"><p>消息</p></main>
      <textarea data-testid="input" />
    </>
  );
}

const touch = (y: number) => ({ touches: [{ clientY: y }] });

/// 手机上键盘弹着（输入框有焦点）时，手指拖动对话就收起键盘；轻触、没在输入时不动焦点。
describe("useDismissKeyboardOnDrag", () => {
  it("输入框有焦点时在对话区拖动超过 10px，输入框失焦（键盘收起），草稿还在", () => {
    const { getByTestId } = render(<Page />);
    const input = getByTestId("input") as HTMLTextAreaElement;
    input.value = "写了一半";
    input.focus();
    const scroll = getByTestId("scroll");
    fireEvent.touchStart(scroll, touch(300));
    fireEvent.touchMove(scroll, touch(296));
    expect(document.activeElement).toBe(input);
    fireEvent.touchMove(scroll, touch(280));
    expect(document.activeElement).not.toBe(input);
    expect(input.value).toBe("写了一半");
  });

  it("轻触（位移不到 10px）不收键盘", () => {
    const { getByTestId } = render(<Page />);
    const input = getByTestId("input");
    input.focus();
    const scroll = getByTestId("scroll");
    fireEvent.touchStart(scroll, touch(300));
    fireEvent.touchMove(scroll, touch(305));
    fireEvent.touchEnd(scroll);
    expect(document.activeElement).toBe(input);
  });

  it("没在输入时拖动对话，什么都不做", () => {
    const { getByTestId } = render(<Page />);
    const scroll = getByTestId("scroll");
    const before = document.activeElement;
    fireEvent.touchStart(scroll, touch(300));
    fireEvent.touchMove(scroll, touch(200));
    expect(document.activeElement).toBe(before);
  });
});
