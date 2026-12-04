import { memo } from "react";
import { AssistantReply, MessageGuard, UserMessage } from "../../chat/Message";
import { journalStamp } from "../journalSteps";
import type { RowProps } from "./registry";

/** 用户的话、Agent 的回复：直接拿条目的正文与时间画，气泡与正文组件和终端会话共用（Message.tsx）。 */
export const MessageRow = memo(function MessageRow({ item }: RowProps) {
  const body = item.body;
  if (body.kind !== "message" || !body.text.trim()) return null;
  const content = body.role === "user"
    ? <UserMessage id={item.id} text={body.text} timestamp={journalStamp(item.createdAt)} />
    // 回复在写时也按写完的画（目录等写完才出由 AssistantReply 自己按正文判断，流式时正文还在变）。
    // 正在写的回复先补全半截的 markdown 标记（ChatMarkdown 的 healStreaming）。
    : <AssistantReply id={item.id} text={body.text} done streaming={body.state === "running"} />;
  return <MessageGuard id={item.id} resetText={body.text} fallbackText={body.text}>{content}</MessageGuard>;
});
