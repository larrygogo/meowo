import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { zh } from "../../i18n/zh";
import { SharedRules } from "./SharedRules";

const invoke = vi.hoisted(() => vi.fn());
const openDialog = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: openDialog }));
vi.mock("../../workspaces", () => ({ useWorkspaces: () => [] }));

afterEach(cleanup);
beforeEach(() => {
  invoke.mockReset();
  openDialog.mockReset();
});

describe("SharedRules", () => {
  it("清空已移出工作区的项目后回到全局，保留全局草稿", async () => {
    const previous = { global: "old", projects: { "/project": "custom" } };
    invoke.mockResolvedValueOnce(previous).mockResolvedValueOnce(undefined);
    render(<SharedRules />);
    const editor = await screen.findByDisplayValue("old");
    const scope = screen.getByRole("combobox") as HTMLSelectElement;
    fireEvent.change(editor, { target: { value: "new" } });
    fireEvent.change(scope, { target: { value: "/project" } });
    fireEvent.change(editor, { target: { value: "   " } });
    fireEvent.click(screen.getByRole("button", { name: zh.settings.sharedRules.save }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("shared_rules_save", {
        previous,
        next: { global: "new", projects: {} },
      })
    );
    await screen.findByDisplayValue("new");
    expect(scope.value).toBe("");
  });

  it("删除再输回同一项目规则不误报 dirty，点击独立按钮可选择目录", async () => {
    const previous = { global: "", projects: { "/a": "one", "/b": "two" } };
    invoke.mockResolvedValueOnce(previous);
    openDialog.mockResolvedValueOnce("/picked");
    render(<SharedRules />);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("shared_rules_load"));
    const scope = screen.getByRole("combobox") as HTMLSelectElement;
    const editor = screen.getByRole("textbox");
    const saveBtn = screen.getByRole("button", { name: zh.settings.sharedRules.save }) as HTMLButtonElement;
    expect(saveBtn.disabled).toBe(true);

    fireEvent.change(scope, { target: { value: "/a" } });
    fireEvent.change(editor, { target: { value: "" } });
    expect(saveBtn.disabled).toBe(false);
    fireEvent.change(editor, { target: { value: "one" } });
    expect(saveBtn.disabled).toBe(true);

    fireEvent.click(screen.getByRole("button", { name: zh.settings.sharedRules.pick }));
    await waitFor(() => expect(scope.value).toBe("/picked"));
  });
});
