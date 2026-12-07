// 发出的消息与排队：回显 / 插话回执（chat/outgoingPrompts）、宿主持久队列（chat/usePromptQueue）、投递在途、
// 停止时扣下的排队，以及从它们派生的几份视图（排队栈、回显气泡状态）。原样搬自 ChatWindow 同一位置，
// 时间线（回显上屏）、发送管线、排队区渲染都读它。
import { useMemo, useState } from "react";
import { echoItemId, useOutgoingPrompts } from "../../views/chat/outgoingPrompts";
import { usePromptQueue } from "../../views/chat/usePromptQueue";

export type OutgoingQueue = ReturnType<typeof useOutgoingQueue>;

export function useOutgoingQueue(sessionId: number) {
  // 发出的消息（空闲态回显 + 运行中插话回执）：生命周期与对账在 chat/outgoingPrompts，
  // 按会话分仓。这里只读视图、在发送成功时登记、在证据变化时触发对账。
  const outgoing = useOutgoingPrompts(sessionId);
  const { items: persistedQueue, refresh: refreshPromptQueue, upsert: upsertPromptQueue } = usePromptQueue(sessionId);
  const [queueBusy, setQueueBusy] = useState(false);
  // 对话会话里用户按了停止：排着的消息不自动接着发（Agent 被叫停却又开始干活，redteam-4 N6）。
  // 宿主在停止时把它们改成 paused 存进库里（换窗口、切会话、手机页都认得，redteam-5 N10），
  // 留在排队卡片上，用户再发一句或点「现在交给 Agent」才放回等待。
  // 不限对话会话：扣下的跟着会话 id 走，以后同一会话转到终端也不能让后面的插队（redteam-6 N14）。
  const queueHeldByStop = persistedQueue.some((item) => item.state === "paused");
  const queuedInterjections = useMemo(() => outgoing.filter((prompt) => prompt.kind === "queued"), [outgoing]);
  const pendingEchoes = useMemo(() => outgoing.filter((prompt) => prompt.kind === "echo"), [outgoing]);
  const queuedPending = queuedInterjections.filter((prompt) => prompt.phase === "pending" || prompt.phase === "accepted").length
    + persistedQueue.filter((prompt) => prompt.state === "held" || prompt.state === "paused").length;
  const persistedQueueShown = useMemo(() => persistedQueue.filter((queued) =>
    !outgoing.some((prompt) => prompt.queueId === queued.id)), [persistedQueue, outgoing]);
  // 排队区只放还没进对话的：已插入的那条此刻已经以「回合中插入」的气泡出现在对话里，
  // 回执再挂一份就是同一句话显示两遍（用户实拍）。已插入的状态仍由运行条那句交代。
  const queuedShown = useMemo(() => queuedInterjections.filter((prompt) => prompt.phase !== "inserted"), [queuedInterjections]);
  // 回显气泡的状态（未确认要在气泡上照实标出来），经 context 交给 Message。
  const echoPhases = useMemo(
    () => new Map(pendingEchoes.map((echo) => [echoItemId(echo.id), echo.phase] as const)),
    [pendingEchoes],
  );
  return {
    outgoing, persistedQueue, refreshPromptQueue, upsertPromptQueue, queueBusy, setQueueBusy, queueHeldByStop,
    queuedInterjections, pendingEchoes, queuedPending, persistedQueueShown, queuedShown, echoPhases,
  };
}
