import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";

// 执行真正要安装的桥接模板，而非另一份仿实现；事件载荷取自 OpenCode 官方 SDK / docs/plugins（2026-10）。
const rust = readFileSync(new URL("../app/src-tauri/crates/meowo-agent/src/config.rs", import.meta.url), "utf8");
const template = rust.match(/const TEMPLATE: &str = r#"([\s\S]*?)"#;/)?.[1];
assert.ok(template, "找不到 OpenCode 桥接模板");

async function bridge(spawn, timers = {}) {
  const context = vm.createContext({ Bun: { spawn }, setTimeout, clearTimeout, ...timers });
  vm.runInContext(template
    .replaceAll("__MEOWO_REPORTER__", JSON.stringify("C:/Program Files/Meowo/meowo-reporter.exe"))
    .replaceAll("__MEOWO_PROVIDER__", JSON.stringify("opencode"))
    .replace("export const MeowoReporter", "globalThis.MeowoReporter"), context);
  return context.MeowoReporter({ directory: "C:/project" });
}

function reporter(captured, exited = Promise.resolve(0)) {
  return {
    stdin: { write: (json) => captured.push(JSON.parse(json)), end() {} },
    exited, unref() {}, kill() {},
  };
}

test("OpenCode 官方生命周期、审批和压缩事件能转换为 reporter 载荷", async () => {
  const captured = [];
  const hooks = await bridge((argv) => {
    assert.equal(argv[0], "C:/Program Files/Meowo/meowo-reporter.exe");
    assert.equal(argv[2], "opencode");
    return reporter(captured);
  });
  for (const event of [
    { type: "session.created", properties: { info: { id: "ses_1", directory: "C:/worktree" } } },
    { type: "permission.asked", properties: { id: "per_1", sessionID: "ses_1", permission: "bash", patterns: ["git *"], metadata: { command: "git status" } } },
    { type: "permission.replied", properties: { sessionID: "ses_1", requestID: "per_1", reply: "reject" } },
    { type: "session.error", properties: { sessionID: "ses_1", error: { name: "APIError" } } },
    { type: "session.compacted", properties: { sessionID: "ses_1" } },
    { type: "session.idle", properties: { sessionID: "ses_1" } },
  ]) await hooks.event({ event });
  assert.deepEqual(captured.map((payload) => payload.hook_event_name), ["SessionStart", "PermissionRequest", "PermissionResult", "StopFailure", "PostCompact", "Stop"]);
  assert.equal(captured[0].cwd, "C:/worktree");
  assert.equal(captured[1].tool_input.command, "git status");
  assert.ok(captured.every((payload) => payload.session_id === "ses_1"));
  await hooks.event({ event: { type: "session.error", properties: {} } });
  assert.equal(captured.length, 6, "缺失 sessionID 不能污染其他会话");
});

test("前一个 reporter 未落库时，紧邻的审批解除必须等候", async () => {
  const captured = [];
  let release;
  const pending = new Promise((resolve) => { release = resolve; });
  const hooks = await bridge(() => reporter(captured, captured.length === 0 ? pending : Promise.resolve(0)));
  const asked = hooks.event({ event: { type: "permission.asked", properties: { sessionID: "s", permission: "bash" } } });
  const replied = hooks.event({ event: { type: "permission.replied", properties: { sessionID: "s" } } });
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(captured.length, 1);
  release(0);
  await Promise.all([asked, replied]);
  assert.deepEqual(captured.map((payload) => payload.hook_event_name), ["PermissionRequest", "PermissionResult"]);
});

test("reporter 派生失败后，后续事件仍能继续上报", async () => {
  const captured = [];
  let attempts = 0;
  const hooks = await bridge(() => {
    if (attempts++ === 0) throw new Error("spawn failed");
    return reporter(captured);
  });
  await hooks.event({ event: { type: "permission.asked", properties: { sessionID: "s" } } });
  await hooks.event({ event: { type: "permission.replied", properties: { sessionID: "s" } } });
  assert.equal(captured[0].hook_event_name, "PermissionResult");
});

test("reporter 超时且 kill 失败时也能解除队列阻塞", async () => {
  const captured = [];
  let timeout;
  const hooks = await bridge(() => ({
    ...reporter(captured, new Promise(() => {})),
    kill() { throw new Error("already exited"); },
  }), {
    setTimeout(callback) { timeout = callback; return 1; },
    clearTimeout() {},
  });
  const event = hooks.event({ event: { type: "session.idle", properties: { sessionID: "s" } } });
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(typeof timeout, "function");
  timeout();
  await event;
  assert.equal(captured[0].hook_event_name, "Stop");
});

// 用实际安装模板回放 OpenCode 的父子会话。只有原生 session.get 可以提供归属信息。
async function leadBridge(sessions, globals = {}) {
  const plugin = readFileSync(new URL("../app/src-tauri/crates/meowo-agent/src/plugins/opencode/lead.rs", import.meta.url), "utf8")
    .match(/const PLUGIN: &str = r#"([\s\S]*?)"#;/)?.[1];
  assert.ok(plugin);
  const calls = [], reads = [];
  const context = vm.createContext({
    Bun: { spawn: () => ({ ...reporter(calls), stdout: null }) },
    Response, setTimeout, clearTimeout, AbortSignal, ...globals,
  });
  vm.runInContext(plugin.replace("__REPORTER__", JSON.stringify("meowo-reporter.exe"))
    .replace("export const MeowoLead", "globalThis.MeowoLead"), context);
  const directory = "C:/project";
  const get = async ({ path, query }) => {
    reads.push([path.id, query.directory]);
    const info = sessions[path.id];
    if (!info) throw new Error("session missing");
    if (typeof info === "function") return info();
    return { data: { id: path.id, projectID: "project", directory, ...info } };
  };
  const hooks = await context.MeowoLead({ directory, client: { session: { get } } });
  const write = (sessionID, filePath = "C:/project/.lead/check/progress.md") =>
    hooks["tool.execute.after"]({ sessionID, tool: "write", args: { filePath, sessionID: "forged" } }, { output: "ok" });
  return { calls, reads, write, hooks };
}

test("OpenCode 主会话和两级子会话写 Lead 都认领到主会话，普通文件不查父链", async () => {
  const { calls, reads, write, hooks } = await leadBridge({ root: {}, middle: { parentID: "root" }, leaf: { parentID: "middle" } });
  await write("leaf", "C:/project/main.ts");
  await hooks["tool.execute.after"]({ sessionID: "leaf", tool: "read", args: { filePath: ".lead/check/SPEC.md" } }, {});
  await hooks["tool.execute.after"]({ sessionID: "leaf", tool: "edit", args: { filePath: "README.md", newString: ".lead" } }, {});
  assert.deepEqual(reads, []);
  for (const id of ["root", "middle", "leaf"]) await write(id);
  assert.deepEqual(calls.map(c => c.input.sessionID), ["root", "root", "root"]);
  assert.equal(calls[2].input.args.sessionID, "forged");
  assert.ok(reads.every(([, dir]) => dir === "C:/project"));
  for (const [tool, args] of [
    ["edit", { filePath: ".lead/check/progress.md" }],
    ["bash", { command: "echo ok >> .lead/check/progress.md" }],
  ]) {
    await hooks["tool.execute.after"]({ sessionID: "leaf", tool, args }, { output: "ok", metadata: { exit: 0 } });
  }
  assert.deepEqual(calls.slice(3).map(c => [c.input.tool, c.input.sessionID]), [["edit", "root"], ["bash", "root"]]);
  await hooks["experimental.chat.system.transform"]({ sessionID: "leaf" }, { system: [] });
  assert.equal(calls.at(-1).input.sessionID, "leaf", "子会话不能取得主会话的恢复上下文");
});

test("OpenCode 父链查询有深度和时间上限，查询超时不能卡住工具或误认领", { timeout: 2000 }, async () => {
  const chain = Object.fromEntries(Array.from({ length: 17 }, (_, i) => [i, i ? { parentID: String(i - 1) } : {}]));
  const run = await leadBridge(chain);
  await run.write("16");
  assert.equal(run.reads.length, 16);
  assert.deepEqual(run.calls, []);
  await run.write("15");
  assert.equal(run.calls[0].input.sessionID, "0");

  const controller = new AbortController();
  const stalled = await leadBridge({ leaf: () => new Promise(() => {}) }, {
    AbortSignal: { timeout: () => controller.signal },
  });
  const pending = stalled.write("leaf");
  controller.abort();
  await pending;
  assert.deepEqual(stalled.calls, []);
});

test("OpenCode 父链断裂、循环、跨项目或身份异常时不认领 Lead", async () => {
  for (const sessions of [
    { leaf: { parentID: "missing" } },
    { leaf: { parentID: "loop" }, loop: { parentID: "leaf" } },
    { leaf: { parentID: "other" }, other: { projectID: "another" } },
    { leaf: { parentID: "other" }, other: { directory: "C:/unrelated" } },
    { leaf: { id: "mismatch" } }, { leaf: { parentID: 1 } }, { leaf: { parentID: "" } },
    { leaf: { parentID: "../wrong" } },
    { leaf: { projectID: "" } },
    { leaf: () => ({ error: "unavailable", data: { id: "leaf", projectID: "project", directory: "C:/project" } }) },
  ]) {
    const { calls, reads, write } = await leadBridge(sessions);
    await write("leaf");
    assert.deepEqual(calls, []);
    assert.ok(reads.length <= 2);
  }
});
