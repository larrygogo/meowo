import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("./useDelegation", () => ({
  useDelegation: () => ({
    task: {
      runId: "run",
      taskId: "task",
      parentId: 11,
      childId: 12,
      childNativeId: "native",
      dispatchId: "dispatch",
      version: 1,
      generation: 1,
      goal: "检查实现",
      cwd: "C:/repo",
      profileId: null,
      provider: "claude",
      model: "claude-sonnet",
      workspaceWrite: false,
      state: "running",
      canReassign: false,
      events: [{ id: "result", dispatchId: "dispatch", version: 1, kind: "result", body: "结果已准备", evidence: null, createdAt: 1710000000000, delivery: "acked", claimId: null, targetId: 11, senderId: 11 }],
    },
    error: "",
    busy: false,
    refresh: vi.fn(),
    body: "",
    setBody: vi.fn(),
    act: vi.fn(),
  }),
}));
vi.mock("../../platform", async (original) => ({ ...(await original<typeof import("../../platform")>()), isWindows: () => true }));

import { DelegationDock } from "./DelegationDock";
import { descriptors } from "../../test/agents";

afterEach(cleanup);

describe("DelegationDock child session view", () => {
  it("marks the child as a dedicated view and keeps a direct parent route", () => {
    render(<DelegationDock sessionId={12} agents={descriptors(["claude"])} coordinator={false} onSelect={vi.fn()} />);
    expect(document.querySelector("[data-delegation-view='child']")).toBeTruthy();
    expect(screen.getByRole("button", { name: "返回主会话" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "返回主会话" }));
  });
});
