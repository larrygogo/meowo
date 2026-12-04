import { memo, useContext } from "react";
import { useT } from "../../../i18n";
import { ToolDisclosure } from "../ToolDisclosure";
import { toolKindLabel, toolShortName } from "../ToolIcon";
import { ToolResultLine } from "../ToolResultLine";
import { CommandLines } from "../terminalText";
import { commandLabel } from "../commandLabel";
import { ChatCwdContext, toolSummary } from "../ToolActivity";
import { useToolRunState } from "../toolState";
import { ToolBodyText } from "./ToolBodyText";
import type { ToolCall, ToolOutcome } from "../toolSteps";

/// Bash 工具（对照 Kimi 的 BashTool）：摘要「运行 + 命令」，展开区是命令与完整输出。
export const BashTool = memo(function BashTool({ item, result }: { item: ToolCall; result?: ToolOutcome }) {
  const t = useT();
  const cwd = useContext(ChatCwdContext);
  const state = useToolRunState(result);
  const detail = item.detail?.kind === "command" ? item.detail : null;
  // 没有结构化详情时也走 toolSummary：摘要若是整包入参 JSON，取出其中的命令而不是原样摊开。
  const command = detail?.command ?? toolSummary(item, cwd);
  return (
    <ToolDisclosure
      item={item}
      result={result}
      summary={
        <>
          <span className="chat-tool-verb" data-kind="run">{toolShortName(item.name, "run", t)}</span>
          <span className="chat-tool-name chat-sronly">{toolKindLabel(item.name, "run", t)}</span>
          {/* 行上去掉开头的 cd：完整命令在展开区和悬停提示里。 */}
          <span className="chat-tool-summary" data-tip={detail?.description ?? (commandLabel(command) !== command ? command : undefined)}>{commandLabel(command)}</span>
        </>
      }
      body={
        <>
          {/* 成功回执不再放预览行（头 3 行 +「还有 N 行」）：下面的 OutputBlock 就是全文，再放预览就是
              前 3 行显示两遍，还自相矛盾地写「还有 57 行」（UI 调研 chat #10）。跑着时的计时、失败时的
              首行报错只有一行，照旧留着当「⎿ 结果摘要」。 */}
          {state !== "done" && (
            <div className="chat-tool-result">
              <span className="chat-tool-elbow" aria-hidden="true">⎿</span>
              <ToolResultLine item={item} result={result} kind="run" detail={detail} patch={null} />
            </div>
          )}
          {detail && <CommandLines command={detail.command} />}
          <ToolBodyText result={result} />
        </>
      }
    />
  );
});
