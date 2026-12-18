import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { createRef } from "react";
import type { ChatItem } from "../../api";
import { TooltipLayer } from "../../Tooltip";
import { UserMessageNav, userNavEntries } from "./UserMessageNav";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
  convertFileSrc: (path: string) => `asset://localhost/${encodeURIComponent(path)}`,
}));

const user = (id: string, text: string): ChatItem => ({ type: "user_text", id, timestamp: null, text });
const ai = (id: string, text: string): ChatItem => ({ type: "assistant_text", id, timestamp: null, text });

afterEach(cleanup);

describe("userNavEntries", () => {
  it("只收用户自己说的话:命令显示成命令行,通知/免责声明/助手消息不进导航", () => {
    const entries = userNavEntries([
      user("u1", "帮我\n  看看这个 bug"),
      ai("a1", "好的"),
      user("c1", "<command-name>/model</command-name>\n<command-message>model</command-message>\n<command-args>opus</command-args>"),
      user("caveat", "<local-command-caveat>Caveat: ignore</local-command-caveat>"),
      user("n1", "<task-notification>\n<task-id>x</task-id>\n<status>completed</status>\n</task-notification>"),
      user("u2", "继续"),
    ]);
    expect(entries).toEqual([
      { id: "u1", label: "帮我 看看这个 bug", kind: "text" },
      { id: "c1", label: "/model opus", kind: "command" },
      { id: "u2", label: "继续", kind: "text" },
    ]);
  });

  it("去掉 CLI 粘贴图片留下的 [Image #N] 占位符;只剩占位符的算图片项", () => {
    const entries = userNavEntries([user("a", "[Image #4] 为什么这个滚动条里有重复"), user("b", "[Image #5]")]);
    expect(entries.map((entry) => [entry.label, entry.kind])).toEqual([["为什么这个滚动条里有重复", "text"], ["", "image"]]);
  });

  it("连续纯图消息与 Transcript 一样并成一组,只留组首", () => {
    const entries = userNavEntries([
      user("i1", "[Image: source: C:\\tmp\\a.png]"),
      user("i2", "[Image: source: C:\\tmp\\b.png]"),
      user("u1", "这两张图"),
    ]);
    expect(entries.map((entry) => [entry.id, entry.kind])).toEqual([["i1", "image"], ["u1", "text"]]);
  });
});

describe("UserMessageNav 滚动", () => {
  afterEach(() => { vi.useRealTimers(); });

  function setup() {
    vi.useFakeTimers();
    const scrollRef = createRef<HTMLElement>();
    const items = [user("u1", "第一条"), user("u2", "第二条"), user("u3", "第三条")];
    const { unmount } = render(<>
      <main ref={scrollRef}>{items.map((item) => <article key={item.id} data-msg-id={item.id} />)}</main>
      <UserMessageNav items={items} scrollRef={scrollRef} />
      <TooltipLayer />
    </>);
    const main = scrollRef.current!;
    Object.defineProperties(main, { scrollHeight: { value: 1200 }, clientHeight: { value: 300 } });
    const articles = Array.from(main.querySelectorAll("article"));
    articles.forEach((el, i) => {
      el.getBoundingClientRect = () => new DOMRect(0, i * 400 - main.scrollTop, 300, 50);
      el.scrollIntoView = vi.fn(() => { main.scrollTop = i * 400; });
    });
    const buttons = screen.getAllByRole("button");
    const frame = () => act(() => { vi.advanceTimersToNextFrame(); });
    return { main, articles, buttons, frame, unmount };
  }

  it("只在标题被截断时预览，提示位于目录左侧", () => {
    const { buttons } = setup();
    const button = buttons[0];
    const label = within(button).getByText("第一条");
    button.getBoundingClientRect = () => new DOMRect(700, 100, 240, 32);
    Object.defineProperty(label, "clientWidth", { value: 100 });
    fireEvent.mouseOver(label);
    act(() => { vi.advanceTimersByTime(400); });
    expect(screen.queryByRole("tooltip")).toBeNull();
    fireEvent.mouseOut(label, { relatedTarget: document.body });
    Object.defineProperty(label, "scrollWidth", { value: 180 });
    fireEvent.mouseOver(label);
    act(() => { vi.advanceTimersByTime(400); });
    const tip = screen.getByRole("tooltip");
    expect(tip.textContent).toBe("第一条");
    expect(parseFloat(tip.style.left) + tip.offsetWidth).toBeLessThan(700);
  });

  it("跨过阅读线只更新当前项，连续滚动复用同一批消息节点", () => {
    const { main, buttons, frame } = setup();
    const scan = vi.spyOn(main, "querySelectorAll");
    frame();
    for (const [top, index] of [[40, 0], [299, 0], [300, 1], [580, 1], [900, 2]]) {
      main.scrollTop = top;
      fireEvent.scroll(main);
      frame();
      expect(buttons.filter((button) => button.ariaCurrent === "true")).toEqual([buttons[index]]);
    }
    expect(scan.mock.calls.filter(([selector]) => selector.includes("data-msg-id")).length).toBeLessThanOrEqual(1);
  });

  it("跳转到位后只在布局漂移时校正，滚轮接管后不拉回", () => {
    const { main, articles, buttons, frame } = setup();
    fireEvent.click(buttons[1]);
    frame();
    expect(articles[1].scrollIntoView).toHaveBeenCalledTimes(1);
    main.scrollTop -= 80;
    frame();
    expect(main.scrollTop).toBe(400);
    fireEvent.wheel(main, { deltaY: 120 });
    main.scrollTop += 120;
    frame();
    expect(main.scrollTop).toBe(520);
  });

  it("连续跳转只校正最后一次，卸载时停止", () => {
    const { main, articles, buttons, frame, unmount } = setup();
    fireEvent.click(buttons[1]);
    fireEvent.click(buttons[2]);
    main.scrollTop = 680;
    frame();
    expect(articles[1].scrollIntoView).toHaveBeenCalledTimes(1);
    expect(main.scrollTop).toBe(800);
    unmount();
    main.scrollTop = 680;
    frame();
    expect(main.scrollTop).toBe(680);
  });

  it("多条短消息同时越过阅读线时，优先标记刚跳到的目标", () => {
    const { main, articles, buttons, frame } = setup();
    articles[2].getBoundingClientRect = () => new DOMRect(0, 460 - main.scrollTop, 300, 50);
    fireEvent.click(buttons[1]);
    fireEvent.scroll(main);
    frame();
    expect(buttons[1].ariaCurrent).toBe("true");
    fireEvent.wheel(main, { deltaY: 120 });
    main.scrollTop += 120;
    fireEvent.scroll(main);
    frame();
    expect(buttons[2].ariaCurrent).toBe("true");
  });
});

describe("UserMessageNav", () => {
  it("挑选时锁定消息和序号，前插、改标题和追加都不改变点击目标，移出后同步", () => {
    const scrollRef = createRef<HTMLElement>();
    const before = [user("a", "开头"), user("b", "准备点击"), user("c", "结尾")];
    const after = [user("old", "更早"), before[0], user("b", "改过的标题"), before[2], user("d", "刚发出")];
    const view = (items: ChatItem[]) => <>
      <main ref={scrollRef}>{items.map((item) => <article key={item.id} data-msg-id={item.id} />)}</main>
      <UserMessageNav items={items} scrollRef={scrollRef} />
    </>;
    const { rerender } = render(view(before));
    const nav = screen.getByRole("navigation");
    const row = within(nav).getByRole("button", { name: "准备点击" });
    fireEvent.pointerEnter(row);
    rerender(view(after));
    expect(row.textContent).toBe("02准备点击");
    expect(nav.querySelectorAll("[data-nav-id]")).toHaveLength(3);
    const target = scrollRef.current!.querySelector<HTMLElement>('[data-msg-id="b"]')!;
    target.scrollIntoView = vi.fn();
    fireEvent.click(row, { detail: 1 });
    expect(target.scrollIntoView).toHaveBeenCalledTimes(1);
    fireEvent.pointerLeave(nav);
    expect(within(nav).getByRole("button", { name: "改过的标题" }).textContent).toBe("03改过的标题");
    expect(nav.querySelectorAll("[data-nav-id]")).toHaveLength(5);
  });

  it("长目录只渲染可视区附近的行，能搜到远处消息并用回车跳转", () => {
    const scrollRef = createRef<HTMLElement>();
    const items = Array.from({ length: 1000 }, (_, i) => user(String(i), i === 712 ? "Review 目标" : "其他"));
    render(<>
      <main ref={scrollRef}><article data-msg-id="712" /></main>
      <UserMessageNav items={items} scrollRef={scrollRef} />
    </>);
    const nav = screen.getByRole("navigation");
    expect(nav.querySelectorAll("[data-nav-id]").length).toBeLessThan(50);
    fireEvent.pointerEnter(nav);
    const input = within(nav).getByRole("searchbox");
    fireEvent.change(input, { target: { value: "review" } });
    expect(within(nav).getByRole("button", { name: "Review 目标" }).textContent).toBe("713Review 目标");
    const target = scrollRef.current!.querySelector("article")!;
    target.scrollIntoView = vi.fn();
    fireEvent.keyDown(input, { key: "Enter" });
    expect(target.scrollIntoView).toHaveBeenCalledTimes(1);
  });

  it("从目录补一页历史时保留搜索词，能找到新加载的旧消息", async () => {
    const scrollRef = createRef<HTMLElement>();
    const recent = [user("a", "今天"), user("b", "现在")];
    const loadEarlier = vi.fn(async () => rerender(view(true)));
    const view = (loaded: boolean) => <>
      <main ref={scrollRef} />
      <UserMessageNav items={loaded ? [user("old", "上周"), ...recent] : recent} scrollRef={scrollRef}
        history={{ hasEarlier: !loaded, loadingEarlier: false, earlierError: false, loadEarlier }} />
    </>;
    const { rerender } = render(view(false));
    const nav = screen.getByRole("navigation");
    fireEvent.pointerEnter(nav);
    const input = within(nav).getByRole("searchbox");
    fireEvent.change(input, { target: { value: "上周" } });
    await act(async () => { fireEvent.click(within(nav).getByRole("button", { name: "更早的消息" })); });
    expect(loadEarlier).toHaveBeenCalledTimes(1);
    expect(within(nav).getByRole("button", { name: "上周" })).toBeTruthy();
    expect(within(nav).queryByRole("button", { name: "今天" })).toBeNull();
  });

  it("少于两条不渲染;点导航项把对应气泡滚进视口并标为当前", () => {
    const scrollRef = createRef<HTMLElement>();
    const { rerender } = render(<>
      <main ref={scrollRef}><article data-msg-id="u1">第一条</article></main>
      <UserMessageNav items={[user("u1", "第一条")]} scrollRef={scrollRef} />
    </>);
    expect(screen.queryByRole("navigation", { name: "用户消息导航" })).toBeNull();

    const items = [user("u1", "第一条"), ai("a1", "回复"), user("u2", "第二条问题")];
    rerender(<>
      <main ref={scrollRef}>
        <article data-msg-id="u1">第一条</article>
        <article data-msg-id="u2">第二条问题</article>
      </main>
      <UserMessageNav items={items} scrollRef={scrollRef} />
    </>);
    const target = scrollRef.current!.querySelector<HTMLElement>('[data-msg-id="u1"]')!;
    const scrollIntoView = vi.fn();
    target.scrollIntoView = scrollIntoView;
    const nav = screen.getByRole("navigation", { name: "用户消息导航" });
    // 收起态文字不可见，按钮名字靠 aria-label 提供。
    const button = within(nav).getByRole("button", { name: "第一条" });
    fireEvent.click(button);
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "start", behavior: "instant" });
    expect(button.getAttribute("aria-current")).toBe("true");
  });

  it.each([
    { width: 820, touch: false, show: false },
    { width: 1280, touch: true, show: true },
  ])("远程页按窗口宽度切换消息目录（$width px，触屏 $touch）", ({ width, touch, show }) => {
    vi.stubGlobal("__MEOWO_REMOTE__", true);
    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: (touch && query.includes("(hover: none)")) || width <= Number(query.match(/max-width: (\d+)px/)?.[1]),
      addEventListener: vi.fn(), removeEventListener: vi.fn(),
    }));
    try {
      const scrollRef = createRef<HTMLElement>();
      render(<UserMessageNav items={[user("a", "第一条"), user("b", "第二条")]} scrollRef={scrollRef} />);
      expect(!!screen.queryByRole("navigation")).toBe(show);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("触屏/窄窗命中隐藏查询时不渲染、不挂滚动监听", () => {
    vi.stubGlobal("matchMedia", () => ({ matches: true, addEventListener: vi.fn(), removeEventListener: vi.fn() }));
    try {
      const scrollRef = createRef<HTMLElement>();
      const items = [user("u1", "第一条"), user("u2", "第二条")];
      const main = document.createElement("main");
      const addListener = vi.spyOn(main, "addEventListener");
      (scrollRef as { current: HTMLElement }).current = main;
      render(<UserMessageNav items={items} scrollRef={scrollRef} />);
      expect(screen.queryByRole("navigation", { name: "用户消息导航" })).toBeNull();
      expect(addListener).not.toHaveBeenCalledWith("scroll", expect.anything(), expect.anything());
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("每条一根竖条、标题随条渲染(悬停展开靠 CSS);阅读列右侧没有留白时贴右缘", () => {
    const scrollRef = createRef<HTMLElement>();
    const items = ["a", "b", "c"].map((id) => user(id, "消息 " + id));
    render(<>
      <main ref={scrollRef}>{items.map((item) => <article key={item.id} data-msg-id={item.id} />)}</main>
      <UserMessageNav items={items} scrollRef={scrollRef} />
    </>);
    const nav = screen.getByRole("navigation", { name: "用户消息导航" });
    const buttons = within(nav).getAllByRole("button");
    expect(buttons.map((button) => button.querySelector(".chat-msg-nav-bar") !== null)).toEqual([true, true, true]);
    expect(buttons.map((button) => button.querySelector(".chat-msg-nav-text")?.textContent)).toEqual(["消息 a", "消息 b", "消息 c"]);
    // jsdom 里滚动区宽度为 0,两侧没有留白 → 退到窗口右缘、标题往左展开。
    expect(nav.classList.contains("is-edge")).toBe(true);
  });
});
