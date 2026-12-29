-- 只有首次派发才需要这些表。run 和 task 一对一，一个主会话可以同时有多个，协议版本随 run 固定。
CREATE TABLE IF NOT EXISTS delegation_runs (
  seq INTEGER PRIMARY KEY,
  run_id TEXT NOT NULL UNIQUE,
  protocol INTEGER NOT NULL CHECK(protocol = 1),
  parent_id INTEGER NOT NULL REFERENCES sessions(id),
  task_id TEXT NOT NULL UNIQUE,
  goal TEXT NOT NULL,
  cwd TEXT NOT NULL,
  profile_id TEXT,
  workspace_write INTEGER NOT NULL CHECK(workspace_write IN (0,1)),
  accepted_at INTEGER,
  retired_at INTEGER
) STRICT;
-- 名字不能换也不能去掉：旧版每次派发都重跑「不存在就建唯一索引」，找不到同名索引会因并行任务建不成而报错。
CREATE INDEX IF NOT EXISTS delegation_active ON delegation_runs(parent_id)
  WHERE accepted_at IS NULL AND retired_at IS NULL;
CREATE INDEX IF NOT EXISTS delegation_history ON delegation_runs(parent_id, seq);

-- 模型与任务一起固定，重派沿用。单独存放让旧库的历史只读查询无需升级或猜测模型。
CREATE TABLE IF NOT EXISTS delegation_models (
  task_id TEXT PRIMARY KEY REFERENCES delegation_runs(task_id),
  provider TEXT NOT NULL CHECK(provider IN ('claude','codex')),
  model TEXT NOT NULL CHECK(length(trim(model)) > 0)
) STRICT;

-- 每次重派独立留痕。仅有宿主确认终止之后才能腾出写入位置。
CREATE TABLE IF NOT EXISTS delegation_dispatches (
  dispatch_id TEXT PRIMARY KEY,
  task_id TEXT NOT NULL REFERENCES delegation_runs(task_id),
  generation INTEGER NOT NULL CHECK(generation > 0),
  retry_of TEXT UNIQUE REFERENCES delegation_dispatches(dispatch_id),
  child_id INTEGER UNIQUE REFERENCES sessions(id),
  child_native_id TEXT UNIQUE,
  version INTEGER NOT NULL CHECK(version > 0),
  state TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  terminated_at INTEGER,
  UNIQUE(task_id, generation)
) STRICT;
CREATE UNIQUE INDEX IF NOT EXISTS delegation_writer ON delegation_dispatches(task_id) WHERE terminated_at IS NULL;

-- 授权只对本代次生效。已有代次沿用当时的任务权限，不能被后续批准覆盖。
CREATE TABLE IF NOT EXISTS delegation_grants (
  dispatch_id TEXT PRIMARY KEY REFERENCES delegation_dispatches(dispatch_id),
  workspace_write INTEGER NOT NULL CHECK(workspace_write IN (0,1))
) STRICT;

CREATE TABLE IF NOT EXISTS delegation_requests (
  parent_id INTEGER NOT NULL REFERENCES sessions(id),
  request_id TEXT NOT NULL,
  dispatch_id TEXT NOT NULL REFERENCES delegation_dispatches(dispatch_id),
  PRIMARY KEY(parent_id,request_id)
) STRICT;

-- 答复会生成新版本。原操作按输入版本去重，目标收到的则是更新后的版本。
CREATE TABLE IF NOT EXISTS delegation_events (
  seq INTEGER PRIMARY KEY,
  dispatch_id TEXT NOT NULL REFERENCES delegation_dispatches(dispatch_id),
  id TEXT NOT NULL,
  input_version INTEGER NOT NULL,
  version INTEGER NOT NULL,
  kind TEXT NOT NULL,
  body TEXT NOT NULL,
  evidence TEXT,
  sender_id INTEGER NOT NULL REFERENCES sessions(id),
  target_id INTEGER REFERENCES sessions(id),
  created_at INTEGER NOT NULL,
  delivery TEXT NOT NULL CHECK(delivery IN ('pending','claimed','acked','stale','recorded')),
  claim_id TEXT UNIQUE,
  CHECK((delivery = 'claimed') = (claim_id IS NOT NULL)),
  UNIQUE(dispatch_id,id)
) STRICT;
-- 在途位置按任务分开。一件任务的回执下落不明时，不能连带挡住其他任务的回报。
CREATE UNIQUE INDEX IF NOT EXISTS delegation_inflight ON delegation_events(target_id,dispatch_id) WHERE delivery='claimed';
CREATE INDEX IF NOT EXISTS delegation_pending ON delegation_events(target_id,seq) WHERE delivery='pending';

-- 附件和用户手调的执行者设置单放附表，避免改动已有主表导致旧版本回退读表失败。
CREATE TABLE IF NOT EXISTS delegation_event_attachments (
  event_seq INTEGER PRIMARY KEY REFERENCES delegation_events(seq),
  paths_json TEXT NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS delegation_worker_settings (
  dispatch_id TEXT PRIMARY KEY REFERENCES delegation_dispatches(dispatch_id),
  permission_mode TEXT,
  effort TEXT
) STRICT;
