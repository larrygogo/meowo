#!/usr/bin/env node
// 汇总 TOUCH_AUDIT 的输出：同一个控件（按选择器）在多个场景里不达标只列一行，带最小命中面和出现的场景数。
// 用法：node visual/touch-audit-report.mjs <audit.json> [--all]
import { readFileSync } from "node:fs";
const [file, flag] = process.argv.slice(2);
const data = JSON.parse(readFileSync(file, "utf8"));
const by = new Map();
for (const { shot, items } of data) for (const it of items) {
  if (it.inline && flag !== "--all") continue;
  const k = it.sel + (it.stolen ? ` ⇢ 被 ${it.stolen} 抢走` : "") + (it.escape ? ` ⇢ 热区越界压到 ${it.escape}` : "");
  const e = by.get(k) ?? { ...it, shots: new Set(), min: [Infinity, Infinity] };
  if (it.block && (!e.blk || Math.min(...it.hit) < Math.min(...e.min))) e.blk = it.block;
  e.shots.add(shot.split("__")[0]);
  if (it.lost && (!e.maxLost || parseInt(it.lost) > parseInt(e.maxLost))) e.maxLost = it.lost;
  e.min = [Math.min(e.min[0], it.hit[0]), Math.min(e.min[1], it.hit[1])];
  by.set(k, e);
}
const rows = [...by.entries()].sort((a, b) => Math.min(...a[1].min) - Math.min(...b[1].min));
for (const [k, e] of rows) console.log(`${String(e.min[0]).padStart(3)}×${String(e.min[1]).padEnd(3)} vis ${e.vis.join("×").padEnd(8)} ${k}${e.maxLost ? " 最多 " + e.maxLost : ""}  「${e.label}」  [${e.shots.size}: ${[...e.shots].slice(0, 3).join(", ")}]` + (e.blk ? "\n      挡：" + Object.entries(e.blk).map(([d, b]) => d + " " + b).join("；") : ""));
console.log(`共 ${rows.length} 类控件不达标（场景 ${data.length} 个）`);
process.exitCode = rows.length ? 1 : 0;
