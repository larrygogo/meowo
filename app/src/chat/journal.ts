import type { ChatItem } from "../api";
import type { JournalBatch } from "../generated/contracts/JournalBatch";
import type { JournalItem } from "../generated/contracts/JournalItem";
import type { ToolKind } from "../generated/contracts/ToolKind";

/**
 * 对话日志在界面这一侧的副本：按条目 id 收下推送来的当前状态，按 ord 排序。
 *
 * 推送的是改动过条目的完整状态，同一批收两次结果一样。手里的游标和批次的 `from` 对不上，
 * 说明漏了一批（窗口重挂、事件丢失），调用方用 `chat_journal_since` 补齐后再 apply。
 */
export class JournalTimeline {
  readonly sessionId: number;
  cursor = 0;
  private items = new Map<string, JournalItem>();

  constructor(sessionId: number) {
    this.sessionId = sessionId;
  }

  /** 收一批。返回 "applied" 收下了；"gap" 漏了前面的批次，没收，要先补齐；"ignored" 不是这条会话或是旧批次。 */
  apply(batch: JournalBatch): "applied" | "gap" | "ignored" {
    if (batch.sessionId !== this.sessionId) return "ignored";
    if (batch.reset) {
      this.items = new Map();
    } else if (batch.from > this.cursor) {
      return "gap";
    } else if (batch.cursor <= this.cursor) {
      // 补齐时已经拿到过的批次又推来了（since 和推送交错）。条目是完整状态，按 seq 取新的也行，
      // 但游标没前进就说明里面没有更新的内容。
      return "ignored";
    }
    for (const item of batch.items) {
      const prev = this.items.get(item.id);
      if (!prev || prev.seq <= item.seq) this.items.set(item.id, item);
    }
    this.cursor = Math.max(this.cursor, batch.cursor);
    return "applied";
  }

  list(): JournalItem[] {
    return [...this.items.values()].sort((a, b) => a.ord - b.ord);
  }
}

function stamp(ms: number): string {
  return new Date(ms).toISOString().replace(/\.\d{3}Z$/, "Z");
}

function toolKind(name: string): ToolKind {
  if (name === "shell") return "run";
  if (name === "web_search") return "web";
  if (name === "apply_patch") return "edit";
  return "other";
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
      case "diff": {
        const isDiff = body.kind === "diff";
        const name = isDiff ? "apply_patch" : body.name;
        const summary = body.kind === "diff"
          ? (body.files.length === 1 ? body.files[0].path : `${body.files.length} 个文件`)
          : body.title;
        out.push({ type: "tool_use", id, timestamp, name, kind: toolKind(name), summary });
        if (body.state !== "running") {
          const text = body.kind === "diff" ? body.files.map((f) => f.patch).join("\n") : (body.output ?? "");
          const exitCode = body.kind === "tool_call" ? body.exitCode : undefined;
          out.push({
            type: "tool_result",
            id: `${id}:result`,
            timestamp,
            tool_use_id: id,
            text,
            is_error: body.state === "failed",
            ...(exitCode != null ? { exit_code: exitCode } : {}),
          });
        }
        break;
      }
      case "status":
        if (body.presentation === "compaction") out.push({ type: "meta", id, timestamp, kind: "compact" });
        else if (body.presentation === "interrupted") out.push({ type: "meta", id, timestamp, kind: "interrupted" });
        else if (body.presentation === "error") out.push({ type: "turn_error", id, timestamp, label: "出错", text: body.text });
        break;
      case "turn":
        break;
    }
  }
  return out;
}
