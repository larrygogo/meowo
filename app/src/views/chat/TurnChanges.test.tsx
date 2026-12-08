import { afterEach, describe, expect, it } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { ChatItem } from "../../api";
import { collectFileChanges, TurnChanges } from "./TurnChanges";
import { zh } from "../../i18n/zh";
import { RevealChangeContext } from "./panelReveal";

afterEach(cleanup);

function edit(id: string, path: string, oldText: string, newText: string): ChatItem {
  return { type: "tool_use", id, timestamp: null, name: "Edit", kind: "edit", summary: path, detail: { kind: "edit", path, old: oldText, new: newText, replace_all: false, truncated: false } };
}

function done(id: string, isError = false): ChatItem {
  return { type: "tool_result", id: `r-${id}`, timestamp: null, tool_use_id: id, text: "ok", is_error: isError };
}

describe("TurnChanges", () => {
  it("同一文件多次编辑合并累加，失败的编辑不计，路径相对 cwd", () => {
    const items: ChatItem[] = [
      edit("e1", "C:/repo/src/a.ts", "x", "x\ny"), done("e1"),
      edit("e2", "C:\\repo\\src\\a.ts", "p\nq", "p"), done("e2"),
      edit("e3", "C:/repo/b.ts", "1", "2"), done("e3", true),
    ];
    expect(collectFileChanges(items, "C:/repo")).toMatchObject([{ path: "src/a.ts", added: 1, removed: 1 }]);
    expect(collectFileChanges(items, "C:/repo")[0].details.map((detail) => detail.id)).toEqual(["e1", "e2"]);
  });

  it("超过 4 个文件时先列 4 个，点「再显示 N 个」看全部", () => {
    const names = Array.from({ length: 6 }, (_, index) => `f${index}`);
    const items: ChatItem[] = names.flatMap((name) => [edit(name, `src/${name}.ts`, "", "1"), done(name)]);
    render(<TurnChanges items={items} />);
    expect(screen.getByText(zh.chat.turnChangedFiles(6))).toBeTruthy();
    expect(document.querySelectorAll(".chat-turn-changes-row")).toHaveLength(4);
    fireEvent.click(screen.getByText(zh.chat.turnChangedMore(2)));
    expect(document.querySelectorAll(".chat-turn-changes-row")).toHaveLength(6);
    expect(screen.queryByText(zh.chat.turnChangedMore(2))).toBeNull();
  });

  it("回复进行中重排时，展开着的文件掉出前 4 个仍列出并保持展开", () => {
    const names = ["a", "b", "c", "d", "e"];
    const base: ChatItem[] = names.flatMap((name, index) => [edit(name, `src/${name}.ts`, "", Array(10 - index).fill("x").join("\n")), done(name)]);
    const { rerender } = render(<TurnChanges items={base} />);
    fireEvent.click(screen.getByRole("button", { name: /src\/d.ts/ }));
    expect(screen.getByRole("region", { name: "src/d.ts" })).toBeTruthy();
    // 又大改了 e，d 被挤到第 5 位。
    rerender(<TurnChanges items={[...base, edit("e2", "src/e.ts", "", Array(20).fill("y").join("\n")), done("e2")]} />);
    expect(screen.getByRole("region", { name: "src/d.ts" })).toBeTruthy();
    expect(document.querySelectorAll(".chat-turn-changes-row")).toHaveLength(5);
    expect(screen.queryByText(zh.chat.turnChangedMore(1))).toBeNull();
    // 收起后回到只列前 4 个。
    fireEvent.click(screen.getByRole("button", { name: /src\/d.ts/ }));
    expect(document.querySelectorAll(".chat-turn-changes-row")).toHaveLength(4);
    expect(screen.getByText(zh.chat.turnChangedMore(1))).toBeTruthy();
  });

  it("标题写文件数和总增删；行内是文件名、目录、增删和类型，删掉的写「已删除」；按修改量降序排", () => {
    const patch: ChatItem = { type: "tool_use", id: "p", timestamp: null, name: "apply_patch", kind: "edit", summary: "2 files", detail: { kind: "patch", files: [
      { path: "docs/README.md", op: "update", hunks: [{ old_start: 1, new_start: 1, lines: ["-a", "+b", "+c"] }], added: 2, removed: 1, truncated: false },
      { path: "src/old.ts", op: "delete", hunks: [], added: 0, removed: 20, truncated: false },
    ] } };
    render(<TurnChanges items={[patch, done("p"), edit("e", "src/views/Row.tsx", "x", "x\ny"), done("e")]} />);
    expect(document.querySelector(".chat-turn-changes-head")?.textContent).toBe(`${zh.chat.turnChangedFiles(3)}+3-21`);
    const rows = [...document.querySelectorAll(".chat-turn-changes-row")].map((row) => [
      row.querySelector(".chat-turn-changes-name")?.textContent, row.querySelector(".chat-turn-changes-dir")?.textContent, row.querySelector(".chat-turn-changes-meta")?.textContent]);
    expect(rows).toEqual([
      ["old.ts", "src/", `-20· ${zh.chat.turnChangeDeleted}`],
      ["README.md", "docs/", "+2-1· MD"],
      ["Row.tsx", "src/views/", "+1· TSX"],
    ]);
  });

  it("桌面（有右侧面板）：箭头展开 diff，点行到「更改」看这个文件；删掉的文件没处可看，整行只是展开", () => {
    const revealed: string[] = [];
    const patch: ChatItem = { type: "tool_use", id: "p", timestamp: null, name: "apply_patch", kind: "edit", summary: "1 file", detail: { kind: "patch", files: [
      { path: "C:/repo/src/gone.ts", op: "delete", hunks: [], added: 0, removed: 3, truncated: false },
    ] } };
    render(<RevealChangeContext.Provider value={(path) => revealed.push(path)}><TurnChanges items={[edit("a", "C:/repo/src/a.ts", "x", "y"), done("a"), patch, done("p")]} /></RevealChangeContext.Provider>);
    fireEvent.click(screen.getByRole("button", { name: `${zh.chat.revealInChanges} C:/repo/src/a.ts` }));
    expect(revealed).toEqual(["C:/repo/src/a.ts"]);
    expect(screen.queryByRole("region")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: zh.chat.turnShowDiff("C:/repo/src/a.ts") }));
    expect(screen.getByRole("region", { name: "C:/repo/src/a.ts" })).toBeTruthy();
    const gone = screen.getByRole("button", { name: zh.chat.turnShowDiff("C:/repo/src/gone.ts") });
    expect(gone.classList.contains("chat-turn-changes-row")).toBe(true);
    fireEvent.click(gone);
    expect(revealed).toHaveLength(1);
  });

  it("文件行展开本回合每次修改的 diff，不加说明和「第几次」标题；收起后卸载详情", () => {
    render(<TurnChanges items={[edit("a", "src/a.ts", "before", "after"), done("a"), edit("b", "src/a.ts", "after", "final"), done("b")]} />);
    const row = screen.getByRole("button", { name: /src\/a.ts/ });
    expect(row.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(row);
    expect(screen.getByRole("region", { name: "src/a.ts" })).toBeTruthy();
    expect(document.querySelectorAll(".chat-edit-card-code")).toHaveLength(2);
    fireEvent.click(row);
    expect(screen.queryByRole("region")).toBeNull();
  });

  it("写入内容和截断状态可查看，未返回的调用不冒充已确认", () => {
    render(<TurnChanges items={[{ type: "tool_use", id: "w", timestamp: null, name: "Write", kind: "write", summary: "new.txt", detail: { kind: "write", path: "new.txt", content: "hello detail", lines: 1, truncated: true } }]} />);
    fireEvent.click(screen.getByRole("button", { name: /new.txt/ }));
    expect(screen.getByText("hello detail")).toBeTruthy();
    expect(screen.getByText(zh.chat.toolTruncated)).toBeTruthy();
    expect(screen.getByText(zh.chat.turnChangePending)).toBeTruthy();
  });

  it("多文件补丁按文件展开，缺详情和截断不伪造正文", () => {
    const patch: ChatItem = { type: "tool_use", id: "patch", timestamp: null, name: "apply_patch", kind: "edit", summary: "2 files", detail: { kind: "patch", files: [
      { path: "old.ts", move_to: "moved.ts", op: "update", hunks: [{ old_start: 10, new_start: 10, lines: ["-old", "+new"] }], added: 1, removed: 1, truncated: true },
      { path: "deleted.ts", op: "delete", hunks: [], added: 0, removed: 20, truncated: false },
    ] } };
    render(<TurnChanges items={[patch, done("patch")]} />);
    fireEvent.click(screen.getByRole("button", { name: /moved.ts/ }));
    expect(screen.getByRole("region", { name: "moved.ts" })).toBeTruthy();
    expect(screen.getByText(zh.chat.toolTruncated)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /deleted.ts/ }));
    // 每行各自展开（不是手风琴）：点开第二个，第一个还开着。
    expect(screen.getByRole("region", { name: "moved.ts" })).toBeTruthy();
    expect(screen.getByText(zh.chat.turnChangeMissing)).toBeTruthy();
    expect(screen.queryByText(zh.chat.turnChangePending)).toBeNull();
  });

  it("优先展示回执中的实际 diff，打断调用不纳入文件汇总", () => {
    const result = { ...done("a"), patch: [{ old_start: 42, new_start: 42, lines: ["-actual before", "+actual after"] }] } as ChatItem;
    const changes = collectFileChanges([edit("a", "a.ts", "requested before", "requested after"), result,
      edit("b", "b.ts", "x", "y"), { ...done("b"), interrupted: true } as ChatItem], null);
    expect(changes).toHaveLength(1);
    expect(changes[0].details[0].file.patch).toEqual([{ old_start: 42, new_start: 42, lines: ["-actual before", "+actual after"] }]);
  });

  it("没有改动文件时不渲染", () => {
    render(<TurnChanges items={[{ type: "tool_use", id: "t", timestamp: null, name: "Read", kind: "read", summary: "a.ts" }]} />);
    expect(document.querySelector(".chat-turn-changes")).toBeNull();
  });
});
