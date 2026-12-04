// 回合结束后挂在回合末尾的东西，按顺序登记：改动汇总、复制与时间。要在回合末加一样东西（额度提示等）
// 只在这里多一项，时间线不动（回合末汇总取自 Orca native-chat 的按回合汇总 diff，MIT）。

import type { ComponentType } from "react";
import { TurnFooter } from "../../chat/Transcript";
import { TurnChangesView } from "../../chat/TurnChanges";
import { journalToolSteps } from "../journalSteps";
import { turnCopyText, type TurnView } from "../projection";

export type TurnTail = { key: string; Component: ComponentType<{ turn: TurnView }> };

/** 这一回合改了哪些文件、改完跑没跑检查：和终端会话共用改动汇总（没改文件也没检查结果时它自己不出）。 */
function ChangesTail({ turn }: { turn: TurnView }) {
  // replyId 是检查行跳回去时要展开的回合折叠（TurnFrame 的 ReplyFold）的键，必须同为 turn.key。
  // 原先传回合第一条条目的 id，「消息自动折叠」开着时点检查行折叠不展开、跳转落空（redteam-f6-1 问题 4）。
  return <TurnChangesView steps={journalToolSteps(turn.items)} replyId={turn.key} />;
}

/** 整回合正文的复制与回合结束的时间；没有正文不出。 */
function FooterTail({ turn }: { turn: TurnView }) {
  const text = turnCopyText(turn);
  const at = turn.turn?.completedAt ?? turn.items[turn.items.length - 1]?.updatedAt;
  return text ? <TurnFooter text={text} timestamp={at != null ? new Date(at).toISOString() : null} /> : null;
}

export const turnTails: TurnTail[] = [
  { key: "changes", Component: ChangesTail },
  { key: "footer", Component: FooterTail },
];
