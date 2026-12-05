import { afterEach, describe, expect, it, vi } from "vitest";
import { disarmDismissClicksForTest, swallowDismissClick } from "./dismissClick";

/// 「点外关浮层」那一下的 click 被吃掉；触屏上 click 在松手后另起任务、隔一会儿才来，也要吃到。
describe("swallowDismissClick", () => {
  afterEach(() => {
    disarmDismissClicksForTest();
    vi.useRealTimers();
  });

  const target = () => {
    const el = document.createElement("button");
    document.body.appendChild(el);
    let clicks = 0;
    el.addEventListener("click", () => { clicks += 1; });
    return { el, clicks: () => clicks };
  };

  it("触屏：松手后隔一会儿才来的 click 也被吃掉，之后的点击照常", () => {
    vi.useFakeTimers();
    const { el, clicks } = target();
    swallowDismissClick();
    el.dispatchEvent(new Event("pointerup"));
    vi.advanceTimersByTime(50);
    el.click();
    expect(clicks()).toBe(0);
    el.dispatchEvent(new Event("pointerdown"));
    el.click();
    expect(clicks()).toBe(1);
  });

  it("松手后 1 秒还没等到 click 就撤，不误吃脚本触发的点击", () => {
    vi.useFakeTimers();
    const { el, clicks } = target();
    swallowDismissClick();
    el.dispatchEvent(new Event("pointerup"));
    vi.advanceTimersByTime(1001);
    el.click();
    expect(clicks()).toBe(1);
  });

  it("没产生 click 时，按键先撤：键盘回车触发的 click 照常生效", () => {
    const { el, clicks } = target();
    swallowDismissClick();
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    el.click();
    expect(clicks()).toBe(1);
  });
});
