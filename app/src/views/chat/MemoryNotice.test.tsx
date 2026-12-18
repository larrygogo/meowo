import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { MemoryNotice } from "./MemoryNotice";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

afterEach(() => { cleanup(); invoke.mockReset(); });

async function openMemories() {
  invoke.mockImplementation(async cmd => cmd === "recalled_memories" ? [
    [2, "发布用 npm", "", 1, ""],
    [3, "旧约定", "", 1, "C:\\workspace\\demo"],
    [4, "统一图标", "", 2, "workspace:/projects/design"],
  ] : 2);
  render(<MemoryNotice sessionId={22} />);
  fireEvent.click(await screen.findByRole("button", { name: /本次会话参考的记忆/ }));
  return screen.getAllByRole("listitem").map(item => within(item));
}

it("说明评价会保留记忆，改选评价时只更新标记", async () => {
  const [, repo] = await openMemories();
  expect(screen.getByText(/评价后，记忆仍会留在列表中/)).toBeTruthy();
  const feedback = within(repo.getByRole("group", { name: "评价这条记忆" }));
  for (const [name, reaction] of [["有帮助", "helpful"], ["相关性低", "irrelevant"], ["可能已过时", "outdated"]]) {
    fireEvent.click(feedback.getByRole("button", { name }));
    await feedback.findByRole("button", { name, pressed: true });
    expect(feedback.getAllByRole("button", { pressed: true })).toHaveLength(1);
    expect(invoke).toHaveBeenCalledWith("memory_reaction", { session: 22, id: 3, reaction });
  }
  expect(repo.getByText("旧约定")).toBeTruthy();
  expect(repo.getByText("仓库 · demo")).toBeTruthy();
  expect(invoke).not.toHaveBeenCalledWith("edit_recalled_memory", expect.anything());
});

it.each([
  [0, "所有工作区的会话"],
  [1, "「demo」仓库的所有会话"],
  [2, "「design」工作区的所有会话"],
] as const)("第 %i 条记忆在编辑和删除前说明范围，取消时保留内容", async (index, scope) => {
  const row = (await openMemories())[index];
  fireEvent.click(row.getByRole("button", { name: "编辑记忆" }));
  expect(row.getByText(/保存后/).textContent).toContain(scope);
  fireEvent.click(row.getByRole("button", { name: "取消" }));
  fireEvent.click(row.getByRole("button", { name: "删除这条记忆" }));
  const warning = row.getByText(/无法撤销/);
  expect(warning.textContent).toContain(scope);
  expect(warning.textContent).toContain("已有聊天记录会保留");
  const cancel = row.getByRole("button", { name: "取消" });
  expect(document.activeElement).toBe(cancel);
  fireEvent.click(cancel);
  expect(row.queryByRole("button", { name: "确认删除" })).toBeNull();
  expect(invoke).not.toHaveBeenCalledWith("edit_recalled_memory", expect.anything());
});

it("保存编辑后保留归属，确认删除才移除对应记忆", async () => {
  const [global, repo] = await openMemories();
  fireEvent.click(global.getByRole("button", { name: "编辑记忆" }));
  fireEvent.change(global.getByRole("textbox", { name: "编辑记忆" }), { target: { value: "发布用 Bun" } });
  fireEvent.click(global.getByRole("button", { name: "确认保存" }));
  await global.findByText("发布用 Bun");
  expect(global.getByText("全局")).toBeTruthy();
  fireEvent.click(repo.getByRole("button", { name: "删除这条记忆" }));
  expect(repo.getByText("旧约定")).toBeTruthy();
  fireEvent.click(repo.getByRole("button", { name: "确认删除" }));
  await waitFor(() => expect(screen.queryByText("旧约定")).toBeNull());
  expect(invoke).toHaveBeenCalledWith("edit_recalled_memory", { id: 2, session: 22, version: 1, text: "发布用 Bun" });
  expect(invoke).toHaveBeenCalledWith("edit_recalled_memory", { id: 3, session: 22, version: 1, text: null });
});
