pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS projects (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    root_path   TEXT NOT NULL UNIQUE,
    name        TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

-- pid/cwd/archived/archived_at 新库直接建在表里；旧库由 Store::migrate 的 ALTER 补齐。
CREATE TABLE IF NOT EXISTS sessions (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id    INTEGER NOT NULL REFERENCES projects(id),
    cc_session_id TEXT NOT NULL UNIQUE,
    status        TEXT NOT NULL,
    started_at    INTEGER NOT NULL,
    last_event_at INTEGER NOT NULL,
    ended_at      INTEGER,
    pid           INTEGER,
    -- 共享引擎的 PID 可同时服务多个 session，不能驱逐同 PID 的其他行。
    pid_shared    INTEGER NOT NULL DEFAULT 0,
    cwd           TEXT,
    archived      INTEGER NOT NULL DEFAULT 0,
    archived_at   INTEGER,
    pending_review TEXT,
    last_ai_text   TEXT,
    last_user_text TEXT,
    -- 已结束的回合数（v26）：每次回合结束（Stop）在 finish_turn 里与正文、状态同一事务加一。
    -- 切模型的钉子据此判断「切换之后有没有新回复」（任务 20261114-tui-model-switch 第七轮 R1）。
    turns          INTEGER NOT NULL DEFAULT 0,
    -- agent provider：claude（默认）/ kimi…，驱动卡片图标/标签与 resume 命令。旧库由 migrate 的 ALTER 补齐。
    -- 此 'claude' 默认值须与 DEFAULT_PROVIDER 常量、store.rs ALTER 语句中的 'claude' 一致；
    -- 改默认 provider 时三处都要改，models.rs 的绊线测试会在改常量时提醒。
    provider       TEXT NOT NULL DEFAULT 'claude',
    -- 多账号：该会话跑在哪个 profile（账号）上。**NULL = 默认账号**（agent 自己的目录），
    -- 老会话与不经 meowo 启动的会话都是 NULL——恰好是对的。
    --
    -- 恢复会话必须按它注入隔离环境变量，回到**同一个**账号：用当前活跃账号去 resume 一个旧会话，
    -- 会拿错误的身份去续一段不属于它的对话。
    profile        TEXT,
    -- 启动选项的**选择 map**（JSON 对象，option id → choice id，如 {"permission":
    -- "bypassPermissions"}）。新建时的选择在 claim 认领时写入；resume/接管重启进程时
    -- 按插件声明表把它现场翻译成 flag 回放——权限模式等选项是**启动参数**而非会话状态，
    -- 不回放的话每次重启都重置成 CLI 默认。接管时用户改了权限模式会合并写回（成为
    -- 会话新的持久形态）。存选择而非 flag：CLI 改 flag 名不受影响，且能按选项维度合并。
    -- NULL = 从未选过任何选项（或会话非 meowo 启动），恢复时不追加任何 flag。
    launch_args    TEXT,
    -- 跨 provider 切换的接续链（两列在 set_session_lineage 的同一事务里成对写入）：
    -- predecessor_id：本会话接替的上一段会话 id。NULL = 非切换产生的普通会话。
    -- superseded_by：本会话已被哪个后继接替。非 NULL 的行从看板列表/角标里折叠隐藏
    -- （谓词 superseded_by IS NULL，见 query.rs——四处口径必须同生共死），
    -- 但按 id 直取的回看路径（get_chat_history / session_header）不受影响。
    predecessor_id INTEGER,
    superseded_by  INTEGER,
    -- 工作组挂靠(v12,功能已移除):列保留,全仓无读写端(降版本要再做一版迁移,不值)。
    work_group_id  INTEGER REFERENCES work_groups(id),
    -- 附加目录（JSON 字符串数组）：一个会话经 agent 的附加目录 flag（claude --add-dir）
    -- 访问的其它仓。resume/接管重启时回放——不回放的话恢复的进程就丢了这些仓的访问权。
    -- NULL = 单目录会话。旧库由 migrate 的 ALTER 补齐。
    extra_dirs     TEXT,
    -- 侧栏「手动排序」拖出来的位置（v18）。NULL = 没拖过，排序键退回 started_at * 1024
    -- （见 query.rs MANUAL_KEY）：没拖过时手动顺序就是创建时间倒序，新会话出现在最上面。
    manual_rank    INTEGER,
    -- 会话开在 linked worktree 里时的原项目（主检出根目录，v32）。平时由 cwd 现场推算，
    -- 用不着它；worktree 被删、.git 文件跟着没了以后就推不出来了——标记完成、删 worktree
    -- 时趁目录还在记一笔，目录没了的会话才能给出「在原项目新开会话」。NULL = 没记过。
    origin_root    TEXT,
    -- Meowo 自己把这条会话的进程拉进了外部终端（v33）：「打开会话落到外部终端」偏好下的恢复
    -- 不建托管 PTY，进程归外部终端，光看托管表分不出它和用户在别处手起的会话。有这一笔的
    -- 不算「外部会话」，照常提醒、留在正常列表（见 meowo-app session_query::is_external_session）。
    -- 0 = 没记过（老库补齐后全是 0）。
    launched_by_meowo INTEGER NOT NULL DEFAULT 0,
    -- 这条会话是在 Meowo 里建的、或用户在 Meowo 里恢复/接管过（v34）。0 = 外部会话：hook
    -- 捕捉到的、用户在别处手起的会话，以及首次启动导入的历史会话。设置「显示外部会话」关着时
    -- 列表、角标、最近目录都只看 1 的行（Store::hiding_external）。写入点：pty handle_claim、
    -- acp create_row、supersede_session 抄给新段、恢复/接管路径。只在 origin_known = 1 时有意义。
    created_in_meowo INTEGER NOT NULL DEFAULT 0,
    -- 这条会话由认得 created_in_meowo 的版本写入（v36），上一列可信。0 = 来源未知：升级前的会话、
    -- 或升级后旧版本二进制写的，一律照常显示，不当外部会话藏（Store::meowo_only_sql）。
    -- 写入点：start_session、import_session 的 INSERT。
    origin_known INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS tasks (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id       INTEGER NOT NULL REFERENCES projects(id),
    session_id       INTEGER REFERENCES sessions(id),
    title            TEXT NOT NULL,
    column_name      TEXT NOT NULL,
    column_locked    INTEGER NOT NULL DEFAULT 0,
    current_activity TEXT,
    created_at       INTEGER NOT NULL,
    updated_at       INTEGER NOT NULL,
    -- 用户在 Meowo 里改过名（v19）：1 = 标题是用户定的，agent 自己起的标题（codex
    -- thread_name、kimi 生成标题、opencode 标题）不再覆盖它。见 Store::adopt_agent_title。
    title_locked     INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS todos (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id   INTEGER NOT NULL REFERENCES tasks(id),
    content   TEXT NOT NULL,
    status    TEXT NOT NULL,
    order_idx INTEGER NOT NULL,
    -- agent 自己的任务编号（claude TaskCreate 的 "1"/"2"…）。增量更新（TaskUpdate）靠它
    -- 定位行；快照式同步（sync_todos）不写它，恒 NULL。
    external_id TEXT,
    -- 「上一任务」残留标记（v14）：用户开新回合（UserPromptSubmit）时把现有行置 1——
    -- 它们属于上一个任务，新任务的待办还没写出来，不能照旧当成当前进度展示。
    -- 任何一条真实的待办写入（快照重插/增量触碰）都把对应行清回 0。
    -- 旧库由 migrate 的 ALTER 补齐，存量行归 0（= 现状语义，不算残留）。
    stale INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS prompt_queue (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    -- 临时会话尚未落 sessions 表，不能用外键；认领时整批搬到正式 id。
    session_id  INTEGER NOT NULL,
    draft_json  TEXT NOT NULL,
    state       TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    -- 拖拽排序后的位置（v31）。NULL = 没拖过，按 id（入队先后）排；拖过的取被挪动那几条原有的位置值
    -- 重新分配，所以新入队的（id 更大）照样排在最后。
    position    INTEGER
);

CREATE INDEX IF NOT EXISTS ix_prompt_queue_live ON prompt_queue(session_id, id)
    WHERE state IN ('held', 'paused', 'delivering', 'failed');
CREATE INDEX IF NOT EXISTS ix_prompt_queue_delivery ON prompt_queue(session_id) WHERE state = 'delivering';

CREATE TABLE IF NOT EXISTS turn_checkpoints (
    session_id  INTEGER NOT NULL,
    turn        INTEGER NOT NULL,
    repo_root   TEXT NOT NULL,
    start_ref   TEXT NOT NULL,
    end_ref     TEXT,
    error       TEXT,
    updated_at  INTEGER NOT NULL,
    PRIMARY KEY(session_id, turn, repo_root)
);

CREATE TABLE IF NOT EXISTS checkpoint_restores (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id  INTEGER NOT NULL,
    created_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS checkpoint_restore_repos (
    restore_id   INTEGER NOT NULL REFERENCES checkpoint_restores(id) ON DELETE CASCADE,
    repo_root    TEXT NOT NULL,
    snapshot_ref TEXT NOT NULL,
    PRIMARY KEY(restore_id, repo_root)
);

CREATE TABLE IF NOT EXISTS pr_monitors (
    key            TEXT PRIMARY KEY,
    cwd            TEXT NOT NULL,
    session_id     INTEGER NOT NULL,
    slug           TEXT NOT NULL,
    number         INTEGER NOT NULL,
    enabled        INTEGER NOT NULL DEFAULT 1,
    seeded         INTEGER NOT NULL DEFAULT 0,
    checks_state   TEXT,
    mergeable      TEXT,
    head_oid       TEXT,
    known_comments TEXT NOT NULL DEFAULT '[]',
    last_error     TEXT,
    updated_at     INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS pr_monitor_events (
    id           TEXT NOT NULL,
    monitor_key  TEXT NOT NULL REFERENCES pr_monitors(key) ON DELETE CASCADE,
    kind         TEXT NOT NULL,
    summary      TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    wake_state   TEXT NOT NULL DEFAULT 'pending',
    PRIMARY KEY(monitor_key, id)
);

CREATE INDEX IF NOT EXISTS ix_pr_monitor_events_key ON pr_monitor_events(monitor_key, created_at DESC);

CREATE UNIQUE INDEX IF NOT EXISTS ux_tasks_session ON tasks(session_id) WHERE session_id IS NOT NULL;

-- session_context: 来自 Claude Code statusline 的上下文用量（准确窗口与百分比）。
-- 按 cc_session_id 主键 upsert；statusline 每次渲染刷新。
CREATE TABLE IF NOT EXISTS session_context (
    cc_session_id TEXT PRIMARY KEY,
    used_pct      INTEGER,
    window_size   INTEGER,
    model         TEXT,
    effort        TEXT,
    updated_at    INTEGER NOT NULL
);

-- session_notes: 用户给会话挂的本地便签（手写备忘），按 cc_session_id 主键 upsert；
-- 清空便签即删除该行。与 transcript 标题/CC 数据无关，纯用户私有。
CREATE TABLE IF NOT EXISTS session_notes (
    cc_session_id TEXT PRIMARY KEY,
    note          TEXT NOT NULL,
    updated_at    INTEGER NOT NULL
);

-- work_groups(v12,功能已移除):多会话聚合的「工作组」,跨仓需求已收敛为单会话 +
-- 附加目录(sessions.extra_dirs)。表保留,全仓无读写端。
CREATE TABLE IF NOT EXISTS work_groups (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    title      TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

-- session_profile_history(v37):会话换过账号时记下「换之前在哪个账号、用到什么时候」。
-- profile 为 NULL = 默认账号。按账号统计 token 时据此切时段,切号后旧用量不跟着搬家。
CREATE TABLE IF NOT EXISTS session_profile_history (
    session_id INTEGER NOT NULL,
    profile    TEXT,
    until_ms   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_session_profile_history_session
    ON session_profile_history(session_id);

-- items(v39): 挂在工作区下的事项主线。未开始时无关联会话，开始后挂载主会话与子会话，
-- 状态从关联会话实时推导，不手工拖列。
CREATE TABLE IF NOT EXISTS items (
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    workspace_cwd     TEXT NOT NULL,
    title             TEXT NOT NULL,
    note              TEXT NOT NULL DEFAULT '',
    plan              TEXT NOT NULL DEFAULT '',
    conclusion        TEXT NOT NULL DEFAULT '',
    attachments_json  TEXT NOT NULL DEFAULT '[]',
    source_label      TEXT NOT NULL DEFAULT '',
    source_session_id INTEGER,
    done              INTEGER NOT NULL DEFAULT 0,
    done_at           INTEGER,
    created_at        INTEGER NOT NULL,
    updated_at        INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_items_workspace_done
    ON items(workspace_cwd, done, updated_at DESC);

-- item_sessions(v39): 事项与会话的主从关联。一个会话至多归属一条事项。
-- role: 'main' = 主线会话，'child' = 派出的子会话或延续会话。
CREATE TABLE IF NOT EXISTS item_sessions (
    item_id     INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    session_id  INTEGER NOT NULL UNIQUE,
    role        TEXT NOT NULL DEFAULT 'main',
    summary     TEXT NOT NULL DEFAULT '',
    created_at  INTEGER NOT NULL,
    PRIMARY KEY(item_id, session_id)
);
CREATE INDEX IF NOT EXISTS ix_item_sessions_item
    ON item_sessions(item_id, created_at ASC);

-- item_ledger(v39): 由 AI 自动同步维护的进展台账（不做手工待办勾选框）。
-- status: 'open' | 'active' | 'done' | 'dropped'
CREATE TABLE IF NOT EXISTS item_ledger (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    item_id     INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    external_id TEXT,
    text        TEXT NOT NULL,
    note        TEXT NOT NULL DEFAULT '',
    status      TEXT NOT NULL DEFAULT 'open',
    order_idx   INTEGER NOT NULL DEFAULT 0,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_item_ledger_item
    ON item_ledger(item_id, order_idx ASC, id ASC);
"#;
