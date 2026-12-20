import type { ChatCommandDto } from "../../generated/contracts/ChatCommandDto";
import type { ChatModeCommand } from "../../generated/contracts/ChatModeCommand";
import type { SlashCommand } from "../../generated/contracts/SlashCommand";

/**
 * 对话界面会话（history.acp）的斜杠命令：列表 = Meowo 自己执行的几条 + Agent 自己报的目录
 * （ChatHistoryDto.acpCommands）。
 *
 * Meowo 自己执行的（取自 Orca（MIT）的做法，各家能用哪几条由插件和 Agent 报的能力决定）：
 * - `/model`、`/effort` 打开模型和思考档选择，带参数直接切；
 * - `/plan`、`/default` 切模式（插件声明了才列，见 ChatUi.chat_host_commands）；
 * - `/clear` 清空上下文：新开一个对话会话接替这一段；
 * - `/compact` 压缩上下文：交给宿主（Claude、ACP 发同名命令，Codex 走协议请求）；
 * - `/fork` 从这里分出一个新的对话会话（Agent 支持分叉才列）；
 * - `/resume` 打开会话搜索，只看这家 Agent 的会话；
 * - `/usage` 打开账号用量（插件声明了才列）。
 * 其余命令原样发给 Agent，由 Agent 自己执行。
 *
 * Agent 还没报目录时，用这家的命令文件扫出来的用户级、项目级命令垫上（内置命令不垫：对话里
 * 能不能用要 Agent 说了算）。
 */
export type ChatSlashRow = {
  /** 带前缀的写法：`/review`、Codex 技能 `$pdf`。补全按它匹配、选中写进输入框。 */
  name: string;
  description: string | null;
  argumentHint?: string;
  kind: "command" | "skill";
  /** Meowo 自己执行的命令（不发给 Agent）。 */
  host?: ChatHostCommand;
  /** `host === "mode"` 时它切的选项和档。 */
  mode?: { option: string; choice: string };
};

export type ChatHostCommand = "model" | "effort" | "mode" | "clear" | "compact" | "fork" | "undo" | "resume" | "usage";

export type ChatSlashText = {
  model: string;
  effort: string;
  /** 切模式命令的说明，按命令名取（`plan`、`default`）；没有的用命令名。 */
  modes: Record<string, string>;
  clear: string;
  compact: string;
  fork: string;
  undo?: string;
  resume: string;
  usage: string;
};

export type ChatSlashOptions = {
  /** 插件声明的切模式命令（ChatUi.chat_host_commands.modes）。 */
  modes: readonly ChatModeCommand[];
  /** Agent 支持分叉（ChatHistoryDto.acpFork）。 */
  fork: boolean;
  /** 当前模型可选的思考档和对话设置栏的压缩入口。 */
  effort: boolean;
  compact: boolean;
  /** Agent 支持原位撤回上一轮（ChatHistoryDto.chatUndo）。 */
  undo?: boolean;
  /** 插件声明了 `/usage`。 */
  usage: boolean;
  /** Agent 还没报目录时垫底的命令（终端那份命令表，只取用户级、项目级）。 */
  fallback?: readonly SlashCommand[];
  text: ChatSlashText;
};

/** 补全菜单每组最多列几条（命令少、技能可能很多）。 */
export const CHAT_SLASH_LIMITS = { command: 50, skill: 500 } as const;

export function chatSlashRows(reported: ChatCommandDto[] | undefined, opts: ChatSlashOptions): ChatSlashRow[] {
  const { text } = opts;
  const host: ChatSlashRow[] = [
    { name: "/model", description: text.model, kind: "command", host: "model", argumentHint: "[model]" },
    ...(opts.effort ? [{ name: "/effort", description: text.effort, kind: "command" as const, host: "effort" as const, argumentHint: "[level]" }] : []),
    ...opts.modes.map((mode): ChatSlashRow => ({
      name: `/${mode.name}`,
      description: text.modes[mode.name] ?? mode.name,
      kind: "command",
      host: "mode",
      mode: { option: mode.option, choice: mode.choice },
    })),
    { name: "/clear", description: text.clear, kind: "command", host: "clear" },
    ...(opts.compact ? [{ name: "/compact", description: text.compact, kind: "command" as const, host: "compact" as const }] : []),
    ...(opts.fork ? [{ name: "/fork", description: text.fork, kind: "command" as const, host: "fork" as const }] : []),
    ...(opts.undo ? [{ name: "/undo", description: text.undo ?? "", kind: "command" as const, host: "undo" as const }] : []),
    { name: "/resume", description: text.resume, kind: "command", host: "resume" },
    ...(opts.usage ? [{ name: "/usage", description: text.usage, kind: "command" as const, host: "usage" as const }] : []),
  ];
  const taken = new Set(host.map((row) => row.name.toLowerCase()));
  const fromAgent: ChatSlashRow[] = reported
    ? reported.map((entry): ChatSlashRow => ({
      name: `${entry.token}${entry.name}`,
      description: entry.description ?? null,
      ...(entry.argumentHint ? { argumentHint: entry.argumentHint } : {}),
      // Kimi 把技能报成 `skill:<名字>` 的普通命令，归到技能组。
      kind: entry.kind === "skill" || entry.name.startsWith("skill:") ? "skill" : "command",
    }))
    : (opts.fallback ?? [])
      .filter((entry) => entry.source !== "builtin")
      .map((entry): ChatSlashRow => ({ name: entry.name, description: entry.description, kind: "command" }));
  // Meowo 自己执行的同名命令盖过 Agent 报的那条（技能不受影响：写法不同或本来就该由 Agent 处理）。
  const own = fromAgent.filter((row) => row.kind === "skill" || !taken.has(row.name.toLowerCase()));
  // 命令在前、技能在后，各自保持 Agent 报的顺序。
  return [...host, ...own.filter((row) => row.kind === "command"), ...own.filter((row) => row.kind === "skill")];
}

/**
 * 补全菜单要显示的行：按输入匹配名字和说明（名字前缀优先），命令、技能各自限条数。
 * `query` 是输入框里 `/`（或 `$`）后面的那段，不含前缀。
 */
export function chatSlashMatches(rows: readonly ChatSlashRow[], prefix: string, query: string): ChatSlashRow[] {
  const q = query.toLowerCase();
  const candidates = rows.filter((row) => row.name.startsWith(prefix));
  const byName = candidates.filter((row) => row.name.slice(prefix.length).toLowerCase().startsWith(q));
  const byText = q
    ? candidates.filter((row) => !byName.includes(row)
      && (row.name.toLowerCase().includes(q) || (row.description ?? "").toLowerCase().includes(q)))
    : [];
  const ordered = [...byName, ...byText];
  const commands = ordered.filter((row) => row.kind === "command").slice(0, CHAT_SLASH_LIMITS.command);
  const skills = ordered.filter((row) => row.kind === "skill").slice(0, CHAT_SLASH_LIMITS.skill);
  return [...commands, ...skills];
}

/** 一条要发出去的消息是不是 Meowo 自己执行的命令：整条消息以 `/名字` 开头，名字不分大小写。 */
export function chatHostCommand(
  text: string,
  rows: ChatSlashRow[],
): { command: ChatHostCommand; name: string; args: string; mode?: { option: string; choice: string } } | null {
  const match = /^\/(\S+)(?:\s+([\s\S]*))?$/.exec(text.trim());
  if (!match) return null;
  const row = rows.find((entry) => entry.host && entry.name.slice(1).toLowerCase() === match[1].toLowerCase());
  if (!row?.host) return null;
  return { command: row.host, name: row.name, args: (match[2] ?? "").trim(), ...(row.mode ? { mode: row.mode } : {}) };
}

/** `/effort <档>`：按 id 不分大小写匹配这一档；没有返回 null。 */
export function matchEffort(levels: readonly string[], wanted: string): string | null {
  const w = wanted.trim().toLowerCase();
  return levels.find((level) => level.toLowerCase() === w) ?? null;
}
