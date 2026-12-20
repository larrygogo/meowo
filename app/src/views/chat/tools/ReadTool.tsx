import { memo, useContext } from "react";
import { useT } from "../../../i18n";
import { ToolDisclosure } from "../ToolDisclosure";
import { toolShortName } from "../ToolIcon";
import { ToolResultLine } from "../ToolResultLine";
import { ChatCwdContext, toolSummary } from "../ToolActivity";
import { outputLines, readLineCount } from "../shared";
import { ToolBodyText } from "./ToolBodyText";
import { FileTarget } from "../FileTarget";
import { languageForPath } from "../highlight";
import type { ToolCall, ToolOutcome } from "../toolSteps";

/// Read 工具（对照 Kimi 的 ReadTool）：摘要「读取 + 文件 + 行号范围」，展开区是文件内容。
/// image：读的是图片（回执带图片引用行，或文件本身是图片）。图由 ToolActivity 露在行下，这里行尾写「图片」，
/// 不写「读取了 0 行」；这一行不能展开（展开区没有内容可放）。
export const ReadTool = memo(function ReadTool({ item, result, image = false }: { item: ToolCall; result?: ToolOutcome; image?: boolean }) {
  const t = useT();
  const cwd = useContext(ChatCwdContext);
  const detail = item.detail?.kind === "read" ? item.detail : null;
  const path = detail?.path ?? item.summary;
  const range = detail?.offset != null ? `:${detail.offset}${detail.limit != null ? `-${detail.offset + detail.limit}` : ""}` : "";
  // 真实行数优先（后端从 CLI 的结构化回执里取）：正文会被截断，数正文会少报。
  const lines = result ? result.count ?? readLineCount(outputLines(result.text)) : null;
  const countLabel = result?.is_error ? t.chat.toolReadFailed : image ? t.chat.toolReadImage
    : lines === null ? null : t.chat.toolReadLines(lines);
  return (
    <ToolDisclosure
      item={item}
      result={result}
      summary={
        <>
          <span className="chat-tool-verb" data-kind="read">{toolShortName(item.name, "read", t)}</span>
          {/* 路径可点：在右侧面板打开这个文件，从读的那一行起（FileTarget；手机上、文件不在时是纯文字）。 */}
          <span className="chat-tool-summary">
            {detail ? <FileTarget path={detail.path} line={detail.offset || null}>{toolSummary(item, cwd)}</FileTarget> : toolSummary(item, cwd)}{range}
          </span>
          {/* 失败时回执是错误信息，按行数算会写成「读取了 1 行」，把失败说成成功（UI 调研 chat #11）。 */}
          {result && !result.interrupted && countLabel && <span className="chat-tool-count">{countLabel}</span>}
        </>
      }
      body={image ? null : (
        <>
          {(!result || result.is_error || result.interrupted || lines !== null) && <div className="chat-tool-result">
            <span className="chat-tool-elbow" aria-hidden="true">⎿</span>
            <ToolResultLine item={item} result={result} kind="read" detail={detail} patch={null} />
          </div>}
          <ToolBodyText result={result} lang={languageForPath(path)} />
        </>
      )}
    />
  );
});
