// 对话会话的时间线：只读日志条目。两层结构，各自可扩展：
// - 回合层（turns/）：按回合分组（projection.ts）、过程折叠、回合尾部（tails.tsx 按列表挂）
// - 行层（rows/）：每条条目按「行种类 → 行组件」注册表分发；没登记的种类画一行占位，看得出缺了什么
// 时间线主干不认识任何具体条目种类。

import { memo, useCallback } from "react";
import type { TurnActivity } from "../chat/toolState";
import type { JournalItem } from "../../generated/contracts/JournalItem";
import { useT } from "../../i18n";
import { projectTurns } from "./projection";
import { chatRows } from "./rows";
import { rowKindOf, type RowRegistry } from "./rows/registry";
import { TurnFrame } from "./turns/TurnFrame";
import { useRecheckPathLinksWhenSettled } from "../pathLinks";
import { NewRowsMark } from "../chat/newRows";

type Props = {
  sessionId: number;
  items: JournalItem[];
  /** 在跑的回合此刻的活动态（在跑 / 停在审批或提问上）；结束了的回合一律按已不在进行画。 */
  activity?: TurnActivity;
  /** 回合折叠：已结束的回合只露最终回答，过程收成一行。对话窗固定开。 */
  foldTurns?: boolean;
  /** 换一套行（测试或别的入口）；缺省用对话页登记的那套。 */
  rows?: RowRegistry;
};

export const JournalTranscript = memo(function JournalTranscript({ sessionId, items, activity = "idle", foldTurns = false, rows = chatRows }: Props) {
  useRecheckPathLinksWhenSettled(activity);
  const renderRow = useCallback((item: JournalItem) => <JournalRow item={item} sessionId={sessionId} rows={rows} />, [sessionId, rows]);
  return (
    <>
      {projectTurns(items).map((turn) => (
        <TurnFrame key={turn.key} sessionId={sessionId} turn={turn} activity={activity} foldTurns={foldTurns} rows={rows} renderRow={renderRow} />
      ))}
    </>
  );
});

/** 一条条目一行；条目对象没换就不重画。离开期间的第一条新消息上方画「新消息」分隔线（chat/newRows.tsx）。 */
const JournalRow = memo(function JournalRow({ item, sessionId, rows }: { item: JournalItem; sessionId: number; rows: RowRegistry }) {
  const Row = rows.resolve(item);
  return (
    <>
      <NewRowsMark id={item.id} />
      {Row ? <Row item={item} sessionId={sessionId} /> : <UnregisteredRow kind={rowKindOf(item)} />}
    </>
  );
});

function UnregisteredRow({ kind }: { kind: string }) {
  const t = useT();
  return <div className="chat-meta" data-row-kind={kind}><span />{t.chat.journalRowUnregistered(kind)}<span /></div>;
}
