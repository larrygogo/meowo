import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { zh } from "../../i18n/zh";
import { SharedMemory } from "./SharedMemory";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

afterEach(cleanup);
beforeEach(() => {
  invoke.mockReset();
});

describe("SharedMemory", () => {
  it("搜索后取消遗忘，再确认遗忘并刷新，同时支持按「全局」搜索", async () => {
    invoke
      .mockResolvedValueOnce({
        items: [
          { id: 4, scope: "/app", text: "Bun", session: 10, pending: false, expired: false },
          { id: 5, scope: "", text: "中文回复", session: 11, pending: false, expired: false },
        ],
        warning: null,
      })
      .mockResolvedValueOnce(undefined)
      .mockResolvedValueOnce({ items: [], warning: null });
    const { container } = render(<SharedMemory />);
    fireEvent.click(container.querySelector("summary")!);
    await screen.findByText("Bun");
    const search = screen.getByRole("searchbox");
    fireEvent.change(search, { target: { value: zh.settings.sharedMemory.global } });
    expect(screen.getByText("中文回复")).toBeTruthy();
    expect(screen.queryByText("Bun")).toBeNull();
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

  it("warning 非空时仍正常展示已有列表并提示保存失败", async () => {
    invoke.mockResolvedValueOnce({
      items: [{ id: 7, scope: "/app", text: "保持列表可见", session: 12, pending: false, expired: false }],
      warning: "memory/capture",
    });
    render(<SharedMemory expandAll />);
    await screen.findByText("保持列表可见");
    expect(screen.getByRole("alert").textContent).toContain("有记忆未能保存");
  });
});
