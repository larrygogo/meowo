import type { ChatItem } from "../api";
import type { JournalBatch } from "../generated/contracts/JournalBatch";
import type { JournalBody } from "../generated/contracts/JournalBody";
import type { JournalItem } from "../generated/contracts/JournalItem";
import type { JournalToolState } from "../generated/contracts/JournalToolState";
import type { SubagentLocator } from "../generated/contracts/SubagentLocator";
import type { ToolDetail } from "../generated/contracts/ToolDetail";
import type { ToolKind } from "../generated/contracts/ToolKind";
import type { Dict } from "../i18n/zh";

export function isHandover(kind: string): kind is keyof Dict["delegation"]["handover"] {
  return kind === "delegated" || kind === "reassigned" || kind === "delegationFailed" || kind === "delegationUnconfirmed";
}

/** 对话里换引擎的分隔行：label 是「原来的\n现在的」两个名字，按界面语言拼句子。读不懂就照写后端的原文。 */
export function engineSwitchText(label: string | undefined, text: string, t: Pick<Dict, "chat">): string {
  const [from, to] = (label ?? "").split("\n");
  return from && to ? t.chat.engineSwitched(from, to) : text;
}

function liveBackground(item: JournalItem) {
  return item.body.kind === "tool_call" && item.body.background && item.body.state === "running";
}

/**
 * 对话日志在界面这一侧的副本：按条目 id 收下推送来的当前状态，按 ord 排序。
 *
 * 推送的是改动过条目的完整状态，同一批收两次结果一样。手里的游标和批次的 `from` 对不上，
 * 说明漏了一批（窗口重挂、事件丢失），调用方用 `chat_journal_since` 补齐后再 apply。
 *
 * 快照（reset）回来之前收到的推送先存着，快照到了再按顺序补进来：快照可能比这些推送更早
 * 读的库，直接丢掉会少内容。比手里旧的快照（游标更小）不收，免得条目回退。
 */
export class JournalTimeline {
  readonly sessionId: number;
  cursor = 0;
  /** 收到过快照：之后的漏批才需要补齐。 */
  ready = false;
  /**
   * 窗口下沿（显示顺序 ord）：长会话首开只取尾部一页，下沿以下的条目还没读进来；推送、补齐里
   * 落在下沿以下的（更早条目的晚到更新）不收，免得孤零零插在顶上。null = 已经读到最早一条。
   */
  floor: number | null = null;
  /** 下沿前面还有更早的条目（「加载更早」）。 */
  hasMore = false;
  private items = new Map<string, JournalItem>();
  private early: JournalBatch[] = [];

  constructor(sessionId: number) {
    this.sessionId = sessionId;
  }

  /**
   * 收一批。返回 "applied" 收下了；"gap" 漏了前面的批次要补齐（普通批次没收；快照收下了，
   * 但它之前存着的推送有接不上的）；"ignored" 不是这条会话、旧批次，或快照前先存着。
   */
  apply(batch: JournalBatch): "applied" | "gap" | "ignored" {
    if (batch.sessionId !== this.sessionId) return "ignored";
    if (batch.reset) {
      if (this.ready && batch.cursor < this.cursor) return "ignored";
      this.items = new Map();
      this.floor = null;
      this.merge(batch);
      this.setEdge(batch);
      this.cursor = batch.cursor;
      this.ready = true;
      // 存着的推送按游标先后重放（两条线程各自推送，到达顺序可能颠倒）；仍接不上的要补齐。
      const early = this.early.sort((a, b) => a.from - b.from);
      this.early = [];
      let gap = false;
      for (const pending of early) gap = this.apply(pending) === "gap" || gap;
      return gap ? "gap" : "applied";
    }
    if (!this.ready) {
      this.early.push(batch);
      return "ignored";
    }
    if (batch.from > this.cursor) return "gap";
    // 补齐时已经拿到过的批次又推来了（since 和推送交错）：游标没前进就没有新内容。
    if (batch.cursor <= this.cursor) return "ignored";
    this.merge(batch);
    this.cursor = batch.cursor;
    return "applied";
  }

  /**
   * 往上翻取回的前一页（不 reset）：前插，下沿往前推。游标不动（这一页是旧条目，不是新改动）。
   */
  prepend(batch: JournalBatch) {
    if (batch.sessionId !== this.sessionId || batch.reset) return;
    this.floor = null;
    this.merge(batch);
    this.setEdge(batch);
  }

  private setEdge(batch: JournalBatch) {
    this.hasMore = !!batch.hasMore;
    this.floor = this.hasMore && batch.items.length > 0 ? Math.min(...batch.items.map((item) => item.ord)) : null;
  }

  private merge(batch: JournalBatch) {
    // 被裁在分页窗口之前的回合和后台任务（batch.turns）：不受 floor 过滤，也不参与 floor 计算。
    // 这样长回合超过首屏分页时，回合行仍在线上，回合状态、计时起点与在跑工具都能拿到，
    // 而向上翻页（before = floor）不会把中间页跳过。
    for (const turn of batch.turns ?? []) {
      const prev = this.items.get(turn.id);
      if (!prev || prev.seq <= turn.seq) this.items.set(turn.id, turn);
    }
    for (const item of batch.items) {
      // 回合行（kind === "turn"）不画内容行，它可能在长回合里早就落在 floor 之前；
      // 回合结束时推送它的更新必须照收，否则前端会一直停在旧的 running 状态（2026-12-17）。
      const prev = this.items.get(item.id);
      // 转入后台的确认可能晚于首页快照，已知条目的终态也要收下来防止旧页把任务复活。
      if (this.floor !== null && item.ord < this.floor && item.body.kind !== "turn" && !prev && !liveBackground(item)) continue;
      if (!prev || prev.seq <= item.seq) this.items.set(item.id, item);
    }
  }

  list(): JournalItem[] {
    const { floor } = this;
    const items = [...this.items.values()];
    const visible = floor === null ? items : items.filter((i) => i.ord >= floor || i.body.kind === "turn" || liveBackground(i));
    return visible.sort((a, b) => a.ord - b.ord);
  }
}

function stamp(ms: number): string {
  return new Date(ms).toISOString().replace(/\.\d{3}Z$/, "Z");
}

function pushTool(
  out: ChatItem[],
  item: JournalItem,
  use: { name: string; kind: ToolKind; summary: string; detail?: ToolDetail; plan?: string },
  result: { text: string; state: JournalToolState; exitCode?: number; background?: boolean },
) {
  const timestamp = stamp(item.createdAt);
  out.push({ type: "tool_use", id: item.id, timestamp, name: use.name, kind: use.kind, summary: use.summary, ...(use.detail ? { detail: use.detail } : {}), ...(use.plan ? { plan: use.plan } : {}) });
  // 后台子代理在跑时已经有启动回执：照样给回执，由 markDelegation 记成在跑（同后端 journal::tool_items_with_plan）。
  // 后台命令在跑：启动回执照样给，回执上记一个在跑的后台任务（和终端会话解析后台命令启动回执的形状一样），
  // 停靠栏的「后台命令」据此认出它（同后端 journal::background_receipt）。
  const background = result.state === "running" && !!result.background && use.kind !== "agent";
  if (result.state === "running" && !(use.kind === "agent" && (result.background || result.text)) && !background) return;
  out.push({
    type: "tool_result",
    id: `${item.id}:result`,
    // 回执用跑完那一刻（同后端 journal::tool_items_with_plan）：和调用同一时刻的话耗时恒为 0、不显示。
    timestamp: stamp(item.updatedAt),
    tool_use_id: item.id,
    text: result.text,
    is_error: result.state === "failed",
    ...(result.exitCode != null ? { exit_code: result.exitCode } : {}),
    ...(result.state === "interrupted" ? { interrupted: true } : {}),
    ...(background ? { subagent: { running: 1, completed: 0, failed: 0 } } : {}),
  });
}

/**
 * 一次委派派出了几个子任务：子任务定位里的子会话数，没有按 1 个算（同后端 SubagentLocator::count）。
 * 定位由写日志的适配器填，这里不认各家的字段名。
 */
export function delegatedCount(locator: SubagentLocator | null | undefined): number {
  return Math.max(locator?.threads?.length ?? 0, 1);
}

/** 派子代理的工具卡画成子任务块：调用上挂任务描述，回执上挂结局（同后端 journal::mark_delegation）。 */
function markDelegation(out: ChatItem[], from: number, title: string, count: number, state: JournalToolState) {
  for (let i = from; i < out.length; i++) {
    const chat = out[i];
    if (chat.type === "tool_use") out[i] = { ...chat, subagent: { description: title, agent_type: null, count } };
    else if (chat.type === "tool_result") {
      out[i] = {
        ...chat,
        subagent: {
          running: state === "running" ? count : 0,
          completed: state === "completed" ? count : 0,
          failed: state === "failed" ? count : 0,
          ...(state === "interrupted" ? { interrupted: true } : {}),
        },
      };
    }
  }
}

/** 计划卡标题：正文第一行非空文字，去掉 Markdown 标题井号，最多 80 字（同后端 plan_title）。 */
export function planTitle(text: string): string {
  const line = text.split("\n").map((l) => l.trim().replace(/^#+/, "").trim()).find((l) => l.length > 0) ?? "";
  return Array.from(line).slice(0, 80).join("");
}

/** 审批/提问记录行的 kind：`request:` 加条目原文（同后端 journal::request_kind）。 */
export function requestKind(body: JournalBody): string {
  return `request:${JSON.stringify(body)}`;
}

export type RequestRecord = {
  /** allow / allow_always / deny / answered / cancelled */
  outcome: "allow" | "allow_always" | "deny" | "answered" | "cancelled";
  question: boolean;
  plan: boolean;
  /** 一行摘要：Agent 的说明，没有就是命令、路径或工具名；提问是答案。 */
  text: string;
};

/** 反解审批/提问记录行；不是记录行返回 null。 */
export function parseRequestKind(kind: string): RequestRecord | null {
  if (!kind.startsWith("request:")) return null;
  try {
    return requestRecord(JSON.parse(kind.slice("request:".length)));
  } catch {
    return null;
  }
}

/** 答过、撤回的请求条目 → 记录行的结论与摘要（新时间线直接拿条目用，手机页经 parseRequestKind）。 */
export function requestRecord(body: Extract<JournalBody, { kind: "request" }>): RequestRecord {
  const question = body.requestKind === "question";
  const plan = body.subject === "plan";
  const outcome: RequestRecord["outcome"] = body.state === "cancelled" ? "cancelled"
    : question ? "answered"
    : body.answer === "allow_always" ? "allow_always"
    : body.answer === "deny" ? "deny" : "allow";
  // 计划审批：计划标题（正文第一行），工具名 ExitPlanMode 对人没有意义。
  let text = plan && body.plan ? planTitle(body.plan) : body.title !== body.toolName ? body.title : "";
  if (question && outcome === "answered") {
    try {
      text = Object.values(JSON.parse(body.answer ?? "{}") as Record<string, unknown>).map(String).join("；");
    } catch {
      // 答案不是 JSON：留标题
    }
  } else if (!text) {
    try {
      const input = JSON.parse(body.input) as Record<string, unknown>;
      const hint = ["command", "file_path", "path", "url"].map((k) => input[k]).find((v) => typeof v === "string");
      text = typeof hint === "string" ? hint : body.toolName;
    } catch {
      text = body.toolName;
    }
  }
  return { outcome, question, plan, text: Array.from(text.split("\n")[0]).slice(0, 120).join("") };
}

/** 重试分隔行的 kind（同后端 journal::retry_kind）。 */
export function retryKind(label: string | null, text: string): string {
  return `retry:${JSON.stringify({ label, text })}`;
}

/** 反解重试分隔行；不是重试行返回 null。 */
/** 普通提示行的 meta kind：`notice:` 加原文（meta 只有 kind 一个字段，同 retry:）。 */
export function noticeKind(text: string): string {
  return `notice:${text}`;
}

export function parseNoticeKind(kind: string): string | null {
  return kind.startsWith("notice:") ? kind.slice("notice:".length) : null;
}

export function parseRetryKind(kind: string): { label: string | null; text: string } | null {
  if (!kind.startsWith("retry:")) return null;
  try {
    const v = JSON.parse(kind.slice("retry:".length)) as { label?: unknown; text?: unknown };
    return { label: typeof v.label === "string" ? v.label : null, text: typeof v.text === "string" ? v.text : "" };
  } catch {
    return { label: null, text: "" };
  }
}

/**
 * 日志条目 → 现有时间线认的 ChatItem（第一期复用现有的消息、工具卡片）。规则与后端
 * journal::to_chat_items 相同：手机页走后端那份，桌面走这份，两边显示一致。
 */
export function journalToChatItems(items: JournalItem[]): ChatItem[] {
  const out: ChatItem[] = [];
  for (const item of items) {
    const id = item.id;
    const timestamp = stamp(item.createdAt);
    const body = item.body;
    switch (body.kind) {
      case "message":
        if (!body.text.trim()) break;
        if (body.role === "user") {
          out.push({ type: "user_text", id, timestamp, text: body.text, ...(item.turnId ? { turn_id: item.turnId } : {}) });
        } else if (body.role === "assistant") {
          // 进行中也给定稿类型：reducer 会把相邻的增量并进上一条正文，两条回复会粘成一条。
          out.push({ type: "assistant_text", id, timestamp, text: body.text });
        } else {
          out.push({ type: body.state === "running" ? "reasoning_delta" : "reasoning", id, timestamp, text: body.text });
        }
        break;
      case "tool_call": {
        const from = out.length;
        pushTool(
          out,
          item,
          { name: body.name, kind: body.toolKind ?? "other", summary: body.title, detail: body.detail },
          { text: body.output ?? "", state: body.state, exitCode: body.exitCode, background: body.background },
        );
        if (body.toolKind === "agent") markDelegation(out, from, body.title, delegatedCount(body.subagent), body.state);
        break;
      }
      case "diff": {
        // 只新建文件的是「写入」，其余是「编辑」（与终端会话的 apply_patch 解析一致）。
        const kind: ToolKind = body.files.length > 0 && body.files.every((f) => f.op === "add") ? "write" : "edit";
        const detail: ToolDetail | undefined = body.files.length > 0 ? { kind: "patch", files: body.files } : undefined;
        pushTool(out, item, { name: "apply_patch", kind, summary: body.files.map((f) => f.path).join(", "), detail }, { text: "", state: body.state });
        break;
      }
      case "status":
        if (body.presentation === "compaction") out.push({ type: "meta", id, timestamp, kind: "compact" });
        else if (body.presentation === "interrupted" || isHandover(body.presentation)) out.push({ type: "meta", id, timestamp, kind: body.presentation });
        else if (body.presentation === "error") out.push({ type: "turn_error", id, timestamp, label: body.label ?? "", text: body.text });
        // 计划：带计划正文的工具卡，底栏「计划」面板照常读到（latestPlan）。
        else if (body.presentation === "plan") pushTool(out, item, { name: "update_plan", kind: "other", summary: planTitle(body.text), plan: body.text }, { text: "", state: "completed" });
        // 正在重试：分隔行，编码同后端 journal::retry_kind。
        else if (body.presentation === "retry") out.push({ type: "meta", id, timestamp, kind: retryKind(body.label ?? null, body.text) });
        else if (body.presentation === "clear") out.push({ type: "meta", id, timestamp, kind: "context-cleared" });
        // notice 和读不懂的 presentation：按普通提示行显示（契约 JournalBody 的约定），编码同后端 journal::notice_kind。
        else if (body.text || body.label) out.push({ type: "meta", id, timestamp, kind: noticeKind(body.text || body.label || "") });
        break;
      // 答过、撤回的审批和提问：一行记录（同后端）。等待中的卡由审批表弹出，这里不重复画。
      case "request":
        if (body.state !== "pending") out.push({ type: "meta", id, timestamp, kind: requestKind(body) });
        break;
      case "turn":
        break;
    }
  }
  return out;
}
