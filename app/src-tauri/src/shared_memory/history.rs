use super::*;
use meowo_protocol::journal::{JournalBody, JournalRole};

pub(super) fn normalize(line: &str) -> String {
    if let Some(pref) = upkeep::preference(line) {
        return pref.into();
    }
    let sentence = line.trim().trim_end_matches(['。', '.', '！', '!']);
    for subject in ["这个项目", "这个仓库", "我们项目", "本项目", "项目", "仓库"]
    {
        let Some(rule) = sentence.strip_prefix(subject) else {
            continue;
        };
        let rule = rule.strip_prefix("以后").unwrap_or(rule);
        for verb in ["统一使用", "统一用", "统一采用", "默认使用", "默认用"] {
            let Some(tool) = rule.strip_prefix(verb) else {
                continue;
            };
            for name in [
                "Bun",
                "npm",
                "pnpm",
                "Yarn",
                "SQLite",
                "React",
                "Rust",
                "TypeScript",
            ] {
                if tool.trim().eq_ignore_ascii_case(name) {
                    let mode = if verb.starts_with("默认") {
                        "默认"
                    } else {
                        "统一"
                    };
                    return format!("项目{mode}使用 {name}");
                }
            }
        }
    }
    line.to_owned()
}

fn eligible(line: &str) -> bool {
    let lower = line.to_lowercase();
    if transient(line)
        || line.chars().count() > 180
        || line.chars().any(char::is_control)
        || line.contains(['?', '？', '@', '=', ':', '：', '/'])
        || sensitive(line)
        || [
            "假如",
            "如果",
            "比如",
            "例如",
            "临时",
            "这次",
            "能否",
            "是否",
            "可以吗",
            "忘记",
            "忘掉",
            "之前",
            "撤销",
            "token",
            "secret",
        ]
        .iter()
        .any(|s| lower.contains(s))
    {
        return false;
    }
    !line.is_empty()
}

fn candidate(line: &str, scopes: &Scopes) -> Option<(String, String)> {
    let line = line.trim();
    if !eligible(line) {
        return None;
    }
    if let Some(pref) = upkeep::preference(line) {
        return Some((String::new(), pref.into()));
    }
    let scope = if line.starts_with("这个工作区") || line.starts_with("本工作区") {
        &scopes.workspace
    } else if ["项目", "这个项目", "本项目", "这个仓库", "我们项目", "仓库"]
        .iter()
        .any(|s| line.starts_with(s))
    {
        &scopes.project
    } else {
        return None;
    };
    if scope.is_empty()
        || ![
            "决定", "约定", "始终", "默认", "统一", "必须", "以后", "禁止",
        ]
        .iter()
        .any(|s| line.contains(s))
    {
        return None;
    }
    Some((scope.clone(), normalize(line)))
}

pub(super) fn scan(db: &Connection) -> rusqlite::Result<()> {
    if !automation::enabled(db, "")? {
        return Ok(());
    }
    let path = crate::db_path().with_file_name("chat-journal.db");
    if !path.is_file() {
        return Ok(());
    }
    let journal = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let Ok(store) = crate::open_store(&crate::db_path()) else {
        return Ok(());
    };
    let hubs = db
        .prepare(
            "SELECT hub FROM memory_auto WHERE enabled=1 AND hub<>'' AND hub<>'manual-review'",
        )?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for hub in hubs {
        let workspace = Scopes::resolve(Path::new(&hub), None);
        if workspace.workspace.is_empty() {
            continue;
        }
        replay(db, &journal, &hub, |sid| {
            let dir = store.session_cwd(sid).ok().flatten()?;
            (dir == hub && automation::allowed(db, &hub).unwrap_or(false))
                .then(|| Scopes::resolve(Path::new(&dir), None))
        })?;
    }
    Ok(())
}

pub(super) mod semantic;

fn replay(
    db: &Connection,
    journal: &Connection,
    hub: &str,
    resolve: impl Fn(i64) -> Option<Scopes>,
) -> rusqlite::Result<()> {
    let mut cursor: i64 = db.query_row(
        "SELECT COALESCE(MAX(cursor),0) FROM memory_workspace_scan WHERE hub=?",
        [hub],
        |row| row.get(0),
    )?;
    let mut scopes = std::collections::HashMap::new();
    let mut statement=journal.prepare("SELECT rowid,session_id,body FROM journal_items WHERE rowid>? AND kind='message' AND length(body)<4096 ORDER BY rowid LIMIT 500")?;
    for _ in 0..20 {
        let batch = statement
            .query_map([cursor], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if batch.is_empty() {
            break;
        }
        for (id, sid, body) in batch {
            cursor = id;
            let Ok(JournalBody::Message {
                role: JournalRole::User,
                text,
                ..
            }) = serde_json::from_str(&body)
            else {
                continue;
            };
            let Some(scope) = scopes.entry(sid).or_insert_with(|| resolve(sid)) else {
                continue;
            };
            if let Some((key, note)) = candidate(&text, scope) {
                let known: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM memory_sources WHERE session=? AND digest=?)",
                    params![sid, Sha256::digest(note.as_bytes()).to_vec()],
                    |row| row.get(0),
                )?;
                if !known {
                    insert(db, &key, sid, &note, true, false)?;
                }
            }
        }
        db.execute("INSERT INTO memory_workspace_scan VALUES(?,?) ON CONFLICT(hub) DO UPDATE SET cursor=max(cursor,excluded.cursor)",params![hub,cursor])?;
    }
    Ok(())
}

#[test]
fn history_review_and_replay() {
    let db = Connection::open_in_memory().unwrap();
    init(&db).unwrap();
    let journal = Connection::open_in_memory().unwrap();
    journal
        .execute_batch("CREATE TABLE journal_items(session_id INTEGER,kind TEXT,body TEXT)")
        .unwrap();
    for (role, text) in [
        ("assistant", "本项目决定使用 npm"),
        ("user", "本项目决定用密码登录"),
        ("user", "这个仓库以后统一用 bun"),
        ("user", "项目统一使用 Bun。"),
    ] {
        let body = serde_json::json!({"kind":"message","role":role,"text":text});
        journal
            .execute(
                "INSERT INTO journal_items VALUES(1,'message',?)",
                [body.to_string()],
            )
            .unwrap();
    }
    let run = || {
        replay(&db, &journal, "W", |_| {
            Some(Scopes {
                project: "A".into(),
                workspace: "W".into(),
            })
        })
        .unwrap()
    };
    run();
    let items = entries(&db, None).unwrap();
    assert_eq!(items.len(), 1);
    assert!(!items[0].pending);
    assert_eq!(ranked(&db, "A", "Bun").unwrap().len(), 1);
    forget(&db, items[0].id).unwrap();
    db.execute("DELETE FROM memory_workspace_scan", []).unwrap();
    run();
    assert!(entries(&db, None).unwrap().is_empty());
}
