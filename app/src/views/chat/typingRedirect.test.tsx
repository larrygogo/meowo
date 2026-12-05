import { afterEach, describe, expect, it } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useRef, useState } from "react";
import { pushEscLayer } from "../../escLayers";
import { shouldFocusForEditingKey, shouldFocusForPaste, shouldRedirectTyping, useTypingRedirect } from "./typingRedirect";

const key = (over: Partial<Parameters<typeof shouldRedirectTyping>[0]> = {}) => ({
  key: "a", ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, defaultPrevented: false, target: document.body, ...over,
});

describe("打字转给输入框的判据", () => {
  it("可打印字符转过去，组合键、功能键、输入法组字中不拦", () => {
    expect(shouldRedirectTyping(key(), false)).toBe(true);
    expect(shouldRedirectTyping(key({ key: "中" }), false)).toBe(true);
    expect(shouldRedirectTyping(key({ ctrlKey: true }), false)).toBe(false);
    expect(shouldRedirectTyping(key({ metaKey: true }), true)).toBe(false);
    expect(shouldRedirectTyping(key({ altKey: true }), false)).toBe(false);
    // macOS 的 Option 是打特殊字符用的。
    expect(shouldRedirectTyping(key({ altKey: true, key: "å" }), true)).toBe(true);
    expect(shouldRedirectTyping(key({ key: "Enter" }), false)).toBe(false);
    expect(shouldRedirectTyping(key({ key: "Process", keyCode: 229 }), false)).toBe(false);
    expect(shouldRedirectTyping(key({ isComposing: true }), false)).toBe(false);
    expect(shouldRedirectTyping(key({ defaultPrevented: true }), false)).toBe(false);
  });

  it("「?」留给快捷键速查表", () => {
    expect(shouldRedirectTyping(key({ key: "?" }), false)).toBe(false);
  });

  it("输入控件、菜单项、选项、终端自己接键", () => {
    document.body.innerHTML = `<input id="i"/><div role="menuitem"><span id="m">x</span></div><div role="option" id="o"></div>
      <div class="managed-terminal"><div id="t"></div></div><div contenteditable="true" id="c"></div>`;
    for (const id of ["i", "m", "o", "t", "c"]) {
      expect(shouldRedirectTyping(key({ target: document.getElementById(id) }), false)).toBe(false);
    }
  });

  it("按钮上的空格是按下它，其他字符照样转", () => {
    document.body.innerHTML = `<button id="b">复制</button><main class="chat-scroll" id="s"></main>`;
    const button = document.getElementById("b");
    expect(shouldRedirectTyping(key({ key: " ", target: button }), false)).toBe(false);
    expect(shouldRedirectTyping(key({ key: "x", target: button }), false)).toBe(true);
    expect(shouldRedirectTyping(key({ key: " ", target: document.getElementById("s") }), false)).toBe(false);
  });

  it("Backspace / Delete 只聚焦；带修饰键的不管", () => {
    expect(shouldFocusForEditingKey(key({ key: "Backspace" }))).toBe(true);
    expect(shouldFocusForEditingKey(key({ key: "Delete" }))).toBe(true);
    expect(shouldFocusForEditingKey(key({ key: "Backspace", ctrlKey: true }))).toBe(false);
  });

  it("粘贴键按平台认", () => {
    expect(shouldFocusForPaste(key({ key: "v", ctrlKey: true }), false)).toBe(true);
    expect(shouldFocusForPaste(key({ key: "Insert", shiftKey: true }), false)).toBe(true);
    expect(shouldFocusForPaste(key({ key: "v", metaKey: true }), true)).toBe(true);
    expect(shouldFocusForPaste(key({ key: "v", ctrlKey: true }), true)).toBe(false);
    expect(shouldFocusForPaste(key({ key: "v", ctrlKey: true, altKey: true }), false)).toBe(false);
  });
});

function Harness({ active = true, overlay = false }: { active?: boolean; overlay?: boolean }) {
  const root = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const [value, setValue] = useState("你好");
  useTypingRedirect(root, input, () => active);
  return <>
    <div ref={root}>
      <p data-testid="msg">一条消息</p>
      <button type="button">复制</button>
      <div className={"chat-approval-overlay" + (overlay ? " is-active" : "")} />
      <textarea ref={input} aria-label="输入框" value={value} onChange={(event) => setValue(event.target.value)} />
    </div>
    <aside><button type="button">面板按钮</button></aside>
  </>;
}

const box = () => screen.getByLabelText("输入框") as HTMLTextAreaElement;

afterEach(() => {
  cleanup();
  document.body.innerHTML = "";
});

describe("useTypingRedirect", () => {
  it("焦点在消息上打字：字接在输入框光标处，焦点进输入框", () => {
    render(<Harness />);
    box().setSelectionRange(2, 2);
    const button = screen.getByRole("button", { name: "复制" });
    button.focus();
    fireEvent.keyDown(button, { key: "x" });
    expect(box().value).toBe("你好x");
    expect(document.activeElement).toBe(box());
  });

  it("焦点在 body 上、最近点的是对话区：照样转", () => {
    render(<Harness />);
    fireEvent.pointerDown(screen.getByTestId("msg"));
    fireEvent.keyDown(document.body, { key: "y" });
    expect(box().value).toBe("你好y");
  });

  it("刚点过右侧面板：不抢键", () => {
    render(<Harness />);
    fireEvent.pointerDown(screen.getByRole("button", { name: "面板按钮" }));
    fireEvent.keyDown(document.body, { key: "y" });
    expect(box().value).toBe("你好");
  });

  it("焦点在对话列之外的元素上：不抢键", () => {
    render(<Harness />);
    const outside = screen.getByRole("button", { name: "面板按钮" });
    outside.focus();
    fireEvent.keyDown(outside, { key: "y" });
    expect(box().value).toBe("你好");
  });

  it("Backspace 只聚焦不删，Ctrl+V 先聚焦", () => {
    render(<Harness />);
    const button = screen.getByRole("button", { name: "复制" });
    button.focus();
    fireEvent.keyDown(button, { key: "Backspace" });
    expect(box().value).toBe("你好");
    expect(document.activeElement).toBe(box());
    button.focus();
    fireEvent.keyDown(button, { key: "v", ctrlKey: true });
    expect(document.activeElement).toBe(box());
  });

  it("有弹层、有待处理的审批卡、或被停用时让位", () => {
    const { rerender } = render(<Harness overlay />);
    const button = () => screen.getByRole("button", { name: "复制" });
    fireEvent.keyDown(button(), { key: "1" });
    expect(box().value).toBe("你好");

    rerender(<Harness active={false} />);
    fireEvent.keyDown(button(), { key: "1" });
    expect(box().value).toBe("你好");

    rerender(<Harness />);
    const pop = pushEscLayer();
    fireEvent.keyDown(button(), { key: "1" });
    pop();
    expect(box().value).toBe("你好");
    fireEvent.keyDown(button(), { key: "1" });
    expect(box().value).toBe("你好1");
  });
});
