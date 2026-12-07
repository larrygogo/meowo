/// 输入框底栏贡献：发送钮（手机第二颗停止钮 + 主圆钮）。固定在末尾（最后一组），永不收。
import type { ToolbarItem } from "../toolbarSlot/types";
import { SendButtons, type SendButtonsProps } from "./SendButtons";

export function sendButtonsComposeItem(props: SendButtonsProps): ToolbarItem {
  return { id: "send", group: "9_send", order: 10, when: true, collapse: null, render: () => <SendButtons {...props} /> };
}
