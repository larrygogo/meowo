import { memo } from "react";
import { engineSwitchText, isHandover } from "../../../chat/journal";
import { useT } from "../../../i18n";
import { ClearedDivider, CompactDivider, InterruptedDivider, MessageGuard, NoticeDivider, RetryDivider, TurnErrorCard } from "../../chat/Message";
import { PlanNote } from "../../chat/PlanPanel";
import { journalToolStep } from "../journalSteps";
import type { RowProps } from "./registry";

/** 提示行：重试、出错、中断、压缩、清空，以及普通提示和读不懂的种类（按普通提示照写原文，契约 JournalBody 的约定）。 */
export const NoticeRow = memo(function NoticeRow({ item }: RowProps) {
  const t = useT();
  const body = item.body;
  if (body.kind !== "status") return null;
  const row = (() => {
    switch (body.presentation) {
      case "compaction": return <CompactDivider id={item.id} summary={null} />;
      case "interrupted": return <InterruptedDivider />;
      case "error": return <TurnErrorCard id={item.id} label={body.label ?? ""} text={body.text} latest={false} />;
      case "retry": return <RetryDivider label={body.label ?? null} text={body.text} />;
      case "clear": return <ClearedDivider />;
      case "engine-switched": return <NoticeDivider text={engineSwitchText(body.label, body.text, t)} />;
      default: {
        const text = isHandover(body.presentation) ? t.delegation.handover[body.presentation] : body.text || body.label || "";
        return text ? <NoticeDivider text={text} /> : null;
      }
    }
  })();
  return row && <MessageGuard id={item.id} resetText={body.text} fallbackText={body.text || body.presentation}>{row}</MessageGuard>;
});

/** Agent 写的计划：计划卡和终端会话共用 PlanNote（底栏「计划」面板读的也是它）。 */
export const PlanRow = memo(function PlanRow({ item }: RowProps) {
  const step = journalToolStep(item);
  return step ? <PlanNote item={step.call} /> : null;
});
