import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { SharedRules } from "./SharedRules";
import { zh } from "../../i18n/zh";

const invoke = vi.hoisted(() => vi.fn());
const pickFolder = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: pickFolder }));
vi.mock("../../workspaces", () => ({ useWorkspaces: () => [] }));

afterEach(() => {
  cleanup();
  invoke.mockReset();
  pickFolder.mockReset();
});

it("重新选择同一个 Windows 文件夹时沿用已有规则和草稿", async () => {
  const previous = { global: "global", projects: { "C:\\Work\\Demo": "saved" } };
  invoke.mockResolvedValueOnce(previous).mockResolvedValueOnce(undefined);
  pickFolder.mockResolvedValue("c:/work/demo/");
  render(<SharedRules />);
  const editor = await screen.findByDisplayValue("global");
  const scope = screen.getByRole("button", { name: zh.settings.sharedRules.scope });
  fireEvent.click(scope);
  fireEvent.click(screen.getByRole("option", { name: zh.settings.sharedRules.pick }));
  await screen.findByDisplayValue("saved");
  fireEvent.change(editor, { target: { value: "new" } });
  fireEvent.click(screen.getByRole("button", { name: zh.settings.sharedRules.save }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("shared_rules_save", {
    previous, next: { global: "global", projects: { "C:\\Work\\Demo": "new" } },
  }));
});

it("删除再输回项目规则不误报修改，保存失败仍保留各范围草稿", async () => {
  const previous = { global: "global", projects: { "/one": "first", "/two": "second" } };
  invoke.mockResolvedValueOnce(previous).mockRejectedValueOnce("rules/conflict");
  render(<SharedRules />);
  const editor = await screen.findByDisplayValue("global");
  const scope = screen.getByRole("button", { name: zh.settings.sharedRules.scope });
  const save = screen.getByRole("button", { name: zh.settings.sharedRules.save });
  fireEvent.click(scope);
  fireEvent.click(screen.getByRole("option", { name: "one" }));
  fireEvent.change(editor, { target: { value: "" } });
  fireEvent.change(editor, { target: { value: "first" } });
  expect(save.hasAttribute("disabled")).toBe(true);
  fireEvent.change(editor, { target: { value: "edited" } });
  fireEvent.click(save);
  await screen.findByRole("alert");
  expect(screen.getByDisplayValue("edited")).toBe(editor);
  fireEvent.click(scope);
  fireEvent.click(screen.getByRole("option", { name: "two" }));
  expect(screen.getByDisplayValue("second")).toBe(editor);
  fireEvent.click(scope);
  fireEvent.click(screen.getByRole("option", { name: "one" }));
  expect(screen.getByDisplayValue("edited")).toBe(editor);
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
