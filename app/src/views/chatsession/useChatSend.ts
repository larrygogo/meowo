// 对话会话的发送、排队与停止：消息经宿主发给 Agent（sendAcpPrompt；Claude stream-json、Codex app-server、
// ACP 三家同一个入口，后端按适配器分发）。回合在跑时先进宿主队列，回合结束按先后发出（宿主排队投递的
// 做法取自 Orca native-chat，MIT）；用户按了停止，排着的扣下不自动发（redteam-4 N6）。

import { useCallback, useEffect, useRef, useState } from "react";
import {
  cancelAcpTurn, promptQueueClaim, promptQueueEnqueue, promptQueueClaimBatch, promptQueueDispatchChat, promptQueueRelease, promptQueueRetry,
  reopenChatSession, sendAcpPrompt, type ChatHistory, type QueuedPromptDto,
} from "../../api";
import { formatBackendError } from "../../i18n/errors";
import { useT } from "../../i18n";
import type { Attachment } from "../chat/drafts";
import { queueAttachments } from "../chat/QueuedPrompts";
import { usePromptQueue } from "../chat/usePromptQueue";

export type ChatDraft = { prompt: string; attachments: Attachment[] };

import { settleDelivery, useAutoDelivery } from "../../features/send/queueDelivery";

type Options = {
  sessionId: number;
  history: ChatHistory | null;
  /** 会话在跑（轮询带回的状态）。 */
  running: boolean;
  /** 日志里有在跑的回合：宿主发出 prompt 时立刻写回合行，比轮询早一两秒。 */
  turnRunningRef: { readonly current: boolean };
  turnRunning: boolean;
  onError: (message: string, retry?: { label: string; run: () => void } | null) => void;
  /** 打不开对话进程时给的出路（能分叉的家：在终端中继续）。 */
  reopenFallback?: { label: string; run: () => void } | null;
};

export function useChatSend({ sessionId, history, running, turnRunningRef, turnRunning, onError, reopenFallback }: Options) {
  const t = useT();
  const [sending, setSending] = useState(false);
  const sessionRef = useRef(sessionId);
  sessionRef.current = sessionId;
  const runningRef = useRef(running);
  runningRef.current = running;
  const historyRef = useRef(history);
  historyRef.current = history;
  const onErrorRef = useRef(onError);
  onErrorRef.current = onError;
  const fail = useCallback((error: unknown) => onErrorRef.current(formatBackendError(error, t.locale)), [t.locale]);

  const { items: queue, refresh: refreshQueue, upsert } = usePromptQueue(sessionId);
  const [queueBusy, setQueueBusy] = useState(false);
  // 停止时宿主把排着的改成 paused（存库里，换窗口、手机页都认得），用户再发一句或点「现在交给 Agent」才放回。
  const heldByStop = queue.some((item) => item.state === "paused");
  const heldRef = useRef(heldByStop);
  heldRef.current = heldByStop;

  // 只合并同时发起的重开。进程可能再次退出，已完成的请求不能证明它还活着。
  const reopenRef = useRef<{ sid: number; promise: Promise<void> } | null>(null);
  // 入队在途锁：回合在跑时快速连按 Enter / 双击发送不会把同一句重复入队两次。
  const enqueuingRef = useRef(false);
  // 停止：session/cancel（后端按适配器分发：Claude 中断、Codex turn/interrupt、ACP session/cancel）。
  const [interrupting, setInterrupting] = useState(false);
  useEffect(() => { if (!running) setInterrupting(false); }, [running]);
  // 换会话时归零本地在途态，防止上一条会话的发送中/中断中/排队占用/入队锁残留到新会话。
  useEffect(() => {
    reopenRef.current = null;
    enqueuingRef.current = false;
    setSending(false);
    setInterrupting(false);
    setQueueBusy(false);
  }, [sessionId]);
  const ensureOpen = useCallback((targetSid: number = sessionRef.current): Promise<void> => {
    const current = historyRef.current;
    if (!current || current.acp || !current.chatSession) return Promise.resolve();
    const pending = reopenRef.current;
    if (pending && pending.sid === targetSid) return pending.promise;
    const promise = reopenChatSession(targetSid).finally(() => {
      if (reopenRef.current?.promise === promise) reopenRef.current = null;
    });
    reopenRef.current = { sid: targetSid, promise };
    return promise;
  }, []);

  const busyNow = () => runningRef.current || turnRunningRef.current || heldRef.current;
  /** 回合在跑时这一句会进排队（Agent 不收回合中途的输入）。Claude、Codex 收：直接发，CLI 自己并进当前回合。 */
  const queuesMidTurn = history?.chatMidTurnInput !== true;
  const hostDispatch = history?.chatQueueDispatch === true;

  const prepareSend = useCallback(async (sid: number) => {
    try {
      await ensureOpen(sid);
      return true;
    } catch (error) {
      if (sessionRef.current === sid) onErrorRef.current(formatBackendError(error, t.locale), reopenFallback ?? null);
      return false;
    }
  }, [ensureOpen, t.locale, reopenFallback]);

  /** 发一句。返回 true 表示已交出去（发出或进了排队），调用方据此清掉输入框里这份草稿。 */
  const send = useCallback(async (draft: ChatDraft, queueId?: number, targetSid?: number, onDispatch?: () => void): Promise<boolean> => {
    const sid = targetSid ?? sessionRef.current;
    // 调用方显式指定目标会话（如 deliver / interruptAndRelease）且中途已切走：立刻中止，不能串发到新会话。
    if (sid !== sessionRef.current) return false;
    const prompt = draft.prompt.trim();
    const attachmentPaths = draft.attachments.map((file) => file.path).filter(Boolean);
    if (!prompt && attachmentPaths.length === 0) return false;
    if (queuesMidTurn && queueId == null && busyNow()) {
      if (enqueuingRef.current) return false;
      enqueuingRef.current = true;
      try {
        // 停止后再发一句 = 接着来：扣下的先放回等待，再把这句排到队尾。先入队后放行的话，中间那一下这句
        // 已经能领、扣下的还领不走，别的窗口（手机页）会先把这句发出去（真机 jpause 实测）。
        if (heldRef.current) await promptQueueRelease(sid);
        if (sessionRef.current !== sid) return false;
        const queued = await promptQueueEnqueue(sid, { prompt: draft.prompt, attachments: draft.attachments });
        if (sessionRef.current === sid) {
          upsert(queued);
          void refreshQueue().catch(() => {});
        }
        return sessionRef.current === sid;
      } catch (error) {
        if (sessionRef.current === sid) fail(error);
        return false;
      } finally {
        if (sessionRef.current === sid) enqueuingRef.current = false;
      }
    }
    setSending(true);
    try {
      if (!await prepareSend(sid) || sessionRef.current !== sid) return false;
      onDispatch?.();
      if (attachmentPaths.length > 0) {
        await sendAcpPrompt(sid, prompt, attachmentPaths);
      } else {
        await sendAcpPrompt(sid, prompt);
      }
      return true;
    } catch (error) {
      if (sessionRef.current === sid) fail(error);
      return false;
    } finally {
      if (sessionRef.current === sid) setSending(false);
    }
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 忙闲读 ref，取当下值
  }, [queuesMidTurn, prepareSend, upsert, refreshQueue, fail]);

  // 宿主从库里取正文和附件、交给适配器并结算。网络超时只刷新队列，
  // 不能改走旧接口重发，也不能由手机把已经发出的消息记成失败。
  const dispatchQueued = useCallback(async (sid: number, item: QueuedPromptDto | null) => {
    setSending(true);
    try {
      if (!await prepareSend(sid) || sessionRef.current !== sid) return;
      // 进程重开可能失败，确认能接话后才能让其它窗口继续投递暂停的消息。
      if (item?.state === "paused") await promptQueueRelease(sid);
      if (sessionRef.current === sid) await promptQueueDispatchChat(sid, item === null ? null : item.id);
    } finally {
      if (sessionRef.current === sid) setSending(false);
    }
  }, [prepareSend]);

  const finishClaims = useCallback(async (sid: number, items: QueuedPromptDto[], dispatched: boolean, delivered: boolean) => {
    const restore = !dispatched && sessionRef.current !== sid;
    for (const { id, updatedAt } of items) {
      try {
        const settled = await settleDelivery(sid, id, delivered, updatedAt);
        if (restore && settled) await promptQueueRetry(sid, id);
      } catch (error) {
        if (sessionRef.current === sid) fail(error);
      }
    }
  }, [fail]);

  /** 排队卡片上的「现在交给 Agent」与回合结束后的自动续发：领一条、发出、记结局。 */
  const deliver = useCallback(async (item: QueuedPromptDto) => {
    // 单条缺少编号时不能放行队列，null 专供中断成功后的整批操作。
    if (queueBusy || item.sessionId !== sessionRef.current || !Number.isSafeInteger(item.id)) return;
    const sid = item.sessionId;
    setQueueBusy(true);
    let claimed: QueuedPromptDto | null = null;
    let handedOff = false;
    let dispatched = false;
    try {
      if (hostDispatch) {
        await dispatchQueued(sid, item);
        return;
      }
      if (item.state === "paused") await promptQueueRelease(sid);
      if (sessionRef.current !== sid) return;
      const current = await promptQueueClaim(sid, item.id);
      if (!current) return;
      claimed = current;
      if (sessionRef.current !== sid) return;
      handedOff = await send({ prompt: current.draft.prompt, attachments: queueAttachments(current.draft) }, item.id, sid, () => { dispatched = true; });
    } catch (error) {
      if (sessionRef.current === sid) fail(error);
    } finally {
      if (claimed) await finishClaims(sid, [claimed], dispatched, handedOff);
      if (sessionRef.current === sid) {
        setQueueBusy(false);
        await refreshQueue().catch(() => {});
      }
    }
  }, [queueBusy, hostDispatch, dispatchQueued, send, refreshQueue, fail, finishClaims]);

  // 回合结束、没被停止扣下：排着的按先后自动发出。
  useAutoDelivery(queue, !running && !turnRunning && !queueBusy && !!history?.connected && !heldByStop, deliver);

  const retryQueued = useCallback((item: QueuedPromptDto) => {
    const sid = sessionRef.current;
    void promptQueueRetry(sid, item.id)
      .then(() => { if (sessionRef.current === sid) return refreshQueue(); })
      .catch((error) => { if (sessionRef.current === sid) fail(error); });
  }, [refreshQueue, fail]);

  const interrupt = useCallback(async () => {
    if (interrupting) return;
    const sid = sessionRef.current;
    setInterrupting(true);
    try {
      await cancelAcpTurn(sid);
    } catch (error) {
      if (sessionRef.current === sid) {
        setInterrupting(false);
        fail(error);
      }
    }
  }, [interrupting, fail]);

  // 中断并处理：停掉当前回合，排着的几条合成一句马上发出。Kimi、Antigravity 这类走 ACP 的回合中不收话
  // （Kimi 2.9.0 包内 assertNoActiveTurn：another turn is already in progress），想立刻插话只能先停再发。
  // 合成一句而不是逐条发：逐条发时刚按 Ctrl+Enter 的那句要等前面排着的整整跑完一轮（2026-12-06 dev 实测）；
  // Kimi 自己的「ctrl-s 立即插入」也是把排着的一次性全部插进去（包内 steer(promptIds)）。
  // 停止本会把排着的扣下（redteam-4 N6），这里用户要的正是接着发，停完立刻放行再全部领走；领取期间占住
  // queueBusy，免得自动续发抢先领走一条单发。新回合排在被停的回合后面发出，由后端发送队列保证先后。
  const interruptAndReleaseRef = useRef<() => Promise<boolean>>(async () => false);
  const interruptAndRelease = useCallback(async (): Promise<boolean> => {
    if (interrupting || queueBusy) return false;
    const sid = sessionRef.current;
    setInterrupting(true);
    setQueueBusy(true);
    const claimed: QueuedPromptDto[] = [];
    let handedOff = false;
    let dispatched = false;
    try {
      await cancelAcpTurn(sid);
      if (sessionRef.current !== sid) return false;
      if (hostDispatch) {
        await dispatchQueued(sid, null);
        return true;
      }
      await promptQueueRelease(sid);
      if (sessionRef.current !== sid) return false;
      const drafts = [];
      for (const item of await promptQueueClaimBatch(sid)) {
        claimed.push(item);
        drafts.push(item.draft);
      }
      if (claimed.length === 0) return true;
      if (sessionRef.current !== sid) return false;
      handedOff = await send({
        prompt: drafts.map((draft) => draft.prompt.trim()).filter(Boolean).join("\n\n"),
        attachments: drafts.flatMap(queueAttachments),
      }, claimed[0].id, sid, () => { dispatched = true; });
      return handedOff;
    } catch (error) {
      if (sessionRef.current === sid) {
        // 失败仍留在这一次 onError 里并附重试动作：既不静默吞错、也不额外多报一次错误。
        onErrorRef.current(formatBackendError(error, t.locale), {
          label: t.chat.errorRetry,
          run: () => { void interruptAndReleaseRef.current(); },
        });
      }
      return false;
    } finally {
      // 停止键的「正在中断」在这里收：新回合紧接着开跑，「回合停下」那一下前端常常赶不上，靠 running
      // 变假来收会一直转圈、停止键点不动（2026-12-06 dev 实测）。
      await finishClaims(sid, claimed, dispatched, handedOff);
      if (sessionRef.current === sid) {
        setInterrupting(false);
        setQueueBusy(false);
        await refreshQueue().catch(() => {});
      }
    }
  }, [interrupting, queueBusy, hostDispatch, dispatchQueued, send, refreshQueue, finishClaims, t.locale, t.chat.errorRetry]);
  interruptAndReleaseRef.current = interruptAndRelease;

  /** 中断并发送（Ctrl+Enter）：这句先排到队尾，再中断并处理。返回 true 表示已交出去。 */
  const interruptAndSend = useCallback(async (draft: ChatDraft): Promise<boolean> => {
    if (interrupting || enqueuingRef.current) return false;
    const sid = sessionRef.current;
    if (!draft.prompt.trim() && draft.attachments.length === 0) return false;
    enqueuingRef.current = true;
    try {
      const queued = await promptQueueEnqueue(sid, { prompt: draft.prompt, attachments: draft.attachments });
      if (sessionRef.current !== sid) return false;
      upsert(queued);
    } catch (error) {
      if (sessionRef.current === sid) fail(error);
      return false;
    } finally {
      if (sessionRef.current === sid) enqueuingRef.current = false;
    }
    await interruptAndRelease();
    return true;
  }, [interrupting, upsert, fail, interruptAndRelease]);

  return {
    sending, setSending, send, ensureOpen,
    queue, queueBusy, heldByStop, refreshQueue, deliver, retryQueued,
    interrupt, interrupting, interruptAndRelease, interruptAndSend,
    /** 回合在跑时发的话进排队（界面上发送钮的说法跟着变）。 */
    queuesMidTurn,
  };
}

export type ChatSend = ReturnType<typeof useChatSend>;
