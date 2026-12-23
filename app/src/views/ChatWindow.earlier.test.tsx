import { expect, it } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { invoke, stubEarlierObserver } from "./chatWindow.harness";
import { ChatWindow } from "./ChatWindow";

// 长回合里 200 条日志大多是折叠的命令。首屏只比窗口高几十像素，
// 贴底时哨兵就已进入 200px 范围，滚到顶也不会再收到第二次相交事件。
async function openJournal(overflow: number) {
  const { revealEarlier } = stubEarlierObserver();
  const sessionId = 9600 + overflow;
  window.history.replaceState({}, "", `/?sessionId=${sessionId}`);
  const pages: (number | null)[] = [];
  invoke.mockImplementation(async (command: string, args: { before: number | null }) => {
    if (command === "get_chat_history") return {
      sessionId, title: "长会话", status: "running", provider: "codex", supported: true, connected: true,
      offset: 201, reset: true, chatSession: true, journal: true, items: [],
    };
    if (command === "chat_journal_snapshot") {
      pages.push(args.before);
      const initial = args.before === null;
      const ord = initial ? 201 : 1;
      return {
        sessionId, cursor: 201, from: 0, reset: initial, hasMore: initial,
        items: [{ id: String(ord), ord, seq: ord, createdAt: 0, updatedAt: 0,
          body: { kind: "message", role: "assistant", text: initial ? "最近的回复" : "早期的回复" } }],
      };
    }
    if (command === "pending_interaction") return { approval: null, question: null };
    if (command.startsWith("prompt_queue_")) return [];
  });
  render(<ChatWindow />);
  const root = (await screen.findByText("最近的回复")).closest<HTMLElement>(".chat-scroll")!;
  Object.defineProperties(root, {
    clientHeight: { value: 762 },
    scrollHeight: { value: 762 + overflow },
  });
  root.scrollTop = overflow;
  return { root, pages, revealEarlier };
}

it("顶部一直在预加载范围时，离开底部就补历史，同一页只请求一次", async () => {
  const { root, pages, revealEarlier } = await openJournal(89);
  revealEarlier();
  expect(pages).toEqual([null]);
  root.scrollTop = 0;
  fireEvent.scroll(root);
  fireEvent.scroll(root);
  expect(await screen.findByText("早期的回复")).toBeTruthy();
  expect(pages).toEqual([null, 201]);
  await act(async () => { await new Promise(requestAnimationFrame); });
  expect(root.querySelector(".chat-jump-latest")).toBeTruthy();
});

it("短首屏只上翻 20px 也能加载历史，补完后仍停在阅读位置", async () => {
  const { root, pages, revealEarlier } = await openJournal(120);
  revealEarlier();
  fireEvent.wheel(root, { deltaY: -20 });
  root.scrollTop = 100;
  fireEvent.scroll(root);
  expect(pages).toEqual([null, 201]);
  expect(await screen.findByText("早期的回复")).toBeTruthy();
  await act(async () => { await new Promise(requestAnimationFrame); });
  // 历史补完后，图片加载也会触发一次吸底检查。
  fireEvent.load(root);
  await act(async () => { await new Promise(requestAnimationFrame); });
  expect(root.scrollTop).toBe(100);
});

it("折叠后只溢出 30px，滚到顶仍算贴底，首屏自动补历史", async () => {
  const { root, pages, revealEarlier } = await openJournal(30);
  // 自动吸底派发的 scroll 与观察回调可能发生在同一帧。
  act(() => {
    revealEarlier();
    fireEvent.scroll(root);
  });
  expect(await screen.findByText("早期的回复")).toBeTruthy();
  expect(pages).toEqual([null, 201]);
});
