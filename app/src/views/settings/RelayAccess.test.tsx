import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { ModelPicker } from "./RelayAccess";

afterEach(cleanup);

it("已选模型不限制打开列表，输入才筛选，重开恢复全部选项", () => {
  const onCommit = vi.fn();
  render(<ModelPicker value="gpt-6.1-sol" fallback={["recommended"]}
    remote={["gpt-6.1-sol", "other-model"]} loading={false} error={null}
    placeholder="model" customHint="hint" relayLabel="relay" refreshLabel="refresh"
    onOpen={vi.fn()} onRefresh={vi.fn()} onCommit={onCommit} />);
  const input = screen.getByRole("combobox");
  fireEvent.focus(input);
  expect(screen.getAllByRole("option")).toHaveLength(3);
  expect(onCommit).not.toHaveBeenCalled();
  fireEvent.change(input, { target: { value: "other" } });
  expect(screen.getAllByRole("option")).toHaveLength(1);
  fireEvent.keyDown(input, { key: "Escape" });
  fireEvent.keyDown(input, { key: "ArrowDown" });
  expect(screen.getAllByRole("option")).toHaveLength(3);
  fireEvent.click(screen.getByRole("option", { name: /other-model/ }));
  expect(onCommit).toHaveBeenCalledWith("other-model");
});
