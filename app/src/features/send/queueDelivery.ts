import { useEffect, useRef } from "react";
import { promptQueueFinish, type QueuedPromptDto } from "../../api";

export async function settleDelivery(sid: number, id: number, delivered: boolean) {
  for (const delay of [150, 500]) {
    try {
      await promptQueueFinish(sid, id, delivered);
      return;
    } catch {
      await new Promise(resolve => setTimeout(resolve, delay));
    }
  }
  await promptQueueFinish(sid, id, delivered);
}

export function useAutoDelivery(queue: readonly QueuedPromptDto[], enabled: boolean, deliver: (item: QueuedPromptDto) => Promise<void>) {
  const next = queue.find(item => item.state === "held");
  const key = next && `${next.sessionId}:${next.id}:${next.updatedAt}`;
  const attempts = useRef(0);
  const latest = useRef(deliver);
  latest.current = deliver;
  useEffect(() => { attempts.current = 0; }, [key]);
  useEffect(() => {
    if (!enabled || !next || attempts.current >= 3) return;
    const run = () => {
      attempts.current++;
      void latest.current(next);
    };
    if (!attempts.current) return run();
    const timer = window.setTimeout(run, attempts.current * 1000);
    return () => window.clearTimeout(timer);
  }, [enabled, next]);
}
