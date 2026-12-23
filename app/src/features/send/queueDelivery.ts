import { useEffect, useRef } from "react";
import { promptQueueFinish, type QueuedPromptDto } from "../../api";

export async function settleDelivery(sid: number, id: number, delivered: boolean, claimedAt: number) {
  for (const delay of [150, 500]) {
    try {
      return await promptQueueFinish(sid, id, delivered, claimedAt);
    } catch {
      await new Promise(resolve => setTimeout(resolve, delay));
    }
  }
  return promptQueueFinish(sid, id, delivered, claimedAt);
}

export function useAutoDelivery(queue: readonly QueuedPromptDto[], enabled: boolean, deliver: (item: QueuedPromptDto) => Promise<void>) {
  const next = queue.some(item => item.state === "delivering") ? undefined : queue.find(item => item.state === "held");
  const key = next && `${next.sessionId}:${next.id}:${next.updatedAt}`;
  const attempts = useRef(0);
  const latest = useRef({ deliver, next });
  latest.current = { deliver, next };
  useEffect(() => { attempts.current = 0; }, [key]);
  useEffect(() => {
    if (!enabled || !key) return;
    let stopped = false;
    let timer: number | undefined;
    const schedule = () => {
      const delay = Math.min(30000, 1000 * 2 ** (attempts.current - 1));
      timer = window.setTimeout(run, delay);
    };
    const run = () => {
      const { next: item, deliver: send } = latest.current;
      if (stopped || !item) return;
      attempts.current = Math.min(6, attempts.current + 1);
      const retry = () => { if (!stopped) schedule(); };
      void send(item).then(retry, retry);
    };
    if (attempts.current) schedule();
    else run();
    return () => { stopped = true; window.clearTimeout(timer); };
  }, [enabled, key]);
}
