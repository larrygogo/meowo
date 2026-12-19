import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("../app/scripts/cli-drift.mjs", import.meta.url));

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
