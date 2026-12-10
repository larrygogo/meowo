#!/usr/bin/env node
// 棘轮门禁：存量问题记在基线文件里先放过，新问题一律失败；基线只许缩短。
//
// 为什么要它：Agent 写代码时最省事的路往往是把文件越写越长、新建一个 utils 文件把东西塞进去。lint 规则一开就要先
// 清完存量才能上，所以用基线：已有的先记下，新的不许再有。修好一个存量就从基线里删掉（--prune 会删），名单只减不增。
//
// 用法：
//   node scripts/ratchets/run.mjs           检查（CI 与本地都跑这个）
//   node scripts/ratchets/run.mjs --prune   删掉已经不违规的基线条目（只删不加）
//
// 报错信息直接写怎么改：Agent 撞上报错就能照着改对，不用再去猜规则。

import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync, existsSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const HERE = path.join(ROOT, "scripts/ratchets");

/** 产品源码：前端 app/src 与 Rust app/src-tauri（不含生成物）。 */
const SOURCE = /^app\/(src|src-tauri\/(src|crates\/[^/]+\/src))\/.+\.(ts|tsx|rs)$/;
const GENERATED = /^app\/src\/generated\//;

/** 测试文件：独立的测试文件、tests 目录、名字就叫 tests 的 Rust 测试模块文件。它们不算产品代码的体量。 */
export function isTestFile(file) {
  return (
    /\.(test|spec)\.(ts|tsx)$/.test(file) ||
    /(^|\/)(tests?|__tests__|e2e)\//.test(file) ||
    /(^|\/)([a-z_]+_)?tests\.rs$/.test(file)
  );
}

/** 每个文件的行数上限：按语言定。Rust 不数内联测试模块（`#[cfg(test)]` 紧跟的 `mod x { … }` 整块），其余照数。 */
export const BUDGET = { ts: 800, tsx: 800, rs: 1500 };

export function countLines(file, text) {
  let lines = text.split(/\r?\n/);
  if (file.endsWith(".rs")) lines = withoutTestModules(lines);
  return lines.filter((l) => l.trim() !== "").length;
}

/** 去掉 `#[cfg(test)]` + `mod 名字 {` 开头、到配对 `}` 为止的块。只剔除这个块本身：
 *  早先「从第一个 #[cfg(test)] 起全不算」会被文件开头一行 `#[cfg(test)] use …;` 整个绕过（做空 redteam-1 P1）。 */
export function withoutTestModules(lines) {
  const out = [];
  for (let i = 0; i < lines.length; i++) {
    const attr = /^\s*#\[cfg\(test\)\]\s*$/.test(lines[i]);
    // 中间可以隔着别的属性（`#[allow(...)]`）和空行。
    const next = attr ? lines.slice(i + 1).findIndex((l) => l.trim() !== "" && !/^\s*#\[/.test(l)) + i + 1 : -1;
    if (attr && next > i && /^\s*(pub(\([^)]*\))?\s+)?mod\s+\w+\s*\{/.test(lines[next])) {
      let depth = 0;
      let j = next;
      for (; j < lines.length; j++) {
        // 粗略配对：去掉字符串和行注释里的括号再数，够应付测试模块。
        const code = lines[j].replace(/"(?:[^"\\]|\\.)*"/g, '""').replace(/'(?:[^'\\]|\\.)'/g, "''").replace(/\/\/.*$/, "");
        for (const c of code) depth += c === "{" ? 1 : c === "}" ? -1 : 0;
        if (depth <= 0) break;
      }
      // 配不上（跨行字符串、块注释里有括号）就不剔除：宁可多数，不能让后面的产品代码整段不算（redteam-2 N4）。
      if (j < lines.length) {
        i = j;
        continue;
      }
    }
    out.push(lines[i]);
  }
  return out;
}

/** `helpers`、`utils`、`misc` 这类名字说不出里面装的是什么，很快变成杂物间。返回最短的模糊路径前缀。 */
const VAGUE = /(^|[-_.])(helpers?|utils?|util|misc)([-_.]|$)/i;
const VAGUE_CAMEL = /(^|[a-z0-9])(Helpers?|Utils?|Misc)([A-Z_.-]|$)|(^|[-_.])(helpers?|utils?|misc)[A-Z]/;
export function vagueEntry(file) {
  const parts = file.split("/");
  for (let i = 0; i < parts.length; i++) {
    const name = i === parts.length - 1 ? parts[i].replace(/\.[^.]+$/, "").replace(/\.(test|spec)$/, "") : parts[i];
    if (VAGUE.test(name) || VAGUE_CAMEL.test(name)) return parts.slice(0, i + 1).join("/");
  }
  return null;
}

function listFiles() {
  // 未提交的新文件也算：模糊名、超长文件是在提交前写出来的。
  const out = execFileSync("git", ["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", "app"], {
    cwd: ROOT,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  });
  return out
    .split("\0")
    .filter(Boolean)
    .filter((f) => SOURCE.test(f) && !GENERATED.test(f) && existsSync(path.join(ROOT, f)));
}

function readBaseline(name) {
  const file = path.join(HERE, name);
  const text = existsSync(file) ? readFileSync(file, "utf8") : "";
  const header = [];
  const entries = new Set();
  for (const line of text.split(/\r?\n/)) {
    if (line.startsWith("#") || (!line.trim() && entries.size === 0)) header.push(line);
    else if (line.trim()) entries.add(line.trim());
  }
  return { file, header: header.filter((l, i, a) => l || i < a.length - 1), entries };
}

function writeBaseline(base, keep) {
  const body = [...keep].sort().join("\n");
  writeFileSync(base.file, `${base.header.join("\n")}\n${body}${body ? "\n" : ""}`);
}

/** 一条规则：算出当前违规的集合，与基线比较。 */
function ratchet({ name, baseline, current, fix }) {
  const base = readBaseline(baseline);
  const fresh = [...current.keys()].filter((k) => !base.entries.has(k)).sort();
  const stale = [...base.entries].filter((k) => !current.has(k)).sort();
  return { name, base, fresh, stale, current, fix };
}

export function run({ prune = false } = {}) {
  const files = listFiles();
  const long = new Map();
  const vague = new Map();
  for (const file of files) {
    if (!isTestFile(file)) {
      const ext = file.split(".").pop();
      const n = countLines(file, readFileSync(path.join(ROOT, file), "utf8"));
      if (n > BUDGET[ext]) long.set(file, n);
    }
    const v = vagueEntry(file);
    if (v) vague.set(v, file);
  }
  const results = [
    ratchet({
      name: "文件行数",
      baseline: "max-lines-baseline.txt",
      current: long,
      fix: (file) =>
        `${file} 有 ${long.get(file)} 行（不含空行${file.endsWith(".rs") ? "和内联测试模块" : ""}），超过 ${BUDGET[file.split(".").pop()]} 行的上限。` +
        `按职责拆成几个文件（每个文件说得清自己管什么），不要把它加进基线。`,
    }),
    ratchet({
      name: "模糊文件名",
      baseline: "vague-module-name-baseline.txt",
      current: vague,
      fix: (entry) =>
        `${entry} 用了 helpers / utils / misc 这类说不出内容的名字。按里面的东西起名（如 path_normalize.rs、` +
        `sessionTitle.ts），不要把它加进基线。`,
    }),
  ];
  let failed = false;
  for (const r of results) {
    if (prune && r.stale.length) {
      writeBaseline(r.base, [...r.base.entries].filter((k) => r.current.has(k)));
      console.log(`${r.name}：从基线删掉 ${r.stale.length} 条已经不违规的条目。`);
    } else if (r.stale.length) {
      failed = true;
      console.error(
        `${r.name}：基线里有 ${r.stale.length} 条已经不违规了，运行 node scripts/ratchets/run.mjs --prune 删掉它们（基线只许缩短）：\n` +
          r.stale.map((k) => `  ${k}`).join("\n"),
      );
    }
    for (const k of r.fresh) {
      failed = true;
      console.error(`${r.name}：${r.fix(k)}`);
    }
  }
  if (!failed) console.log("棘轮检查通过");
  return failed ? 1 : 0;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  process.exit(run({ prune: process.argv.includes("--prune") }));
}
