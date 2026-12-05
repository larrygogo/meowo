import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import {
  CHAT_TEXT_DEFAULT,
  bootChatText,
  chatTextPrefs,
  clampChatTextSize,
  resetChatTextPrefsForTest,
  setChatTextPrefs,
} from "./chatTextSize";
import { installChatPinch, pinchedSize } from "./chatPinch";
import { ChatTextSizeSheet } from "./TextSizeSheet";

const KEY = "meowo-remote-chat-text";
const rootVar = (name: string) => document.documentElement.style.getPropertyValue(name);

beforeEach(() => {
  localStorage.clear();
  resetChatTextPrefsForTest();
  document.documentElement.removeAttribute("style");
});
afterEach(() => cleanup());

describe("对话文字大小的读写", () => {
  it("没存过时是默认 14、行距默认", () => {
    expect(chatTextPrefs()).toEqual({ size: CHAT_TEXT_DEFAULT, spacing: "default" });
    bootChatText();
    expect(rootVar("--m-chat-font")).toBe("14");
    expect(rootVar("--m-chat-line")).toBe("1");
  });

  it("取整并夹到 11–24，非数字回默认", () => {
    expect(clampChatTextSize(3)).toBe(11);
    expect(clampChatTextSize(99)).toBe(24);
    expect(clampChatTextSize(15.6)).toBe(16);
    expect(clampChatTextSize(Number.NaN)).toBe(14);
  });

  it("存进 localStorage，重新打开读得回来；存坏的项逐项回退", () => {
    setChatTextPrefs({ size: 30, spacing: "relaxed" });
    expect(JSON.parse(localStorage.getItem(KEY)!)).toEqual({ size: 24, spacing: "relaxed" });
    expect(rootVar("--m-chat-font")).toBe("24");
    expect(rootVar("--m-chat-line")).toBe("1.15");

    resetChatTextPrefsForTest();
    expect(chatTextPrefs()).toEqual({ size: 24, spacing: "relaxed" });

    localStorage.setItem(KEY, JSON.stringify({ size: "big", spacing: "compact" }));
    resetChatTextPrefsForTest();
    expect(chatTextPrefs()).toEqual({ size: 14, spacing: "compact" });

    localStorage.setItem(KEY, "{oops");
    resetChatTextPrefsForTest();
    expect(chatTextPrefs()).toEqual({ size: 14, spacing: "default" });
  });
});

describe("文字大小面板", () => {
  it("拖滑杆、点行距立刻改 CSS 变量并保存", () => {
    render(<ChatTextSizeSheet onClose={() => {}} />);
    expect(screen.getByRole("dialog", { name: "文字大小" })).toBeTruthy();
    expect(document.querySelector(".m-text-size-value")?.textContent).toBe("默认");
    const slider = screen.getByRole("slider", { name: "文字大小" }) as HTMLInputElement;
    expect(slider.min).toBe("11");
    expect(slider.max).toBe("24");

    fireEvent.change(slider, { target: { value: "18" } });
    expect(rootVar("--m-chat-font")).toBe("18");
    expect(document.querySelector(".m-text-size-value")?.textContent).toBe("18 pt");
    expect(chatTextPrefs().size).toBe(18);

    fireEvent.click(screen.getByRole("radio", { name: "紧凑" }));
    expect(rootVar("--m-chat-line")).toBe("0.9");
    expect(JSON.parse(localStorage.getItem(KEY)!)).toEqual({ size: 18, spacing: "compact" });
  });

  it("遮罩透明，点它仍关闭", () => {
    let closed = false;
    const { container } = render(<ChatTextSizeSheet onClose={() => { closed = true; }} />);
    const scrim = container.ownerDocument.querySelector(".chat-sheet-scrim")!;
    expect(scrim.classList.contains("is-clear")).toBe(true);
    fireEvent.click(scrim);
    expect(closed).toBe(true);
  });

  it("别处改了字号（比如捏合），面板跟着变", () => {
    render(<ChatTextSizeSheet onClose={() => {}} />);
    act(() => { setChatTextPrefs({ size: 20 }); });
    expect((screen.getByRole("slider", { name: "文字大小" }) as HTMLInputElement).value).toBe("20");
  });
});

describe("双指捏合", () => {
  it("换算按整点：两指距离翻倍字号翻倍，夹在范围内", () => {
    expect(pinchedSize(14, 100, 100)).toBe(14);
    expect(pinchedSize(14, 100, 115)).toBe(16);
    expect(pinchedSize(14, 100, 200)).toBe(24);
    expect(pinchedSize(14, 100, 40)).toBe(11);
    expect(pinchedSize(14, 0, 50)).toBe(14);
  });

  // jsdom 没有 Touch 构造器：拿普通 Event 挂上 touches，字段只给用到的几个。
  const touch = (target: Element, x: number, y: number) => ({ target, clientX: x, clientY: y });
  const fire = (target: Element, type: string, touches: ReturnType<typeof touch>[]) => {
    const event = new Event(type, { bubbles: true, cancelable: true });
    Object.defineProperty(event, "touches", { value: touches });
    target.dispatchEvent(event);
    return event;
  };

  const setup = () => {
    document.body.innerHTML = '<main class="chat-scroll"><p id="msg">hi</p></main><textarea id="ta"></textarea>';
    return { msg: document.getElementById("msg")!, ta: document.getElementById("ta")!, off: installChatPinch(document) };
  };

  it("对话区里捏合实时改字号，松手才保存", () => {
    const { msg, off } = setup();
    fire(msg, "touchstart", [touch(msg, 100, 100)]);
    fire(msg, "touchstart", [touch(msg, 100, 100), touch(msg, 200, 100)]);
    const move = fire(msg, "touchmove", [touch(msg, 80, 100), touch(msg, 220, 100)]);
    // 两指 100 → 140：14 × 1.4 = 19.6，取整 20。
    expect(move.defaultPrevented).toBe(true);
    expect(rootVar("--m-chat-font")).toBe("20");
    expect(localStorage.getItem(KEY)).toBeNull();

    fire(msg, "touchend", [touch(msg, 80, 100)]);
    expect(chatTextPrefs().size).toBe(20);
    expect(JSON.parse(localStorage.getItem(KEY)!).size).toBe(20);
    off();
  });

  it("捏小后又放回原样，不写存储、显示复位", () => {
    const { msg, off } = setup();
    fire(msg, "touchstart", [touch(msg, 100, 100), touch(msg, 200, 100)]);
    fire(msg, "touchmove", [touch(msg, 130, 100), touch(msg, 170, 100)]);
    expect(rootVar("--m-chat-font")).toBe("11");
    fire(msg, "touchmove", [touch(msg, 100, 100), touch(msg, 200, 100)]);
    fire(msg, "touchend", []);
    expect(rootVar("--m-chat-font")).toBe("14");
    expect(localStorage.getItem(KEY)).toBeNull();
    off();
  });

  it("对话区外的捏合不拦，留给浏览器整页缩放", () => {
    const { ta, msg, off } = setup();
    fire(ta, "touchstart", [touch(ta, 100, 100), touch(ta, 200, 100)]);
    const move = fire(ta, "touchmove", [touch(ta, 50, 100), touch(ta, 250, 100)]);
    expect(move.defaultPrevented).toBe(false);
    expect(rootVar("--m-chat-font")).toBe("");

    // 一指在对话里、一指在输入框上，同样不接管。
    fire(msg, "touchstart", [touch(msg, 100, 100), touch(ta, 200, 100)]);
    expect(fire(msg, "touchmove", [touch(msg, 50, 100), touch(ta, 250, 100)]).defaultPrevented).toBe(false);

    // iOS 的 gesture 事件：对话区里拦，区外不拦。
    expect(fire(msg, "gesturestart", []).defaultPrevented).toBe(true);
    expect(fire(ta, "gesturestart", []).defaultPrevented).toBe(false);
    off();
  });
});
