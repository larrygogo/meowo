use super::*;
use serde_json::{json, Value};

fn database() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    init(&db).unwrap();
    db
}

fn save(db: &Connection, args: Value) -> Value {
    let scopes = Scopes {
        project: "P".into(),
        workspace: "W".into(),
    };
    scopes::persist(db, &scopes, 1, &args).unwrap()
}

#[test]
fn no_padding_and_aliases() {
    let db = database();
    save(
        &db,
        json!({"scope":"project","review":false,"text":"Meowo 链接的右键菜单","keywords":["鼠标右击"]}),
    );
    save_live(&db, "P", 2, "记住：端口映射").unwrap();
    assert!(ranked(&db, "P", "世界地理").unwrap().is_empty());
    assert!(ranked(&db, "P", "Meowo 记忆系统 召回").unwrap().is_empty());
    let hits = ranked(&db, "P", "鼠标右击").unwrap();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].text.contains("右键菜单"));
    assert!(ranked(&db, "Q", "鼠标右击").unwrap().is_empty());
    forget(&db, hits[0].id).unwrap();
    assert!(ranked(&db, "P", "鼠标右击").unwrap().is_empty());
}

#[test]
fn either_review_flag_holds_suggestions() {
    let db = database();
    save(
        &db,
        json!({"scope":"project","review":true,"text":"推测偏好"}),
    );
    db.execute("INSERT INTO memory_auto VALUES('manual-review',1)", [])
        .unwrap();
    save(
        &db,
        json!({"scope":"project","review":false,"text":"另一个偏好"}),
    );
    assert!(entries(&db, Some("P")).unwrap().is_empty());
    assert_eq!(entries(&db, None).unwrap().len(), 2);
}

#[test]
fn questions_and_one_offs() {
    for msg in [
        "这个项目以后统一用 npm 吗？",
        "这个项目默认用 Bun，这次先试试 npm",
        "这个项目以后统一用 npm 吗",
    ] {
        assert!(parse(msg).is_none(), "{msg}");
    }
}

#[test]
fn stale_agent_note_is_revalidated() {
    let db = database();
    let args = json!({"scope":"project","text":"本地使用 SQLite","review":false});
    save(&db, args.clone());
    db.execute("UPDATE memory_review SET checked=0", [])
        .unwrap();
    save(&db, args);
    assert_eq!(ranked(&db, "P", "SQLite").unwrap().len(), 1);
}

#[test]
fn decisions_supersede_only_after_confirmation() {
    let db = database();
    save_live(&db, "P", 1, "这个项目以后统一用 npm").unwrap();
    db.execute("INSERT INTO memory_auto VALUES('manual-review',1)", [])
        .unwrap();
    save_live(&db, "P", 2, "这个项目以后统一用 Bun").unwrap();
    let pending = entries(&db, None)
        .unwrap()
        .into_iter()
        .find(|e| e.pending)
        .unwrap();
    assert_eq!(entries(&db, Some("P")).unwrap().len(), 1);
    approve(&db, pending.id, &pending.text).unwrap();
    let active = entries(&db, Some("P")).unwrap();
    assert_eq!(active.len(), 1);
    assert!(active[0].text.contains("Bun"));
}

#[test]
fn explicit_update_is_atomic_and_stale_updates_fail() {
    let db = database();
    save(
        &db,
        json!({"scope":"project","text":"允许中继","review":false,"topic":"relay","type":"decision"}),
    );
    let old = entries(&db, Some("P")).unwrap()[0].id;
    save(
        &db,
        json!({"scope":"project","text":"关闭中继","review":false,"topic":"relay","type":"decision","supersedes":old,"version":1}),
    );
    assert_eq!(entries(&db, Some("P")).unwrap().len(), 1);
    let scope = Scopes {
        project: "P".into(),
        workspace: "W".into(),
    };
    assert!(scopes::persist(
        &db,
        &scope,
        1,
        &json!({"scope":"project","review":false,"text":"过时的修改","supersedes":old,"version":1})
    )
    .is_err());
}

#[test]
fn old_records_migrate_and_reopen() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE memories(id INTEGER PRIMARY KEY,scope TEXT NOT NULL,session INTEGER NOT NULL,digest BLOB NOT NULL,body TEXT,UNIQUE(scope,session,digest))").unwrap();
    let text = "默认用中文回复";
    db.execute(
        "INSERT INTO memories VALUES(1,'',1,?,?)",
        params![Sha256::digest(text).to_vec(), text],
    )
    .unwrap();
    init(&db).unwrap();
    init(&db).unwrap();
    let hits = select(&db, "P", "W", "").unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].kind, "preference");
}

#[test]
fn inferred_preferences_wait_in_manual_mode() {
    let db = database();
    db.execute("INSERT INTO memory_auto VALUES('manual-review',1)", [])
        .unwrap();
    save_live(&db, "P", 1, "以后用中文回复").unwrap();
    assert!(entries(&db, Some("P")).unwrap().is_empty());
    save_live(&db, "P", 1, "记住：明确要求").unwrap();
    assert_eq!(entries(&db, Some("P")).unwrap().len(), 1);
}

#[test]
fn task_progress_and_manual_close() {
    let db = database();
    save(
        &db,
        json!({"type":"task","scope":"project","text":"迁移还差测试","topic":"migration","review":false}),
    );
    let task = select(&db, "P", "W", "").unwrap().remove(0);
    save(
        &db,
        json!({"type":"task","scope":"project","text":"迁移已完成","topic":"migration","review":false,"supersedes":task.id,"version":1,"completed":true}),
    );
    assert!(select(&db, "P", "W", "").unwrap().is_empty());
}

#[test]
fn approve_edited_duplicate_keeps_active_memory_and_replay_guard() {
    let db = database();
    db.execute("INSERT INTO memory_auto VALUES('manual-review',1)", []).unwrap();
    insert(&db, "P", 1, "使用 Bun", false, true).unwrap();
    insert(&db, "Q", 1, "使用 Bun", false, true).unwrap();
    let active = entries(&db, Some("P")).unwrap()[0].id;
    db.execute("UPDATE memory_review SET checked=0 WHERE id=?", [active]).unwrap();
    let candidate = "这个项目统一用 Bun 安装";
    insert(&db, "P", 2, candidate, true, false).unwrap();
    let pending = entries(&db, None).unwrap().into_iter().find(|e| e.pending).unwrap();
    approve(&db, pending.id, "使用 Bun").unwrap();
    insert(&db, "P", 2, candidate, true, false).unwrap();
    assert_eq!(entries(&db, None).unwrap().len(), 2);
    assert_eq!(ranked(&db, "P", "Bun").unwrap()[0].id, active);
    assert_eq!(entries(&db, Some("Q")).unwrap().len(), 1);
    let pending: i64 = db.query_row("SELECT count(*) FROM pending_memory", [], |r| r.get(0)).unwrap();
    assert_eq!(pending, 0);
}
