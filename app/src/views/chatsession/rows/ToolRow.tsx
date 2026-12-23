import { memo } from "react";
import { SubagentBlock } from "../../chat/SubagentBlock";
import { ToolActivity } from "../../chat/ToolActivity";
import { AskMessage, isNativeAskTool } from "../../chat/turnOutputs";
import { journalToolStep } from "../journalSteps";
import type { RowProps } from "./registry";

/**
 * 工具调用与改动：一条日志条目就是一张卡（调用和结果在同一条里）。卡体和终端会话共用 ToolActivity
 * （命令、读写文件、改动带行号的 diff 都在里面）；派子代理的画成子任务块，结局就在这条条目的状态里。
 * 在跑还是已结束由时间线按所属回合给（TurnLiveContext）。
 */
export const ToolRow = memo(function ToolRow({ item, sessionId }: RowProps) {
  const step = journalToolStep(item);
  if (!step) return null;
  const { call, result } = step;
  if (call.subagent) {
    return <SubagentBlock sessionId={sessionId} item={call} outcome={result?.subagent ?? undefined}
      settled={!!result} finishedAt={result?.timestamp ?? null}
      conclusion={result?.subagent && result.subagent.running === 0 && !result.subagent.interrupted ? result.text : null} />;
  }
  if (isNativeAskTool(call)) {
    return <AskMessage item={call} result={result} />;
  }
  return <ToolActivity item={call} result={result} />;
});
