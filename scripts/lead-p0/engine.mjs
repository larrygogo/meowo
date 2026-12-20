// P0 探针专用数据库。外层宿主用真实会话通道传入身份，不能把这些方法直接交给模型调用。
import { DatabaseSync } from "node:sqlite";
import { randomUUID } from "node:crypto";

function check(condition, reason) {
  if (!condition) throw new Error(reason);
}

function text(value) {
  check(typeof value === "string" && value.trim() && !value.includes("\0"), "invalid text");
  return value;
}

function fields(input, allowed) {
  check(input && Object.keys(input).every((key) => allowed.includes(key)), "unknown field");
}

const schema = `
  CREATE TABLE IF NOT EXISTS attempts (
    dispatchId TEXT PRIMARY KEY, parentId TEXT NOT NULL, workerId TEXT UNIQUE,
    taskId TEXT NOT NULL, version INTEGER NOT NULL, state TEXT NOT NULL,
    generation INTEGER NOT NULL, retryOf TEXT UNIQUE,
    UNIQUE(taskId, generation)
  ) STRICT;
  CREATE UNIQUE INDEX IF NOT EXISTS single_writer ON attempts(taskId) WHERE state IN ('reserved','running');
  CREATE TABLE IF NOT EXISTS presence (id TEXT PRIMARY KEY, mode TEXT NOT NULL) STRICT;
  CREATE TABLE IF NOT EXISTS inbox (
    seq INTEGER PRIMARY KEY, id TEXT NOT NULL, kind TEXT NOT NULL, body TEXT NOT NULL,
    target TEXT NOT NULL, senderId TEXT, dispatchId TEXT REFERENCES attempts, version INTEGER,
    delivery TEXT NOT NULL DEFAULT 'pending', claimId TEXT UNIQUE,
    UNIQUE(target, id)
  ) STRICT;
  CREATE UNIQUE INDEX IF NOT EXISTS single_delivery ON inbox(target) WHERE delivery='claimed';
`;

// 复验 D2 中重开后旧提问抢在失败消息前送出。重排和领取共用同一条件，也挡住旧版残留的待发消息。
const deliverable = `(inbox.kind='user' OR EXISTS (
  SELECT 1 FROM attempts a
  WHERE a.dispatchId=inbox.dispatchId AND a.version=inbox.version
    AND NOT EXISTS (SELECT 1 FROM attempts b WHERE b.taskId=a.taskId AND b.generation>a.generation)
    AND ((a.state='running' AND inbox.kind IN ('request','question','answer'))
      OR (a.state='submitted' AND inbox.kind='result')
      OR (a.state='failed' AND inbox.kind='failure'))
))`;

export class LeadEngine {
  #db;
  // 令牌只用于限制当前连接能直接绑定和确认的范围。重启时只信落库的意图和宿主核实的回执。
  #launches = new Set();
  #claims = new Map();

  constructor(dbPath) {
    this.#db = new DatabaseSync(dbPath);
    this.#db.exec("PRAGMA busy_timeout=5000; PRAGMA foreign_keys=ON;");
    this.#db.exec(schema);
  }

  close() {
    this.#db?.close();
    this.#db = null;
  }

  #atomic(fn) {
    this.#db.exec("BEGIN IMMEDIATE");
    try {
      const result = fn();
      this.#db.exec("COMMIT");
      return result;
    } catch (error) {
      this.#db.exec("ROLLBACK");
      throw error;
    }
  }

  #one(sql, ...values) {
    const row = this.#db.prepare(sql).get(...values);
    return row ? { ...row } : null;
  }

  #run(sql, ...values) {
    return this.#db.prepare(sql).run(...values).changes;
  }

  status(parentId, taskId) {
    const row = this.#one("SELECT * FROM attempts WHERE taskId=? ORDER BY generation DESC LIMIT 1", text(taskId));
    check(!row || row.parentId === text(parentId), "wrong owner");
    return row;
  }

  reserve(parentId, { taskId, version, retryOf = null }, lookup) {
    text(parentId);
    check(Number.isSafeInteger(version) && version > 0, "invalid version");
    if (retryOf !== null) text(retryOf);
    const decision = this.#atomic(() => {
      const previous = this.status(parentId, taskId);
      if (retryOf !== null) check(previous?.version === version, "retry must match current version");
      if (previous) {
        if (version === previous.version && (!retryOf || retryOf === previous.retryOf)) {
          return { ...previous, launch: false };
        }
        check(retryOf === previous.dispatchId || version > previous.version, "stale dispatch");
        // 执行者发出失败/交付时，写入进程可能仍未退出。宿主必须另行证实同一批次已终止。
        check(previous.workerId && typeof lookup === "function", "original writer unverified");
        const proof = lookup(previous.dispatchId);
        check(proof?.state === "terminated" && proof.dispatchId === previous.dispatchId &&
          proof.workerId === previous.workerId && proof.parentId === parentId &&
          proof.taskId === taskId && proof.version === previous.version, "original writer unverified");
        this.#run("UPDATE attempts SET state='interrupted' WHERE dispatchId=? AND state='running'", previous.dispatchId);
        this.#run("UPDATE inbox SET delivery='stale',claimId=NULL WHERE dispatchId=? AND delivery IN ('pending','claimed')", previous.dispatchId);
      }
      check(!this.#one("SELECT 1 FROM attempts WHERE workerId=?", parentId), "worker cannot dispatch");
      const dispatchId = randomUUID();
      this.#run("INSERT INTO attempts(dispatchId, parentId, taskId, version, generation, retryOf, state) VALUES (?, ?, ?, ?, ?, ?, 'reserved')",
        dispatchId, parentId, taskId, version, (previous?.generation ?? 0) + 1, retryOf);
      return { ...this.status(parentId, taskId), launch: true };
    });
    if (decision.launch) this.#launches.add(decision.dispatchId);
    return decision;
  }

  #attach(parentId, dispatchId, workerId) {
    check(text(parentId) !== text(workerId), "same session");
    this.#atomic(() => {
      check(!this.#one("SELECT 1 FROM attempts WHERE parentId=? OR workerId=?", workerId, workerId), "session already bound");
      check(this.#run("UPDATE attempts SET state='running',workerId=? WHERE parentId=? AND dispatchId=? AND state='reserved'",
        workerId, parentId, text(dispatchId)), "invalid binding");
    });
    this.#launches.delete(dispatchId);
  }

  bind(parentId, dispatchId, workerId) {
    check(this.#launches.has(dispatchId), "verify original launch before binding");
    this.#attach(parentId, dispatchId, workerId);
  }

  reconcile(parentId, dispatchId, lookup) {
    // 宿主须按启动批次查询，不能根据 cwd、进程号或目录里最近的文件推定归属。
    const row = this.#one("SELECT * FROM attempts WHERE parentId=? AND dispatchId=? AND state='reserved'", text(parentId), text(dispatchId));
    check(row, "not awaiting reconciliation");
    const receipt = lookup(dispatchId);
    if (receipt == null) return false;
    check(receipt.parentId === parentId && receipt.dispatchId === dispatchId &&
      receipt.taskId === row.taskId && receipt.version === row.version, "wrong launch");
    this.#attach(parentId, dispatchId, receipt.workerId);
    return true;
  }

  #enqueue(target, senderId, { id, kind, body, dispatchId, version }) {
    text(target);
    text(id);
    text(body);
    const prior = this.#one("SELECT * FROM inbox WHERE target=? AND id=?", target, id);
    if (prior) {
      check(prior.senderId === senderId && prior.kind === kind && prior.dispatchId === dispatchId &&
        prior.version === version && prior.body === body, "conflicting event");
      return false;
    }
    this.#run("INSERT INTO inbox(target,id,senderId,kind,body,dispatchId,version) VALUES (?,?,?,?,?,?,?)",
      target, id, senderId, kind, body, dispatchId, version);
    return true;
  }

  post(senderId, message) {
    fields(message, ["id", "kind", "dispatchId", "version", "body"]);
    const { dispatchId, version, kind } = message;
    return this.#atomic(() => {
      const current = this.#one("SELECT * FROM attempts WHERE dispatchId=?", text(dispatchId));
      check(current?.workerId && current.version === version, "unbound or wrong version");
      check(this.status(current.parentId, current.taskId).dispatchId === dispatchId, "stale dispatch");
      const fromParent = ["request", "answer"].includes(kind);
      check(fromParent || ["question", "result", "failure"].includes(kind), "invalid kind");
      check(text(senderId) === (fromParent ? current.parentId : current.workerId), "wrong sender");
      const target = fromParent ? current.workerId : current.parentId;
      if (!this.#enqueue(target, senderId, message)) return false;
      check(current.state === "running", "attempt ended");
      if (kind === "result" || kind === "failure") {
        // 执行者的退出只关闭写入，不替用户或独立验证者验收。
        this.#run("UPDATE attempts SET state=? WHERE dispatchId=?", kind === "result" ? "submitted" : "failed", dispatchId);
        this.#run("UPDATE inbox SET delivery='stale' WHERE dispatchId=? AND delivery='pending' AND kind IN ('request','answer','question')", dispatchId);
      }
      return true;
    });
  }

  user(sessionId, message) {
    fields(message, ["id", "body"]);
    return this.#atomic(() => this.#enqueue(sessionId, null, {
      id: message.id, body: message.body, kind: "user", dispatchId: null, version: null,
    }));
  }

  setState(sessionId, state) {
    check(["idle", "busy", "closed"].includes(state), "invalid presence");
    this.#run("INSERT INTO presence VALUES(?,?) ON CONFLICT(id) DO UPDATE SET mode=excluded.mode", text(sessionId), state);
  }

  inFlight(sessionId) {
    return this.#one("SELECT * FROM inbox WHERE target=? AND delivery='claimed'", text(sessionId));
  }

  next(sessionId) {
    const item = this.#atomic(() => {
      if (this.inFlight(sessionId) || this.#one("SELECT 1 FROM presence WHERE id=? AND mode!='idle'", sessionId)) return null;
      const event = this.#one(`SELECT seq FROM inbox WHERE target=? AND delivery='pending' AND ${deliverable}
        ORDER BY (kind='user') DESC, seq LIMIT 1`, sessionId);
      if (!event) return null;
      this.#run("UPDATE inbox SET delivery='claimed',claimId=? WHERE seq=?", randomUUID(), event.seq);
      return this.inFlight(sessionId);
    });
    if (item) this.#claims.set(sessionId, item.claimId);
    return item;
  }

  ack(sessionId, id, claimId) {
    // 复验 D1 中旧回调和新领取共用同一连接和事件号。必须核对回调持有的原始领取号。
    check(claimId && this.#claims.get(sessionId) === claimId, "not current claim");
    check(this.#run(`UPDATE inbox SET delivery='acked',claimId=NULL
      WHERE target=? AND id=? AND claimId=? AND delivery='claimed'`,
      text(sessionId), text(id), text(claimId)), "not current claim");
    this.#claims.delete(sessionId);
  }

  reconcileDelivery(sessionId, claimId, outcome) {
    // 发送成功而确认丢失时，盲目重放会多执行一次。只有明确未送达才重新排队。
    check(["unknown", "delivered", "not-delivered"].includes(outcome), "invalid outcome");
    const delivery = { unknown: "claimed", delivered: "acked", "not-delivered": "pending" }[outcome];
    check(this.#run(`UPDATE inbox SET
      delivery=CASE WHEN ?='pending' AND NOT ${deliverable} THEN 'stale' ELSE ? END,claimId=?
      WHERE target=? AND claimId=? AND delivery='claimed'`,
      delivery, delivery, outcome === "unknown" ? claimId : null, text(sessionId), text(claimId)), "not current claim");
    if (outcome !== "unknown" && this.#claims.get(sessionId) === claimId) this.#claims.delete(sessionId);
  }
}
