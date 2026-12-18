import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { zh } from "../../i18n/zh";
import { ContextMeter, cacheState, fmtTokens, hitRate } from "./ContextMeter";

const meter = (extra: Partial<Parameters<typeof ContextMeter>[0]> = {}) => (
  <ContextMeter pct={30} window={200_000} t={zh} {...extra} />
);

afterEach(() => { cleanup(); vi.useRealTimers(); });

describe("ContextMeter 卡片", () => {
  it("token 数按 k/M 缩写", () => {
    expect(fmtTokens(607_700)).toBe("607.7k");
    expect(fmtTokens(1_000_000)).toBe("1M");
    expect(fmtTokens(950)).toBe("950");
  });

  it("点击弹出：只有上下文已用/窗口（账号额度照 Orca 归底部状态条）", () => {
    render(meter());
    fireEvent.click(screen.getByTestId("chat-context"));
    expect(screen.getByText("60k/200k")).toBeTruthy();
    expect(screen.queryByText(zh.chat.chatAccountUsage)).toBeNull();
  });

  it("不上报上下文时说明", () => {
    render(meter({ pct: null, window: null }));
    fireEvent.click(screen.getByTestId("chat-context"));
    expect(screen.getByTestId("chat-context-card").textContent).toContain(zh.chat.contextUnsupported);
  });

  it("悬停 150ms 打开，移开关闭；点开的 Esc 关闭", async () => {
    vi.useFakeTimers();
    render(meter());
    const wrap = screen.getByTestId("chat-context").parentElement!;
    fireEvent.mouseEnter(wrap);
    expect(screen.queryByTestId("chat-context-card")).toBeNull();
    await act(async () => { vi.advanceTimersByTime(160); });
    expect(screen.getByTestId("chat-context-card")).toBeTruthy();
    fireEvent.mouseLeave(wrap);
    await act(async () => { vi.advanceTimersByTime(160); });
    expect(screen.queryByTestId("chat-context-card")).toBeNull();
    vi.useRealTimers();
    fireEvent.click(screen.getByTestId("chat-context"));
    expect(screen.getByTestId("chat-context-card")).toBeTruthy();
    fireEvent.keyDown(document, { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("chat-context-card")).toBeNull());
  });
});

describe("ContextMeter 本会话用量", () => {
  const usage = { input: 2_276, cacheRead: 239_785_144, cacheWrite: 2_321_242, output: 661_388, lastPrompt: 264_500, lastCallMs: 1_000_000, cacheTtlSecs: 3600 };

  it("四项去向按 k/M 显示，压缩按钮发命令", () => {
    const onCompact = vi.fn();
    render(meter({ usage, onCompact }));
    fireEvent.click(screen.getByTestId("chat-context"));
    const sec = screen.getByTestId("chat-context-tokens");
    expect(sec.textContent).toContain("239.8M");
    expect(sec.textContent).toContain("2.3M");
    expect(sec.textContent).toContain("661.4k");
    fireEvent.click(screen.getByTestId("chat-context-compact"));
    expect(onCompact).toHaveBeenCalledTimes(1);
  });

  it("回合进行中压缩按钮不可点", () => {
    render(meter({ usage, onCompact: () => {}, compactBlocked: true }));
    fireEvent.click(screen.getByTestId("chat-context"));
    expect((screen.getByTestId("chat-context-compact") as HTMLButtonElement).disabled).toBe(true);
  });

  it("不提供拆分用量的 Agent 明说不支持", () => {
    render(meter({ usage: null, usageSupported: false }));
    fireEvent.click(screen.getByTestId("chat-context"));
    expect(screen.getByTestId("chat-context-tokens").textContent).toContain(zh.chat.tokenUnsupported);
  });

  it("缓存剩余时间按最近一次调用起算，过期后提示要重写多少", () => {
    expect(cacheState(usage, 1_000_000 + 18 * 60_000)).toEqual({ expired: false, minutesLeft: 42 });
    expect(cacheState(usage, 1_000_000 + 3600_000)?.expired).toBe(true);
    expect(cacheState({ ...usage, cacheTtlSecs: null }, 0)).toBeNull();
  });

  it("命中率 = 读缓存 ÷ 全部输入，低于 90% 标提醒色", () => {
    expect(hitRate(usage)).toBeCloseTo(239_785_144 / (2_276 + 239_785_144 + 2_321_242));
    expect(hitRate({ ...usage, input: 0, cacheRead: 0, cacheWrite: 0 })).toBeNull();
    render(meter({ usage: { ...usage, cacheRead: 80, cacheWrite: 20, input: 0 } }));
    fireEvent.click(screen.getByTestId("chat-context"));
    const hit = screen.getByTestId("chat-context-hit");
    expect(hit.textContent).toBe(zh.chat.tokenHit("80%"));
    expect(hit.className).toContain("is-low");
  });

  it("差一点到 90% 时不显示成 90%", () => {
    render(meter({ usage: { ...usage, cacheRead: 8997, cacheWrite: 1003, input: 0 } }));
    fireEvent.click(screen.getByTestId("chat-context"));
    expect(screen.getByTestId("chat-context-hit").textContent).toBe(zh.chat.tokenHit("89.9%"));
  });

  it("缓存还热、上下文 10 万以上时提示现在压缩更省", () => {
    vi.useFakeTimers();
    vi.setSystemTime(1_000_000 + 18 * 60_000);
    render(meter({ usage, onCompact: () => {} }));
    fireEvent.click(screen.getByTestId("chat-context"));
    expect(screen.getByTestId("chat-context-cache").textContent).toBe(zh.chat.tokenCacheWarmCompact(42));
  });
});
