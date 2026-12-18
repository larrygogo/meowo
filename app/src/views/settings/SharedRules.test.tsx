import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { SharedRules } from "./SharedRules";
import { zh } from "../../i18n/zh";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("../../workspaces", () => ({ useWorkspaces: () => [] }));

afterEach(() => {
  cleanup();
  invoke.mockReset();
});

it("清空已移出工作区的项目后回到全局，保留全局草稿（使用自绘 Dropdown）", async () => {
  const previous = { global: "old", projects: { "/project": "custom" } };
  invoke.mockResolvedValueOnce(previous).mockResolvedValueOnce(undefined);
  const { container } = render(<SharedRules />);
  const editor = await screen.findByDisplayValue("old");
  expect(container.querySelector("select")).toBeNull();

  const scopeBtn = screen.getByRole("button", { name: zh.settings.sharedRules.scope });
  fireEvent.change(editor, { target: { value: "new" } });
  fireEvent.click(scopeBtn);
  fireEvent.click(screen.getByRole("option", { name: "project" }));
  fireEvent.change(editor, { target: { value: "" } });
  fireEvent.click(screen.getByRole("button", { name: zh.settings.sharedRules.save }));

  await waitFor(() => expect(invoke).toHaveBeenCalledWith("shared_rules_save", { previous, next: { global: "new", projects: {} } }));
  await screen.findByDisplayValue("new");
  expect(scopeBtn.textContent).toContain(zh.settings.sharedRules.global);
});
