// 「回到最新」悬浮钮：对话区上翻后出现，点一下回到底部；运行中图标换成转圈，徽章是没看的回复数（口径见 unseen.ts）。
// 终端会话（ConversationView）和对话会话（ChatSessionPage）共用这一个，显隐与计数由 useStickToBottom 给。

import { useT } from "../../i18n";
import { SnakeSpinner } from "./RunningBar";
import { ChevronDownIcon } from "../sticker/icons";

export function JumpToLatest({ atBottom, running, unseenCount, onJump }: {
  atBottom: boolean;
  running: boolean;
  unseenCount: number;
  onJump: () => void;
}) {
  const t = useT();
  if (atBottom) return null;
  return (
    <button type="button" className={"chat-jump-latest" + (running ? " is-running" : "")} onClick={onJump}>
      {running ? <SnakeSpinner /> : <ChevronDownIcon />}{t.chat.jumpLatest}
      {unseenCount > 0 && <span className="chat-jump-latest-count" aria-live="polite">{unseenCount > 99 ? "99+" : unseenCount}</span>}
    </button>
  );
}
