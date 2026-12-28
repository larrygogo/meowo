import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { awaitingInteractionSessions, delegationHistory, delegationTasks, type AgentDescriptor } from "../../api";
import type { Delegation } from "../../generated/contracts/Delegation";
import { useTauriEvent } from "../../hooks/useTauriEvent";
import { useVisibleInterval } from "../../hooks/useVisibleInterval";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { remoteUi } from "../../remoteMode";
import { groupTasks, type TaskGroups } from "./taskList";

type Change = Pick<Delegation, "parentId" | "childId">;

/** 任务条和右侧面板共用的一份。null 表示这个会话没有子任务。 */
export type SessionTasks = {
  sessionId: number;
  /** 当前会话就是某件任务的执行者，只有它自己那件。 */
  worker: boolean;
  /** 含已结束的，按编号排列。 */
  all: readonly Delegation[];
  groups: TaskGroups;
  /** 停在审批或提问上的会话。 */
  awaiting: ReadonlySet<number>;
  error: string;
  /** 切回会话后首轮请求尚未落地，避免把加载态闪现成空态「暂无执行者」。 */
  loading?: boolean;
  agents: AgentDescriptor[] | null;
  refresh: () => Promise<void>;
  onSelectSession: (sessionId: number) => void;
};

const NONE: readonly Delegation[] = [];
const NOBODY: ReadonlySet<number> = new Set();

/** 打开会话和宿主通知时各读一次。电脑上只有子会话在等人处理时才定时复查，因为答完提问没有通知。 */
export function useSessionTasks({ sessionId, enabled, agents, onSelectSession }: {
  sessionId: number;
  enabled: boolean;
  agents: AgentDescriptor[] | null;
  onSelectSession: (sessionId: number) => void;
}): SessionTasks | null {
  const { locale } = useT();
  const [read, setRead] = useState<{ sessionId: number; all: readonly Delegation[]; error: string; loaded: boolean }>({ sessionId, all: NONE, error: "", loaded: false });
  const [awaiting, setAwaiting] = useState(NOBODY);
  const all = enabled && read.sessionId === sessionId ? read.all : NONE;
  const error = read.sessionId === sessionId ? read.error : "";
  const loading = enabled && (read.sessionId !== sessionId || !read.loaded);
  const sequence = useRef(0);
  // 操作完成时用户可能已经换到别的会话。那次回读只属于原来的会话，不能盖掉眼前这份。
  const current = useRef(sessionId);
  current.current = sessionId;

  const refresh = useCallback(async () => {
    if (!enabled || current.current !== sessionId) return;
    const order = ++sequence.current;
    try {
      const [open, history] = await Promise.all([delegationTasks(sessionId), delegationHistory(sessionId)]);
      if (order !== sequence.current) return;
      const mine = open.some((task) => task.childId === sessionId) || history.some((task) => task.childId === sessionId);
      // 未结束的以核对过的那份为准。执行者的历史接口返回的是整个主会话，只留自己那件。
      const known = new Set(open.map((task) => task.taskId));
      const rest = history.filter((task) => !known.has(task.taskId) && (!mine || task.childId === sessionId));
      const all = [...open, ...rest].sort((a, b) => a.number - b.number);
      setRead((prev) => (prev.sessionId === sessionId && prev.loaded && !prev.error && JSON.stringify(prev.all) === JSON.stringify(all) ? prev : { sessionId, all, error: "", loaded: true }));
    } catch (e) {
      if (order !== sequence.current) return;
      const message = formatBackendError(e, locale);
      setRead((prev) => ({ sessionId, all: prev.sessionId === sessionId ? prev.all : NONE, error: message, loaded: true }));
    }
  }, [sessionId, enabled, locale]);
  // 换会话后，上一个会话还在路上的结果作废。
  useEffect(() => {
    const order = sequence;
    void refresh();
    return () => { order.current++; };
  }, [refresh]);

  const allRef = useRef(all);
  allRef.current = all;
  useTauriEvent<Change>("delegation-changed", ({ payload }) => {
    if (payload.parentId === sessionId || payload.childId === sessionId) void refresh();
  }, enabled);
  // 切回账号时主会话可能仍在忙。提示按当前账号刷新，不必等下一次任务进度。
  useTauriEvent<string>("active-profile-changed", ({ payload }) => {
    if (allRef.current.some((task) => task.provider === payload)) void refresh();
  }, enabled);

  const children = all.flatMap((task) => (task.childId !== null && task.childId !== sessionId ? [task.childId] : [])).join(",");
  const check = useCallback(async () => {
    if (!children) { setAwaiting(NOBODY); return; }
    const mine = new Set(children.split(",").map(Number));
    try {
      const ids = await awaitingInteractionSessions();
      const next = (Array.isArray(ids) ? ids : []).filter((id) => mine.has(id));
      setAwaiting((prev) => (prev.size === next.length && next.every((id) => prev.has(id)) ? prev : new Set(next)));
    } catch { /* 读不到就保留上次的结果，下一次通知再查 */ }
  }, [children]);
  useEffect(() => { void check(); }, [check]);
  const watch = !!children;
  useTauriEvent("pending-approval", () => void check(), watch);
  useTauriEvent("pending-approval-cleared", () => void check(), watch);
  useTauriEvent("interactive-question", () => void check(), watch);
  useVisibleInterval(() => { if (awaiting.size > 0 && !remoteUi()) void check(); }, 2500);
  // 手机收不到宿主通知，定时读。上一次还没回来就跳过，否则网络慢时每次都被下一次作废。
  const polling = useRef(false);
  useVisibleInterval(() => {
    if (!remoteUi() || !enabled || polling.current) return;
    polling.current = true;
    void Promise.all([refresh(), check()]).finally(() => { polling.current = false; });
  }, 4000);

  return useMemo(() => {
    if (all.length === 0) {
      if (!loading) return null;
      return {
        sessionId, all: NONE, awaiting: NOBODY, error: "", loading: true, agents, refresh, onSelectSession,
        worker: false, groups: groupTasks(NONE, NOBODY),
      };
    }
    return {
      sessionId, all, awaiting, error, loading: false, agents, refresh, onSelectSession,
      worker: all.some((task) => task.childId === sessionId),
      groups: groupTasks(all, awaiting),
    };
  }, [sessionId, all, awaiting, error, loading, agents, refresh, onSelectSession]);
}
