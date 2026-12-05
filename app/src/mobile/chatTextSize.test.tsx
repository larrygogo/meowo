import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { CHAT_TEXT_DEFAULT, clampChatTextSize, desktopChatText, remoteChatText } from "../chatTextSize";
import { ChatTextSizeSheet } from "./TextSizeSheet";

const KEY = "meowo-remote-chat-text";
const rootVar = (name: string) => document.documentElement.style.getPropertyValue(name);

beforeEach(() => {
  localStorage.clear();
  remoteChatText.resetForTest();
  document.documentElement.removeAttribute("style");
});
afterEach(() => cleanup());

describe("对话文字大小的读写", () => {
  it("没存过时是默认 14、行距默认", () => {
    expect(remoteChatText.prefs()).toEqual({ size: CHAT_TEXT_DEFAULT, spacing: "default" });
    remoteChatText.boot();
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
    remoteChatText.set({ size: 30, spacing: "relaxed" });
    expect(JSON.parse(localStorage.getItem(KEY)!)).toEqual({ size: 24, spacing: "relaxed" });
    expect(rootVar("--m-chat-font")).toBe("24");
    expect(rootVar("--m-chat-line")).toBe("1.15");

    remoteChatText.resetForTest();
    expect(remoteChatText.prefs()).toEqual({ size: 24, spacing: "relaxed" });

    localStorage.setItem(KEY, JSON.stringify({ size: "big", spacing: "compact" }));
    remoteChatText.resetForTest();
    expect(remoteChatText.prefs()).toEqual({ size: 14, spacing: "compact" });

    localStorage.setItem(KEY, "{oops");
    remoteChatText.resetForTest();
    expect(remoteChatText.prefs()).toEqual({ size: 14, spacing: "default" });
  });

  it("手机和电脑各存一份，改一边不动另一边", () => {
    desktopChatText.resetForTest();
    remoteChatText.set({ size: 20 });
    expect(desktopChatText.prefs().size).toBe(14);
    desktopChatText.set({ size: 16 });
    expect(remoteChatText.prefs().size).toBe(20);
    expect(rootVar("--m-chat-font")).toBe("20");
    expect(rootVar("--chat-font")).toBe("16");
    expect(JSON.parse(localStorage.getItem("meowo-desktop-chat-text")!).size).toBe(16);
    expect(JSON.parse(localStorage.getItem(KEY)!).size).toBe(20);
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
    expect(remoteChatText.prefs().size).toBe(18);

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

  it("别处改了字号（比如设置页），面板跟着变", () => {
    render(<ChatTextSizeSheet onClose={() => {}} />);
    act(() => { remoteChatText.set({ size: 20 }); });
    expect((screen.getByRole("slider", { name: "文字大小" }) as HTMLInputElement).value).toBe("20");
  });
});
