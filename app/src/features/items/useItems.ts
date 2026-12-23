import { useCallback, useEffect, useMemo, useState } from "react";
import { itemList, liveSessionTone, type ItemDto, type LiveSession, type SessionTone } from "../../api";
import { useBoardRefresh } from "../../hooks/useBoardRefresh";
import { pathKey } from "../../paths";

const TONE_PRIORITY: Record<SessionTone, number> = {
  pending: 5,
  error: 4,
  waiting: 3,
  running: 2,
  background: 1,
  offline: 0,
  ended: 0,
};

/**
 * 派生事项的实时状态（单点复用 activity.ts 的 liveSessionTone，不另起炉灶）：
 * - 未关联任何会话 → null（前端显示为轻量的未开始态）
 * - 关联了主线/子会话 → 取所有关联会话中最强的召唤态，与侧栏会话行严格一致。
 */
export function deriveItemStatus(
  item: ItemDto,
  sessionMap: ReadonlyMap<number, LiveSession>,
  approvalAwaitingIds: ReadonlySet<number>,
): { tone: SessionTone | null; awaitingApproval: boolean; mainSessionId: number | null; childSessionIds: number[] } {
  const mainLink = item.sessions.find((s) => s.role === "main") ?? item.sessions[0] ?? null;
  const mainSessionId = mainLink?.sessionId ?? null;
  const childSessionIds = item.sessions
    .filter((s) => s.sessionId !== mainSessionId)
    .map((s) => s.sessionId);

  let awaitingApproval = false;
  let bestTone: SessionTone | null = null;
  for (const link of item.sessions) {
    if (approvalAwaitingIds.has(link.sessionId)) awaitingApproval = true;
    const session = sessionMap.get(link.sessionId);
    if (!session) continue;
    const tone = liveSessionTone(session);
    if (!bestTone || TONE_PRIORITY[tone] > TONE_PRIORITY[bestTone]) {
      bestTone = tone;
    }
  }
  return { tone: bestTone, awaitingApproval, mainSessionId, childSessionIds };
}

export type ItemsStoreState = {
  items: readonly ItemDto[];
  loading: boolean;
  refresh: () => void;
  /** 按工作区 pathKey 分组的事项列表。 */
  byWorkspace: ReadonlyMap<string, readonly ItemDto[]>;
  /** 按 sessionId 反查其归属事项与角色（用于主线/子会话导航、进展面板）。 */
  bySessionId: ReadonlyMap<number, { item: ItemDto; role: string; mainSessionId: number | null }>;
  /** 按 itemId 索引。 */
  byId: ReadonlyMap<number, ItemDto>;
  /** 已挂载为主线子会话的 sessionId 集合：侧栏里嵌套显示在主线下，不再在顶层重复平铺。 */
  nestedChildSessionIds: ReadonlySet<number>;
};

/**
 * 订阅全量事项列表，随 board-changed / 远程轮询自动刷新。
 */
export function useItems(): ItemsStoreState {
  const [items, setItems] = useState<ItemDto[]>([]);
  const [loading, setLoading] = useState(true);

  const load = useCallback(() => {
    itemList(null, true)
      .then((list) => {
        setItems(Array.isArray(list) ? list : []);
      })
      .catch(() => {})
      .finally(() => setLoading(false));
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  const refresh = useBoardRefresh(load);

  const derived = useMemo(() => {
    const byWorkspace = new Map<string, ItemDto[]>();
    const bySessionId = new Map<number, { item: ItemDto; role: string; mainSessionId: number | null }>();
    const byId = new Map<number, ItemDto>();
    const nestedChildSessionIds = new Set<number>();

    for (const item of items) {
      byId.set(item.id, item);
      const key = pathKey(item.workspaceCwd);
      const bucket = byWorkspace.get(key) ?? [];
      bucket.push(item);
      byWorkspace.set(key, bucket);

      const mainLink = item.sessions.find((s) => s.role === "main") ?? item.sessions[0] ?? null;
      const mainSessionId = mainLink?.sessionId ?? null;
      for (const link of item.sessions) {
        bySessionId.set(link.sessionId, { item, role: link.role, mainSessionId });
        if (mainSessionId !== null && link.sessionId !== mainSessionId) {
          nestedChildSessionIds.add(link.sessionId);
        }
      }
    }
    return { byWorkspace, bySessionId, byId, nestedChildSessionIds };
  }, [items]);

  return {
    items,
    loading,
    refresh,
    ...derived,
  };
}
