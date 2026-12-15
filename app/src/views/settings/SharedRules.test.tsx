import { expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { SharedRules } from "./SharedRules";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("../../workspaces", () => ({ useWorkspaces: () => [] }));

it("清空已移出工作区的项目后回到全局，保留全局草稿", async () => {
  const previous = { global: "old", projects: { "/project": "custom" } };
  invoke.mockResolvedValueOnce(previous).mockResolvedValueOnce(undefined);
  render(<SharedRules />);
  const editor = await screen.findByDisplayValue("old");
  const scope = screen.getByRole("combobox") as HTMLSelectElement;
  fireEvent.change(editor, { target: { value: "new" } });
  fireEvent.change(scope, { target: { value: "/project" } });
  fireEvent.change(editor, { target: { value: "" } });
  fireEvent.click(screen.getByRole("button"));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("shared_rules_save", { previous, next: { global: "new", projects: {} } }));
  await screen.findByDisplayValue("new");
  expect(scope.value).toBe("");
});
