import { useCallback, useState } from "react";
import type { ReviewComment } from "../../views/chat/diffComments";

const NO_COMMENTS: readonly ReviewComment[] = [];

export type ReviewComments = {
  /** 当前会话攒着的行评论（全部仓库）。 */
  list: readonly ReviewComment[];
  /** dir 缺省记在会话目录下。 */
  add: (comment: Omit<ReviewComment, "id" | "dir">, dir?: string) => void;
  remove: (id: string) => void;
  /** 插入输入框之后清空。 */
  clear: () => void;
  /** 撤销清空：放回原来那一份。 */
  restore: (list: readonly ReviewComment[]) => void;
};

/**
 * 改动面板里写的行评论，按会话分开攒着：切去别的会话再回来还在，点「插入输入框」
 * 才拼成一段文字交给用户自己发（发之前还能再改几句）。
 */
export function useReviewComments(sessionId: number, cwd: string | null): ReviewComments {
  const [bySession, setBySession] = useState<ReadonlyMap<number, readonly ReviewComment[]>>(new Map());
  const list = bySession.get(sessionId) ?? NO_COMMENTS;
  const update = useCallback((change: (list: readonly ReviewComment[]) => readonly ReviewComment[]) => {
    setBySession((prev) => {
      const next = new Map(prev);
      const updated = change(prev.get(sessionId) ?? NO_COMMENTS);
      if (updated.length > 0) next.set(sessionId, updated);
      else next.delete(sessionId);
      return next;
    });
  }, [sessionId]);
  // dir：评论所在仓库的根（多仓库「更改」里别的仓库 / worktree 的评论记在它自己下面，插入输入框时
  // formatReviewComments 才会拼成绝对路径；记成会话目录的话 agent 会去会话目录下找这个相对路径）。
  const add = useCallback((comment: Omit<ReviewComment, "id" | "dir">, dir?: string) => {
    const at = dir ?? cwd;
    if (!at) return;
    const id = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
    update((current) => [...current, { ...comment, id, dir: at }]);
  }, [cwd, update]);
  const remove = useCallback((id: string) => {
    update((current) => current.filter((comment) => comment.id !== id));
  }, [update]);
  const clear = useCallback(() => update(() => []), [update]);
  const restore = useCallback((saved: readonly ReviewComment[]) => update(() => saved), [update]);
  return { list, add, remove, clear, restore };
}
