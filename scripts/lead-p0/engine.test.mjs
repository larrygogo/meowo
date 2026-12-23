// node --test scripts/lead-p0/engine.test.mjs
import assert from "node:assert/strict";
import { fork } from "node:child_process";
import { once } from "node:events";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { randomUUID } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import { LeadEngine } from "./engine.mjs";
import { createFixture, runEdit } from "./fixture.mjs";

function setup(t) {
  const fixture = createFixture();
  const open = () => {
    const e = new LeadEngine(fixture.dbPath);
    t.after(() => e.close());
    return e;
  };
  const e = open();
  const { parentId, workerId, task } = fixture;
  const { dispatchId } = e.reserve(parentId, task);
  const post = (sender, id, kind, body, overrides) =>
    e.post(sender, { id, dispatchId, version: 1, kind, body, ...overrides });
  e.bind(parentId, dispatchId, workerId);
  return { ...fixture, e, open, dispatchId, post };
}

test("同目录的第二个主会话不能领取、作答、派发或冒充执行者", (t) => {
  const { e, otherId, workerId, parentId, task, dispatchId, post } = setup(t);
  assert.throws(() => e.status(otherId, task.taskId));
  assert.throws(() => e.reserve(otherId, task));
  assert.throws(() => e.bind(otherId, dispatchId, workerId));
  assert.throws(() => e.bind(parentId, dispatchId, otherId));
  assert.throws(() => post(otherId, "a", "answer", "wrong"));
  assert.throws(() => post(otherId, "r", "result", "wrong"));
  assert.throws(() => post(parentId, "r", "result", "wrong"));
  assert.throws(() => post(workerId, "u", "user", "wrong"));
  assert.throws(() => post(workerId, "a", "answer", "wrong", { senderId: parentId }));
  assert.throws(() => post(workerId, "q", "question", "hidden", { target: otherId }));
  assert.equal(e.status(parentId, task.taskId).state, "running");
  post(workerId, "q", "question", "visible");
  assert.equal(e.next(otherId), null);
  const item = e.next(parentId);
  assert.equal(item.body, "visible");
  assert.throws(() => e.ack(otherId, "q", item.claimId));
});

test("忙时保留提问，空闲优先用户，关闭时成果等待原会话重新打开", (t) => {
  const { e, open, parentId, workerId, post } = setup(t);
  e.setState(parentId, "busy");
  assert.equal(post(workerId, "q", "question", "colour?"), true);
  assert.equal(post(workerId, "q", "question", "colour?"), false);
  assert.throws(() => post(workerId, "q", "question", "different"));
  e.user(parentId, { id: "u", body: "blue" });
  assert.equal(e.next(parentId), null);
  e.setState(parentId, "idle");
  const other = open();
  const user = other.next(parentId);
  assert.equal(user.kind, "user");
  assert.equal(e.next(parentId), null);
  other.ack(parentId, user.id, user.claimId);
  const question = e.next(parentId);
  assert.equal(question.id, "q");
  e.ack(parentId, question.id, question.claimId);
  post(parentId, "a", "answer", "blue");
  const answer = e.next(workerId);
  assert.equal(answer.body, "blue");
  e.ack(workerId, answer.id, answer.claimId);
  e.setState(parentId, "closed");
  post(workerId, "r", "result", "artifact");
  e.close();
  const reopened = open();
  assert.equal(reopened.next(parentId), null);
  reopened.setState(parentId, "idle");
  const result = reopened.next(parentId);
  assert.equal(result.id, "r");
  reopened.ack(parentId, result.id, result.claimId);
  assert.equal(reopened.next(parentId), null);
});

test("已领未确认时冻结，按真实投递记录恢复，旧领取者的确认不能越过新领取", (t) => {
  const { e, open, parentId, workerId, post } = setup(t);
  post(workerId, "q", "question", "colour?");
  const first = e.next(parentId);
  const restarted = open();
  assert.equal(restarted.inFlight(parentId).claimId, first.claimId);
  assert.equal(restarted.next(parentId), null);
  restarted.reconcileDelivery(parentId, first.claimId, "unknown");
  assert.equal(restarted.next(parentId), null);
  assert.throws(() => restarted.reconcileDelivery(workerId, first.claimId, "not-delivered"));
  restarted.reconcileDelivery(parentId, first.claimId, "not-delivered");
  const second = restarted.next(parentId);
  assert.equal(second.id, first.id);
  assert.notEqual(second.claimId, first.claimId);
  assert.throws(() => e.ack(parentId, first.id, first.claimId));
  assert.throws(() => e.reconcileDelivery(parentId, first.claimId, "delivered"));
  restarted.close();
  const third = open();
  third.reconcileDelivery(parentId, second.claimId, "delivered");
  assert.equal(third.next(parentId), null);
  assert.equal(third.inFlight(parentId), null);
});

for (const acrossConnections of [false, true]) {
  test(`${acrossConnections ? "跨连接" : "同连接"}重排后原连接重领，旧回调不能确认新领取`, (t) => {
    const { e, open, parentId, workerId, post } = setup(t);
    post(workerId, "r", "result", "artifact");
    const first = e.next(parentId);
    const late = () => e.ack(parentId, first.id, first.claimId);
    const inspector = acrossConnections ? open() : e;
    inspector.reconcileDelivery(parentId, first.claimId, "not-delivered");
    const second = e.next(parentId);
    assert.equal(second.id, first.id);
    assert.notEqual(second.claimId, first.claimId);
    assert.throws(late, /not current claim/);
    assert.throws(() => e.ack(parentId, first.id));
    assert.throws(() => e.ack(parentId, "wrong", second.claimId));
    assert.throws(() => e.ack(workerId, second.id, second.claimId));
    assert.equal(inspector.inFlight(parentId).claimId, second.claimId);
    e.ack(parentId, second.id, second.claimId);
    assert.throws(() => e.ack(parentId, second.id, second.claimId));
    assert.equal(inspector.inFlight(parentId), null);
  });
}

for (const terminal of ["failure", "result"]) {
  for (const kind of ["request", "question", "answer"]) {
    test(`${terminal} 后重开核实未送达，不重发旧 ${kind}，终态消息仍可投递`, (t) => {
      const { e, open, dbPath, parentId, workerId, post } = setup(t);
      const fromWorker = kind === "question";
      const recipient = fromWorker ? parentId : workerId;
      post(fromWorker ? workerId : parentId, "old", kind, "pending");
      const first = e.next(recipient);
      e.setState(recipient, "closed");
      post(workerId, "end", terminal, "terminal");
      e.close();
      const reopened = open();
      reopened.reconcileDelivery(recipient, first.claimId, "unknown");
      assert.equal(reopened.inFlight(recipient).claimId, first.claimId);
      reopened.reconcileDelivery(recipient, first.claimId, "not-delivered");
      assert.equal(reopened.next(recipient), null);
      reopened.setState(recipient, "idle");
      assert.equal(reopened.next(workerId), null);
      const notice = reopened.next(parentId);
      assert.equal(notice.kind, terminal);
      reopened.ack(parentId, notice.id, notice.claimId);
      assert.equal(reopened.next(parentId), null);
      const db = new DatabaseSync(dbPath, { readOnly: true });
      t.after(() => db.close());
      const row = db.prepare("SELECT delivery,claimId FROM inbox WHERE id='old'").get();
      assert.equal(row.delivery, "stale");
      assert.equal(row.claimId, null);
    });
  }

  test(`${terminal} 不打断已送达的确认，也不丢用户输入`, (t) => {
    const { e, open, parentId, workerId, post } = setup(t);
    post(parentId, "reply", "answer", "ok");
    post(workerId, "question", "question", "ready?");
    const reply = e.next(workerId);
    const question = e.next(parentId);
    post(workerId, "finish", terminal, "terminal");
    e.ack(workerId, reply.id, reply.claimId);
    const reopened = open();
    reopened.reconcileDelivery(parentId, question.claimId, "delivered");
    const first = reopened.next(parentId);
    assert.equal(first.kind, terminal);
    reopened.reconcileDelivery(parentId, first.claimId, "not-delivered");
    reopened.user(parentId, { id: "u", body: "new instructions" });
    const user = reopened.next(parentId);
    assert.equal(user.kind, "user");
    reopened.ack(parentId, user.id, user.claimId);
    const second = reopened.next(parentId);
    assert.equal(second.kind, terminal);
    reopened.ack(parentId, second.id, second.claimId);
    assert.equal(reopened.next(workerId), null);
    assert.equal(reopened.next(parentId), null);
  });
}

test("旧版留下的已结束批次待发事件不能越过领取检查", (t) => {
  const { e, open, parentId, workerId, post, dbPath } = setup(t);
  post(workerId, "old", "question", "obsolete");
  post(workerId, "end", "failure", "finished");
  e.close();
  const db = new DatabaseSync(dbPath);
  db.exec("UPDATE inbox SET delivery='pending' WHERE id='old'");
  db.close();
  const reopened = open();
  assert.equal(reopened.next(parentId).kind, "failure");
});

test("新版本只能在上次执行结束后启动。旧回执、重复回执和错误版本不改变当前状态", (t) => {
  const { e, open, task, parentId, workerId, otherId, dispatchId, post } = setup(t);
  const next = { ...task, version: 2 };
  assert.throws(() => e.reserve(parentId, next));
  assert.throws(() => post(workerId, "r", "result", "wrong version", { version: 2 }));
  assert.equal(post(workerId, "f", "failure", "quota"), true);
  assert.equal(post(workerId, "f", "failure", "quota"), false);
  assert.equal(e.status(parentId, task.taskId).state, "failed");
  assert.equal(e.reserve(parentId, task).launch, false);
  assert.throws(() => e.reserve(parentId, next));
  const retry = e.reserve(parentId, next, () => ({ ...task, parentId, workerId, dispatchId, state: "terminated" }));
  assert.notEqual(retry.dispatchId, dispatchId);
  const another = open();
  assert.equal(another.reserve(parentId, next).launch, false);
  assert.equal(another.next(parentId), null);
  e.bind(parentId, retry.dispatchId, otherId);
  assert.throws(() => post(workerId, "late", "result", "stale"));
  assert.throws(() => post(workerId, "forged", "result", "stale", retry));
  assert.throws(() => e.reserve(parentId, task));
  assert.equal(e.status(parentId, task.taskId).state, "running");
  const result = { dispatchId: retry.dispatchId, version: 2, id: "done", kind: "result", body: "review me" };
  assert.throws(() => e.post(workerId, result));
  assert.equal(e.post(otherId, result), true);
  assert.equal(e.post(otherId, result), false);
  assert.throws(() => e.post(otherId, { ...result, id: "another" }));
  assert.equal(e.status(parentId, task.taskId).state, "submitted");
  assert.equal(another.next(parentId).id, "done");
});

test("同版本必须显式指向上次执行，并核实已经终止。确认丢失时重发不多派", (t) => {
  const { e, open, task, parentId, workerId, otherId, dispatchId, post } = setup(t);
  const proof = { ...task, dispatchId, parentId, workerId, state: "terminated" };
  const request = { ...task, retryOf: dispatchId };
  const sibling = open();
  assert.throws(() => e.reserve(parentId, { ...task, retryOf: "wrong" }, () => proof));
  assert.throws(() => e.reserve(parentId, request, () => null));
  assert.throws(() => e.reserve(parentId, request, () => ({ ...proof, workerId: otherId })));
  assert.throws(() => e.reserve(parentId, request, () => ({ ...proof, state: "running" })));
  assert.equal(e.status(parentId, task.taskId).dispatchId, dispatchId);
  post(workerId, "q", "question", "pending");
  const claim = e.next(parentId);
  assert.equal(claim.id, "q");
  const retry = e.reserve(parentId, request, () => proof);
  assert.equal(retry.launch, true);
  assert.notEqual(retry.dispatchId, dispatchId);
  assert.equal(retry.version, task.version);
  const duplicate = sibling.reserve(parentId, request, () => proof);
  assert.equal(duplicate.launch, false);
  assert.equal(duplicate.dispatchId, retry.dispatchId);
  assert.throws(() => e.reserve(parentId, { ...task, retryOf: retry.dispatchId }, () => proof));
  assert.throws(() => e.ack(parentId, claim.id, claim.claimId));
  assert.equal(e.inFlight(parentId), null);
  assert.throws(() => post(workerId, "late", "result", "done"));
  assert.throws(() => e.bind(parentId, retry.dispatchId, workerId));
  e.bind(parentId, retry.dispatchId, otherId);
  assert.throws(() => post(workerId, "late", "result", "done", { dispatchId: retry.dispatchId }));
  assert.equal(e.status(parentId, task.taskId).state, "running");
  assert.equal(post(otherId, "ok", "result", "done", { dispatchId: retry.dispatchId }), true);
  assert.equal(e.next(parentId).id, "ok");
});

test("隔离小改造可控失败和重跑，有实际文件证据", async () => {
  const first = createFixture();
  const second = createFixture();
  assert.notEqual(first.root, second.root);
  await assert.rejects(runEdit(first, { fail: true }), /controlled failure/);
  assert.equal(readFileSync(first.file, "utf8"), "before\n");
  const evidence = await runEdit(first, { delayMs: 10 });
  assert.equal(readFileSync(first.file, "utf8"), "after\n");
  assert.equal(evidence.file, first.file);
  assert.equal(readFileSync(second.file, "utf8"), "before\n");
});

function simulatedHost(t, f) {
  const children = [];
  const spawn = (role) => {
    const child = fork(new URL("./fixture.mjs", import.meta.url), [role], {
      cwd: f.root, windowsHide: true, execArgv: [], stdio: ["ignore", "ignore", "inherit", "ipc"],
      env: { SystemRoot: process.env.SystemRoot, TEMP: f.root, TMP: f.root },
    });
    children.push(child);
    return child;
  };
  t.after(() => { for (const child of children) if (child.exitCode === null && !child.signalCode) child.kill(); });
  async function start() {
    const host = spawn("scheduler");
    const ready = once(host, "message");
    host.send(f);
    return [host, (await ready)[0]];
  }
  return { start, spawn };
}

test("两个独立调度进程并发请求，只有一个拿到启动许可", { timeout: 15_000 }, async (t) => {
  const f = createFixture();
  const { start } = simulatedHost(t, f);
  const pairs = await Promise.all([start(), start()]);
  assert.equal(pairs.filter(([, receipt]) => receipt.launch).length, 1);
  assert.equal(pairs[0][1].dispatchId, pairs[1][1].dispatchId);
  for (const [host] of pairs) host.disconnect();
});

test("同名任务与会话在两个库分别调度，回执不可互用", (t) => {
  const { e, task, parentId, workerId, dispatchId } = setup(t);
  const other = new LeadEngine(createFixture().dbPath);
  t.after(() => other.close());
  const launch = other.reserve(parentId, task);
  other.bind(parentId, launch.dispatchId, workerId);
  const result = { dispatchId, version: 1, kind: "result", body: "A", id: "r" };
  assert.throws(() => other.post(workerId, result));
  assert.equal(other.status(parentId, task.taskId).state, "running");
  assert.equal(e.post(workerId, result), true);
  assert.equal(other.next(parentId), null);
});

test("启动子会话后、绑定前强杀调度进程，重启只复用已有执行者", { timeout: 15_000 }, async (t) => {
  const f = createFixture();
  const { start, spawn } = simulatedHost(t, f);
  const [first, intent] = await start();
  assert.equal(intent.launch, true);
  // 宿主保有执行进程，调度器在落库前退出。真实 CLI 由另一路探针验证。
  const worker = spawn("worker");
  const ready = once(worker, "message");
  worker.send({ ...f, dispatchId: intent.dispatchId });
  const [receipt] = await ready;
  const exited = once(first, "exit");
  first.kill("SIGKILL");
  await exited;
  const [restart, frozen] = await start();
  assert.equal(frozen.launch, false);
  assert.equal(frozen.dispatchId, intent.dispatchId);
  const authenticated = receipt;
  const e = new LeadEngine(f.dbPath);
  t.after(() => e.close());
  assert.throws(() => e.bind(f.parentId, intent.dispatchId, randomUUID()));
  assert.equal(e.reconcile(f.parentId, intent.dispatchId, () => null), false);
  assert.throws(() => e.reconcile(f.parentId, intent.dispatchId, () => ({ ...authenticated, version: 2 })));
  assert.throws(() => e.reconcile(f.parentId, intent.dispatchId, () => ({ ...authenticated, taskId: "foreign" })));
  assert.throws(() => e.reconcile(f.parentId, intent.dispatchId, () => ({ ...authenticated, parentId: f.otherId })));
  assert.throws(() => e.reconcile(f.parentId, intent.dispatchId, () => ({ ...authenticated, dispatchId: "foreign" })));
  assert.equal(e.status(f.parentId, f.task.taskId).state, "reserved");
  assert.equal(e.reconcile(f.parentId, intent.dispatchId, () => authenticated), true);
  assert.equal(e.status(f.parentId, f.task.taskId).workerId, receipt.workerId);
  const done = once(worker, "message");
  worker.send("edit");
  const [evidence] = await done;
  assert.equal(readFileSync(evidence.file, "utf8"), "after\n");
  assert.equal(readFileSync(f.log, "utf8").trim(), receipt.workerId);
  assert.equal(e.reserve(f.parentId, f.task).launch, false);
  worker.disconnect();
  restart.disconnect();
});
