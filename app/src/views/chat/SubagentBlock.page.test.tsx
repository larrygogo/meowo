import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { getSubagentTranscript } from "../../api";
import { I18nProvider } from "../../i18n";
import { resetFoldMemory } from "./foldMemory";
import { SubagentBlock } from "./SubagentBlock";
import { requestOpenSubagent } from "./openSubagent";
import type { ToolCall } from "./toolSteps";

vi.mock("../../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../api")>()),
  getSubagentTranscript: vi.fn(() => Promise.resolve([{ label: null, status: "completed", items: [
    { type: "assistant_text", id: "sa-a1", timestamp: "2026-12-05T01:01:00Z", text: "边界情况都覆盖到了" },
  ] }])),
}));

const REMOTE_FLAG = "__MEOWO_REMOTE__";
afterEach(() => {
  cleanup();
  resetFoldMemory();
  delete (globalThis as Record<string, unknown>)[REMOTE_FLAG];
  vi.mocked(getSubagentTranscript).mockClear();
});

const call: ToolCall = {
  id: "toolu_a", timestamp: "2026-12-05T01:00:00Z", name: "Agent", kind: "agent", summary: "复核边界情况",
  subagent: { description: "复核边界情况", agent_type: "Explore", count: 1 },
};

const mount = () => render(
  <I18nProvider initial="zh">
    <SubagentBlock sessionId={7} item={call} outcome={{ running: 0, completed: 1, failed: 0 }} settled finishedAt="2026-12-05T01:02:00Z"
      conclusion={"误报来自**缓存**"} />
  </I18nProvider>,
);

/// 手机上点子任务卡推进整页（结论与过程一起滚），不在对话流里就地展开；桌面仍就地展开。
describe("子任务整页（手机）", () => {
  it("手机：点卡片推进整页，顶栏有任务名和状态，结论与过程都在页里；返回回到对话", async () => {
    (globalThis as Record<string, unknown>)[REMOTE_FLAG] = true;
    const view = mount();
    fireEvent.click(view.container.querySelector(".chat-subagent > summary")!);
    const page = await screen.findByRole("dialog", { name: "复核边界情况" });
    expect(view.container.querySelector("details.chat-subagent")?.hasAttribute("open")).toBe(false);
    expect(view.container.querySelector(".chat-subagent-body")).toBeNull();
    expect(page.querySelector(".chat-subagent-status")?.textContent).toContain("已完成");
    expect(page.querySelector("[data-testid=subagent-conclusion] strong")?.textContent).toBe("缓存");
    // 过程不限高：在整页里按自然高度铺开。
    await waitFor(() => expect(page.querySelector(".chat-subagent-scroll .chat-message")?.textContent).toContain("边界情况都覆盖到了"));
    expect(getSubagentTranscript).toHaveBeenCalledWith(7, "toolu_a");

    fireEvent.click(screen.getByRole("button", { name: "返回对话" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    // 点返回会退掉整页那条历史；浏览器随后发 popstate，jsdom 不发，补上，免得下一个浮层一直等它落地。
    window.dispatchEvent(new PopStateEvent("popstate", { state: null }));
  });

  it("手机：右滑返回（popstate）只关整页", async () => {
    (globalThis as Record<string, unknown>)[REMOTE_FLAG] = true;
    const view = mount();
    fireEvent.click(view.container.querySelector(".chat-subagent > summary")!);
    await screen.findByRole("dialog");
    act(() => { window.dispatchEvent(new PopStateEvent("popstate", { state: null })); });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(view.container.querySelector(".chat-subagent")).not.toBeNull();
  });

  // 2026-12-05 用户：「这个面板里的子任务能不能点一下也能进入看详情」——面板只发事件，卡自己打开。
  it("手机：子任务面板点这一行，推进同一个整页", async () => {
    (globalThis as Record<string, unknown>)[REMOTE_FLAG] = true;
    mount();
    let handled = false;
    act(() => { handled = requestOpenSubagent("toolu_a"); });
    expect(handled).toBe(true);
    expect(await screen.findByRole("dialog", { name: "复核边界情况" })).toBeTruthy();
    expect(requestOpenSubagent("toolu_other")).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "返回对话" }));
    window.dispatchEvent(new PopStateEvent("popstate", { state: null }));
  });

  // 只滚对话区，不用 scrollIntoView：它会连带滚动外层，把整个对话窗往上拽（2026-12-07 用户反馈）。
  it("桌面：子任务面板点这一行，就地展开，只滚对话区", () => {
    Element.prototype.scrollIntoView = vi.fn();
    const scroller = document.body.appendChild(document.createElement("main"));
    scroller.className = "chat-scroll";
    const scrollTo = vi.fn();
    scroller.scrollTo = scrollTo as typeof scroller.scrollTo;
    const view = render(
      <I18nProvider initial="zh">
        <SubagentBlock sessionId={7} item={call} outcome={{ running: 0, completed: 1, failed: 0 }} settled />
      </I18nProvider>,
      { container: scroller },
    );
    act(() => { requestOpenSubagent("toolu_a"); });
    expect(view.container.querySelector("details.chat-subagent")?.hasAttribute("open")).toBe(true);
    expect(scrollTo).toHaveBeenCalledWith(expect.objectContaining({ behavior: "smooth" }));
    expect(Element.prototype.scrollIntoView).not.toHaveBeenCalled();
    expect(screen.queryByRole("dialog")).toBeNull();
    delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView;
    scroller.remove();
  });

  it("桌面：仍在对话流里就地展开，不推整页", () => {
    const view = mount();
    const details = view.container.querySelector("details.chat-subagent") as HTMLDetailsElement;
    details.open = true;
    fireEvent(details, new Event("toggle"));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(view.container.querySelector(".chat-subagent-body [data-testid=subagent-conclusion]")).not.toBeNull();
  });
});
