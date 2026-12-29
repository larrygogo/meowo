import { createContext, useContext, useMemo, useState } from "react";
import type { ChatItem, SubagentRun } from "../../api";
import { useT } from "../../i18n";
import { ChatMarkdown } from "../ChatMarkdown";
import { ChatActionsContext } from "./chatActions";
import { useRememberedDetails } from "./foldMemory";
import { TodoBadge } from "./TodoBadge";
import { Transcript } from "./Transcript";
import type { TurnActivity } from "./toolState";
import type { ToolCall } from "./toolSteps";

export type SubagentOutcome = {
  running: number;
  completed: number;
  failed: number;
  background_running?: boolean;
  interrupted?: boolean;
};

export type SubagentSummary = { tone: string; text: string; note?: string };

/// 当前时间线所在的委派链（各层子任务块的调用 id）。fork 子任务的侧车会带着「派出自己」
/// 的那条调用（与主链同 id），后端已经滤掉（read_subagent_chat）；这里再兜一层：链上已有的
/// id 不再渲染子任务块，否则展开又拉回同一份侧车，自己套自己无限嵌套（用户实拍反馈）。
/// 侧车格式再变时宁可少显示一条回声，也不能把对话页撑爆。
export const SubagentAncestors = createContext<ReadonlySet<string>>(new Set());

/// 一次子任务委派的分支状态文案。
export function statusText(status: string, t: ReturnType<typeof useT>): string {
  if (status === "completed") return t.chat.subagentCompleted;
  if (status === "failed") return t.chat.subagentFailed;
  return t.chat.subagentRunning;
}

/// 状态标记。图标与标题栏进度面板同一套徽章(TodoBadge,用户指定):进行中是旋转的
/// 绿色缺口圆环——静态文字看不出「还在动」，而这正是用户盯着它的原因。
/// 不再画胶囊底：行里只有标题该抢眼，状态靠徽章和状态色文字认。单个子任务跑完只留勾，
/// 「已完成」三个字和时长放在一起是重复的；一批的计数（「2 完成 · 1 失败」）照常写出来。
export function StatusBadge({ tone, text, quiet }: { tone: string; text: string; quiet?: boolean }) {
  return (
    <span className={"chat-subagent-status is-" + tone}>
      {/* 已中断用待办同款的空圈：它没有完成，也不是失败。 */}
      <TodoBadge status={tone === "running" ? "in_progress" : tone === "interrupted" ? "pending" : tone} small />
      {quiet ? <span className="chat-subagent-sr">{text}</span> : text}
    </span>
  );
}

/// 侧车流开头那条用户消息是派活时的任务说明（主 agent 写给子代理的），不是用户说的话：
/// 抽出来单独画成说明卡，不按用户气泡靠右显示（2026-12-09 改版：原样塞进时间线，看着像用户自己发的）。
export function splitPrompt(items: ChatItem[]): { prompt: string | null; rest: ChatItem[] } {
  const first = items.findIndex((item) => item.type !== "meta");
  const head = first >= 0 ? items[first] : null;
  if (head?.type !== "user_text" || !head.text.trim()) return { prompt: null, rest: items };
  return { prompt: head.text, rest: [...items.slice(0, first), ...items.slice(first + 1)] };
}

/// 任务说明卡：默认收成三行，点一下看全文。说明往往是一大段要求，全铺开会把过程推远。
function SubagentPrompt({ text }: { text: string }) {
  const t = useT();
  const [full, setFull] = useState(false);
  return (
    <div className={"chat-subagent-prompt" + (full ? " is-full" : "")}>
      <div className="chat-subagent-section">{t.chat.subagentPrompt}</div>
      <button type="button" className="chat-subagent-prompt-text" aria-expanded={full} onClick={() => setFull((v) => !v)}>
        {text}
      </button>
    </div>
  );
}

/// 子任务时间线容器。就地展开态由样式限高内滚；整页 / 切换视图态下不限高，跟着外层自然滚动。
function SubagentTimeline({
  sessionId, items, launchId, running, ancestors: explicitAncestors,
}: {
  sessionId: number;
  items: ChatItem[];
  launchId: string;
  running: boolean;
  ancestors?: ReadonlySet<string>;
}) {
  const t = useT();
  const contextAncestors = useContext(SubagentAncestors);
  const baseAncestors = explicitAncestors ?? contextAncestors;
  const chain = useMemo(() => new Set(baseAncestors).add(launchId), [baseAncestors, launchId]);
  const { prompt, rest } = useMemo(() => splitPrompt(items), [items]);
  if (items.length === 0) return <div className="chat-subagent-hint">{t.chat.subagentEmpty}</div>;
  return (
    <>
      {prompt && <SubagentPrompt text={prompt} />}
      {rest.length > 0 && (
        <div className="chat-subagent-scroll">
          <SubagentAncestors.Provider value={chain}>
            {/* 子任务时间线只作查看，断开主会话的 ChatActionsContext（见 chatActions.ts），
                免得出错卡「继续」、撤回、选择/表单卡把动作发进主会话。 */}
            <ChatActionsContext.Provider value={null}>
              {/* 子任务自己的时间线：它还在跑时，里面没回执的调用才算在跑。 */}
              <Transcript sessionId={sessionId} items={rest} activity={running ? "running" : "idle"} />
            </ChatActionsContext.Provider>
          </SubagentAncestors.Provider>
        </div>
      )}
    </>
  );
}

/// 结局统计 → 徽标。多个分支时报出数量，单个只说状态。
/// background_running：子代理交了结论、它派出的后台活儿还在跑（claude「is waiting on its own background
/// work」）。按完成算，另给次行小字 note；不算进行中——本机实拍 9 次里 4 次之后再无 finished（做空第二轮）。
/// interrupted：这个子任务被叫停了（codex 的 interrupt_agent），三个计数都是 0。没跑完，也不是失败。
export function outcomeBadge(
  outcome: SubagentOutcome,
  t: ReturnType<typeof useT>,
): SubagentSummary | null {
  if (outcome.interrupted) return { tone: "interrupted", text: t.chat.interrupted };
  const badge = tallyBadge(outcome, t);
  return badge && outcome.background_running ? { ...badge, note: t.chat.subagentBackgroundRunning } : badge;
}

function tallyBadge(
  outcome: { running: number; completed: number; failed: number },
  t: ReturnType<typeof useT>,
): { tone: string; text: string } | null {
  const known = outcome.running + outcome.completed + outcome.failed;
  if (known === 0) return null;
  const one = (tone: string, single: string, many: (n: number) => string) =>
    ({ tone, text: known > 1 ? many(known) : single });
  if (outcome.failed === known) return one("failed", t.chat.subagentFailed, t.chat.subagentTallyFailed);
  if (outcome.completed === known) return one("completed", t.chat.subagentCompleted, t.chat.subagentTallyCompleted);
  if (outcome.running === known) return one("running", t.chat.subagentRunning, t.chat.subagentTallyRunning);
  const parts = [
    outcome.completed && t.chat.subagentTallyCompleted(outcome.completed),
    outcome.failed && t.chat.subagentTallyFailed(outcome.failed),
    outcome.running && t.chat.subagentTallyRunning(outcome.running),
  ].filter(Boolean);
  return { tone: outcome.running ? "running" : "failed", text: parts.join(" · ") };
}

/// 统一计算子任务行 / 标签 / 详情页的状态徽标。
/// 展开取过侧车时优先用逐分支的实时状态；否则退回主链回执统计。
export function computeSubagentSummary({
  runs, outcome, settled, count, live, alive, t,
}: {
  runs: SubagentRun[] | null;
  outcome?: SubagentOutcome | null;
  settled?: boolean;
  count: number;
  live: TurnActivity;
  alive: boolean;
  t: ReturnType<typeof useT>;
}): SubagentSummary | null {
  const interrupted: SubagentSummary = { tone: "interrupted", text: t.chat.interrupted };
  if (runs?.length) {
    const tally = { completed: 0, failed: 0, running: 0 };
    for (const run of runs) {
      if (run.status === "completed" || run.status === "failed" || run.status === "running") {
        tally[run.status] += 1;
      }
    }
    // 侧车里写着在跑，可会话进程已经没了：它不会再有进展。
    if (tally.running > 0 && !alive) return interrupted;
    // 「后台仍在运行」只在主链回执里有：侧车只记到子代理停手（正常 end_turn，读出来就是 completed），
    // 不知道它派出的截图/命令还在跑。不并进来的话，卡片展开过一次次行就永远没了（2026-12-07 实拍：
    // 截图回归跑到 360/1565，卡片只剩「已完成」，用户找不到还在跑的东西）。子代理续上在跑时不挂。
    const badge = outcomeBadge({ ...tally, background_running: tally.running === 0 && outcome?.background_running === true }, t);
    if (badge) return badge;
  }
  if (outcome) {
    // 后台委派的启动回执只说「派出去了」；进程没了，「进行中」就不成立。
    if (outcome.running > 0 && !alive) return interrupted;
    return outcomeBadge(outcome, t);
  }
  // 回执还没写进主链 = 这批子任务派出去了还没回来。一批 fan-out 的结局要等整批结束
  // 才落盘，若只认回执，正在跑的那段时间反而什么都不显示——那恰是最该显示的时候。
  // 但所在回合已经不在进行（被打断、进程没了）时，它等不到回执了：已中断，不再计时。
  if (!settled) return live === "idle" ? interrupted : outcomeBadge({ running: count, completed: 0, failed: 0 }, t);
  return null;
}

/// 一批委派里的单个分支：开合按会话记住（与工具、思考、子任务本体同一套记忆）。
function SubagentBranch({ memoryKey, children }: { memoryKey: string; children: React.ReactNode }) {
  return <details className="chat-subagent-branch" {...useRememberedDetails(memoryKey)}>{children}</details>;
}

/// 回执正文里给主 agent 看的机器字段不是结论，去掉再显示：
/// - kimi 的子任务回执开头是 `agent_id: … status: … stop_reason: …` 几行，再一行 `[summary]`，之后才是报告（实拍回执）。
/// - claude 的 Agent 回执末尾可能附 `agentId: …（续接用）` 一行和 `<usage>…</usage>` 用量块。
/// 一律按行首锚定认：报告正文里引用到这些字样（比如在讲这段协议）时不能被误删。
export function conclusionBody(raw: string): string {
  let text = raw.replace(/\r\n/g, "\n");
  const head = /^(?:[ \t]*(?:[a-z_]+:[^\n]*)?\n)+[ \t]*\[summary\][ \t]*\n/.exec(text);
  if (head && /^[ \t]*agent_id:/.test(text)) text = text.slice(head[0].length);
  text = text.replace(/\n[ \t]*<usage>[\s\S]*?<\/usage>[ \t]*$/, "");
  text = text.replace(/\n[ \t]*agentId: [^\n]*$/, "");
  return text.trim();
}

export function SubagentDetailBody({
  sessionId, item, runs, loading, error, settled, conclusion, summary, alive, ancestors,
}: {
  sessionId: number;
  item: ToolCall;
  runs: SubagentRun[] | null;
  loading: boolean;
  error: string;
  settled?: boolean;
  conclusion?: string | null;
  summary: SubagentSummary | null;
  alive: boolean;
  ancestors?: ReadonlySet<string>;
}) {
  const t = useT();
  const isRunning = summary?.tone === "running";
  // 在跑、被叫停的没有结论可给；回执正文为空也不占位。
  const conclusionText = conclusion ? conclusionBody(conclusion) : "";
  const showConclusion = !!conclusionText && settled !== false && !isRunning && summary?.tone !== "interrupted";
  const subagent = item.subagent;
  return (
    <>
      {/* 已结束的先给结论：查看子任务多半是想知道它查出了什么，结论就在主链回执里、不用等侧车拉取；
          过程（侧车时间线）排在下面。 */}
      {showConclusion && (
        <div className="chat-subagent-conclusion" data-testid="subagent-conclusion">
          <div className="chat-subagent-section">{t.chat.subagentConclusion}</div>
          <div className="chat-subagent-conclusion-body chat-md"><ChatMarkdown text={conclusionText} /></div>
        </div>
      )}
      {showConclusion && <div className="chat-subagent-section is-process">{t.chat.subagentProcess}</div>}
      {loading && <div className="chat-subagent-hint">{t.chat.subagentLoading}</div>}
      {error && <div className="chat-subagent-hint is-error" role="alert">{error}</div>}
      {runs && (runs.length === 0
        ? <div className="chat-subagent-hint">{t.chat.subagentEmpty}</div>
        // 单个分支直接铺开；一次派一批（swarm 可达十几个）则每个分支各自折叠，
        // 否则一次展开会把十几条完整时间线全部倒进页面。
        : runs.length === 1
        ? <SubagentTimeline sessionId={sessionId} items={runs[0].items} launchId={item.id} running={runs[0].status === "running" && alive} ancestors={ancestors} />
        : runs.map((run, index) => (
          <SubagentBranch memoryKey={`subagent:${item.id}:branch:${run.label ?? index}`} key={run.label ?? index}>
            <summary>
              <span className="chat-subagent-branch-label">{run.label ?? `#${index + 1}`}</span>
              {run.status && <StatusBadge tone={run.status} text={statusText(run.status, t)} />}
              <span className="chat-subagent-branch-count">{t.chat.subagentSteps(run.items.length)}</span>
              <span className="chat-tool-chevron">›</span>
            </summary>
            <SubagentTimeline sessionId={sessionId} items={run.items} launchId={item.id} running={run.status === "running" && alive} ancestors={ancestors} />
          </SubagentBranch>
        )))}
      {/* 子代理的类型（general-purpose、explore…）是给想深究的人看的：收在过程末尾一行灰字，不占折叠行。 */}
      {subagent?.agent_type && <div className="chat-subagent-meta">{t.chat.subagentType(subagent.agent_type)}</div>}
    </>
  );
}
