import type { RequestRecord } from "../../chat/journal";
import { useT } from "../../i18n";

/** 答过、撤回的审批和提问：一行记录，结论在前、内容在后。卡片已经不能再答，比卡片轻，
 *  读得出这里曾经要过人（新时间线与手机页共用）。 */
export function RequestRecordRow({ record }: { record: RequestRecord }) {
  const t = useT();
  return (
    <div className={"chat-request-record is-" + record.outcome} role="note">
      <span className="chat-request-record-verdict">{t.chat.requestRecord(record.outcome, record.question, record.plan)}</span>
      {record.text && <span className="chat-request-record-text">{record.text}</span>}
    </div>
  );
}
