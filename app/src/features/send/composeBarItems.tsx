/// 输入框底栏贡献：发送钮（手机第二颗停止钮 + 主圆钮）。固定在末尾（最后一组），永不收。
/// 终端会话与对话会话各一份圆钮（发送、中断的路径不同，见 ChatSendButtons），贡献形态相同：同一个 id、同一组。
import type { ToolbarItem } from "../toolbarSlot/types";
import { ChatSendButtons, type ChatSendButtonsProps } from "./ChatSendButtons";
import { SendButtons, type SendButtonsProps } from "./SendButtons";

export function sendButtonsComposeItem(props: SendButtonsProps): ToolbarItem {
  return { id: "send", group: "9_send", order: 10, when: true, collapse: null, render: () => <SendButtons {...props} /> };
}

/** 对话会话（ChatComposer）的发送钮。 */
export function chatSendButtonsComposeItem(props: ChatSendButtonsProps): ToolbarItem {
  return { id: "send", group: "9_send", order: 10, when: true, collapse: null, render: () => <ChatSendButtons {...props} /> };
}
