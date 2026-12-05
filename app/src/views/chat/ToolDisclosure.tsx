import { memo, useContext, type ReactNode } from "react";
import { useT } from "../../i18n";
import { useRememberedDetails } from "./foldMemory";
import { fmtSpan } from "./shared";
import { ToolHasImageContext, ToolIcon } from "./ToolIcon";
import { useToolRunState } from "./toolState";
import type { ToolCall, ToolOutcome } from "./toolSteps";
import type { Glyph } from "../../icons/Icon";

/// 工具行的公共折叠外壳（对照 Kimi 的 ToolDisclosure）：图标、状态点、耗时、展开区。
/// 具体工具只提供 summary 与 body；复制集中在回合页脚，不在每行重复放按钮。
/// body 为 null 时这一行没有可展开的内容（比如读图片：图已经露在行下面），不给箭头、点了也不展开——
/// 原先照样展开出一个空的深色展开区，手机上看是一块黑框（leader 实拍 IMG_2426，2026-11-22）。
export const ToolDisclosure = memo(function ToolDisclosure({ item, result, summary, body, defaultOpen = false, glyph }: {
  item: ToolCall;
  result?: ToolOutcome;
  summary: ReactNode;
  body: ReactNode | null;
  defaultOpen?: boolean;
  /** 换掉按类别给的图标（文件修改卡按新建/删除换图标）。 */
  glyph?: Glyph;
}) {
  const t = useT();
  const details = useRememberedDetails(`tool:${item.id}`, defaultOpen);
  const state = useToolRunState(result);
  const hasImage = useContext(ToolHasImageContext);
  const startedAt = Date.parse(item.timestamp ?? "");
  const endedAt = Date.parse(result?.timestamp ?? "");
  const elapsed = result && Number.isFinite(startedAt) && Number.isFinite(endedAt) ? endedAt - startedAt : NaN;
  const command = item.kind === "run";
  // 别的工具不到 1 秒不报耗时（读文件、搜索都是瞬间的事，报了只是噪声）；命令行连毫秒也报：
  // 一条命令 40ms 还是 900ms 是读者判断它干了什么的线索。等于 0 多半是两头时间戳同一刻（日志条目没更新），不报。
  const span = elapsed >= 1000 ? fmtSpan(elapsed) : command && elapsed > 0 ? `${Math.round(elapsed)}ms` : null;
  // 命令行收着也写非 0 退出码：原先要展开看回执首行才知道它为什么算失败。0 不写——claude 只在失败时
  // 给退出码，写出 exit 0 的只有部分 CLI，同一屏里时有时无反而让人以为没写的那几条失败了。
  const exitCode = command && result && !result.interrupted && result.exit_code ? result.exit_code : null;
  const empty = body === null;
  return (
    <details
      className={"chat-tool" + (state === "error" ? " is-error" : "")}
      data-state={state}
      data-enter-id={item.id}
      {...details}
    >
      <summary onClick={empty ? (event) => event.preventDefault() : undefined} data-static={empty || undefined}>
        <ToolIcon kind={item.kind} name={item.name} hasImage={hasImage} glyph={glyph} />
        {summary}
        {/* 等人、已中断写在行上：这两个词原先只在展开区里，而行默认收起，等审批时只看到一行没有任何标记的
            命令（2026-11-14 截图自验）。与会话状态、中断分隔用的是同一个词。 */}
        {state === "waiting" && <span className="chat-tool-status is-waiting">{t.vocab.request.approval}</span>}
        {state === "interrupted" && <span className="chat-tool-status">{t.chat.interrupted}</span>}
        {(span || exitCode !== null) && (
          <span className="chat-tool-time">
            {exitCode !== null && <span className="chat-tool-exit">{t.chat.toolExitShort(exitCode)}</span>}
            {exitCode !== null && span && " · "}
            {span}
          </span>
        )}
        {/* 状态点只给「在跑」和「失败」：等人、已中断是静止的事实，不需要一个亮点去抢眼。 */}
        {(state === "running" || state === "error") && <span className="chat-tool-state" aria-hidden="true" />}
        {!empty && <span className="chat-tool-chevron">›</span>}
      </summary>
      {!empty && <div className="chat-tool-body">{body}</div>}
    </details>
  );
});
