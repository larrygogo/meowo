import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { SharedMemory } from "./SharedMemory";
import { zh } from "../../i18n/zh";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

afterEach(() => {
  cleanup();
  invoke.mockReset();
});

it("展开后搜索、取消遗忘，再确认遗忘并刷新", async () => {
  invoke.mockResolvedValueOnce([{ id: 4, scope: "workspace:/app", last_session: 23, text: "Bun", session: 10, pending: false, expired: false }])
    .mockResolvedValueOnce(undefined).mockResolvedValueOnce([]);
  const { container } = render(<SharedMemory />);
  expect(container.querySelector("details")).toBeNull();

  const toggle = screen.getByRole("button", { name: new RegExp(zh.settings.sharedMemory.title) });
  fireEvent.click(toggle);
  await screen.findByText("Bun");
  expect(screen.getByText("工作区 · app")).toBeTruthy();
  expect(screen.getByText("最近召回会话 #23")).toBeTruthy();

  const search = screen.getByRole("searchbox");
  fireEvent.change(search, { target: { value: "npm" } });
  expect(screen.queryByText("Bun")).toBeNull();
  fireEvent.change(search, { target: { value: "/app" } });

  fireEvent.click(screen.getByRole("button", { name: zh.settings.sharedMemory.forget }));
  fireEvent.click(screen.getByRole("button", { name: zh.settings.sharedMemory.cancel }));
  expect(invoke).toHaveBeenCalledTimes(1);

  fireEvent.click(screen.getByRole("button", { name: zh.settings.sharedMemory.forget }));
  fireEvent.click(screen.getByRole("button", { name: zh.settings.sharedMemory.confirm }));
  await waitFor(() => expect(screen.queryByText("Bun")).toBeNull());
  expect(invoke).toHaveBeenCalledWith("shared_memory_forget", { id: 4 });
});

it("编辑并确认保存单条记忆", async () => {
  invoke.mockResolvedValueOnce([{ id: 7, scope: "", text: "用 pnpm", session: 2, pending: true, expired: false }])
    .mockResolvedValueOnce(undefined)
    .mockResolvedValueOnce([{ id: 7, scope: "", text: "用 bun", session: 2, pending: false, expired: false }]);
  render(<SharedMemory />);
  fireEvent.click(screen.getByRole("button", { name: new RegExp(zh.settings.sharedMemory.title) }));
  await screen.findByText("用 pnpm");

  fireEvent.click(screen.getByRole("button", { name: zh.settings.sharedMemory.review }));
  const input = screen.getByRole("textbox", { name: zh.settings.sharedMemory.edit });
  fireEvent.change(input, { target: { value: "用 bun" } });
  fireEvent.click(screen.getByRole("button", { name: zh.settings.sharedMemory.approve }));

  await waitFor(() => expect(invoke).toHaveBeenCalledWith("shared_memory_approve", { id: 7, text: "用 bun" }));
  await screen.findByText("用 bun");
});
