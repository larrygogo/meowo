import { act, renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { useReviewComments } from "./useReviewComments";

const comment = { path: "src/a.ts", line: 3, side: "new" as const, code: "const a = b;", text: "这里漏了空值" };

describe("useReviewComments", () => {
  it("按会话分开攒；dir 缺省记会话目录，给了就记仓库根；清空后能撤销", () => {
    const { result, rerender } = renderHook(({ id, cwd }) => useReviewComments(id, cwd), { initialProps: { id: 1, cwd: "C:/repo" as string | null } });
    act(() => result.current.add(comment));
    act(() => result.current.add(comment, "C:/repo-wt"));
    expect(result.current.list.map((c) => c.dir)).toEqual(["C:/repo", "C:/repo-wt"]);
    rerender({ id: 2, cwd: "C:/other" });
    expect(result.current.list).toEqual([]);
    rerender({ id: 1, cwd: "C:/repo" });
    const saved = result.current.list;
    expect(saved).toHaveLength(2);
    act(() => result.current.clear());
    expect(result.current.list).toEqual([]);
    act(() => result.current.restore(saved));
    expect(result.current.list).toBe(saved);
    act(() => result.current.remove(saved[0].id));
    expect(result.current.list.map((c) => c.dir)).toEqual(["C:/repo-wt"]);
  });

  it("目录已删（cwd 为 null）且没给仓库根时不记", () => {
    const { result } = renderHook(() => useReviewComments(1, null));
    act(() => result.current.add(comment));
    expect(result.current.list).toEqual([]);
  });
});
