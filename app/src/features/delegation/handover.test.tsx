import { cleanup, render } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { journalToChatItems } from "../../chat/journal";
import type { JournalItem } from "../../generated/contracts/JournalItem";
import { Message } from "../../views/chat/Message";
import { liveTurnStart } from "../../views/chat/toolState";
import { JournalTranscript } from "../../views/chatsession/JournalTranscript";

afterEach(cleanup);

const turn: JournalItem = {
  id: "turn:t", turnId: "t", ord: 0, seq: 2, createdAt: 1, updatedAt: 2,
  body: { kind: "turn", turnId: "t", state: "interrupted", startedAt: 1, completedAt: 2 },
};

function status(presentation: string): JournalItem {
  return {
    ...turn, id: "delegation:tool-t-call", ord: 1, seq: 3,
    body: { kind: "status", presentation, text: "" },
  };
}

it.each([
  ["delegated", "已交给子会话"],
  ["reassigned", "已重新安排"],
  ["delegationFailed", "未能交给子会话"],
  ["delegationUnconfirmed", "尚未确认子会话是否已启动"],
  ["interrupted", "已中断"],
])("交接状态 %s 在对话和历史中使用同一条提示", (kind, expected) => {
  const items = [turn, status(kind)];
  const view = render(<JournalTranscript sessionId={7} items={items} activity="idle" />);
  expect(view.container.querySelector(".chat-meta")?.textContent).toBe(expected);
  const history = journalToChatItems(items);
  expect(history).toHaveLength(1);
  expect(history[0]).toMatchObject({ type: "meta", kind });
  expect(liveTurnStart(history)).toBe(0);
  const old = render(<Message item={history[0]} />);
  expect(old.container.querySelector(".chat-meta")?.textContent).toBe(expected);
});

it("新回合收到交付后，原来的交接行仍可更新，用户中断单独保留", () => {
  const stopped = { ...status("interrupted"), id: "interrupted:later", turnId: "later", ord: 3, seq: 5 };
  const data = (kind: string) => [
    turn, { ...status(kind), seq: kind === "delegated" ? 6 : 3 },
    { ...turn, id: "turn:later", turnId: "later", body: { ...turn.body, turnId: "later" }, ord: 2, seq: 4 }, stopped,
  ];
  const view = render(<JournalTranscript sessionId={1} items={data("delegationUnconfirmed")} activity="idle" />);
  const rows = () => Array.from(view.container.querySelectorAll(".chat-meta"), row => row.textContent);
  expect(rows()).toEqual(["尚未确认子会话是否已启动", "已中断"]);
  view.rerender(<JournalTranscript sessionId={1} items={data("delegated")} activity="idle" />);
  expect(rows()).toEqual(["已交给子会话", "已中断"]);
});
