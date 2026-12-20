import { renderHook, waitFor } from "@testing-library/react";
import { useEffect } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { JournalBatch } from "../../generated/contracts/JournalBatch";
import type { JournalItem } from "../../generated/contracts/JournalItem";

const api = vi.hoisted(() => ({
  chatJournalSnapshot: vi.fn(),
  chatJournalSince: vi.fn(),
}));
vi.mock("../../api", () => api);
vi.mock("../../remoteMode", () => ({ remoteUi: () => true }));
vi.mock("../../hooks/useTauriEvent", () => ({ useTauriEvent: vi.fn() }));

import { useJournal } from "./useJournal";

const editItem = (id: string, path: string): JournalItem => ({
  id,
  ord: 1,
  seq: 1,
  turnId: "t1",
  createdAt: 1000,
  updatedAt: 1000,
  body: {
    kind: "tool_call",
    name: "Edit",
    toolKind: "edit",
    title: path,
    detail: { kind: "edit", path, old: "a", new: "b", replace_all: false, truncated: false },
    state: "completed",
  },
});

const batchOf = (sessionId: number, items: JournalItem[], hasMore = false): JournalBatch => ({
  sessionId,
  from: 0,
  cursor: items.length,
  reset: true,
  hasMore,
  items,
});

beforeEach(() => {
  api.chatJournalSnapshot.mockReset();
  api.chatJournalSince.mockReset();
});

describe("useJournal", () => {
  it("手机切回长会话，跨页命令仍在停靠栏，正文无孤立行，补到结局后收起", async () => {
    const tail = { ...editItem("latest", "c.ts"), ord: 203 };
    const command = (running: boolean): JournalItem => ({
      id: "cmd", ord: 1, seq: running ? 1 : 2, createdAt: 1000, updatedAt: 2000,
      body: { kind: "tool_call", name: "Bash", toolKind: "run", title: "cmd", state: running ? "running" : "completed", background: running },
    });
    api.chatJournalSnapshot.mockResolvedValueOnce({ ...batchOf(7, [tail], true), turns: [command(true)] });
    api.chatJournalSince.mockResolvedValue({ sessionId: 7, reset: false, from: 1, cursor: 2, items: [command(false)] });
    const { result, rerender } = renderHook((sessionId: number) => useJournal({ sessionId, live: sessionId > 0, cursorHint: 0 }), { initialProps: 7 });
    await waitFor(() => expect(result.current.ready).toBe(true));
    expect(result.current.list).toEqual([tail]);
    expect(result.current.dockList).toEqual([command(true), tail]);
    rerender(0);
    expect(result.current.dockList).toBeUndefined();
    rerender(7);
    expect(result.current.dockList).toEqual([command(true), tail]);
    await waitFor(() => expect(result.current.dockList).toBeUndefined());
    expect(result.current.list).toEqual([tail]);
    expect(api.chatJournalSnapshot).toHaveBeenCalledTimes(1);
  });

  it("手机从列表返回时直接恢复正文和分页，只补离开后的变化", async () => {
    const first = editItem("a", "a.ts");
    api.chatJournalSnapshot.mockResolvedValueOnce(batchOf(1, [first], true))
      .mockImplementation(() => new Promise(() => {}));
    api.chatJournalSince.mockResolvedValue({
      sessionId: 1, reset: false, from: 1, cursor: 2,
      items: [{ ...editItem("b", "b.ts"), ord: 2, seq: 2 }],
    });
    const { result, rerender } = renderHook(
      (id: number) => useJournal({ sessionId: id, live: id > 0, cursorHint: 1 }),
      { initialProps: 1 },
    );
    await waitFor(() => expect(result.current.ready).toBe(true));
    rerender(0);
    expect(result.current.list).toBeNull();
    rerender(1);
    expect(result.current.list).toEqual([first]);
    expect(result.current.hasMore).toBe(true);
    await waitFor(() => expect(result.current.list).toHaveLength(2));
    expect(api.chatJournalSince).toHaveBeenCalledWith(1, 1);
    expect(api.chatJournalSnapshot).toHaveBeenCalledTimes(1);
  });

  it("切会话的首帧同步归零归属，下游 effect 拿不到上一会话的日志条目", async () => {
    api.chatJournalSnapshot.mockImplementation((sessionId: number) => {
      if (sessionId === 1) {
        return Promise.resolve(batchOf(1, [
          editItem("e1", "D:/other/repo-x/src/App.ts"),
          { id: "turn1", ord: 2, seq: 2, turnId: "t1", createdAt: 1000, updatedAt: 1000, body: { kind: "turn", turnId: "t1", state: "running" } },
        ], true));
      }
      return new Promise(() => {});
    });

    const seenInDownstreamEffect: Array<{ sessionId: number; list: JournalItem[] | null }> = [];
    const { result, rerender } = renderHook(
      ({ sessionId, live }: { sessionId: number; live: boolean }) => {
        const journal = useJournal({ sessionId, live, cursorHint: 0 });
        // 模拟 ChatWindow 里排在 useJournal 之后的 useSessionActivity → useSessionChanges：
        // 切会话那一帧 commit 里的 effect 读到的必须是新会话（null），不能把旧会话改过的文件带进新会话。
        useEffect(() => {
          seenInDownstreamEffect.push({ sessionId, list: journal.list });
        }, [sessionId, journal.list]);
        return journal;
      },
      { initialProps: { sessionId: 1, live: true } },
    );

    await waitFor(() => expect(result.current.ready).toBe(true));
    expect(result.current.list?.length).toBe(2);
    expect(result.current.hasMore).toBe(true);
    expect(result.current.turnRunning).toBe(true);
    expect(result.current.turnRunningRef.current).toBe(true);

    rerender({ sessionId: 2, live: true });

    expect(result.current.list).toBeNull();
    expect(result.current.ready).toBe(false);
    expect(result.current.hasMore).toBe(false);
    expect(result.current.turnRunning).toBe(false);
    expect(result.current.turnRunningRef.current).toBe(false);
    const forSession2 = seenInDownstreamEffect.filter((entry) => entry.sessionId === 2);
    expect(forSession2.length).toBeGreaterThan(0);
    expect(forSession2.every((entry) => entry.list === null)).toBe(true);
  });

  it("live 切回 false 时同步隐藏上一会话日志", async () => {
    api.chatJournalSnapshot.mockResolvedValue(batchOf(1, [editItem("e1", "D:/a/x.ts")]));
    const { result, rerender } = renderHook(
      ({ sessionId, live }: { sessionId: number; live: boolean }) => useJournal({ sessionId, live, cursorHint: 0 }),
      { initialProps: { sessionId: 1, live: true } },
    );
    await waitFor(() => expect(result.current.ready).toBe(true));
    expect(result.current.list?.length).toBe(1);

    rerender({ sessionId: 1, live: false });

    expect(result.current.list).toBeNull();
    expect(result.current.ready).toBe(false);
  });

  it("手机缓存回放带截断回合行时：不拉低 floor 且保留 turnRunning 与回合起点", async () => {
    const turn: JournalItem = {
      id: "turn:t1", ord: 1, seq: 1, turnId: "t1", createdAt: 1000, updatedAt: 1000,
      body: { kind: "turn", turnId: "t1", state: "running", startedAt: 1000 },
    };
    const tail: JournalItem = { ...editItem("e1", "a.ts"), ord: 250, seq: 250 };
    api.chatJournalSnapshot.mockResolvedValueOnce({
      sessionId: 1, from: 0, cursor: 250, reset: true, hasMore: true, items: [tail], turns: [turn],
    });
    api.chatJournalSince.mockResolvedValue({
      sessionId: 1, reset: false, from: 250, cursor: 250, items: [],
    });
    const { result, rerender } = renderHook(
      (id: number) => useJournal({ sessionId: id, live: id > 0, cursorHint: 250 }),
      { initialProps: 1 },
    );
    await waitFor(() => expect(result.current.ready).toBe(true));
    expect(result.current.turnRunning).toBe(true);
    // 切走再切回：从缓存恢复后翻页 before 仍用 ord=250 而不是 turn 的 ord=1。
    rerender(0);
    rerender(1);
    expect(result.current.turnRunning).toBe(true);
    api.chatJournalSnapshot.mockResolvedValueOnce({
      sessionId: 1, from: 0, cursor: 250, reset: false, hasMore: false, items: [],
    });
    await result.current.loadEarlier();
    expect(api.chatJournalSnapshot).toHaveBeenLastCalledWith(1, 250);
  });
});
