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

  fireEvent.click(screen.getByRole("button", { name: zh.settings.sharedMemory.edit }));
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

it("通过别名找到当前版本并查看历史", async () => {
  invoke.mockImplementation(async cmd => cmd === "memory_automation" ? null : [
    { id: 2, text: "关闭中继", scope: "P", session: 1, version: 2, keywords: "转发服务", previous: 1 },
    { id: 1, text: "开启中继", scope: "P", session: 1, archived: true },
  ]);
  render(<SharedMemory />);
  fireEvent.click(screen.getByRole("button", { name: /公共记忆/ }));
  await screen.findByText("关闭中继");
  fireEvent.change(screen.getByRole("searchbox"), { target: { value: "转发服务" } });
  expect(screen.getByText("关闭中继")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: /历史版本.*v2/ }));
  expect(screen.getByText("开启中继")).toBeTruthy();
});

it("只批量确认当前搜索中没有冲突的候选，切换筛选时清空选择", async () => {
  const pending = [
    { id: 1, scope: "P", text: "使用 Bun", pending: true, version: 1 },
    { id: 2, scope: "P", text: "使用 pnpm", pending: true, version: 1, conflict: true },
    { id: 3, scope: "Q", text: "切换配色", pending: true, version: 1 },
  ];
  invoke.mockResolvedValueOnce([]).mockResolvedValueOnce([]);
  render(<SharedMemory pendingItems={pending.map(item => ({ ...item, session: 8, expired: false }))} />);
  fireEvent.click(screen.getByRole("button", { name: "批量管理" }));
  const search = screen.getByRole("searchbox");
  fireEvent.click(screen.getByRole("button", { name: "全选当前结果" }));
  fireEvent.change(search, { target: { value: "使用" } });
  expect(screen.queryByText("已选 3 条")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "全选当前结果" }));
  expect(screen.getByText("已选 2 条")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "确认 1 条" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("shared_memory_batch", {
    action: "approve", entries: [{ id: 1, version: 1 }]
  }));
});

it("可直接确认，输入法选词时不提交，编辑期间仍能取消", async () => {
  const item = { id: 8, scope: "P", text: "用中文", session: 2, pending: true, expired: false };
  invoke.mockResolvedValueOnce(null).mockResolvedValueOnce([]);
  render(<SharedMemory pendingItems={[item]} />);
  fireEvent.click(screen.getByRole("button", { name: "编辑" }));
  const field = screen.getByRole("textbox", { name: "编辑" });
  fireEvent.keyDown(field, { key: "Enter", isComposing: true });
  expect(invoke).not.toHaveBeenCalled();
  fireEvent.keyDown(field, { key: "Escape" });
  fireEvent.click(screen.getByRole("button", { name: "确认" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("shared_memory_approve", { id: 8, text: "用中文" }));
});

it("整理建议显示对照内容，保留原文无需进入编辑", async () => {
  const suggestion = { id: 8, scope: "P", text: "中继按需启用", session: 2, pending: false, expired: false,
    version: 1, suggestion: "outdated", reference: 9 };
  const current = { id: 9, scope: "P", text: "停止使用中继", session: 3, pending: false, expired: false };
  invoke.mockResolvedValueOnce(null).mockResolvedValueOnce([current]);
  render(<SharedMemory pendingItems={[suggestion, current]} />);
  expect(screen.getByText("停止使用中继")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "保留" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("shared_memory_batch", {
    action: "keep", entries: [{ id: 8, version: 1 }]
  }));
});
