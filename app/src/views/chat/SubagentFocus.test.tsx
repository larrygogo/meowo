import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { getSubagentTranscript, type SubagentRun } from "../../api";
import { pushEscLayer } from "../../escLayers";
import { I18nProvider } from "../../i18n";
import { ChatActionsContext } from "./chatActions";
import { resetFoldMemory } from "./foldMemory";
import { requestOpenSubagent } from "./openSubagent";
import { SubagentBlock } from "./SubagentBlock";
import { MainSessionDock, SubagentFocusedPane, SubagentFocusProvider, SubagentViewBar, useSubagentFocus } from "./SubagentFocus";
import { SessionAliveContext, TurnLiveContext } from "./toolState";
import type { ToolCall } from "./toolSteps";

vi.mock("../../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../api")>()),
  getSubagentTranscript: vi.fn(),
}));

afterEach(() => {
  cleanup();
  resetFoldMemory();
  vi.useRealTimers();
  vi.mocked(getSubagentTranscript).mockReset();
});

const callA: ToolCall = {
  id: "toolu_a",
  timestamp: "2026-12-29T01:00:00Z",
  name: "Agent",
  kind: "agent",
  summary: "检查状态流转",
  subagent: { description: "检查状态流转", agent_type: "Explore", count: 1 },
};

const callB: ToolCall = {
  id: "toolu_b",
  timestamp: "2026-12-29T01:01:00Z",
  name: "Agent",
  kind: "agent",
  summary: "核对边界测试",
  subagent: { description: "核对边界测试", agent_type: "general-purpose", count: 1 },
};

const nestedChild: ToolCall = {
  id: "toolu_nested",
  timestamp: "2026-12-29T01:02:00Z",
  name: "Agent",
  kind: "agent",
  summary: "子级审查",
  subagent: { description: "子级审查", agent_type: "Explore", count: 1 },
};

const doneRun = (text: string): SubagentRun[] => [
  {
    label: null,
    status: "completed",
    items: [{ type: "assistant_text", id: `sa-${text}`, timestamp: "2026-12-29T01:01:00Z", text }],
  },
];

function MainScroll({ children }: { children: React.ReactNode }) {
  const focus = useSubagentFocus();
  return (
    <main className="chat-scroll" data-testid="main-scroll" hidden={!!focus?.activeId}>
      {children}
    </main>
  );
}

function Harness({
  sessionId = 7,
  active = true,
  alive = true,
  aOutcome = { running: 0, completed: 1, failed: 0 },
  aSettled = true,
  aConclusion = "问题已定位",
}: {
  sessionId?: number;
  active?: boolean;
  alive?: boolean;
  aOutcome?: { running: number; completed: number; failed: number; interrupted?: boolean };
  aSettled?: boolean;
  aConclusion?: string | null;
}) {
  return (
    <I18nProvider initial="zh">
      <SubagentFocusProvider sessionId={sessionId} active={active} enabled>
        <div className="chat-main">
          <SubagentViewBar />
          <MainScroll>
            <SessionAliveContext.Provider value={alive}>
              <TurnLiveContext.Provider value="running">
                <SubagentBlock
                  sessionId={sessionId}
                  item={callA}
                  outcome={aOutcome}
                  settled={aSettled}
                  finishedAt={aSettled ? "2026-12-29T01:02:00Z" : null}
                  conclusion={aConclusion}
                />
                <SubagentBlock
                  sessionId={sessionId}
                  item={callB}
                  outcome={{ running: 0, completed: 1, failed: 0 }}
                  settled
                  finishedAt="2026-12-29T01:03:00Z"
                  conclusion="边界测试全部通过"
                />
              </TurnLiveContext.Provider>
            </SessionAliveContext.Provider>
          </MainScroll>
          <SubagentFocusedPane active={active} />
          <div className="chat-approval-overlay is-active" data-testid="approval-overlay" />
          <MainSessionDock>
            <div data-testid="dock-work" />
            <div data-testid="composer-area" />
          </MainSessionDock>
        </div>
      </SubagentFocusProvider>
    </I18nProvider>
  );
}

describe("桌面主会话 / 子任务视图切换", () => {
  it("平时不显示切换条；点子任务切过去并整块收起主会话底栏（含停靠条与输入区），保留审批区，切回主会话后不重复请求", async () => {
    vi.mocked(getSubagentTranscript).mockResolvedValue(doneRun("A 的过程"));
    render(<Harness />);

    expect(screen.queryByRole("tablist")).toBeNull();
    expect(screen.getByTestId("composer-area").closest("[hidden]")).toBeNull();
    expect(screen.getByTestId("dock-work").closest("[hidden]")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: /检查状态流转/ }));

    expect(screen.getByRole("tablist", { name: "会话与子任务" })).toBeTruthy();
    expect(screen.getByRole("tab", { name: "主会话" }).getAttribute("aria-selected")).toBe("false");
    expect(screen.getByRole("tab", { name: "检查状态流转" }).getAttribute("aria-selected")).toBe("true");
    expect(screen.getByTestId("main-scroll").hasAttribute("hidden")).toBe(true);
    expect(screen.getByTestId("composer-area").closest("[hidden]")).not.toBeNull();
    expect(screen.getByTestId("dock-work").closest("[hidden]")).not.toBeNull();
    expect(screen.getByTestId("approval-overlay").className).toContain("is-active");
    expect(await screen.findByText("A 的过程")).toBeTruthy();
    expect(screen.getByText("问题已定位")).toBeTruthy();
    expect(getSubagentTranscript).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("tab", { name: "主会话" }));
    expect(screen.getByTestId("main-scroll").hasAttribute("hidden")).toBe(false);
    expect(screen.getByTestId("composer-area").closest("[hidden]")).toBeNull();
    expect(screen.getByTestId("dock-work").closest("[hidden]")).toBeNull();
    expect(screen.getByRole("tab", { name: "主会话" }).getAttribute("aria-selected")).toBe("true");

    fireEvent.click(screen.getByRole("tab", { name: "检查状态流转" }));
    expect(screen.getByTestId("main-scroll").hasAttribute("hidden")).toBe(true);
    expect(getSubagentTranscript).toHaveBeenCalledTimes(1);
  });

  it("支持多标签切换、关闭当前标签回退到相邻标签、关闭最后一个标签后隐藏切换条", async () => {
    vi.mocked(getSubagentTranscript)
      .mockResolvedValueOnce(doneRun("A 内容"))
      .mockResolvedValueOnce(doneRun("B 内容"));
    render(<Harness />);

    fireEvent.click(screen.getByRole("button", { name: /检查状态流转/ }));
    await screen.findByText("A 内容");
    fireEvent.click(screen.getByRole("tab", { name: "主会话" }));
    fireEvent.click(screen.getByRole("button", { name: /核对边界测试/ }));
    await screen.findByText("B 内容");

    fireEvent.click(screen.getByRole("button", { name: "关闭「核对边界测试」" }));
    expect(screen.getByRole("tab", { name: "检查状态流转" }).getAttribute("aria-selected")).toBe("true");

    fireEvent.click(screen.getByRole("button", { name: "关闭「检查状态流转」" }));
    expect(screen.queryByRole("tablist")).toBeNull();
    expect(screen.getByTestId("main-scroll").hasAttribute("hidden")).toBe(false);
  });

  it("Esc 只切回主会话并保留标签；上层有别的 Esc 层时让位", async () => {
    vi.mocked(getSubagentTranscript).mockResolvedValue(doneRun("A 内容"));
    render(<Harness />);

    fireEvent.click(screen.getByRole("button", { name: /检查状态流转/ }));
    await screen.findByText("A 内容");

    const popModal = pushEscLayer();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.getByRole("tab", { name: "检查状态流转" }).getAttribute("aria-selected")).toBe("true");

    popModal();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.getByRole("tab", { name: "主会话" }).getAttribute("aria-selected")).toBe("true");
    expect(screen.getByRole("tab", { name: "检查状态流转" })).toBeTruthy();
  });

  it("停靠栏 requestOpenSubagent 直接切到对应子任务标签", async () => {
    vi.mocked(getSubagentTranscript).mockResolvedValue(doneRun("B 内容"));
    render(<Harness />);

    let handled = false;
    act(() => { handled = requestOpenSubagent("toolu_b"); });
    expect(handled).toBe(true);
    expect(screen.getByRole("tab", { name: "核对边界测试" }).getAttribute("aria-selected")).toBe("true");
    expect(await screen.findByText("B 内容")).toBeTruthy();
  });

  it("嵌套子任务可继续切出新标签，且 fork 回声（同 id）仍被拦截", async () => {
    vi.mocked(getSubagentTranscript).mockImplementation((_sid, id) => {
      if (id === "toolu_a") {
        return Promise.resolve([{
          label: null,
          status: "completed",
          items: [
            { type: "tool_use", ...callA },
            { type: "tool_use", ...nestedChild },
          ],
        }]);
      }
      return Promise.resolve(doneRun("嵌套结果"));
    });
    render(<Harness />);

    fireEvent.click(screen.getByRole("button", { name: /检查状态流转/ }));
    const childBtn = await screen.findByRole("button", { name: /子级审查/ });
    // 同 id 回声不得再渲染进子任务视图。
    expect(document.querySelectorAll(".chat-subagent-view .chat-subagent-row")).toHaveLength(1);

    fireEvent.click(childBtn);
    expect(screen.getByRole("tab", { name: "子级审查" }).getAttribute("aria-selected")).toBe("true");
    expect(await screen.findByText("嵌套结果")).toBeTruthy();
  });

  it("运行中子任务只在标签激活时每 3 秒轮询，切回主会话后立即停轮询", async () => {
    vi.useFakeTimers();
    const runningRun: SubagentRun[] = [{
      label: null,
      status: "running",
      items: [{ type: "assistant_text", id: "sa-r1", timestamp: "2026-12-29T01:01:00Z", text: "仍在排查" }],
    }];
    vi.mocked(getSubagentTranscript).mockResolvedValue(runningRun);
    render(<Harness aOutcome={{ running: 1, completed: 0, failed: 0 }} aSettled={false} aConclusion={null} />);

    fireEvent.click(screen.getByRole("button", { name: /检查状态流转/ }));
    await act(async () => { await Promise.resolve(); await Promise.resolve(); });
    expect(getSubagentTranscript).toHaveBeenCalledTimes(1);

    await act(async () => { vi.advanceTimersByTime(3_000); await Promise.resolve(); });
    expect(getSubagentTranscript).toHaveBeenCalledTimes(2);

    fireEvent.click(screen.getByRole("tab", { name: "主会话" }));
    await act(async () => { vi.advanceTimersByTime(6_000); await Promise.resolve(); });
    expect(getSubagentTranscript).toHaveBeenCalledTimes(2);
  });

  it("主链回执更新后，已打开标签的标题状态和结论实时同步", async () => {
    vi.mocked(getSubagentTranscript).mockResolvedValue(doneRun("完成记录"));
    const view = render(<Harness aOutcome={{ running: 1, completed: 0, failed: 0 }} aSettled={false} aConclusion={null} />);
    fireEvent.click(screen.getByRole("button", { name: /检查状态流转/ }));
    await waitFor(() => expect(screen.getByText("完成记录")).toBeTruthy());
    expect(screen.queryByText("最终结论")).toBeNull();

    view.rerender(<Harness aOutcome={{ running: 0, completed: 1, failed: 0 }} aSettled aConclusion="最终结论" />);
    expect(await screen.findByText("最终结论")).toBeTruthy();
  });

  it("切换会话后自动清空旧会话的子任务标签", async () => {
    vi.mocked(getSubagentTranscript).mockResolvedValue(doneRun("A 内容"));
    const view = render(<Harness sessionId={7} />);
    fireEvent.click(screen.getByRole("button", { name: /检查状态流转/ }));
    await screen.findByText("A 内容");
    expect(screen.getByRole("tablist")).toBeTruthy();

    view.rerender(<Harness sessionId={8} />);
    expect(screen.queryByRole("tablist")).toBeNull();
    expect(screen.getByTestId("main-scroll").hasAttribute("hidden")).toBe(false);
  });

  it("子任务时间线断开主会话的 ChatActionsContext，末尾出错卡不出「继续」按钮", async () => {
    const sendText = vi.fn().mockResolvedValue(true);
    vi.mocked(getSubagentTranscript).mockResolvedValue([
      {
        label: null,
        status: "running",
        items: [
          {
            type: "turn_error",
            id: "sa-err-1",
            timestamp: "2026-12-29T01:01:00Z",
            label: "回合出错",
            text: "API error (attempt 1): RESOURCE_EXHAUSTED (code 429)",
          },
        ],
      },
    ]);
    render(
      <ChatActionsContext.Provider value={{ sendText }}>
        <Harness aOutcome={{ running: 1, completed: 0, failed: 0 }} aSettled={false} aConclusion={null} />
      </ChatActionsContext.Provider>,
    );

    fireEvent.click(screen.getByRole("button", { name: /检查状态流转/ }));
    expect(await screen.findByText("API error (attempt 1): RESOURCE_EXHAUSTED (code 429)")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "继续" })).toBeNull();
    expect(sendText).not.toHaveBeenCalled();
  });
});
