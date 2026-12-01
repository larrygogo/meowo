import { isRiskyCommand } from "./ApprovalCard";

/// 审批卡上的影响范围标签（对照 WorkBuddy：只在写工作区外、删除、执行脚本这几类时
/// 让人多看一眼）。只是提示，不改变任何决定回路。判定一律宁漏勿冤：漏判只是少一个
/// 标签，误判会让人对一条安全操作起疑。
export type ApprovalScopeTag =
  | { kind: "outside"; path: string }
  | { kind: "inside" }
  | { kind: "delete" }
  | { kind: "risky" }
  | { kind: "network" };

/** 写文件类工具参数里放路径的键（claude 的 Edit/Write/MultiEdit/NotebookEdit，kimi 同名），以及 agent 自己报的
 *  路径：Codex 的工作目录 `cwd`、要写入的根 `grantRoot`，Claude 的 `blocked_path`。 */
const PATH_KEYS = ["file_path", "path", "notebook_path", "filePath", "absolute_path", "cwd", "grantRoot", "blocked_path"];

const DELETE_COMMAND = /(?:^|[\s;&|(])(?:rm|rmdir|unlink|shred|del|erase|rd|Remove-Item|ri)(?=\s|$)|\bgit\s+clean\b/i;
const NETWORK_COMMAND = /(?:^|[\s;&|(])(?:curl|wget|Invoke-WebRequest|Invoke-RestMethod|iwr|irm|scp|ssh|rsync|ftp)(?=\s|$)|\bgit\s+push\b|\b(?:npm|pnpm|yarn|bun|cargo)\s+publish\b/i;
/// 命令参数里的绝对路径：Windows 盘符路径、`~/…`，以及至少两段的 Unix 绝对路径。
/// 两段的门槛是为了不把 cmd 的开关（`/s`、`/q`）当成路径；/dev、/proc 是设备不是文件。
const COMMAND_PATH = /^(?:[a-zA-Z]:[\\/]|~[\\/]|\/(?!dev\/|proc\/)[\w.-]+\/)/;

export type ApprovalScopeOptions = {
  /** 从命令文本里推断路径（终端 hook 卡保留）。对话卡传 false：只用 agent 给的路径，命令里出现的
   *  路径（shell 的可执行文件、读取的文件）不算它要写到哪里（卡上只摆 agent 报的事实）。 */
  commandPaths?: boolean;
};

export function approvalScope(tool: string | null | undefined, input: string, dirs: readonly string[], options: ApprovalScopeOptions = {}): ApprovalScopeTag[] {
  let paths: string[] = [];
  let command: string | null = null;
  const parsed = parseObject(input);
  if (parsed) {
    paths = PATH_KEYS.map((key) => parsed[key]).filter((value): value is string => typeof value === "string" && value.length > 0);
    // Codex 改文件审批的改动清单：每个文件（以及移到哪）都是要写的路径。
    if (Array.isArray(parsed.changes)) {
      for (const change of parsed.changes) {
        if (!change || typeof change !== "object") continue;
        for (const key of ["path", "movePath"]) {
          const value = (change as Record<string, unknown>)[key];
          if (typeof value === "string" && value) paths.push(value);
        }
      }
    }
    if (typeof parsed.command === "string") command = parsed.command;
  } else if (/edit|write/i.test(tool ?? "") && !/\s/.test(input.trim()) && input.trim()) {
    // 屏幕识别的编辑审批只给一个路径（没有 JSON 参数）。
    paths = [input.trim()];
  } else {
    command = input;
  }

  const tags: ApprovalScopeTag[] = [];
  const roots = dirs.map(normalize).filter(Boolean);
  const inferred = command && options.commandPaths !== false ? commandPaths(command) : [];
  const candidates = [...paths, ...inferred];
  const outside = roots.length > 0 ? candidates.filter((path) => !insideAny(path, roots)) : [];
  for (const path of dedupe(outside).slice(0, 2)) tags.push({ kind: "outside", path });
  if (command) {
    if (isRiskyCommand(command)) tags.push({ kind: "risky" });
    if (DELETE_COMMAND.test(command)) tags.push({ kind: "delete" });
    if (NETWORK_COMMAND.test(command)) tags.push({ kind: "network" });
  }
  // 明确是改文件、而且都落在工作区里：给一句定心话。命令类不给（看不全它会碰什么）。
  if (tags.length === 0 && paths.length > 0 && !command && roots.length > 0) tags.push({ kind: "inside" });
  return tags;
}

/** Bash 一类参数里除 command 外只有这些附带键时，卡片只摆命令本身：用户要判断的是这条
 *  命令，`{"command":"…"}` 的 JSON 外壳只是噪音，「复制命令」也该复制命令而不是 JSON。
 *  多出别的键（看不全会做什么）时返回 null，调用方照旧展示完整参数。 */
/// `cwd`（Codex 命令审批的工作目录）单列在卡上，`availableDecisions` 只用来裁剪按钮，都不算「看不全」。
const COMMAND_SIDE_KEYS = new Set(["command", "description", "timeout", "run_in_background", "cwd", "availableDecisions"]);

export function commandOfInput(input: string): string | null {
  const parsed = parseObject(input);
  if (!parsed || typeof parsed.command !== "string" || !parsed.command.trim()) return null;
  return Object.keys(parsed).every((key) => COMMAND_SIDE_KEYS.has(key)) ? parsed.command : null;
}

function parseObject(input: string): Record<string, unknown> | null {
  const text = input.trim();
  if (!text.startsWith("{")) return null;
  try {
    const value: unknown = JSON.parse(text);
    return value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : null;
  } catch {
    // reporter 把超过 16KB 的参数截断（attach.rs），JSON 就不完整了：从开头捞路径和命令。
    const loose: Record<string, unknown> = {};
    for (const key of [...PATH_KEYS, "command"]) {
      const match = new RegExp(`"${key}"\\s*:\\s*"((?:[^"\\\\]|\\\\.)*)"`).exec(text);
      if (match) {
        try { loose[key] = JSON.parse(`"${match[1]}"`); } catch { /* 半截转义,跳过 */ }
      }
    }
    return Object.keys(loose).length > 0 ? loose : null;
  }
}

/// 命令参数里的路径。每段命令（`;`、`|`、`&` 分开）的第一个词是可执行文件本身，不算它要碰的路径
/// （Codex 在 Windows 上的命令以 `C:\Program Files\PowerShell\7\pwsh.exe` 开头，曾被标成工作区外）；
/// 引号里的路径整体算一个（`"C:\Program Files\x"` 不截成 `C:\Program`）。
export function commandPaths(command: string): string[] {
  const out: string[] = [];
  for (const segment of commandSegments(command)) {
    for (const word of segment.slice(1)) {
      // `--out=C:\x`、`(C:\x)` 这类：取等号后面、去掉括号。
      const value = word.slice(word.indexOf("=") + 1).replace(/^\(+/, "").replace(/[),]+$/, "");
      if (COMMAND_PATH.test(value)) out.push(value);
    }
  }
  return out;
}

/// 按 shell 的引号与分隔符把命令切成段、段再切成词。只为找路径：反斜杠不当转义（Windows 路径里全是它），
/// 重定向符只断词不断段（`> C:\x` 的目标仍是参数）。
function commandSegments(command: string): string[][] {
  const segments: string[][] = [[]];
  let word = "";
  let started = false;
  let quote: string | null = null;
  const flush = () => {
    if (started) segments[segments.length - 1].push(word);
    word = "";
    started = false;
  };
  for (const ch of command) {
    if (quote) {
      if (ch === quote) quote = null;
      else word += ch;
      continue;
    }
    if (ch === '"' || ch === "'") { quote = ch; started = true; continue; }
    if (/\s/.test(ch) || ch === "<" || ch === ">") { flush(); continue; }
    if (ch === ";" || ch === "|" || ch === "&") {
      flush();
      if (segments[segments.length - 1].length > 0) segments.push([]);
      continue;
    }
    word += ch;
    started = true;
  }
  flush();
  return segments;
}

/** 正斜杠、小写、解析 `.`/`..`、去尾斜杠。`~` 原样保留（展不开就当工作区外）。 */
function normalize(path: string): string {
  const parts: string[] = [];
  const unified = path.replace(/\\/g, "/").toLowerCase();
  const absolute = unified.startsWith("/");
  for (const part of unified.split("/")) {
    if (part === "" || part === ".") continue;
    if (part === "..") parts.pop();
    else parts.push(part);
  }
  return (absolute ? "/" : "") + parts.join("/");
}

function isAbsolute(path: string): boolean {
  return /^(?:[a-zA-Z]:[\\/]|[\\/]|~)/.test(path);
}

function insideAny(path: string, roots: readonly string[]): boolean {
  // 相对路径按主目录（dirs[0]）补全再比，`..\..\x` 这种能爬出去的照样算出界。
  const full = normalize(isAbsolute(path) ? path : `${roots[0]}/${path}`);
  return roots.some((root) => full === root || full.startsWith(root + "/"));
}

function dedupe(paths: string[]): string[] {
  const seen = new Set<string>();
  return paths.filter((path) => {
    const key = normalize(path);
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}
