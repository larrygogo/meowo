import { memo } from "react";
import { requestRecord } from "../../../chat/journal";
import { RequestRecordRow } from "../RequestRecord";
import type { RowProps } from "./registry";

/** 审批与提问：答过、撤回的画成一行记录；等待作答的卡停在输入框上方（窗口按 request_id 对上活请求画），
 *  时间线里不重复画。 */
export const RequestRow = memo(function RequestRow({ item }: RowProps) {
  if (item.body.kind !== "request" || item.body.state === "pending") return null;
  return <RequestRecordRow record={requestRecord(item.body)} />;
});
