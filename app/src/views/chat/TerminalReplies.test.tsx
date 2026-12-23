import { render } from "@testing-library/react";
import { expect, it } from "vitest";
import type { ChatItem } from "../../api";
import { zh } from "../../i18n/zh";
import { TerminalReplies } from "./TerminalReplies";

it("切到终端时展示本轮问题，手写回复后收起", () => {
  const items: ChatItem[] = [
    { type: "tool_use", id: "c", timestamp: null, kind: "other", summary: "", name: "mcp__meowo__offer_choices" },
    { type: "tool_result", id: "r", timestamp: null, tool_use_id: "c", is_error: false, text: '[Choices: {"question":"选哪个？","options":[{"label":"甲"},{"label":"乙"}]}]' },
  ];
  const view = render(<TerminalReplies items={items} t={zh} />);
  expect(view.container.textContent).toContain("2. 乙");
  view.rerender(<TerminalReplies items={[...items, { type: "meta", id: "handoff-current", timestamp: null, kind: "handoff:Claude" }]} t={zh} />);
  expect(view.container.textContent).toBe("");
  view.rerender(<TerminalReplies items={[...items, { type: "user_text", id: "u", timestamp: null, text: "乙" }]} t={zh} />);
  expect(view.container.textContent).toBe("");
});
