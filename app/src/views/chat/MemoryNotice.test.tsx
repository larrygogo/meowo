import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryNotice } from "./MemoryNotice";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

afterEach(() => { cleanup(); invoke.mockReset(); });

it("在召回面板直接纠正和遗忘，不触碰其他会话", async () => {
  invoke.mockImplementation(async cmd => cmd === "recalled_memories" ? [[2, "发布用 npm", "", 1, ""], [3, "旧约定", "", 1, "C:\\\\workspace\\\\demo"]] : 0);
  render(<MemoryNotice sessionId={22} />);
  fireEvent.click(await screen.findByRole("button", { name: /已召回记忆/ }));
  fireEvent.click(screen.getAllByRole("button", { name: "编辑" })[0]);
  fireEvent.change(screen.getByRole("textbox", { name: "编辑" }), { target: { value: "发布用 Bun" } });
  fireEvent.click(screen.getByRole("button", { name: "确认保存" }));
  await screen.findByText("发布用 Bun");
  fireEvent.click(screen.getAllByRole("button", { name: "遗忘" })[1]);
  expect(screen.getByText("旧约定")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "确认遗忘" }));
  await waitFor(() => expect(screen.queryByText("旧约定")).toBeNull());
  expect(invoke).toHaveBeenCalledWith("edit_recalled_memory", { id: 2, session: 22, version: 1, text: "发布用 Bun" });
  expect(invoke).toHaveBeenCalledWith("edit_recalled_memory", { id: 3, session: 22, version: 1, text: null });
});
