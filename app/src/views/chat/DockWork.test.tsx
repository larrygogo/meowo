import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { ChatItem } from "../../api";
import { DockWork, dockEntries, dockPanelRoom } from "./DockWork";

afterEach(async () => {
  cleanup();
  // 点面板外关面板会挂一次「吃掉这一下点击」，松手后下一个任务才撤（dismissClick）；等它撤完再进下一个用例。
  await new Promise((resolve) => setTimeout(resolve, 0));
});

/// 后台 Bash 的判据是「回执带子任务结局」（与 TasksPanel 同口径）：一条调用 + 一条回执。
const bash = (id: string): ChatItem[] => [
  { type: "tool_use", id, timestamp: null, name: "Bash", kind: "run", summary: "npm run dev", detail: { kind: "command", command: "npm run dev", description: "起开发服务" } },
  { type: "tool_result", id: `r-${id}`, timestamp: null, tool_use_id: id, text: "started", is_error: false, subagent: { running: 1, completed: 0, failed: 0, task_id: `task-${id}` } },
];

describe("dockEntries", () => {
  /// 入口按需出现：没计划、没开计划模式、没派后台任务时，一个入口都没有。
  it("什么都没有时不出入口", () => {
    const entries = dockEntries({ items: [], plan: null, planMode: false, planPending: false });
    expect(entries.showPlan).toBe(false);
    expect(entries.backgroundTasks.bash).toEqual([]);
    expect(entries.backgroundTasks.subagents).toEqual([]);
  });

  it("计划模式开着、或正等计划审批时，即便还没写出计划也给计划入口", () => {
    expect(dockEntries({ items: [], plan: null, planMode: true, planPending: false }).showPlan).toBe(true);
    expect(dockEntries({ items: [], plan: null, planMode: false, planPending: true }).showPlan).toBe(true);
    expect(dockEntries({ items: [], plan: "# 计划", planMode: false, planPending: false }).showPlan).toBe(true);
  });
});

describe("dockPanelRoom", () => {
  /// 面板可用高度 = 锚点上沿到标题栏下沿再留 8px；锚点贴着甚至高过标题栏时是 0，不出负数。
  it("锚点到标题栏下沿的距离扣 8px，不够时为 0", () => {
    expect(dockPanelRoom(592, 84)).toBe(500);
    expect(dockPanelRoom(96.6, 84)).toBe(4);
    expect(dockPanelRoom(84, 84)).toBe(0);
    expect(dockPanelRoom(0, 0)).toBe(0);
  });
});

describe("DockWork", () => {
  const history = { plan: "# 计划\n- 第一步", agentModes: [], pendingReview: null, todos: [] };

  it("点胶囊开合面板，Esc 与点面板外都能关", () => {
    render(<DockWork sessionId={1} items={[]} history={history} loading={false} />);
    const pill = screen.getByRole("button", { name: /计划/ });
    fireEvent.click(pill);
    expect(document.querySelector(".dock-work-panel")).toBeTruthy();
    // 面板挂在胶囊行上方的锚点里（从胶囊向上弹、不越过标题栏，见 dockCardHeight.test）。
    expect(document.querySelector(".dock-work-anchor > .dock-work-panel")).toBeTruthy();
    fireEvent.click(pill);
    expect(document.querySelector(".dock-work-panel")).toBeNull();

    fireEvent.click(pill);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(document.querySelector(".dock-work-panel")).toBeNull();

    fireEvent.click(pill);
    fireEvent.pointerDown(document.body);
    fireEvent.pointerUp(document.body);
    expect(document.querySelector(".dock-work-panel")).toBeNull();
  });

  it("点面板外关面板的那一下不会再点到下面的元素", async () => {
    render(<DockWork sessionId={1} items={[]} history={history} loading={false} />);
    let underneath = 0;
    const fold = document.createElement("button");
    fold.addEventListener("click", () => { underneath += 1; });
    document.body.appendChild(fold);
    try {
      fireEvent.click(screen.getByRole("button", { name: /计划/ }));
      fireEvent.pointerDown(fold);
      fireEvent.pointerUp(fold);
      fireEvent.click(fold);
      expect(document.querySelector(".dock-work-panel")).toBeNull();
      expect(underneath).toBe(0);
      // 面板关着时的下一次点击照常生效。
      await new Promise((resolve) => setTimeout(resolve, 0));
      fireEvent.pointerDown(fold);
      fireEvent.pointerUp(fold);
      fireEvent.click(fold);
      expect(underneath).toBe(1);
    } finally {
      fold.remove();
    }
  });

  // 2026-12-06 用户实拍：手机上驳回 Lead 关卡，理由写在底部面板里（挂在 body 上），点「发送」把停靠面板收了，没发出去。
  it("面板里弹出、挂在 body 上的底部面板和确认框，在上面点按不算点外面", () => {
    render(<DockWork sessionId={1} items={[]} history={history} loading={false} />);
    fireEvent.click(screen.getByRole("button", { name: /计划/ }));
    for (const cls of ["chat-sheet", "chat-modal-overlay"]) {
      const layer = document.createElement("div");
      layer.className = cls;
      const send = document.createElement("button");
      let sent = 0;
      send.addEventListener("click", () => { sent += 1; });
      layer.appendChild(send);
      document.body.appendChild(layer);
      try {
        fireEvent.pointerDown(send);
        fireEvent.pointerUp(send);
        fireEvent.click(send);
        expect(document.querySelector(".dock-work-panel")).toBeTruthy();
        expect(sent).toBe(1);
      } finally {
        layer.remove();
      }
    }
  });

  it("按下后没产生点击（比如拖动），不会吃掉下一次点击", () => {
    render(<DockWork sessionId={1} items={[]} history={history} loading={false} />);
    let underneath = 0;
    const fold = document.createElement("button");
    fold.addEventListener("click", () => { underneath += 1; });
    document.body.appendChild(fold);
    try {
      fireEvent.click(screen.getByRole("button", { name: /计划/ }));
      fireEvent.pointerDown(document.body);
      // 没有 pointerup / click：下一次按下先把上一回撤掉。
      fireEvent.pointerDown(fold);
      fireEvent.click(fold);
      expect(underneath).toBe(1);
    } finally {
      fold.remove();
    }
  });

  it("派过后台 Bash 才出后台入口", () => {
    const { rerender } = render(<DockWork sessionId={1} items={[]} history={null} loading={false} />);
    expect(screen.queryByRole("button", { name: /后台/ })).toBeNull();
    rerender(<DockWork sessionId={1} items={bash("b1")} history={null} loading={false} />);
    expect(screen.getByRole("button", { name: /后台/ })).toBeTruthy();
  });
});
