import { expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { SharedMemory } from "./SharedMemory";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

it("搜索后取消遗忘，再确认遗忘并刷新", async () => {
  invoke.mockResolvedValueOnce([{ id: 4, scope: "/app", text: "Bun", session: 10 }])
    .mockResolvedValueOnce(undefined).mockResolvedValueOnce([]);
  const { container } = render(<SharedMemory />);
  fireEvent.click(container.querySelector("summary")!);
  await screen.findByText("Bun");
  const search = screen.getByRole("searchbox");
  fireEvent.change(search, { target: { value: "npm" } });
  expect(screen.queryByText("Bun")).toBeNull();
  fireEvent.change(search, { target: { value: "/app" } });
  fireEvent.click(screen.getAllByRole("button")[1]!);
  fireEvent.click(screen.getAllByRole("button")[1]!);
  expect(invoke).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getAllByRole("button")[1]!);
  fireEvent.click(screen.getAllByRole("button")[2]!);
  await waitFor(() => expect(screen.queryByText("Bun")).toBeNull());
  expect(invoke).toHaveBeenCalledWith("shared_memory_forget", { id: 4 });
});
