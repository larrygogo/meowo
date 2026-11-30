#!/usr/bin/env node
// 把内置屏幕规则 app/src-tauri/crates/meowo-agent/rules/*.json 打成一份在线更新用的规则集。
//
// 用法：node scripts/bundle-agent-state-rules.mjs <输出文件>
//
// 产物上传到 GitHub Release 的固定 tag `agent-state-rules-engine-<引擎版本>`，文件名
// agent-state-rules.json（下载端见 app/src-tauri/src/agent_state_rules.rs）。版本号取 rules.rs 的
// BUNDLED_VERSION：改了规则要先把它加一，否则已装的客户端认为不比内置新、不会切换。
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const crate = join(root, "app/src-tauri/crates/meowo-agent");
const src = readFileSync(join(crate, "src/rules.rs"), "utf8");
const num = (name) => {
  const m = src.match(new RegExp(`pub const ${name}: u\\d+ = (\\d+);`));
  if (!m) throw new Error(`rules.rs 里找不到 ${name}`);
  return Number(m[1]);
};
const out = process.argv[2];
if (!out) {
  console.error("用法：node scripts/bundle-agent-state-rules.mjs <输出文件>");
  process.exit(2);
}
const engineVersion = num("ENGINE_VERSION");
const dir = join(crate, "rules");
const agents = readdirSync(dir)
  .filter((f) => f.endsWith(".json"))
  .sort()
  .map((f) => JSON.parse(readFileSync(join(dir, f), "utf8")));
for (const a of agents) {
  if (a.engineVersion !== engineVersion) {
    throw new Error(`${a.id} 的 engineVersion ${a.engineVersion} 与引擎 ${engineVersion} 不一致`);
  }
}
const bundle = { version: num("BUNDLED_VERSION"), engineVersion, agents };
const text = JSON.stringify(bundle);
// 按 UTF-8 字节数算（客户端 MAX_BYTES 也是字节）：why 里中文多，字符数会少算约三成（redteam-1 D7）。
const bytes = Buffer.byteLength(text, "utf8");
if (bytes > 256 * 1024) throw new Error(`规则集 ${bytes} 字节，超过客户端上限 256KB`);
writeFileSync(out, text);
console.log(`已写出 ${out}：第 ${bundle.version} 版，${agents.length} 家，${bytes} 字节`);
