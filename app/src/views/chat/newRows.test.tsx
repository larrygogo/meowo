import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render } from "@testing-library/react";
import { useMemo, useRef } from "react";
import type { ChatItem } from "../../api";
import { resetFoldMemory } from "./foldMemory";

vi.mock("../../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../api")>()),
  deliveredFileExists: vi.fn(async () => true),
}));

import { leaveRows, NewRowsContext, NOT_SEEN, resetNewRowsMemory, returnRows, settleRows, useNewRowsMarker, type RowsView } from "./newRows";
import { countsAsUnseen } from "./useStickToBottom";
import { ChatCwdContext } from "./ToolActivity";
import { Transcript } from "./Transcript";
import { JournalTranscript } from "../chatsession/JournalTranscript";
import { journalSampleItems } from "../../test/journalSamples";
import { zh } from "../../i18n/zh";

/// 「新消息」分隔线（newRows.tsx）：离开期间有新消息，回来停在第一条上并画线；没有就照旧到底。

const NOW = Date.UTC(2026, 11, 5, 8, 0, 0);
const at = (s: number) => new Date(NOW + s * 1000).toISOString();
const user = (id: string, s: number, text = "问"): ChatItem => ({ type: "user_text", id, timestamp: at(s), text });
const say = (id: string, s: number, text = "答"): ChatItem => ({ type: "assistant_text", id, timestamp: at(s), text });
const tool = (id: string, s: number): ChatItem => ({ type: "tool_use", id, timestamp: at(s), name: "Bash", kind: "run", summary: "{}" } as ChatItem);
const stampOf = (item: ChatItem) => (item.timestamp ? Date.parse(item.timestamp) : null);
const viewOf = (items: ChatItem[]): RowsView<ChatItem> => ({ items, idOf: (item) => item.id, counts: countsAsUnseen, stampOf });

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(NOW + 100_000);
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  resetNewRowsMemory();
  resetFoldMemory();
});

describe("认出离开期间的第一条新消息", () => {
  const before = [user("u1", 0), say("a1", 1)];

  it("回来时屏上已有的、排在读到位置之后的，就是没看的", () => {
    const left = leaveRows(NOT_SEEN, viewOf(before));
    expect(left.left).toBe("a1");
    const back = settleRows(returnRows(left, NOW + 50_000), viewOf([...before, tool("t1", 2), say("a2", 3), say("a3", 4)]));
    expect(back.missed).toBe("a2");
    expect(back.arriving).toBe(true);
  });

  it("没有新消息：不画线；之后看着它出现的也不算", () => {
    const back = settleRows(returnRows(leaveRows(NOT_SEEN, viewOf(before)), NOW + 50_000), viewOf(before));
    expect(back.missed).toBeNull();
    const live = settleRows(back, viewOf([...before, say("a2", 60)]));
    expect(live.missed).toBeNull();
  });

  it("回来时还是快照，补读稍后才到：按时间戳认离开期间写的", () => {
    const back = settleRows(returnRows(leaveRows(NOT_SEEN, viewOf(before)), NOW + 50_000), viewOf(before));
    const caught = settleRows(back, viewOf([...before, say("a2", 20), say("a3", 70)]));
    expect(caught.missed).toBe("a2");
  });

  it("回来时时间线还是空的（没有快照）：第一次加载到的都算离开期间就有的", () => {
    const back = settleRows(returnRows(leaveRows(NOT_SEEN, viewOf(before)), NOW + 50_000), viewOf([]));
    const loaded = settleRows(back, viewOf([...before, say("a2", 80)]));
    expect(loaded.missed).toBe("a2");
  });

  it("读到的那条不在时间线里了：认不出从哪算起，不画线", () => {
    const back = settleRows(returnRows(leaveRows(NOT_SEEN, viewOf(before)), NOW + 50_000), viewOf([say("x1", 5), say("x2", 6)]));
    expect(back.missed).toBeNull();
    expect(back.pending).toBeNull();
  });

  it("线还画着又走了：留着原来那条线", () => {
    const shown = { ...NOT_SEEN, missed: "a1" };
    expect(leaveRows(shown, viewOf(before)).missed).toBe("a1");
  });
});

/** 一个最小的时间线页：一条条画消息，滚动区几何由测试钉上。 */
function Page({ sessionKey, items, visible = true, reveal }: { sessionKey: string; items: ChatItem[]; visible?: boolean; reveal: (el: HTMLElement, unseen: number) => void }) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const view = useMemo(() => viewOf(items), [items]);
  const marker = useNewRowsMarker({ memoryKey: sessionKey, view, visible, scrollRef, reveal });
  return (
    <div>
      <div ref={scrollRef} className="chat-scroll">
        <NewRowsContext.Provider value={marker.id}>
          <Transcript sessionId={Number(sessionKey.replace(/\D/g, "")) || 1} items={items} />
        </NewRowsContext.Provider>
      </div>
      <footer className="chat-compose"><textarea aria-label="输入" /></footer>
    </div>
  );
}

describe("回到会话", () => {
  const a = [user("u1", 0), say("a1", 1, "第一段回答")];

  it("切去别的会话期间有新回复：回来在第一条新回复上方画线，并把视口带过去", () => {
    const reveal = vi.fn();
    const view = render(<Page sessionKey="term:1" items={a} reveal={reveal} />);
    view.rerender(<Page sessionKey="term:2" items={[say("b1", 2)]} reveal={reveal} />);
    expect(view.container.querySelector(".chat-new-rows")).toBeNull();
    // 回到 1：轮询带回离开期间写的两段。
    view.rerender(<Page sessionKey="term:1" items={[...a, say("a2", 30, "离开时写的"), say("a3", 31, "又一段")]} reveal={reveal} />);
    const line = view.container.querySelector(".chat-new-rows");
    expect(line?.textContent).toBe(zh.chat.newRows);
    expect(line?.getAttribute("role")).toBe("separator");
    expect(line?.nextElementSibling?.textContent).toContain("离开时写的");
    expect(reveal).toHaveBeenCalledTimes(1);
    expect(reveal.mock.calls[0][0]).toBe(line);
    expect(reveal.mock.calls[0][1]).toBe(2);
  });

  it("离开期间没有新消息：不画线，也不挪视口（照旧到底）", () => {
    const reveal = vi.fn();
    const view = render(<Page sessionKey="term:1" items={a} reveal={reveal} />);
    view.rerender(<Page sessionKey="term:2" items={[say("b1", 2)]} reveal={reveal} />);
    view.rerender(<Page sessionKey="term:1" items={a} reveal={reveal} />);
    expect(view.container.querySelector(".chat-new-rows")).toBeNull();
    expect(reveal).not.toHaveBeenCalled();
  });

  it("窗口失焦期间来的算离开；一直看着时来的不算", () => {
    vi.spyOn(document, "hasFocus").mockReturnValue(false);
    const reveal = vi.fn();
    const view = render(<Page sessionKey="term:1" items={a} reveal={reveal} />);
    view.rerender(<Page sessionKey="term:1" items={[...a, say("a2", 5, "看着来的")]} reveal={reveal} />);
    expect(view.container.querySelector(".chat-new-rows")).toBeNull();
    act(() => { window.dispatchEvent(new Event("blur")); });
    const later = [...a, say("a2", 5, "看着来的"), say("a3", 40, "失焦时来的")];
    view.rerender(<Page sessionKey="term:1" items={later} reveal={reveal} />);
    expect(view.container.querySelector(".chat-new-rows")).toBeNull();
    act(() => { window.dispatchEvent(new Event("focus")); });
    expect(view.container.querySelector(".chat-new-rows")?.nextElementSibling?.textContent).toContain("失焦时来的");
    expect(reveal).toHaveBeenCalledTimes(1);
  });

  it("焦点挪进面板里的浏览器（窗口 blur 但文档仍有焦点）不算离开", () => {
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
    const reveal = vi.fn();
    const view = render(<Page sessionKey="term:1" items={a} reveal={reveal} />);
    act(() => { window.dispatchEvent(new Event("blur")); });
    view.rerender(<Page sessionKey="term:1" items={[...a, say("a2", 40)]} reveal={reveal} />);
    act(() => { window.dispatchEvent(new Event("focus")); });
    expect(view.container.querySelector(".chat-new-rows")).toBeNull();
  });

  it("在这个会话的输入框里打字：线消失；切走再回来也不再出现", () => {
    const reveal = vi.fn();
    const view = render(<Page sessionKey="term:1" items={a} reveal={reveal} />);
    view.rerender(<Page sessionKey="term:2" items={[say("b1", 2)]} reveal={reveal} />);
    const more = [...a, say("a2", 30)];
    view.rerender(<Page sessionKey="term:1" items={more} reveal={reveal} />);
    expect(view.container.querySelector(".chat-new-rows")).not.toBeNull();
    act(() => { fireEvent(view.getByLabelText("输入"), new InputEvent("beforeinput", { bubbles: true, data: "好" })); });
    expect(view.container.querySelector(".chat-new-rows")).toBeNull();
    view.rerender(<Page sessionKey="term:2" items={[say("b1", 2)]} reveal={reveal} />);
    view.rerender(<Page sessionKey="term:1" items={more} reveal={reveal} />);
    expect(view.container.querySelector(".chat-new-rows")).toBeNull();
  });

  it("每个会话各记一份：没回话的线切走再回来还在", () => {
    const reveal = vi.fn();
    const view = render(<Page sessionKey="term:1" items={a} reveal={reveal} />);
    view.rerender(<Page sessionKey="term:2" items={[say("b1", 2)]} reveal={reveal} />);
    const more = [...a, say("a2", 30, "新的")];
    view.rerender(<Page sessionKey="term:1" items={more} reveal={reveal} />);
    view.rerender(<Page sessionKey="term:2" items={[say("b1", 2)]} reveal={reveal} />);
    view.rerender(<Page sessionKey="term:1" items={more} reveal={reveal} />);
    expect(view.container.querySelector(".chat-new-rows")?.nextElementSibling?.textContent).toContain("新的");
  });

  it("第一条新回复收在回合折叠里：线画在折叠栏上方", () => {
    const reveal = vi.fn();
    const items0 = [user("u1", 0)];
    const page = (key: string, items: ChatItem[]) => (
      <ChatCwdContext.Provider value={null}>
        <FoldPage sessionKey={key} items={items} reveal={reveal} />
      </ChatCwdContext.Provider>
    );
    const view = render(page("term:1", items0));
    view.rerender(page("term:2", [say("b1", 2)]));
    view.rerender(page("term:1", [...items0, say("a1", 20, "先看看"), tool("t1", 21), { type: "tool_result", id: "t1-r", timestamp: at(22), tool_use_id: "t1", text: "ok", is_error: false } as ChatItem, say("a2", 30, "改好了")]));
    const line = view.container.querySelector(".chat-new-rows");
    expect(line).not.toBeNull();
    expect(line?.nextElementSibling?.classList.contains("turn-fold")).toBe(true);
  });
});

function FoldPage({ sessionKey, items, reveal }: { sessionKey: string; items: ChatItem[]; reveal: (el: HTMLElement, unseen: number) => void }) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const view = useMemo(() => viewOf(items), [items]);
  const marker = useNewRowsMarker({ memoryKey: sessionKey, view, visible: true, scrollRef, reveal });
  return (
    <div ref={scrollRef}>
      <NewRowsContext.Provider value={marker.id}>
        <Transcript sessionId={1} items={items} foldTurns />
      </NewRowsContext.Provider>
    </div>
  );
}

describe("对话会话的时间线", () => {
  it("线画在那条条目上方", () => {
    const items = journalSampleItems("zh");
    const target = items.find((item) => item.body.kind === "message" && item.body.role === "assistant")!;
    const root = render(
      <NewRowsContext.Provider value={target.id}>
        <JournalTranscript sessionId={1} items={items} activity="idle" />
      </NewRowsContext.Provider>,
    ).container;
    const line = root.querySelector(".chat-new-rows");
    expect(line).not.toBeNull();
    expect(line?.nextElementSibling?.textContent).toContain(target.body.kind === "message" ? target.body.text.slice(0, 6) : "");
  });
});

