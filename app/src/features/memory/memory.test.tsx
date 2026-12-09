// 记忆徽标 + 弹层：条数、打开时重读（会话新写的记忆不重启就看得到）、缺失 / 孤立条目、没有记忆能力时不出入口。
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
import { invoke } from "@tauri-apps/api/core";
import type { MemoryEntryDto } from "../../generated/contracts/MemoryEntryDto";
import type { MemoryListDto } from "../../generated/contracts/MemoryListDto";
import { prepBody } from "./MemoryPopover";
import { useMemoryTitleItems } from "./titleBarItems";

const entry = (file: string, title: string, over: Partial<MemoryEntryDto> = {}): MemoryEntryDto => ({
  file, title, description: `${title} 的一句话`, kind: "feedback", indexed: true, missing: false, modifiedMs: Date.UTC(2026, 11, 9), ...over,
});
const listOf = (entries: MemoryEntryDto[]): MemoryListDto => ({ dir: "C:\\cfg\\projects\\p\\memory", exists: true, entries, truncated: false, disabled: false });

function Bar({ sessionId }: { sessionId: number }) {
  const items = useMemoryTitleItems({ sessionId });
  return <div className="chat-bar">{items.filter((i) => i.when).map((i) => <span key={i.id}>{i.render()}</span>)}</div>;
}

function mockBackend(lists: (MemoryListDto | null)[], bodies: Record<string, string> = {}) {
  let n = 0;
  vi.mocked(invoke).mockImplementation(async (cmd: string, args?: unknown) => {
    if (cmd === "session_memory") return lists[Math.min(n++, lists.length - 1)];
    if (cmd === "session_memory_entry") {
      const file = (args as { file: string }).file;
      return { file, text: bodies[file] ?? "", truncated: false };
    }
    return null;
  });
}

afterEach(() => { cleanup(); vi.mocked(invoke).mockReset(); });

describe("记忆徽标", () => {
  it("条数取自后端列表；打开时重读，会话里新写的那条直接出现", async () => {
    mockBackend([
      listOf([entry("a.md", "甲")]),
      listOf([entry("a.md", "甲"), entry("b.md", "乙")]),
    ]);
    render(<Bar sessionId={7} />);
    const chip = await screen.findByRole("button", { name: "这个会话使用 1 条记忆" });
    expect(vi.mocked(invoke)).toHaveBeenCalledWith("session_memory", { sessionId: 7 });
    await act(async () => { fireEvent.click(chip); });
    expect(await screen.findByText("乙")).toBeTruthy();
    expect(screen.getByRole("button", { name: "这个会话使用 2 条记忆" })).toBeTruthy();
  });

  it("后端返回 null（这家 Agent 没有记忆能力）时不出入口", async () => {
    mockBackend([null]);
    render(<Bar sessionId={7} />);
    await waitFor(() => expect(vi.mocked(invoke)).toHaveBeenCalled());
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("目录还没建：入口照样在，点开说还没有记忆并给出保存位置", async () => {
    mockBackend([{ ...listOf([]), exists: false }]);
    render(<Bar sessionId={8} />);
    const chip = await screen.findByRole("button", { name: "这个会话还没有记忆" });
    expect(chip.className).toContain("is-quiet");
    await act(async () => { fireEvent.click(chip); });
    expect(await screen.findByText("还没有记忆")).toBeTruthy();
    expect(screen.getByText("C:\\cfg\\projects\\p\\memory")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "在文件夹中显示" })).toBeNull();
  });

  it("自动记忆关了：入口说已关闭，弹层顶部提示，列表照样能看", async () => {
    const l = { ...listOf([entry("a.md", "甲")]), disabled: true };
    mockBackend([l, l]);
    render(<Bar sessionId={9} />);
    const chip = await screen.findByRole("button", { name: "这个会话关闭了自动记忆" });
    await act(async () => { fireEvent.click(chip); });
    expect(await screen.findByText("自动记忆已关闭，这个会话不会读写下面的记忆")).toBeTruthy();
    expect(screen.getByText("甲")).toBeTruthy();
  });

  it("新会话（还没有 id）不查", () => {
    mockBackend([listOf([entry("a.md", "甲")])]);
    render(<Bar sessionId={0} />);
    expect(vi.mocked(invoke)).not.toHaveBeenCalled();
  });

  it("索引指向的文件丢了：不计入条数、置灰不可点；孤立文件提示不在索引里；点一条看正文", async () => {
    const l = listOf([
      entry("a.md", "甲"),
      entry("gone.md", "丢了", { missing: true, modifiedMs: null }),
      entry("orphan.md", "孤儿", { indexed: false, description: null }),
    ]);
    mockBackend([l, l], { "a.md": "正文第一段，见 [[orphan]] 和 [[nowhere]]。" });
    render(<Bar sessionId={3} />);

    const chip = await screen.findByRole("button", { name: "这个会话使用 2 条记忆" });
    await act(async () => { fireEvent.click(chip); });
    const gone = (await screen.findByText("丢了")).closest("button")!;
    expect(gone.disabled).toBe(true);
    expect(gone.textContent).toContain("文件已不存在");
    expect(screen.getByText("孤儿").closest("button")!.textContent).toContain("不在索引里");
    await act(async () => { fireEvent.click(screen.getByText("甲")); });
    expect(await screen.findByText(/正文第一段/)).toBeTruthy();
    expect(vi.mocked(invoke)).toHaveBeenCalledWith("session_memory_entry", { sessionId: 3, file: "a.md" });
  });
});

describe("prepBody", () => {
  it("[[slug]] 换成那条记忆的标题，找不到留原名", () => {
    expect(prepBody("见 [[a]] 与 [[x]]", [entry("a.md", "甲")])).toBe("见 *甲* 与 *x*");
  });
});
