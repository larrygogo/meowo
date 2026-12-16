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
    .mockResolvedValueOnce(null).mockResolvedValueOnce(undefined).mockResolvedValueOnce([]);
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
  expect(invoke).toHaveBeenCalledTimes(2);

  fireEvent.click(screen.getByRole("button", { name: zh.settings.sharedMemory.forget }));
  fireEvent.click(screen.getByRole("button", { name: zh.settings.sharedMemory.confirm }));
  await waitFor(() => expect(screen.queryByText("Bun")).toBeNull());
  expect(invoke).toHaveBeenCalledWith("shared_memory_forget", { id: 4 });
});

it("编辑并确认保存单条记忆", async () => {
  invoke.mockResolvedValueOnce([{ id: 7, scope: "", text: "用 pnpm", session: 2, pending: true, expired: false }])
    .mockResolvedValueOnce(null).mockResolvedValueOnce(undefined)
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

it("暂停自动整理后保留工作区选择", async () => {
  const spaces = [{ name: "Demo", hub: "A", enabled: true }];
  invoke.mockImplementation(async (cmd, args) => cmd === "memory_automation"
    ? { manual: args?.manual ?? false, enabled: args?.enabled ?? true, spaces, used: 0, limit: 12 } : []);
  render(<SharedMemory />);
  fireEvent.click(screen.getByRole("button", { name: new RegExp(zh.settings.sharedMemory.title) }));
  const master = await screen.findByRole("switch", { name: "自动整理记忆" });
  const manual = screen.getByRole("switch", { name: "手动确认记忆" });
  expect(manual.getAttribute("aria-checked")).toBe("false");
  fireEvent.click(manual);
  await waitFor(() => expect(manual.getAttribute("aria-checked")).toBe("true"));
  fireEvent.click(master);
  await waitFor(() => expect(master.getAttribute("aria-checked")).toBe("false"));
  const space = screen.getByRole("switch", { name: "Demo" });
  expect(space.getAttribute("aria-checked")).toBe("true");
  expect(space.hasAttribute("disabled")).toBe(true);
});
