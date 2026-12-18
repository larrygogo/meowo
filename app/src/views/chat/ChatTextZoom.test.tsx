import { act, cleanup, fireEvent, render } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { useRef } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { desktopChatText } from "../../chatTextSize";
import { ChatTextZoom, HINT_MS, WHEEL_BURST_GAP_MS } from "./ChatTextZoom";

const mac = vi.hoisted(() => ({ on: false }));
vi.mock("../../platform", async (orig) => ({ ...(await orig<typeof import("../../platform")>()), isMac: () => mac.on }));

const KEY = "meowo-desktop-chat-text";
const fontVar = () => document.documentElement.style.getPropertyValue("--chat-font");

function Page({ active = true }: { active?: boolean }) {
  const scrollRef = useRef<HTMLDivElement>(null);
  return (
    <div className="chat-main">
      <main className="chat-scroll" ref={scrollRef} data-testid="scroll">
        <p data-testid="msg">hi</p>
        <div className="xterm" data-testid="term" />
      </main>
      <ChatTextZoom scrollRef={scrollRef} active={active} />
    </div>
  );
}

/** 一次 wheel；jsdom 的 WheelEvent 支持 deltaY/deltaMode/ctrlKey。返回事件，便于看 defaultPrevented。 */
function wheel(target: Element, deltaY: number, init: WheelEventInit = { ctrlKey: true }) {
  const event = new WheelEvent("wheel", { deltaY, bubbles: true, cancelable: true, ...init });
  act(() => { target.dispatchEvent(event); });
  return event;
}

const hint = () => document.querySelector(".chat-text-zoom-hint");

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date("2026-12-05T10:00:00Z"));
  localStorage.clear();
  desktopChatText.resetForTest();
  document.documentElement.removeAttribute("style");
  mac.on = false;
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

/** 隔开一段，下一下算新的一次滚动。 */
const pause = () => act(() => { vi.advanceTimersByTime(WHEEL_BURST_GAP_MS + 50); });

describe("对话区 Ctrl+滚轮改文字大小", () => {
  it("向上 +1、向下 -1，拦住默认行为（WebView 整页缩放）并保存", () => {
    const { getByTestId } = render(<Page />);
    const msg = getByTestId("msg");
    const up = wheel(msg, -100);
    expect(up.defaultPrevented).toBe(true);
    expect(fontVar()).toBe("15");
    pause();
    wheel(msg, -100);
    expect(desktopChatText.prefs().size).toBe(16);
    pause();
    wheel(msg, 100);
    expect(desktopChatText.prefs().size).toBe(15);
    expect(JSON.parse(localStorage.getItem(KEY)!).size).toBe(15);
    // 手机那份不动。
    expect(localStorage.getItem("meowo-remote-chat-text")).toBeNull();
  });

  it("触控板连发的小 delta 按累计 100px 才变一档；第一下立刻变", () => {
    const { getByTestId } = render(<Page />);
    const msg = getByTestId("msg");
    wheel(msg, -4);
    expect(desktopChatText.prefs().size).toBe(15);
    // 同一串里再来 24 × 4 = 96px，不够一档。
    for (let i = 0; i < 24; i++) { act(() => { vi.advanceTimersByTime(10); }); wheel(msg, -4); }
    expect(desktopChatText.prefs().size).toBe(15);
    act(() => { vi.advanceTimersByTime(10); });
    wheel(msg, -4);
    expect(desktopChatText.prefs().size).toBe(16);
    // 快速连拨的鼠标：每格 100px，一格一档。
    for (let i = 0; i < 3; i++) { act(() => { vi.advanceTimersByTime(30); }); wheel(msg, -100); }
    expect(desktopChatText.prefs().size).toBe(19);
    // 中途反向算新的一串，立刻变。
    act(() => { vi.advanceTimersByTime(10); });
    wheel(msg, 3);
    expect(desktopChatText.prefs().size).toBe(18);
  });

  it("行制 delta（deltaMode=1）按一行 40px 折算", () => {
    const { getByTestId } = render(<Page />);
    const msg = getByTestId("msg");
    wheel(msg, -1, { ctrlKey: true, deltaMode: 1 });
    expect(desktopChatText.prefs().size).toBe(15);
    act(() => { vi.advanceTimersByTime(10); });
    wheel(msg, -2, { ctrlKey: true, deltaMode: 1 });
    expect(desktopChatText.prefs().size).toBe(15);
    act(() => { vi.advanceTimersByTime(10); });
    wheel(msg, -1, { ctrlKey: true, deltaMode: 1 });
    expect(desktopChatText.prefs().size).toBe(16);
  });

  it("夹在 11–24，到头了照样拦住并提示", () => {
    const { getByTestId } = render(<Page />);
    const msg = getByTestId("msg");
    for (let i = 0; i < 15; i++) { pause(); wheel(msg, -100); }
    expect(desktopChatText.prefs().size).toBe(24);
    expect(hint()?.textContent).toBe("文字大小 24");
    for (let i = 0; i < 20; i++) { pause(); wheel(msg, 100); }
    expect(desktopChatText.prefs().size).toBe(11);
    pause();
    expect(wheel(msg, 100).defaultPrevented).toBe(true);
    expect(desktopChatText.prefs().size).toBe(11);
  });

  it("Ctrl+0 回默认", () => {
    const { getByTestId } = render(<Page />);
    wheel(getByTestId("msg"), -100);
    expect(desktopChatText.prefs().size).toBe(15);
    const zero = fireEvent.keyDown(window, { key: "0", ctrlKey: true });
    expect(zero).toBe(false); // 被 preventDefault
    expect(desktopChatText.prefs().size).toBe(14);
    expect(hint()?.textContent).toBe("文字大小 默认");
    // 不带修饰键的 0 不管。
    wheel(getByTestId("msg"), -100);
    expect(fireEvent.keyDown(window, { key: "0" })).toBe(true);
    expect(desktopChatText.prefs().size).toBe(15);
  });

  it("不按 Ctrl 的滚轮不拦，留给正常滚动", () => {
    const { getByTestId } = render(<Page />);
    const event = wheel(getByTestId("msg"), -100, {});
    expect(event.defaultPrevented).toBe(false);
    expect(fontVar()).toBe("");
  });

  it("终端（xterm）里的 Ctrl+滚轮不拦", () => {
    const { getByTestId } = render(<Page />);
    const event = wheel(getByTestId("term"), -100);
    expect(event.defaultPrevented).toBe(false);
    expect(fontVar()).toBe("");
  });

  it("对话页不在前台时不接管", () => {
    const { getByTestId } = render(<Page active={false} />);
    expect(wheel(getByTestId("msg"), -100).defaultPrevented).toBe(false);
    expect(fireEvent.keyDown(window, { key: "0", ctrlKey: true })).toBe(true);
    expect(hint()).toBeNull();
  });

  it("macOS 上认 ⌘，不认 Ctrl", () => {
    mac.on = true;
    const { getByTestId } = render(<Page />);
    const msg = getByTestId("msg");
    expect(wheel(msg, -100).defaultPrevented).toBe(false);
    expect(wheel(msg, -100, { metaKey: true }).defaultPrevented).toBe(true);
    expect(desktopChatText.prefs().size).toBe(15);
  });

  it("提示出现、读屏播报，1 秒后淡出", () => {
    const { getByTestId } = render(<Page />);
    const el = hint()!;
    // 播报区先在，内容后填，读屏才稳定播报。
    expect(el.getAttribute("role")).toBe("status");
    expect(el.getAttribute("aria-live")).toBe("polite");
    expect(el.classList.contains("is-shown")).toBe(false);
    wheel(getByTestId("msg"), -100);
    expect(el.classList.contains("is-shown")).toBe(true);
    expect(el.textContent).toBe("文字大小 15");
    act(() => { vi.advanceTimersByTime(HINT_MS + 10); });
    expect(el.classList.contains("is-shown")).toBe(false);
  });
});

// 两种对话页都要接上：终端会话的旧对话页（ConversationView 里的 main.chat-scroll）和对话会话（ChatSessionPage）。
// 整页渲染依赖太多，这里按源码钉住「挂了组件、传的是滚动区那个 ref」。
describe("两种对话页都接上了", () => {
  const views = join(dirname(fileURLToPath(import.meta.url)), "..");
  it.each([["../features/conversation/ConversationView.tsx"], ["chatsession/ChatSessionPage.tsx"]])("%s", (file) => {
    const src = readFileSync(join(views, file), "utf8");
    expect(src).toMatch(/<main className="chat-scroll" ref=\{scrollRef\}/);
    expect(src).toMatch(/<ChatTextZoom scrollRef=\{scrollRef\} active=\{/);
  });

  it("桌面字号梯在 --cc-ui 上再乘「字号/14」，默认 14 时系数为 1", () => {
    const css = readFileSync(join(views, "..", "styles.css"), "utf8");
    expect(css).toContain("--chat-k: calc(var(--chat-font, 14) / 14);");
    for (const [name, px] of [["2xs", 11], ["xs", 12], ["sm", 13], ["base", 14], ["lg", 16]]) {
      expect(css).toContain(`--text-${name}: calc(${px}px * var(--cc-ui) * var(--chat-k));`);
    }
  });
});
