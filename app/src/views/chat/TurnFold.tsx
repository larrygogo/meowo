import { memo, useContext, type ReactNode } from "react";
import { FoldImageStrip } from "./ChatImage";
import { useT } from "../../i18n";
import type { Dict } from "../../i18n/zh";
import { durationText, fmtSpan } from "./shared";
import type { ProcessStep, ToolStep } from "./toolSteps";
import { toolTally, type ToolTally } from "./ToolIcon";
import type { TurnActivity } from "./toolState";
import { ChatCwdContext, toolSummary } from "./ToolActivity";
import { useRememberedOpen } from "./foldMemory";
import { NewRowsFoldMark } from "./newRows";
import { isChoicesTool, isCompareTool, isCopyTool, isFormTool, isViewTool } from "./imageTools";

/// 连续活动的汇总块（对照 Kimi 的 ActivityRun）：两段正文之间 ≥2 条思考/工具收成一行摘要。
/// 默认收起，进行中也收着：在跑时摘要写一句进行时的计数加最新调用（liveHead），停在审批、提问上写
/// 「等待批准 · 已完成的」，结束后改成完成态。
/// 开合记忆按块 id 存进当前会话的那份（foldMemory），流式重渲染、切会话再回来都不丢用户意图。

/// Kimi 的 subject 上限：参数再长就截断，摘要行只要认得出是哪个文件/哪个模式。
const SUBJECT_MAX = 80;

function clip(text: string): string {
  const flat = text.replace(/\s+/g, " ").trim();
  return flat.length > SUBJECT_MAX ? `${flat.slice(0, SUBJECT_MAX)}…` : flat;
}

/// 「正在做什么」：正在流的思考 → 思考中；否则最后一个没回执的工具按类型写动作 + 对象。
/// 工具都回来了（在等模型下一步）返回 null，摘要只剩已完成部分与计时。
/// 停在审批或提问上时，那次没回执的调用还没开始跑：写会话状态同一个词，不写「正在运行」。
function currentClause(steps: ProcessStep[], cwd: string | null, t: Dict, waiting: boolean): { text: string; toolId: string | null } | null {
  const last = steps[steps.length - 1];
  // 逐块流进来的思考排在末尾 = 此刻正在想。整条落盘的思考写完才出现，不算。
  if (!waiting && last?.kind === "thinking" && last.streaming) return { text: t.chat.reasoningLive, toolId: null };
  for (let index = steps.length - 1; index >= 0; index -= 1) {
    const step = steps[index];
    if (step.kind !== "tool" || step.result) continue;
    const item = step.call;
    if (waiting) return { text: t.vocab.request.approval, toolId: item.id };
    const kind = item.kind;
    const doing = t.chat.turnToolDoing;
    if (kind === "run") return { text: doing.run, toolId: item.id };
    if (kind === "image") return { text: doing.image, toolId: item.id };
    if (isCompareTool(item)) return { text: doing.compare, toolId: item.id };
    if (isChoicesTool(item)) return { text: doing.choices, toolId: item.id };
    if (isFormTool(item)) return { text: doing.form, toolId: item.id };
    if (isViewTool(item)) return { text: doing.view, toolId: item.id };
    if (isCopyTool(item)) return { text: doing.copy, toolId: item.id };
    const subject = clip(toolSummary(item, cwd).replace(/\/ /g, "/"));
    const verb = kind === "read" || kind === "edit" || kind === "write" || kind === "search" || kind === "web" ? doing[kind] : null;
    return { text: verb && subject ? verb(subject) : doing.other, toolId: item.id };
  }
  return null;
}

/// 在跑时的组头（做法取自 Orca native-chat 的 nativeChatToolRunHeader，MIT）：一句进行时的分类计数，
/// 按类型首次出现的顺序、在跑的那条也算进去（「正在读取 7 个文件、运行 8 条命令」），结束时同一位置换成
/// 完成态的「读取了 7 个文件 · 已运行 8 条命令」，字不跳行；后面一截小号灰字是最新那次调用，命令写命令本身
///（剥掉「cd 目录 &&」前缀，同运行条），别的工具写对象。组收着也看得出此刻在干什么。
function liveHead(tools: ToolStep[], cwd: string | null, t: Dict): { sentence: string; latest: string | null } {
  const counts = new Map<ToolTally, number>();
  for (const { call } of tools) {
    const tally = toolTally(call.kind, call.name);
    counts.set(tally, (counts.get(tally) ?? 0) + 1);
  }
  const sentence = t.chat.turnToolLiveSentence([...counts].map(([kind, count]) => t.chat.turnToolLive[kind](count)));
  const last = tools[tools.length - 1].call;
  const latest = last.detail?.kind === "command"
    ? clip(last.detail.command.split("\n")[0].replace(/^cd\s+("[^"]*"|'[^']*'|[^\s&]+)\s+&&\s*/, ""))
    : clip(toolSummary(last, cwd).replace(/\/ /g, "/"));
  return { sentence, latest: latest || null };
}

/// 已完成部分：按类型首次出现的顺序每类一条，有失败的附「（N 失败）」。思考不计数（Kimi 同）。
/// 只数真正跑完的调用（有回执、且不是被打断的）。没等到回执的不计入「已运行」：它要么
/// 还在跑、还在等批准，要么被打断了——此前段一结束就把它们全算成已完成，等审批的那次
/// 调用也被写进「已运行 N 条命令」（走查 A4）。被打断的另起一句交代。
function doneClauses(tools: ToolStep[], skip: string | null, t: Dict): string[] {
  const counts = new Map<ToolTally, { done: number; failed: number }>();
  for (const { call: tool, result } of tools) {
    if (tool.id === skip) continue;
    if (!result || result.interrupted) continue;
    const tally = toolTally(tool.kind, tool.name);
    const entry = counts.get(tally) ?? { done: 0, failed: 0 };
    entry.done += 1;
    if (result.is_error) entry.failed += 1;
    counts.set(tally, entry);
  }
  return [...counts.entries()].map(([kind, { done, failed }]) =>
    t.chat.turnToolSummaries[kind](done) + (failed > 0 ? t.chat.turnToolFailed(failed) : ""));
}

/// 没跑完的调用数：没有回执，或回执标了被打断。只在这一段已经不在进行时才有意义。
function interruptedCount(tools: ToolStep[]): number {
  return tools.filter(({ result }) => !result || result.interrupted).length;
}

/// 回合级折叠（设置「消息自动折叠」，对照 Kimi 的 TurnFold）：一整段回复跑完后，最终回答
/// 之前的全部工作过程（思考、工具、活动汇总、中途的话）收成「用时 2 分 13 秒」一行，整行带底线，
/// 兼作回合分隔（回合状态栏的做法取自 Orca native-chat 的 NativeChatWorkingStatus，MIT）。
/// 只在回合结束后由 Transcript 套上；运行中不套，过程照常平铺。默认收起，开合按回复记忆。
///
/// 收起和展开画的是两份：收起时只画 `outside`（回答、提问回执、子任务、计划，交付卡排在回答下面），排在栏下面；
/// 展开时画 `children`，整个回合按发生顺序原样排回来（卡片回到原位）。原先是把过程搬进栏里、留下的东西排在栏后，
/// 展开后先后顺序是乱的（做法取自 Orca native-chat 的 native-chat-turn-fold：折叠只是不画某些行，行不挪位，MIT）。
const NO_IDS: readonly string[] = [];
/** markIds：收起时看不见的条目 id。离开期间的第一条新消息藏在里面时，「新消息」分隔线画在折叠栏上方（newRows.tsx）。 */
export function ReplyFold({ id, durationMs, outside = null, markIds = NO_IDS, children }: { id: string; durationMs: number | null; outside?: ReactNode; markIds?: readonly string[]; children: ReactNode }) {
  const t = useT();
  const [open, setOpen] = useRememberedOpen(`reply:${id}`, false);
  const summary = durationMs !== null && durationMs >= 1000 ? t.chat.replyWorked(durationText(durationMs, t)) : t.chat.turnWorked;
  const fold = (
    <div className={"turn-fold is-reply" + (open ? " is-open" : "")}>
      <button type="button" className="turn-fold-head" aria-expanded={open} onClick={() => setOpen(!open)}>
        <span className="turn-fold-summary">{summary}</span>
        <span className="chat-tool-chevron">›</span>
      </button>
      {open && <div className="turn-fold-body">{children}</div>}
    </div>
  );
  return open ? fold : <><NewRowsFoldMark ids={markIds} />{fold}{outside}</>;
}

export const TurnFold = memo(function TurnFold({ id, steps, durationMs, activity = "idle", aside = null, children }: {
  id: string;
  /** 这一段的思考与工具调用（工具带着回执）。终端会话见 processStepsOfChat，对话会话见 journalSteps。 */
  steps: ProcessStep[];
  durationMs: number | null;
  /** 这一段此刻的活动态：在跑 / 停在审批或提问上 / 已不在进行。 */
  activity?: TurnActivity;
  /** 收起时也露在组头下面的：子任务块（派了谁、跑没跑完，取自 Orca native-chat 的 standaloneRows，MIT）。 */
  aside?: ReactNode;
  children: ReactNode;
}) {
  const t = useT();
  const cwd = useContext(ChatCwdContext);
  // 在跑和在等人都算「这一段还在进行」：等审批时收起并写成完成态，等于说它已经做完了。
  const running = activity !== "idle";
  // 运行中也收起，读者点开才展开，开合记在会话里（Orca native-chat 生产入口 expandSignal 传 false，MIT）。
  // 原先照 Kimi「进行中展开、结束收起」：跑几十次工具的回合运行时摊满一屏、正文被推出视口，结束时又整段塌掉
  //（2026-12-04 长回合样稿对照，选定收起版）。
  const [open, setOpen] = useRememberedOpen(`fold:${id}`, false, (target) => steps.some((step) => step.id === target || (step.kind === "tool" && step.result?.id === target)));

  const tools = steps.filter((step): step is Extract<ProcessStep, { kind: "tool" }> => step.kind === "tool");
  // 在跑（不是等批准）且有调用：组头写一句进行时的分类计数，后面小字是最新那次调用（见 liveHead）。
  const activeTools = activity === "running" ? tools.filter(({ result }) => !result || result.background) : [];
  const live = activeTools.length > 0 ? liveHead(activeTools, cwd, t) : null;
  if (live) {
    return (
      <div className={"turn-fold is-running is-live" + (open ? " is-open" : "")}>
        <button type="button" className="turn-fold-head" aria-expanded={open} aria-live="polite" onClick={() => setOpen(!open)}>
          <span className="turn-fold-sentence">{live.sentence}</span>
          {live.latest && <span className="turn-fold-latest">{live.latest}</span>}
          <span className="chat-tool-chevron">›</span>
        </button>
        {open ? <div className="turn-fold-body">{children}</div> : <><FoldImageStrip tools={tools} />{aside}</>}
      </div>
    );
  }
  let lead: string | null = null;
  let rest: string[];
  let time: string | null = null;
  if (running) {
    const current = currentClause(steps, cwd, t, activity === "waiting");
    lead = current?.text ?? null;
    // 运行中不计时：常驻运行条已经在走表，同一件事只在一处跳（也省掉每秒重渲染整段对话）。
    rest = doneClauses(tools, current?.toolId ?? null, t);
  } else {
    rest = doneClauses(tools, null, t);
    const stopped = interruptedCount(tools);
    if (stopped > 0) rest.push(t.chat.turnToolInterrupted(stopped));
    if (durationMs !== null && durationMs >= 1000) time = fmtSpan(durationMs);
  }
  // 整段只有思考没有工具时，完成态没有可数的动作，用「思考过程」起头，免得摘要只剩一个时长。
  if (!running && rest.length === 0 && tools.length === 0) rest = [t.chat.reasoning];
  const clauses = [...(lead ? [lead] : []), ...rest];

  return (
    <div className={"turn-fold" + (open ? " is-open" : "") + (running ? " is-running" : "")}>
      <button type="button" className="turn-fold-head" aria-expanded={open} onClick={() => setOpen(!open)}>
        <span className="turn-fold-summary">
          {clauses.length === 0 && !time && t.chat.turnWorked}
          {/* 运行中：当前动作是正文色，已完成部分与计时弱一档（Kimi 的 faint 子句）。 */}
          {lead && <span className="turn-fold-lead">{lead}</span>}
          {(lead ? rest : clauses).map((clause, index) => (
            <span key={index} className={running ? "turn-fold-faint" : undefined}>{(index > 0 || lead) ? " · " : ""}{clause}</span>
          ))}
          {time && <span className="turn-fold-faint">{clauses.length > 0 ? " · " : ""}{time}</span>}
        </span>
        <span className="chat-tool-chevron">›</span>
      </button>
      {open ? <div className="turn-fold-body">{children}</div> : <><FoldImageStrip tools={tools} />{aside}</>}
    </div>
  );
});
