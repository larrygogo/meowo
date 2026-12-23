// 时间线三件（useSessionTimeline / useTimelineItems / useTimelineSync）合起来测：分页（加载更早与顶部哨兵）、
// 兜底轮询的两档间隔、切会话不串（晚到的响应不写进新会话）、事件合流、切会话归零与快照恢复。
// 后端调用换成桩；sessionScope、historyCache、reducer 用真的。下面的 useFixture 按 ChatWindow 的装配方式接线，
// switchTo 只做 resetTo 里与时间线相关的那几步（切归属 → scope.reset() → enter → 写 history → setSessionId）。
import { act, cleanup, render } from "@testing-library/react";
import { useRef, useState, type MutableRefObject } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ChatHistory, ChatItem } from "../../api";

const remote = vi.hoisted(() => ({ on: false }));
vi.mock("../../remoteMode", async (importActual) => ({
  ...(await importActual<typeof import("../../remoteMode")>()),
  remoteUi: () => remote.on,
}));
const api = vi.hoisted(() => ({ getChatHistory: vi.fn(), getSessionLineage: vi.fn() }));
vi.mock("../../api", async (importActual) => ({
  ...(await importActual<typeof import("../../api")>()),
  getChatHistory: api.getChatHistory,
  getSessionLineage: api.getSessionLineage,
}));
const diag = vi.hoisted(() => ({ logChatEvent: vi.fn() }));
vi.mock("../../views/chat/chatDiag", async (importActual) => ({
  ...(await importActual<typeof import("../../views/chat/chatDiag")>()),
  logChatEvent: diag.logChatEvent,
}));
// 宿主事件：记下监听，测试里按名字派发。
const tauri = vi.hoisted(() => ({ listeners: new Map<string, Set<(event: { payload: unknown }) => void>>() }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (name: string, handler: (event: { payload: unknown }) => void) => {
    const set = tauri.listeners.get(name) ?? new Set();
    set.add(handler);
    tauri.listeners.set(name, set);
    return Promise.resolve(() => { set.delete(handler); });
  },
}));

const { useSessionTimeline } = await import("./useSessionTimeline");
const { useTimelineItems } = await import("./useTimelineItems");
const { useTimelineSync, fallbackPollMs } = await import("./useTimelineSync");
const { useSessionScope, useSessionState } = await import("../../views/chat/sessionScope");
const { clearHistoryCache } = await import("../../views/chat/historyCache");

const text = (id: string, body = id): ChatItem => ({ type: "user_text", id, timestamp: null, text: body });
function hist(sessionId: number, items: ChatItem[], extra: Partial<ChatHistory> = {}): ChatHistory {
  return {
    sessionId, title: `会话 ${sessionId}`, status: "idle", provider: "claude", cwd: null, supported: true,
    offset: 100, reset: false, pendingReview: null, model: null, contextPct: null, contextWindow: null,
    currentActivity: null, hasMore: false, earliest: 0, agentModes: [], items, ...extra,
  } as ChatHistory;
}
function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}
function emit(name: string, payload: unknown) {
  for (const handler of tauri.listeners.get(name) ?? []) handler({ payload });
}
const flush = () => act(async () => { await Promise.resolve(); await Promise.resolve(); await Promise.resolve(); });

// 顶部哨兵：jsdom 没有 IntersectionObserver，换成能手动触发的桩。
const observers: { callback: IntersectionObserverCallback; node: Element | null; disconnected: boolean }[] = [];
class FakeObserver {
  entry: (typeof observers)[number];
  constructor(callback: IntersectionObserverCallback) {
    this.entry = { callback, node: null, disconnected: false };
    observers.push(this.entry);
  }
  observe(node: Element) { this.entry.node = node; }
  disconnect() { this.entry.disconnected = true; }
}
function intersect() {
  for (const observer of observers.filter((entry) => !entry.disconnected)) {
    observer.callback([{ isIntersecting: true } as IntersectionObserverEntry], observer as unknown as IntersectionObserver);
  }
}

type Fixture = ReturnType<typeof useFixture>;
function useFixture(initial: number, onPtyOutput: () => void) {
  const scope = useSessionScope();
  const [sessionId, setSessionId] = useState(initial);
  const [history, setHistory] = useSessionState<ChatHistory | null>(scope, null);
  const [capabilityOffset, setCapabilityOffset] = useSessionState(scope, 0);
  const activeSessionRef = useRef(initial);
  const switchedFromRef = useRef(0);
  const undoPendingRef = useRef(false);
  const scrollRef = useRef<HTMLDivElement>(null);
  const followRef = useRef(true);
  const [atBottom, setAtBottom] = useState(true);
  const timeline = useSessionTimeline({ sessionId, scope });
  const view = useTimelineItems({
    scope, sessionId, history, items: timeline.items, pendingEchoes: [], agentsForOptions: null, provider: "claude",
  });
  const sync = useTimelineSync({
    sessionId, setSessionId, timeline, history, setHistory, setCapabilityOffset,
    activeSessionRef, switchedFromRef, undoPendingRef, scrollRef, followRef, setAtBottom, onPtyOutput,
  });
  const switchTo = (id: number) => {
    switchedFromRef.current = activeSessionRef.current;
    activeSessionRef.current = id;
    scope.reset();
    const snapshot = timeline.enter(id);
    if (snapshot) {
      setHistory(snapshot.history);
      setCapabilityOffset(snapshot.offset);
    }
    setSessionId(id);
  };
  return { sessionId, history, capabilityOffset, atBottom, timeline, view, sync, switchTo, scrollRef, followRef };
}

function mount(initial: number, onPtyOutput: () => void = () => {}) {
  const result = { current: null as unknown as Fixture };
  function Host() {
    const fixture = useFixture(initial, onPtyOutput);
    result.current = fixture;
    return (
      <div ref={fixture.scrollRef as MutableRefObject<HTMLDivElement>}>
        <div ref={fixture.sync.earlierSentinelRef} />
        {fixture.view.timelineItems.map((item) => <p key={item.id}>{item.type === "user_text" ? item.text : item.id}</p>)}
      </div>
    );
  }
  render(<Host />);
  return result;
}
const shown = (result: { current: Fixture }) => result.current.view.timelineItems.map((item) => item.id);

beforeEach(() => {
  remote.on = false;
  api.getChatHistory.mockReset();
  api.getSessionLineage.mockReset();
  api.getSessionLineage.mockResolvedValue([]);
  diag.logChatEvent.mockReset();
  tauri.listeners.clear();
  observers.length = 0;
  clearHistoryCache();
  vi.stubGlobal("IntersectionObserver", FakeObserver);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

describe("兜底轮询间隔", () => {
  it("手机 650ms、桌面 2s；单测环境同手机（历史测试按 650ms 写的等待）", () => {
    remote.on = true;
    expect(fallbackPollMs()).toBe(650);
    remote.on = false;
    expect(fallbackPollMs()).toBe(650);
    vi.stubEnv("MODE", "production");
    expect(fallbackPollMs()).toBe(2000);
    remote.on = true;
    expect(fallbackPollMs()).toBe(650);
  });

  it("桌面每 2s 拉一次，不到点不拉", async () => {
    vi.stubEnv("MODE", "production");
    vi.useFakeTimers();
    api.getChatHistory.mockImplementation((id: number) => Promise.resolve(hist(id, [])));
    mount(7);
    await flush();
    expect(api.getChatHistory).toHaveBeenCalledTimes(1);
    await act(async () => { vi.advanceTimersByTime(1_999); });
    expect(api.getChatHistory).toHaveBeenCalledTimes(1);
    await act(async () => { vi.advanceTimersByTime(1); });
    expect(api.getChatHistory).toHaveBeenCalledTimes(2);
    expect(api.getChatHistory).toHaveBeenLastCalledWith(7, 100);
  });

  it("手机每 650ms 拉一次", async () => {
    vi.stubEnv("MODE", "production");
    remote.on = true;
    vi.useFakeTimers();
    api.getChatHistory.mockImplementation((id: number) => Promise.resolve(hist(id, [])));
    mount(7);
    await flush();
    expect(api.getChatHistory).toHaveBeenCalledTimes(1);
    await act(async () => { vi.advanceTimersByTime(649); });
    expect(api.getChatHistory).toHaveBeenCalledTimes(1);
    await act(async () => { vi.advanceTimersByTime(1); });
    expect(api.getChatHistory).toHaveBeenCalledTimes(2);
  });
});

describe("加载更早与顶部哨兵", () => {
  function truncatedSession() {
    api.getChatHistory.mockImplementation((id: number, offset: number, _full?: boolean, before?: number) => {
      if (before === 120) return Promise.resolve(hist(id, [text("mid")], { hasMore: true, earliest: 40 }));
      if (before === 40) return Promise.resolve(hist(id, [text("old")], { hasMore: false, earliest: 0 }));
      if (offset === 0) return Promise.resolve(hist(id, [text("recent")], { reset: true, hasMore: true, earliest: 120 }));
      return Promise.resolve(hist(id, []));
    });
  }

  it("按 earliest 一屏屏往上翻，前插不重复，翻到文件头入口消失；跳过一次吸底（旧消息不算未读由 useStickToBottom 按位置数保证）", async () => {
    truncatedSession();
    const result = mount(33);
    await flush();
    expect(shown(result)).toEqual(["recent"]);
    expect(result.current.timeline.hasEarlier).toBe(true);

    await act(async () => { await result.current.sync.loadEarlier(); });
    expect(api.getChatHistory).toHaveBeenCalledWith(33, 0, undefined, 120);
    expect(shown(result)).toEqual(["mid", "recent"]);
    expect(result.current.timeline.hasEarlier).toBe(true);
    expect(result.current.followRef.current).toBe(false);

    await act(async () => { await result.current.sync.loadEarlier(); });
    expect(api.getChatHistory).toHaveBeenCalledWith(33, 0, undefined, 40);
    expect(shown(result)).toEqual(["old", "mid", "recent"]);
    expect(result.current.timeline.hasEarlier).toBe(false);
    expect(result.current.timeline.loadingEarlier).toBe(false);
  });

  it("翻页失败：已有消息不动，挂上失败提示；再点成功后提示收起", async () => {
    truncatedSession();
    const result = mount(33);
    await flush();
    api.getChatHistory.mockRejectedValueOnce(new Error("断了"));
    await act(async () => { await result.current.sync.loadEarlier(); });
    expect(shown(result)).toEqual(["recent"]);
    expect(result.current.timeline.earlierError).toBe(true);
    await act(async () => { await result.current.sync.loadEarlier(); });
    expect(shown(result)).toEqual(["mid", "recent"]);
    expect(result.current.timeline.earlierError).toBe(false);
  });

  it("补历史时在目录跳到另一条消息，保留跳转后的阅读位置", async () => {
    truncatedSession();
    const result = mount(33);
    await flush();
    const node = result.current.scrollRef.current!;
    Object.defineProperty(node, "scrollHeight", { get: () => result.current.timeline.items.length * 1000 });
    node.scrollTop = 100;
    const page = deferred<ChatHistory>();
    api.getChatHistory.mockReturnValueOnce(page.promise);
    let pending!: Promise<void>;
    act(() => { pending = result.current.sync.loadEarlier(); });
    node.scrollTop = 600;
    await act(async () => {
      page.resolve(hist(33, [text("old")], { hasMore: false }));
      await pending;
    });
    await act(async () => { await new Promise(requestAnimationFrame); });
    expect(node.scrollTop).toBe(1600);
  });

  it("哨兵进入视野且人已离开底部才翻页；贴着底部（内容超过一屏）、还在首读、没有更早的都不翻", async () => {
    truncatedSession();
    const result = mount(33);
    // 首读还没回来：loading 中不翻。
    act(() => { result.current.followRef.current = false; intersect(); });
    expect(api.getChatHistory).not.toHaveBeenCalledWith(33, 0, undefined, 120);
    await flush();
    expect(observers.some((entry) => !entry.disconnected && entry.node)).toBe(true);

    // 贴着底部、内容超过一屏：不打扰。
    const root = result.current.scrollRef.current!;
    const setHeights = (scrollHeight: number) => {
      Object.defineProperty(root, "scrollHeight", { configurable: true, value: scrollHeight });
      Object.defineProperty(root, "clientHeight", { configurable: true, value: 500 });
    };
    setHeights(1000);
    result.current.followRef.current = true;
    await act(async () => { intersect(); });
    expect(api.getChatHistory).not.toHaveBeenCalledWith(33, 0, undefined, 120);

    // 离开底部：补上更早的一段。
    result.current.followRef.current = false;
    await act(async () => { intersect(); });
    await flush();
    expect(api.getChatHistory).toHaveBeenCalledWith(33, 0, undefined, 120);
    expect(shown(result)).toEqual(["mid", "recent"]);

    // 贴着底部但内容不满一屏：滚不动也离不开底部，照样补。
    setHeights(400);
    result.current.followRef.current = true;
    await act(async () => { intersect(); });
    await flush();
    expect(api.getChatHistory).toHaveBeenCalledWith(33, 0, undefined, 40);
    expect(shown(result)).toEqual(["old", "mid", "recent"]);

    // 翻到文件头后不再翻。
    api.getChatHistory.mockClear();
    result.current.followRef.current = false;
    await act(async () => { intersect(); });
    await flush();
    expect(api.getChatHistory).not.toHaveBeenCalledWith(33, 0, undefined, expect.anything());
  });
});

describe("切会话不串", () => {
  it("A 的轮询晚到：不写进 B，记一行 late_discarded；B 照常读自己的", async () => {
    vi.useFakeTimers();
    const slowA = deferred<ChatHistory>();
    api.getChatHistory.mockImplementation((id: number) => (id === 1 ? slowA.promise : Promise.resolve(hist(id, [text("b-1")], { reset: true }))));
    const result = mount(1);
    expect(api.getChatHistory).toHaveBeenCalledWith(1, 0);

    act(() => result.current.switchTo(2));
    expect(result.current.sessionId).toBe(2);
    await act(async () => { slowA.resolve(hist(1, [text("a-1")], { reset: true })); });
    expect(shown(result)).not.toContain("a-1");
    expect(diag.logChatEvent).toHaveBeenCalledWith(2, expect.objectContaining({ kind: "foreign_timeline", reason: "late_discarded" }));

    // A 那一发占着在途闸，B 由下一拍轮询读到。
    await act(async () => { vi.advanceTimersByTime(650); });
    expect(api.getChatHistory).toHaveBeenCalledWith(2, 0);
    expect(shown(result)).toEqual(["b-1"]);
    expect(result.current.history?.sessionId).toBe(2);
  });

  it("A 的「加载更早」晚到：不前插进 B", async () => {
    const page = deferred<ChatHistory>();
    api.getChatHistory.mockImplementation((id: number, offset: number, _full?: boolean, before?: number) => {
      if (before !== undefined) return page.promise;
      return Promise.resolve(hist(id, [text(`${id}-recent`)], { reset: offset === 0, hasMore: id === 1, earliest: 120 }));
    });
    const result = mount(1);
    await flush();
    let pending!: Promise<void>;
    act(() => { pending = result.current.sync.loadEarlier(); });
    act(() => result.current.switchTo(2));
    await flush();
    expect(shown(result)).toEqual(["2-recent"]);
    await act(async () => { page.resolve(hist(1, [text("1-old")], { hasMore: false })); await pending; });
    expect(shown(result)).toEqual(["2-recent"]);
    expect(diag.logChatEvent).toHaveBeenCalledWith(2, expect.objectContaining({ reason: "late_discarded", detail: expect.objectContaining({ via: "earlier" }) }));
    await act(async () => { await result.current.sync.refresh(); });
    expect(shown(result)).toEqual(["2-recent"]);
    expect(result.current.timeline.hasEarlier).toBe(false);
  });

  it("响应里写的是别的会话：一条都不收", async () => {
    api.getChatHistory.mockImplementation(() => Promise.resolve(hist(9, [text("别人的")], { reset: true })));
    const result = mount(3);
    await flush();
    expect(shown(result)).toEqual([]);
    expect(diag.logChatEvent).toHaveBeenCalledWith(3, expect.objectContaining({ reason: "response_mismatch" }));
  });
});

describe("事件合流", () => {
  it("pty-output 与 chat-transcript 共用 200ms 窗口；别的会话的事件不理；输出帧照样转给订阅者", async () => {
    vi.useFakeTimers();
    api.getChatHistory.mockImplementation((id: number) => Promise.resolve(hist(id, [])));
    const onOutput = vi.fn();
    mount(5, onOutput);
    await flush();
    api.getChatHistory.mockClear();

    act(() => {
      emit("pty-output", { sessionId: 5 });
      emit("chat-transcript", { sessionId: 5 });
      emit("pty-output", { sessionId: 5 });
      emit("pty-output", { sessionId: 6 });
      emit("chat-transcript", { sessionId: 6 });
    });
    expect(onOutput).toHaveBeenCalledTimes(2);
    await act(async () => { vi.advanceTimersByTime(199); });
    expect(api.getChatHistory).not.toHaveBeenCalled();
    await act(async () => { vi.advanceTimersByTime(1); });
    expect(api.getChatHistory).toHaveBeenCalledTimes(1);
    expect(api.getChatHistory).toHaveBeenCalledWith(5, 100);

    // 窗口过了再来一帧：再开一个窗口。
    act(() => { emit("chat-transcript", { sessionId: 5 }); });
    await act(async () => { vi.advanceTimersByTime(200); });
    expect(api.getChatHistory).toHaveBeenCalledTimes(2);
  });
});

describe("切会话归零与快照", () => {
  it("加载/失败/同步中断/加载更早/回执/读取位置回到初值，回执换成新的空表；看过的会话从快照出画面并从快照的 offset 续读", async () => {
    vi.useFakeTimers();
    let failA = false;
    api.getChatHistory.mockImplementation((id: number, offset: number) => {
      if (id === 1 && failA) return Promise.reject(new Error("断了"));
      if (id === 1) {
        return Promise.resolve(hist(1, [text("a-1"), { type: "prompt_queued", id: "ack-1", timestamp: null, text: "排队" } as ChatItem], {
          reset: offset === 0, hasMore: true, earliest: 50, offset: 300,
        }));
      }
      return slowB.promise;
    });
    const slowB = deferred<ChatHistory>();
    const result = mount(1);
    await flush();
    expect(shown(result)).toEqual(["a-1"]);
    expect(result.current.timeline.loading).toBe(false);
    expect(result.current.timeline.queueAcks).toHaveLength(1);
    expect(result.current.timeline.offsetRef.current).toBe(300);
    expect(result.current.capabilityOffset).toBe(300);

    // 连续失败三次：同步中断。
    failA = true;
    for (let index = 0; index < 3; index += 1) await act(async () => { vi.advanceTimersByTime(650); });
    expect(result.current.timeline.failed).toBe(true);
    expect(result.current.timeline.syncLost).toBe(true);
    failA = false;
    await act(async () => { vi.advanceTimersByTime(650); });
    expect(result.current.timeline.syncLost).toBe(false);
    const acksBefore = result.current.timeline.queueAcks;

    // 切到没看过的 2：全部回到初值，列表空着、加载中。
    act(() => result.current.switchTo(2));
    expect(result.current.sessionId).toBe(2);
    expect(shown(result)).toEqual([]);
    expect(result.current.timeline.loading).toBe(true);
    expect(result.current.timeline.failed).toBe(false);
    expect(result.current.timeline.syncLost).toBe(false);
    expect(result.current.timeline.hasEarlier).toBe(false);
    expect(result.current.timeline.earlierError).toBe(false);
    expect(result.current.timeline.queueAcks).toEqual([]);
    expect(result.current.timeline.queueAcks).not.toBe(acksBefore);
    expect(result.current.timeline.offsetRef.current).toBe(0);
    expect(result.current.timeline.earliestRef.current).toBe(0);
    expect(result.current.timeline.failStreakRef.current).toBe(0);
    expect(result.current.history).toBeNull();
    expect(result.current.capabilityOffset).toBe(0);

    // B 的首读回来（占着的在途闸放开），再切回 1：同一批更新里就是快照的样子（不出加载态），并从快照的 offset 续读。
    await act(async () => { slowB.resolve(hist(2, [text("b-1")], { reset: true })); });
    expect(shown(result)).toEqual(["b-1"]);
    act(() => result.current.switchTo(1));
    expect(shown(result)).toEqual(["a-1"]);
    expect(result.current.timeline.loading).toBe(false);
    expect(result.current.timeline.hasEarlier).toBe(true);
    expect(result.current.history?.sessionId).toBe(1);
    expect(result.current.capabilityOffset).toBe(300);
    expect(result.current.timeline.offsetRef.current).toBe(300);
    expect(result.current.timeline.earliestRef.current).toBe(50);
    await act(async () => { vi.advanceTimersByTime(650); });
    expect(api.getChatHistory).toHaveBeenLastCalledWith(1, 300);
  });

  it("快照里存的是别的会话：扔掉、照常加载，记一行 snapshot_mismatch", async () => {
    const { rememberHistory } = await import("../../views/chat/historyCache");
    api.getChatHistory.mockImplementation(() => new Promise(() => {}));
    const result = mount(1);
    rememberHistory(4, { history: hist(8, []), items: [text("串来的")], offset: 10, earliest: 0, hasEarlier: false });
    act(() => result.current.switchTo(4));
    expect(shown(result)).toEqual([]);
    expect(result.current.timeline.loading).toBe(true);
    expect(diag.logChatEvent).toHaveBeenCalledWith(4, expect.objectContaining({ reason: "snapshot_mismatch" }));
  });

  it("接续会话的前序段：拉到后接在前面；换会话归零后重新拉", async () => {
    api.getSessionLineage.mockImplementation((id: number) => Promise.resolve([{ id: id - 1, provider: "kimi" }, { id, provider: "claude" }]));
    api.getChatHistory.mockImplementation((id: number, _offset: number, full?: boolean) => {
      if (full) return Promise.resolve(hist(id, [text(`prev-${id}`)]));
      return Promise.resolve(hist(id, [text(`cur-${id}`)], { reset: true, predecessorId: id - 1 }));
    });
    const result = mount(11);
    await flush();
    await flush();
    expect(shown(result)).toEqual(["prev-10", "handoff-current", "cur-11"]);
    expect(result.current.view.showHandoffNote).toBe(false);

    act(() => result.current.switchTo(21));
    expect(result.current.view.prefixSegments).toEqual([]);
    await flush();
    await flush();
    expect(shown(result)).toEqual(["prev-20", "handoff-current", "cur-21"]);
  });

  it("预取：读回来记进快照，点进去直接出画面；正在看的会话不预取", async () => {
    api.getChatHistory.mockImplementation((id: number) => (id === 1 ? new Promise(() => {}) : Promise.resolve(hist(id, [text(`p-${id}`)], { reset: true, offset: 77 }))));
    const result = mount(1);
    act(() => result.current.sync.prefetchSession(1));
    expect(api.getChatHistory).toHaveBeenCalledTimes(1);
    act(() => result.current.sync.prefetchSession(6));
    await flush();
    act(() => result.current.switchTo(6));
    expect(shown(result)).toEqual(["p-6"]);
    expect(result.current.timeline.loading).toBe(false);
    expect(result.current.timeline.offsetRef.current).toBe(77);
  });
});
