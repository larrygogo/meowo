// 对话会话的时间线：只读日志条目，逐条按行注册表分发（rows/）。时间线主干不认识任何具体种类；
// 还没登记的种类画一行占位，看得出缺了什么。回合分组、折叠等外层结构后续在这里逐步加。

import { memo } from "react";
import type { JournalItem } from "../../generated/contracts/JournalItem";
import { useT } from "../../i18n";
import { chatRows } from "./rows";
import { rowKindOf, type RowRegistry } from "./rows/registry";

type Props = {
  sessionId: number;
  items: JournalItem[];
  /** 换一套行（测试或别的入口）；缺省用对话页登记的那套。 */
  rows?: RowRegistry;
};

export const JournalTranscript = memo(function JournalTranscript({ sessionId, items, rows = chatRows }: Props) {
  return <>{items.map((item) => <JournalRow key={item.id} item={item} sessionId={sessionId} rows={rows} />)}</>;
});

/** 一条条目一行；条目对象没换（日志副本只替换改过的条目）就不重画。 */
const JournalRow = memo(function JournalRow({ item, sessionId, rows }: { item: JournalItem; sessionId: number; rows: RowRegistry }) {
  const Row = rows.resolve(item);
  return Row ? <Row item={item} sessionId={sessionId} /> : <UnregisteredRow kind={rowKindOf(item)} />;
});

function UnregisteredRow({ kind }: { kind: string }) {
  const t = useT();
  return <div className="chat-meta" data-row-kind={kind}><span />{t.chat.journalRowUnregistered(kind)}<span /></div>;
}
