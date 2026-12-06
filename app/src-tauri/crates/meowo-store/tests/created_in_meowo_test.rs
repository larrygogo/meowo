//! 「在 Meowo 里建的」标记（created_in_meowo，v34）与「显示外部会话」关着时的列表口径。

use meowo_store::{AdminQuery, ListOrder, Store};
use std::path::PathBuf;

struct TempDb(PathBuf);

impl TempDb {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!("meowo-cim-{tag}-{}.db", std::process::id()));
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
        TempDb(path)
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.0.display()));
        }
    }
}

fn ids(store: &Store, filter: &str) -> Vec<String> {
    let mut out: Vec<String> = store
        .live_sessions_scan(Some(filter), None, None, None, None, ListOrder::Activity, 100)
        .unwrap()
        .into_iter()
        .map(|row| row.session.cc_session_id)
        .collect();
    out.sort();
    out
}

/// 新会话默认是外部（hook 落库时什么痕迹都没有），Meowo 打标后才算自己的；关着「显示外部会话」时
/// 列表四个 tab、角标三处、会话管理页、最近目录都只看打过标的；开着时与改动前一样。
#[test]
fn hiding_external_filters_list_counts_admin_and_recent_cwds() {
    let db = TempDb::new("filter");
    {
        let store = Store::open(&db.0).unwrap();
        let pid = store.upsert_project_by_root("/p", "p", 1).unwrap();
        let make = |cc: &str, cwd: &str, at: i64| {
            let (id, _) = store.start_session(pid, cc, at).unwrap();
            store.set_session_cwd(id, cwd, at).unwrap();
            store.set_session_title(id, cc, at).unwrap();
            store.on_user_prompt(id, "hi", at).unwrap();
            id
        };
        let mine = make("mine", "C:/w/meowo", 100);
        let _outside = make("outside", "C:/w/elsewhere", 200);
        let shared_outside = make("shared-outside", "C:/w/meowo", 300);
        let ended_mine = make("ended-mine", "C:/w/done", 400);
        assert!(!store.created_in_meowo(mine).unwrap(), "hook 新建的行默认是外部");
        store.mark_created_in_meowo(mine).unwrap();
        store.mark_created_in_meowo(ended_mine).unwrap();
        store.end_session(ended_mine, 500).unwrap();
        assert!(store.created_in_meowo(mine).unwrap());
        assert!(!store.created_in_meowo(shared_outside).unwrap());
        assert!(!store.created_in_meowo(9999).unwrap(), "会话不存在也不报错");
    }

    let all = Store::open(&db.0).unwrap();
    assert_eq!(ids(&all, "all"), ["ended-mine", "mine", "outside", "shared-outside"]);
    assert_eq!(all.live_sessions_totals().unwrap().0, 4);
    assert_eq!(all.live_count_candidates().unwrap().len(), 3);
    assert_eq!(all.recent_cwds(10).unwrap().len(), 3);

    let hidden = Store::open(&db.0).unwrap().hiding_external(true);
    assert_eq!(ids(&hidden, "all"), ["ended-mine", "mine"]);
    assert_eq!(ids(&hidden, "running"), ["mine"]);
    assert_eq!(hidden.live_sessions_totals().unwrap(), (2, 0));
    assert_eq!(
        hidden.live_totals_for(&["mine".into(), "outside".into()]).unwrap(),
        (1, 0),
        "按 id 扣减也走同一口径，外部会话本来就没算进 total，不能再扣一次"
    );
    let candidates: Vec<String> = hidden
        .live_count_candidates()
        .unwrap()
        .into_iter()
        .map(|c| c.cc_session_id)
        .collect();
    assert_eq!(candidates, ["mine"]);
    let (rows, total) = hidden
        .session_admin_page(&AdminQuery { limit: 10, ..Default::default() })
        .unwrap();
    assert_eq!(total, 2);
    assert_eq!(rows.len(), 2);
    // C:/w/meowo 同时有自己的和外部的会话：照常出现；只被外部会话用过的 C:/w/elsewhere 不出现。
    let mut cwds = hidden.recent_cwds(10).unwrap();
    cwds.sort();
    assert_eq!(cwds, ["C:/w/done", "C:/w/meowo"]);
    let with_last: Vec<String> = hidden
        .recent_cwds_with_last(10)
        .unwrap()
        .into_iter()
        .map(|(cwd, _)| cwd)
        .collect();
    assert!(!with_last.contains(&"C:/w/elsewhere".to_string()));
}

/// /clear 换代出来的新段算 Meowo 建的：关着「显示外部会话」时清空上下文不能让会话从列表里消失。
#[test]
fn supersede_marks_new_segment_as_created_in_meowo() {
    let store = Store::open_in_memory().unwrap();
    let pid = store.upsert_project_by_root("/p", "p", 1).unwrap();
    let (old, _) = store.start_session(pid, "old", 1).unwrap();
    store.mark_created_in_meowo(old).unwrap();
    let (new, _) = store.start_session(pid, "new", 2).unwrap();
    assert!(!store.created_in_meowo(new).unwrap());
    store.supersede_session(old, new, 3).unwrap();
    assert!(store.created_in_meowo(new).unwrap());
}

/// 导入的历史会话（首次启动从 agent 目录导进来的）一律是外部。
#[test]
fn imported_history_is_external() {
    let store = Store::open_in_memory().unwrap();
    let pid = store.upsert_project_by_root("/p", "p", 1).unwrap();
    assert!(store.import_session("hist", pid, "历史", Some("C:/w/x"), 1000).unwrap());
    let sid = store.find_session_id_pub("hist").unwrap().unwrap();
    assert!(!store.created_in_meowo(sid).unwrap());
}

/// v33 老库升级：补列并回填——导入特征的行记 0，其余（分不清谁建的老会话）一律记 1，
/// 升级后 Meowo 里建过的会话不会从列表里消失。重复 open 不会把之后的新外部会话也回填成 1。
#[test]
fn migrate_v33_backfills_created_in_meowo() {
    let db = TempDb::new("mig-v33");
    let (old_mine, old_ended, imported) = {
        let store = Store::open(&db.0).unwrap();
        let pid = store.upsert_project_by_root("/p", "p", 1).unwrap();
        let (a, _) = store.start_session(pid, "old-mine", 10).unwrap();
        let (b, _) = store.start_session(pid, "old-ended", 20).unwrap();
        store.end_session(b, 30).unwrap();
        assert!(store.import_session("imported", pid, "导入", Some("C:/w/x"), 40).unwrap());
        let c = store.find_session_id_pub("imported").unwrap().unwrap();
        drop(store);
        let conn = rusqlite::Connection::open(&db.0).unwrap();
        conn.execute_batch("ALTER TABLE sessions DROP COLUMN created_in_meowo; PRAGMA user_version = 33;")
            .unwrap();
        (a, b, c)
    };
    let store = Store::open(&db.0).unwrap();
    assert_eq!(store.user_version().unwrap(), Store::CURRENT_USER_VERSION);
    assert!(store.created_in_meowo(old_mine).unwrap());
    assert!(store.created_in_meowo(old_ended).unwrap());
    assert!(!store.created_in_meowo(imported).unwrap());
    let pid = store.upsert_project_by_root("/p", "p", 1).unwrap();
    let (fresh, _) = store.start_session(pid, "fresh-outside", 50).unwrap();
    drop(store);
    let store = Store::open(&db.0).unwrap();
    assert!(!store.created_in_meowo(fresh).unwrap(), "升级完成后不再回填");
}

/// 拿本机真实库的副本走一遍升级：回填后列表、角标、最近目录在两种开关下的条数。
///   MEOWO_VERIFY_DB=<副本路径> cargo test -p meowo-store --test created_in_meowo_test -- --ignored --nocapture
/// 只认副本：Store::open 会迁移它。
#[test]
#[ignore = "读本机真实库副本；仅供手动验证"]
fn verify_real_db_copy() {
    let Ok(path) = std::env::var("MEOWO_VERIFY_DB") else {
        return;
    };
    let before = rusqlite::Connection::open(&path)
        .unwrap()
        .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
        .unwrap();
    let all = Store::open(&path).unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    let (total, marked): (i64, i64) = conn
        .query_row("SELECT COUNT(*), COALESCE(SUM(created_in_meowo), 0) FROM sessions", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    println!("user_version {before} -> {}", all.user_version().unwrap());
    println!("sessions {total}, created_in_meowo=1 {marked}");
    println!("show:  all-tab {} totals {:?} cwds {}", ids(&all, "all").len(), all.live_sessions_totals().unwrap(), all.recent_cwds(500).unwrap().len());
    let hidden = Store::open(&path).unwrap().hiding_external(true);
    println!("hide:  all-tab {} totals {:?} cwds {}", ids(&hidden, "all").len(), hidden.live_sessions_totals().unwrap(), hidden.recent_cwds(500).unwrap().len());
}
