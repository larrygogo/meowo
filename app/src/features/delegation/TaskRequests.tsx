import { useState } from "react";
import type { JournalItem } from "../../generated/contracts/JournalItem";
import { RequestDock } from "../../views/chatsession/RequestDock";

const NO_INPUT = { current: null };

/** 子会话自己的审批和提问。列表和详情用同一张卡，都不接主会话的快捷键。 */
export function TaskRequests({ sessionId, owner, journal, dirs, onShown }: {
  sessionId: number;
  /** 读屏念卡片时说明属于哪件子任务。 */
  owner: string;
  journal: JournalItem[] | null;
  dirs: readonly string[];
  /** 卡片出现、收起。 */
  onShown?: (shown: boolean) => void;
}) {
  const [error, setError] = useState("");
  return <div className="task-requests">
    <RequestDock sessionId={sessionId} owner={owner} journal={journal} returnFocusTo={NO_INPUT} active dirs={dirs} onError={setError}
      onState={({ approval, question }) => {
        const shown = approval || question;
        if (shown) setError("");
        onShown?.(shown);
      }} />
    {error && <div className="chat-send-error" role="alert">{error}</div>}
  </div>;
}
