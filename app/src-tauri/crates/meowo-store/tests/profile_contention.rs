//! 同时派出的两个执行者各写各的会话行。写账号要先读旧值，中间别的连接提交过也不能失败。

use meowo_store::Store;

#[test]
fn delegation_parallel_sessions_can_both_record_their_account() {
    let dir = std::env::temp_dir().join(format!("meowo-profile-contention-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("b.db");
    let store = Store::open(&db).unwrap();
    let project = store.upsert_project_by_root("/p", "p", 1).unwrap();
    let results: Vec<_> = std::thread::scope(|scope| {
        let workers: Vec<_> = ["a", "b"]
            .map(|id| {
                let (sid, _) = store.start_session(project, id, 1).unwrap();
                let db = &db;
                scope.spawn(move || {
                    let store = Store::open(db).unwrap();
                    (0..200).try_for_each(|n| {
                        store.set_session_profile(sid, Some("work"))?;
                        store.set_session_source(sid, Some("work"), "{}", n)
                    })
                })
            })
            .into();
        workers.into_iter().map(|w| w.join().unwrap()).collect()
    });
    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(results.iter().all(Result::is_ok), "{results:?}");
}
