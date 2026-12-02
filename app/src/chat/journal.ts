import type { ChatItem } from "../api";
import type { JournalBatch } from "../generated/contracts/JournalBatch";
import type { JournalItem } from "../generated/contracts/JournalItem";
import type { JournalToolState } from "../generated/contracts/JournalToolState";
import type { ToolDetail } from "../generated/contracts/ToolDetail";
import type { ToolKind } from "../generated/contracts/ToolKind";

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
      this.merge(batch);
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

  private merge(batch: JournalBatch) {
    for (const item of batch.items) {
      const prev = this.items.get(item.id);
      if (!prev || prev.seq <= item.seq) this.items.set(item.id, item);
    }
  }

  list(): JournalItem[] {
    return [...this.items.values()].sort((a, b) => a.ord - b.ord);
  }
}

function stamp(ms: number): string {
  return new Date(ms).toISOString().replace(/\.\d{3}Z$/, "Z");
}

function pushTool(
  out: ChatItem[],
  item: JournalItem,
  use: { name: string; kind: ToolKind; summary: string; detail?: ToolDetail },
  result: { text: string; state: JournalToolState; exitCode?: number },
) {
  const timestamp = stamp(item.createdAt);
  out.push({ type: "tool_use", id: item.id, timestamp, name: use.name, kind: use.kind, summary: use.summary, ...(use.detail ? { detail: use.detail } : {}) });
  if (result.state === "running") return;
  out.push({
    type: "tool_result",
    id: `${item.id}:result`,
    timestamp,
    tool_use_id: item.id,
    text: result.text,
    is_error: result.state === "failed",
    ...(result.exitCode != null ? { exit_code: result.exitCode } : {}),
    ...(result.state === "interrupted" ? { interrupted: true } : {}),
  });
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
      case "tool_call":
        pushTool(
          out,
          item,
          { name: body.name, kind: body.toolKind ?? "other", summary: body.title, detail: body.detail },
          { text: body.output ?? "", state: body.state, exitCode: body.exitCode },
        );
        break;
      case "diff": {
        // 只新建文件的是「写入」，其余是「编辑」（与终端会话的 apply_patch 解析一致）。
        const kind: ToolKind = body.files.length > 0 && body.files.every((f) => f.op === "add") ? "write" : "edit";
        const detail: ToolDetail | undefined = body.files.length > 0 ? { kind: "patch", files: body.files } : undefined;
        pushTool(out, item, { name: "apply_patch", kind, summary: body.files.map((f) => f.path).join(", "), detail }, { text: "", state: body.state });
        break;
      }
      case "status":
        if (body.presentation === "compaction") out.push({ type: "meta", id, timestamp, kind: "compact" });
        else if (body.presentation === "interrupted") out.push({ type: "meta", id, timestamp, kind: "interrupted" });
        else if (body.presentation === "error") out.push({ type: "turn_error", id, timestamp, label: body.label ?? "", text: body.text });
        break;
      case "turn":
        break;
    }
  }
  return out;
}
