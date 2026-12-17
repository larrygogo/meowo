use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
pub(crate) struct Selection {
    pub(super) id: i64,
    pub(super) version: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Action {
    Approve,
    Forget,
    Keep,
    Archive,
}

pub(super) fn apply(
    db: &Connection,
    action: Action,
    entries: &[Selection],
) -> rusqlite::Result<()> {
    // 聊天弹窗和设置页可以同时操作。任一版本已变化，整批回滚以免用户看到部分成功。
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
    for Selection { id, version } in entries {
        let (text,scope,topic,can_approve):(String,String,String,bool)=tx.query_row(
            "SELECT body,scope,topic,id IN pending_memory AND id NOT IN memory_archive AND conflict=0 AND previous IS NULL
             FROM memories JOIN memory_meta USING(id) WHERE id=? AND version=? AND body IS NOT NULL",
            params![id,version],|row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?)))?;
        match action {
            Action::Approve => {
                if !can_approve
                    || sensitive(&text)
                    || catalog::current(&tx, &scope, &topic, *id)?.is_some()
                {
                    return Err(rusqlite::Error::InvalidQuery);
                }
                approve_in(&tx, *id, &text)?;
            }
            Action::Forget => forget_in(&tx, *id)?,
            Action::Keep | Action::Archive => {
                if matches!(action, Action::Keep) {
                    tx.execute(
                        "INSERT OR IGNORE INTO memory_keep SELECT memory,other FROM memory_cleanup
                        WHERE memory=? AND other IS NOT NULL",
                        [id],
                    )?;
                }
                if tx.execute("DELETE FROM memory_cleanup WHERE memory=?", [id])? != 1 {
                    return Err(rusqlite::Error::InvalidQuery);
                }
                if matches!(action, Action::Archive) {
                    tx.execute("INSERT INTO memory_archive VALUES(?)", [id])?;
                }
            }
        }
    }
    tx.commit()
}

#[tauri::command]
pub(crate) async fn shared_memory_batch(
    action: Action,
    entries: Vec<Selection>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || open().and_then(|db| apply(&db, action, &entries)))
        .await
        .map_err(|_| "memory/write")?
        .map_err(|error| match error {
            rusqlite::Error::QueryReturnedNoRows | rusqlite::Error::InvalidQuery => {
                "memory/changed".into()
            }
            _ => "memory/write".into(),
        })
}

#[test]
fn changed_version_rolls_back_whole_batch() {
    let db = Connection::open_in_memory().unwrap();
    init(&db).unwrap();
    db.execute("INSERT INTO memory_auto VALUES('manual-review',1)", [])
        .unwrap();
    for note in ["使用文档模板", "发布前检查"] {
        insert(&db, "P", 1, note, true, false).unwrap();
    }
    let mut picks = [
        Selection { id: 1, version: 1 },
        Selection { id: 2, version: 2 },
    ];
    assert!(apply(&db, Action::Approve, &picks).is_err());
    assert!(entries(&db, Some("P")).unwrap().is_empty());
    picks[1].version = 1;
    apply(&db, Action::Approve, &picks).unwrap();
    assert_eq!(entries(&db, Some("P")).unwrap().len(), 2);
    apply(&db, Action::Forget, &picks).unwrap();
    assert!(entries(&db, None).unwrap().is_empty());
}
