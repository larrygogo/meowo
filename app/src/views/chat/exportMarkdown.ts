/// 把对话导出成 Markdown（对照 Kimi 会话菜单的「复制全部对话为 Markdown / 仅复制最终总结」）。
///
/// 只留「人说的话」与「agent 的正文回复」：工具调用、思考过程、终端回显、后台任务通知都不进——
/// 贴进文档 / Issue 时那些是噪音，要看过程回 Meowo 里看。用户消息的取舍与右侧消息目录同口径
/// （userNavEntries）：只剩免责声明的本地命令、后台任务通知、跨会话消息不是用户写的，跳过。
import type { ChatItem } from "../../api";
import { splitUserText } from "./Message";
import { parseUserText } from "./localCommand";

/** 用户消息的正文：剥掉本地命令外壳与粘贴图片的占位符；不是用户亲手写的返回 null。 */
function userBody(raw: string): string | null {
  const parts = parseUserText(raw);
  if (parts.local && !parts.text.trim()) {
    // 纯本地命令（/model 之类）：命令本身是用户敲的，留一行；通知 / 跨会话消息不算。
    const command = parts.commands[0];
    if (!command) return null;
    const name = command.name.startsWith("/") ? command.name : `/${command.name}`;
    return command.args ? `${name} ${command.args}` : name;
  }
  const { body } = splitUserText(parts.text);
  const text = body.replace(/\[Image #\d+\]/g, "").trim();
  return text || null;
}

/** 导出要的一句话：谁说的、原文。终端会话由 ChatItem 换（conversationLinesOfChat），对话会话由日志条目换
 *  （chatsession/journalFacts 的 journalConversationLines）。 */
export type ConversationLine = { role: "user" | "agent"; text: string };

export function conversationLinesOfChat(items: readonly ChatItem[]): ConversationLine[] {
  const out: ConversationLine[] = [];
  for (const item of items) {
    if (item.type === "user_text") out.push({ role: "user", text: item.text });
    else if (item.type === "assistant_text") out.push({ role: "agent", text: item.text });
  }
  return out;
}

export function transcriptMarkdown(
  items: readonly ChatItem[],
  labels: { title: string; user: string; agent: string },
): string {
  return linesMarkdown(conversationLinesOfChat(items), labels);
}

export function linesMarkdown(
  lines: readonly ConversationLine[],
  labels: { title: string; user: string; agent: string },
): string {
  const blocks: string[] = [`# ${labels.title}`];
  for (const line of lines) {
    if (line.role === "user") {
      const body = userBody(line.text);
      if (body) blocks.push(`**${labels.user}**\n\n${body}`);
    } else {
      const text = line.text.trim();
      if (text) blocks.push(`**${labels.agent}**\n\n${text}`);
    }
  }
  return `${blocks.join("\n\n---\n\n")}\n`;
}

/** 最后一条 agent 正文回复（「仅复制最终总结」）；还没有回复时 null。 */
export function finalAnswer(items: readonly ChatItem[]): string | null {
  return finalLine(conversationLinesOfChat(items));
}

export function finalLine(lines: readonly ConversationLine[]): string | null {
  for (let index = lines.length - 1; index >= 0; index -= 1) {
    const line = lines[index];
    if (line.role === "agent" && line.text.trim()) return line.text.trim();
  }
  return null;
}
