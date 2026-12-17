import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CopyMessage, parseCopyReceipt } from "./CopyCard";
import { COPY_TOOL, isImageMessage } from "./imageTools";
import { ToolActivity } from "./ToolActivity";
import { deliveredKind } from "./turnOutputs";
import type { ToolCall, ToolOutcome } from "./toolSteps";

const writeText = vi.fn<(text: string) => Promise<void>>();

beforeEach(() => {
  writeText.mockReset();
  writeText.mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: { writeText },
  });
});

afterEach(() => {
  cleanup();
});

const call = (id = "c1"): ToolCall => ({
  id,
  timestamp: "t1",
  name: COPY_TOOL,
  kind: "other",
  summary: "",
});

const outcome = (id: string, text: string, is_error = false): ToolOutcome => ({
  id: `${id}-res`,
  tool_use_id: id,
  timestamp: "t2",
  is_error,
  text,
});

function receipt(payload: Record<string, unknown>): string {
  return `可复制卡片已显示给用户。\n[Copy: ${JSON.stringify(payload)}]`;
}

describe("CopyCard", () => {
  it("recognizes show_copyable as an inline deliverable message", () => {
    const item = call();
    const res = outcome("c1", receipt({ title: "回复章然", items: [{ label: null, text: "已确认原因。" }] }));
    expect(isImageMessage(item)).toBe(true);
    expect(deliveredKind(item, res)).toBe("copy");
    expect(deliveredKind(item, outcome("c1", "参数错误", true))).toBeNull();
  });

  it("parses valid receipts and rejects invalid ones", () => {
    expect(parseCopyReceipt("普通输出")).toBeNull();
    expect(parseCopyReceipt("[Copy: not-json]")).toBeNull();
    expect(parseCopyReceipt("[Copy: {\"items\":[]}]")).toBeNull();
    const parsed = parseCopyReceipt(
      receipt({
        title: "回复章然",
        note: "直接贴进飞书群",
        items: [{ label: "简短版", text: "第一行\n第二行" }],
      }),
    );
    expect(parsed).toEqual({
      title: "回复章然",
      note: "直接贴进飞书群",
      items: [{ label: "简短版", text: "第一行\n第二行" }],
    });
  });

  it("copies plain text and supports inline editing with reset", async () => {
    const item = call("c2");
    const res = outcome(
      "c2",
      receipt({
        title: "回复章然",
        note: "发前确认客户邮箱",
        items: [{ label: null, text: "查了 GUI 代码：同步字段正常。" }],
      }),
    );
    render(<ToolActivity item={item} result={res} />);
    expect(screen.getByText("回复章然")).toBeTruthy();
    expect(screen.getByText("发前确认客户邮箱")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "复制" }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("查了 GUI 代码：同步字段正常。"));
    expect(screen.getByRole("button", { name: "已复制" })).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "微调" }));
    const editor = screen.getByRole("textbox", { name: "回复章然" });
    fireEvent.change(editor, { target: { value: "查了 GUI 代码：我这边已经改成默认启用了。" } });
    fireEvent.click(screen.getByRole("button", { name: "完成" }));
    expect(screen.getByText("已修改")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: /复制/ }));
    await waitFor(() =>
      expect(writeText).toHaveBeenLastCalledWith("查了 GUI 代码：我这边已经改成默认启用了。"),
    );

    fireEvent.click(screen.getByRole("button", { name: "恢复原文" }));
    expect(screen.queryByText("已修改")).toBeNull();
    expect(screen.getByText("查了 GUI 代码：同步字段正常。")).toBeTruthy();
  });

  it("folds long copy by default and expands on click, while copying full text", async () => {
    const longText = Array.from({ length: 12 }, (_, index) => `第 ${index + 1} 行说明文字`).join("\n");
    const item = call("c3");
    const res = outcome("c3", receipt({ title: "长公告", items: [{ label: null, text: longText }] }));
    const { container } = render(<CopyMessage item={item} result={res} />);
    expect(container.querySelector(".chat-copy-body.is-folded")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "复制" }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(longText));

    fireEvent.click(screen.getByRole("button", { name: "展开全部 12 行" }));
    expect(container.querySelector(".chat-copy-body.is-folded")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "收起" }));
    expect(container.querySelector(".chat-copy-body.is-folded")).toBeTruthy();
  });

  it("renders multi-item copy cards with independent copy buttons", async () => {
    const item = call("c4");
    const res = outcome(
      "c4",
      receipt({
        title: "给客户的回复",
        items: [
          { label: "简短版", text: "原因已确认，马上发版修复。" },
          { label: "详细版", text: "1. 字段同步无问题\n2. 单条新增默认关闭" },
        ],
      }),
    );
    render(<CopyMessage item={item} result={res} />);
    expect(screen.getByText("给客户的回复")).toBeTruthy();
    expect(screen.getByText("2 条")).toBeTruthy();
    expect(screen.getByText("简短版")).toBeTruthy();
    expect(screen.getByText("详细版")).toBeTruthy();

    const copyButtons = screen.getAllByRole("button", { name: "复制" });
    expect(copyButtons).toHaveLength(2);
    fireEvent.click(copyButtons[1]);
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("1. 字段同步无问题\n2. 单条新增默认关闭"));
  });

  it("shows failure message when tool call fails", () => {
    render(<CopyMessage item={call("c5")} result={outcome("c5", "可复制卡片没发出去：缺少 text 或 items 参数", true)} />);
    expect(screen.getByText("可复制卡片发送失败")).toBeTruthy();
    expect(screen.getByText("可复制卡片没发出去：缺少 text 或 items 参数")).toBeTruthy();
  });
});
