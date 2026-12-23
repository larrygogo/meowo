/**
 * 按后端 `split_args` 同样的规则切分（只用来画标签块；保存仍交给后端校验）：
 * 单引号里原样；双引号里只认 `\"`；引号外反斜杠只在空白或引号前转义。没闭合的引号返回 null。
 */
export function splitArgs(raw: string): string[] | null {
  const out: string[] = [];
  let cur = "";
  let has = false;
  let quote: "'" | '"' | null = null;
  for (let i = 0; i < raw.length; i++) {
    const c = raw[i];
    const next = raw[i + 1];
    if (quote === "'") {
      if (c === "'") quote = null;
      else cur += c;
    } else if (quote === '"') {
      if (c === "\\" && next === '"') { cur += '"'; i++; }
      else if (c === '"') quote = null;
      else cur += c;
    } else if (/\s/.test(c)) {
      if (has) { out.push(cur); cur = ""; has = false; }
    } else if (c === "'" || c === '"') {
      quote = c; has = true;
    } else if (c === "\\" && next !== undefined && (/\s/.test(next) || next === "'" || next === '"')) {
      cur += next; has = true; i++;
    } else {
      cur += c; has = true;
    }
  }
  if (quote) return null;
  if (has) out.push(cur);
  return out;
}

/**
 * 把一个参数写回能被 `splitArgs` 原样切回来的文本。以反斜杠结尾的（`C:\proj\`）也要加引号：
 * 不加的话它和后面的空格会被读成「转义空白」，跟下一个参数并成一个（redteam-3 N5）。
 * 一律用单引号（里面原样，结尾的反斜杠也安全）；参数里本身的单引号写成 `'"'"'`，
 * 相邻的引号段会拼成同一个参数。
 */
export function quoteArg(arg: string): string {
  if (arg !== "" && !/[\s'"]/.test(arg) && !arg.endsWith("\\")) return arg;
  return `'${arg.replace(/'/g, `'"'"'`)}'`;
}

export const joinArgs = (args: string[]) => args.map(quoteArg).join(" ");

// Codex 对重复配置取最后一项。清除默认值时要一并移除旧覆盖，否则会恢复更早的档位。
export function codexEffortArgs(args: string[]) {
  const rest: string[] = [];
  let level = "";
  for (let i = 0; i < args.length; i++) {
    const arg = args[i];
    if (arg === "--") break;
    const paired = arg === "-c" || arg === "--config";
    const config = paired ? args[i + 1] : arg.match(/^(?:--config=|-c)(.+)$/)?.[1];
    const match = config?.trim().match(/^model_reasoning_effort\s*=\s*["']?([\w-]+)["']?$/);
    if (match) {
      level = match[1];
      if (paired) i++;
    } else {
      rest.push(arg);
    }
  }
  const tail = args.includes("--") ? args.slice(args.indexOf("--")) : [];
  return { level, set: (value: string) => value
    ? [...rest, "-c", "model_reasoning_effort=" + value, ...tail]
    : [...rest, ...tail] };
}
