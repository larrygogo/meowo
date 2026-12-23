import { delegationTool, replyLabel } from "../../../features/delegation/toolLabel";
import { OutputBlock } from "../terminalText";
import { memo, useContext } from "react";
import { useT } from "../../../i18n";
import { ToolDisclosure } from "../ToolDisclosure";
import { toolShortName } from "../ToolIcon";
import { ToolResultLine } from "../ToolResultLine";
import { ChatCwdContext, relativize, todoSummary, toolSummary } from "../ToolActivity";
import { outputLines } from "../shared";
import { ToolBodyText } from "./ToolBodyText";
import { FileTarget } from "../FileTarget";
import { languageForPath } from "../highlight";
import type { ToolCall, ToolOutcome } from "../toolSteps";

/** 末段带扩展名、不以点开头（`.github` 是目录）：当成文件。 */
const SEARCH_FILE = /(?:^|[\\/])[^\\/.][^\\/]*\.[A-Za-z0-9]{1,8}$/;

/// 其他工具（对照 Kimi 的 GenericTool）：搜索/网络/待办/子任务/未识别工具的统一形态。
/// 回执里的图片引用行已由 ToolActivity 抽走、缩略图露在行下（不分工具类别），这里拿到的是去掉引用行的回执。
export const GenericTool = memo(function GenericTool({ item, result }: { item: ToolCall; result?: ToolOutcome }) {
  const t = useT();
  const cwd = useContext(ChatCwdContext);
  const kind = item.kind;
  const summary = toolSummary(item, cwd);
  const task = kind === "other" ? delegationTool(item.name) : undefined;
  // 命中条数优先用后端给的真实数字：回执可能被截断，或整包是一行 JSON（数正文恒为 1）。
  const count = kind === "search" && result && !result.is_error && !result.interrupted
    ? result.count ?? outputLines(result.text).length
    : null;
  const more = item.detail?.kind === "web" ? item.detail.more : 0;
  // 待办：行尾写完成进度（已完成 / 总数），与标题栏进度胶囊同一种写法。
  const todo = kind === "todo" ? todoSummary(item.summary) : null;
  const detailPath = item.detail && "path" in item.detail ? item.detail.path : null;
  const lang = languageForPath(detailPath ?? "") ?? (result && /^\s*(?:\{|\[)/.test(result.text) ? "json" : null);
  // 在单个文件里搜：路径可点，在右侧面板打开它（FileTarget）。搜的多是目录，面板的「文件」只打开文件，
  // 末段不像文件名（没有扩展名）的不做成可点的。
  const searchFile = item.detail?.kind === "search" && item.detail.path && SEARCH_FILE.test(item.detail.path) ? item.detail : null;
  return (
    <ToolDisclosure
      item={item}
      result={result}
      summary={
        <>
          <span className="chat-tool-verb" data-kind={kind}>{task === "reply" ? replyLabel(item.summary, t) : toolShortName(item.name, kind, t)}</span>
          <span className="chat-tool-summary">
            {searchFile
              ? <>{searchFile.pattern && `${searchFile.pattern} `}<FileTarget path={searchFile.path!}>{relativize(searchFile.path!, cwd)}</FileTarget></>
              : summary}
          </span>
          {more > 0 && <span className="chat-tool-count">{t.chat.toolMoreTargets(more)}</span>}
          {count !== null && <span className="chat-tool-count">{t.chat.toolFoundLines(count)}</span>}
          {todo && <span className="chat-tool-count">{todo.done}/{todo.total}</span>}
        </>
      }
      body={
        <>
          {task && item.summary && <OutputBlock text={item.summary} lang="json" />}
          <div className="chat-tool-result">
            <span className="chat-tool-elbow" aria-hidden="true">⎿</span>
            <ToolResultLine item={item} result={result} kind={kind} detail={item.detail ?? null} patch={null} />
          </div>
          <ToolBodyText result={result} lang={lang} />
        </>
      }
    />
  );
});
