import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render } from "@testing-library/react";
import type { ChatItem } from "../../api";
import { collectSubagentReceipts, reduceChatEvents } from "../../chat/reducer";
import { ChatCwdContext } from "./ToolActivity";
import { Transcript } from "./Transcript";
import { collectBackgroundTasks } from "./TasksPanel";
import { resetFoldMemory } from "./foldMemory";
import { liveTurnStart, toolRunState, turnActivityOf, type TurnActivity } from "./toolState";
import { findInSamples, REPLAY_AGENTS, replaySample, type ReplayAgent } from "../../test/replaySamples";

/// 运行态的显式终态（走查 A1、A3、A4、A10、C6）。
///
/// 数据全部取自五家的真实会话样本（后端回放快照，每份是同一场会话的原顺序片段）。「调用发出了、
/// 回执还没到」这个瞬间，用把真实时间线截到那条调用为止来得到——那正是轮询读到一半时界面手里的数据。

const AGENTS = REPLAY_AGENTS;

/** 这一家里第一份含有满足条件的条目的样本，截到那条为止（含它）。 */
function upTo(agent: ReplayAgent, pick: (item: ChatItem) => boolean): ChatItem[] {
  const { items, at } = findInSamples(agent, pick);
  return reduceChatEvents([], items.slice(0, at + 1), true);
}

function show(items: ChatItem[], activity: TurnActivity, alive = activity !== "idle") {
  return render(
    <ChatCwdContext.Provider value={null}>
      <Transcript sessionId={7} items={items} activity={activity} alive={alive} />
    </ChatCwdContext.Provider>,
  );
}

/** 已结束的过程块默认收起：像用户那样点开，才看得到里面的工具行与子任务块。 */
function openFolds(root: HTMLElement) {
  for (let guard = 0; guard < 20; guard += 1) {
    const closed = root.querySelector<HTMLElement>(".turn-fold:not(.is-open) > .turn-fold-head");
    if (!closed) return;
    fireEvent.click(closed);
  }
}

const lastTool = (root: HTMLElement) => [...root.querySelectorAll<HTMLElement>("details.chat-tool")].pop()!;

afterEach(() => {
  cleanup();
  resetFoldMemory();
  vi.useRealTimers();
});

describe("没有回执的工具调用", () => {
  it.each(AGENTS)("%s：回合已不在进行时显示已中断，不计时；回合在跑时才是运行中", (agent) => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-11-20T00:00:00Z"));
    const items = upTo(agent, (item) => item.type === "tool_use" && !item.subagent);
    const view = show(items, "idle");
    openFolds(view.container);
    const row = () => lastTool(view.container);
    expect(row().getAttribute("data-state")).toBe("interrupted");
    expect(row().querySelector(".chat-tool-out")?.textContent).toBe("已中断");
    // 不标红、不亮状态点。
    expect(row().classList.contains("is-error")).toBe(false);
    expect(row().querySelector(".chat-tool-state")).toBeNull();
    // 过了一分钟还是这句话：没有在走的表。此前这里是「运行中… (几天)」。
    act(() => { vi.advanceTimersByTime(60_000); });
    expect(row().querySelector(".chat-tool-out")?.textContent).toBe("已中断");
    expect(view.container.textContent).not.toContain("运行中");

    view.rerender(
      <ChatCwdContext.Provider value={null}>
        <Transcript sessionId={7} items={items} activity="running" alive />
      </ChatCwdContext.Provider>,
    );
    expect(row().getAttribute("data-state")).toBe("running");
    expect(row().querySelector(".chat-tool-out.is-running")?.textContent).toMatch(/^运行中… \(/);
    expect(row().querySelector(".chat-tool-state")).not.toBeNull();
  });

  it("上一回合里没回执的调用，即使会话此刻在跑也是已中断", () => {
    // codex 样本：命令被用户打断后（中断分隔），会话又开始了新的一轮。
    const { items, at: cut } = findInSamples("codex", (item) => item.type === "tool_use" && item.kind === "run");
    const earlier = reduceChatEvents([], [
      ...items.slice(0, cut + 1),
      { type: "user_text", id: "next-turn", timestamp: null, text: "继续" } as ChatItem,
    ], true);
    const view = show(earlier, "running");
    openFolds(view.container);
    expect(lastTool(view.container).getAttribute("data-state")).toBe("interrupted");
    expect(liveTurnStart(earlier)).toBe(earlier.length - 1);
  });
});

describe("等待审批时的过程块", () => {
  it("收着，组头写待批准，未批准的调用不计入「已运行」，那一行写待批准；回合停掉后单列已中断", () => {
    // claude 样本：读文件、跑命令都完成了，写文件的调用刚发出（正卡在审批上）。
    const items = upTo("claude", (item) => item.type === "tool_use" && item.kind === "write");
    const view = show(items, "waiting");
    const fold = () => view.container.querySelector<HTMLElement>(".turn-fold")!;
    // 运行中、等批准都收着（2026-12-04 改：原先进行中展开），组头说清卡在哪。
    expect(fold().classList.contains("is-open")).toBe(false);
    expect(fold().querySelector(".turn-fold-lead")?.textContent).toBe("待批准");
    const summary = () => fold().querySelector(".turn-fold-summary")?.textContent ?? "";
    expect(summary()).toContain("读取了 1 个文件");
    expect(summary()).toContain("已运行 1 条命令");
    expect(summary()).not.toContain("已写入");
    openFolds(view.container);
    const row = lastTool(view.container);
    expect(row.getAttribute("data-state")).toBe("waiting");
    expect(row.querySelector(".chat-tool-verb")?.textContent).toBe("写入");
    expect(row.querySelector(".chat-tool-body")?.textContent).toContain("待批准");
    // 等人不是在跑：不亮状态点，也没有在走的表。
    expect(row.querySelector(".chat-tool-state")).toBeNull();
    expect(view.container.textContent).not.toContain("运行中…");
    expect(view.container.textContent).not.toContain("正在执行");

    // 用户拒绝、回合停了：这次调用没跑，摘要照实说 1 次已中断（读者点开过的保持开着）。
    view.rerender(
      <ChatCwdContext.Provider value={null}>
        <Transcript sessionId={7} items={items} activity="idle" alive />
      </ChatCwdContext.Provider>,
    );
    expect(fold().classList.contains("is-open")).toBe(true);
    expect(summary()).toContain("1 次已中断");
    expect(summary()).not.toContain("已写入");
  });

  it("先说话再调用工具时同样算进行中：组头写进行时，不把在跑、待批准的调用写成已中断", () => {
    // kimi 样本：先有一段正文，然后才是工具调用，截到第二条命令刚发出（最常见的顺序：先说要做什么再动手）。
    // 此前只看「这一段有没有正文」，有正文就当过程已结束：命令还在跑，过程块却收起并写着「1 次已中断」。
    const items = upTo("kimi", (item) => item.type === "tool_use" && item.kind === "run" && item.summary.includes("cargo test"));
    expect(items.findIndex((item) => item.type === "assistant_text" || item.type === "assistant_delta")).toBeLessThan(items.findIndex((item) => item.type === "tool_use"));
    for (const [activity, head, state] of [["running", ".turn-fold-sentence", "running"], ["waiting", ".turn-fold-lead", "waiting"]] as const) {
      const view = show(items, activity);
      const fold = view.container.querySelector<HTMLElement>(".turn-fold")!;
      expect(fold.classList.contains("is-open"), activity).toBe(false);
      expect(fold.classList.contains("is-running"), activity).toBe(true);
      // 在跑：一句进行时的计数（在跑的那条也算进去）加最新调用；等批准：写待批准。
      expect(fold.querySelector(head)?.textContent, activity).toMatch(activity === "running" ? /^正在.*运行 \d+ 条命令/ : /^待批准$/);
      if (activity === "running") expect(fold.querySelector(".turn-fold-latest")?.textContent).toContain("cargo test");
      expect(fold.querySelector(".turn-fold-head")?.textContent).not.toContain("已中断");
      openFolds(view.container);
      expect(lastTool(view.container).getAttribute("data-state")).toBe(state);
      view.unmount();
      resetFoldMemory();
    }
    // 回合停了才收起、才说已中断。
    const stopped = show(items, "idle");
    const fold = stopped.container.querySelector<HTMLElement>(".turn-fold")!;
    expect(fold.classList.contains("is-open")).toBe(false);
    expect(fold.querySelector(".turn-fold-summary")?.textContent).toContain("1 次已中断");
  });

  it("工具行收起着也看得到状态：待批准、已中断写在行上，不必展开", () => {
    // 截图自验发现：这两个词原先只在展开区里，行默认是收起的，等于没说。
    const items = upTo("claude", (item) => item.type === "tool_use" && item.kind === "write");
    const waiting = show(items, "waiting");
    openFolds(waiting.container);
    const label = (root: HTMLElement) => lastTool(root).querySelector(":scope > summary > .chat-tool-status");
    expect(lastTool(waiting.container).hasAttribute("open")).toBe(false);
    expect(label(waiting.container)?.textContent).toBe("待批准");
    expect(label(waiting.container)?.classList.contains("is-waiting")).toBe(true);
    waiting.unmount();
    resetFoldMemory();
    const stopped = show(items, "idle");
    openFolds(stopped.container);
    expect(label(stopped.container)?.textContent).toBe("已中断");
    expect(label(stopped.container)?.classList.contains("is-waiting")).toBe(false);
    // 跑完的、在跑的行没有这个标签（在跑的是状态点）。
    const done = [...stopped.container.querySelectorAll<HTMLElement>("details.chat-tool")][0];
    expect(done.getAttribute("data-state")).toBe("done");
    expect(done.querySelector(".chat-tool-status")).toBeNull();
  });

  it("会话状态到时间线活动态的换算：待批准算回合仍在进行", () => {
    expect(turnActivityOf("running")).toBe("running");
    expect(turnActivityOf("pending")).toBe("waiting");
    for (const tone of ["waiting", "offline", "ended", "error"] as const) expect(turnActivityOf(tone)).toBe("idle");
  });
});

describe("没有回执的子任务", () => {
  it.each(["claude", "kimi"] as const)("%s：回合已不在进行时显示已中断，不计时；在跑时是运行中", (agent) => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-11-20T00:00:00Z"));
    const items = upTo(agent, (item) => item.type === "tool_use" && !!item.subagent);
    const view = show(items, "idle");
    openFolds(view.container);
    const badge = () => view.container.querySelector(".chat-subagent-status")?.textContent;
    expect(badge()).toBe("已中断");
    // 已中断不显示耗时（此前按「进行中」每秒滴答）。
    expect(view.container.querySelector(".chat-subagent-time")).toBeNull();
    act(() => { vi.advanceTimersByTime(60_000); });
    expect(view.container.querySelector(".chat-subagent-time")).toBeNull();

    view.rerender(
      <ChatCwdContext.Provider value={null}>
        <Transcript sessionId={7} items={items} activity="running" alive />
      </ChatCwdContext.Provider>,
    );
    expect(badge()).toBe("运行中");

    // 任务面板同一口径：回合不在进行 = 已中断，不计入运行中。
    expect(collectBackgroundTasks(items, { activity: "idle", alive: false }).subagents.map((task) => task.state)).toEqual(["stop"]);
    expect(collectBackgroundTasks(items, { activity: "running", alive: true }).subagents.map((task) => task.state)).toEqual(["run"]);
  });
});

describe("调用与回执的配对", () => {
  it("回执隔着别的块才到也能配上：codex 一段脚本两个调用，两条回执排在两个调用之后", () => {
    const items = reduceChatEvents([], replaySample("codex.01a1cea4"), true);
    const { results } = collectSubagentReceipts(items);
    const calls = items.filter((item): item is Extract<ChatItem, { type: "tool_use" }> => item.type === "tool_use");
    // 这场会话里每次调用都有回执（被 Esc 打断的那条命令，回执写着被打断）。
    const unresolved = calls.filter((call) => !results.has(call.id));
    expect(unresolved).toEqual([]);
    const multi = calls.filter((call) => /#1$/.test(call.id));
    expect(multi.length).toBeGreaterThan(0);
    for (const call of multi) expect(toolRunState(results.get(call.id), "idle")).toBe("done");
  });

  it.each(AGENTS)("%s：时间线从一条回执开始时，不画孤立的「工具结果」行", (agent) => {
    // 首屏只读尾部一屏，窗口可能正好从回执切开：调用在窗口之外。
    const { items, at } = findInSamples(agent, (item) => item.type === "tool_result");
    const view = show(reduceChatEvents([], items.slice(at), true), "idle");
    expect(view.container.querySelector(".chat-result")).toBeNull();
    expect(view.container.textContent).not.toContain("工具结果");
    cleanup();
    // 只有一条回执时什么都不画，也不留空行。
    const lone = show([items[at]], "idle");
    expect(lone.container.querySelector("details")).toBeNull();
    expect(lone.container.textContent).toBe("");
  });
});

describe("思考中", () => {
  it("逐块流进来的思考排在末尾且会话在跑时写「思考中…」，想完或回合停了就是「思考过程」", () => {
    // kimi 是唯一逐块落盘思考的一家：截到思考那条为止。
    const { items: all, at } = findInSamples("kimi", (item) => item.type === "reasoning_delta");
    const thinking = reduceChatEvents([], all.slice(0, at + 1), true);
    const view = show(thinking, "running");
    const label = () => view.container.querySelector(".chat-reasoning > summary")?.textContent ?? "";
    expect(label()).toContain("思考中…");

    // 后面有了新内容：想完了。
    view.rerender(
      <ChatCwdContext.Provider value={null}>
        <Transcript sessionId={7} items={reduceChatEvents(thinking, all.slice(at + 1, at + 2), false)} activity="running" alive />
      </ChatCwdContext.Provider>,
    );
    openFolds(view.container);
    expect(label()).toContain("思考过程");
    expect(label()).not.toContain("思考中");

    cleanup();
    // 回合停了（历史里的思考）：不是思考中。
    const stopped = show(thinking, "idle");
    expect(stopped.container.querySelector(".chat-reasoning > summary")?.textContent).toContain("思考过程");
  });

  it("整条落盘的思考（claude、opencode）写完才出现，不显示思考中", () => {
    const items = upTo("opencode", (item) => item.type === "reasoning");
    const view = show(items, "running");
    expect(view.container.querySelector(".chat-reasoning > summary")?.textContent).toContain("思考过程");
  });
});
