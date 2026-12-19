import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("../app/scripts/cli-drift.mjs", import.meta.url));

test("区分未安装与命令已找到但无法解析的启动脚本", (t) => {
  const root = mkdtempSync(path.join(os.tmpdir(), "cli shim "));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const win = process.platform === "win32";
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => k.toLowerCase() !== "path"));
  Object.assign(env, { HOME: root, USERPROFILE: root, LOCALAPPDATA: root,
    PATH: win ? [root, path.join(process.env.SystemRoot, "System32")].join(";") : root + ":/usr/bin:/bin" });
  const check = () => spawnSync(process.execPath, [script, "--only", "antigravity", "--json"],
    { cwd: root, env, encoding: "utf8", timeout: 30000 });
  const absent = check();
  assert.equal(JSON.parse(absent.stdout)[0].installed, false);
  const shim = path.join(root, win ? "agy.cmd" : "agy");
  writeFileSync(shim, win ? `@"${process.execPath}" %*\r\n` : `#!/bin/sh\nexec "${process.execPath}" "$@"\n`, { mode: 0o755 });
  const result = check();
  const [agent] = JSON.parse(result.stdout);
  assert.equal(agent.installed, true);
  assert.equal(agent.problem, "unresolved");
  assert.equal(agent.candidates.includes(shim), true);
  assert.equal(result.status, 1);
  // 首项未解析时，不能跳到另一个安装目录去凑齐版本和文案。
  const second = path.join(root, "another");
  mkdirSync(second);
  copyFileSync(process.execPath, path.join(second, win ? "agy.exe" : "agy"));
  env.PATH += path.delimiter + second;
  const conflict = check();
  const [first] = JSON.parse(conflict.stdout);
  assert.equal(first.problem, "unresolved");
  assert.equal(first.scanned, undefined);
  assert.equal(first.version, undefined);
  assert.equal(conflict.status, 1);
});

test("漂移检查在 PATH 之外也能找到插件声明的安装位置，版本来自同一程序", (t) => {
  const root = mkdtempSync(path.join(os.tmpdir(), "cli drift "));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const win = process.platform === "win32";
  const dir = path.join(root, "agy", "bin");
  mkdirSync(dir, { recursive: true });
  // 用能输出 --version 的本机程序作接收器，不依赖 CI 安装 Agent。
  const exe = path.join(dir, win ? "agy.exe" : "agy");
  copyFileSync(process.execPath, exe);
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => k.toLowerCase() !== "path"));
  Object.assign(env, { HOME: root, USERPROFILE: root, LOCALAPPDATA: root,
    PATH: win ? path.join(process.env.SystemRoot, "System32") : "/usr/bin:/bin" });
  const result = spawnSync(process.execPath, [script, "--only", "antigravity", "--json"], {
    cwd: root, env, encoding: "utf8", timeout: 30000,
  });
  const [agent] = JSON.parse(result.stdout);
  assert.equal(agent.installed, true);
  assert.equal(agent.version, process.version);
  assert.equal(result.status, 1, "替身程序缺少规则文案，仍须报警");
});
