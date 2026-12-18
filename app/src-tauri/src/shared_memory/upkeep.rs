use super::*;
use std::time::Duration;

const LANGUAGE: [&str; 2] = ["默认用中文回复", "默认用英文回复"];
const STYLE: [&str; 2] = ["默认简洁回复", "默认详细回复"];

pub(super) fn preference(line: &str) -> Option<&'static str> {
    let sentence = line.trim().trim_end_matches(['。', '！', '!', '.']);
    let rest = sentence
        .strip_prefix("以后")
        .or_else(|| sentence.strip_prefix("今后"))
        .unwrap_or(sentence);
    if rest == sentence && !rest.starts_with("默认") {
        return None;
    }
    let rest = rest.strip_prefix("默认").unwrap_or(rest);
    match rest {
        "用中文回复" | "用中文回答" | "中文回复" | "都用中文回复" | "用中文回复我" => {
            Some(LANGUAGE[0])
        }
        "用英文回复" | "用英文回答" | "英文回复" | "都用英文回复" | "用英文回复我" => {
            Some(LANGUAGE[1])
        }
        "简洁回复" | "回复简洁一点" | "回复我尽量简洁一点" | "回复尽量简洁一点" => {
            Some(STYLE[0])
        }
        "详细回复" | "回复详细一点" | "回复尽量详细一点" => Some(STYLE[1]),
        _ => None,
    }
}

// Keep the previous choice available for manual restoration.
pub(super) fn supersede(db: &Connection, scope: &str, text: &str) -> rusqlite::Result<()> {
    let Some(pref) = preference(text) else {
        return Ok(());
    };
    let pair = if LANGUAGE.contains(&pref) {
        LANGUAGE
    } else {
        STYLE
    };
    let other = if pref == pair[0] { pair[1] } else { pair[0] };
    db.execute(
        "INSERT OR IGNORE INTO memory_archive SELECT id FROM memories WHERE scope=? AND body=?",
        params![scope, other],
    )?;
    db.execute(
        "DELETE FROM memory_archive WHERE id IN (SELECT id FROM memories WHERE scope=? AND body=?)",
        params![scope, text],
    )?;
    Ok(())
}

fn tidy(db: &Connection) -> rusqlite::Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute_batch("INSERT OR IGNORE INTO memory_archive
        SELECT id FROM memory_review JOIN pending_memory USING(id)
        WHERE checked < unixepoch('now','-30 days');
        DELETE FROM memory_recall WHERE seen < unixepoch('now','-90 days');
        DELETE FROM memory_archive WHERE id NOT IN (SELECT id FROM memories WHERE body IS NOT NULL);")?;
    tx.commit()?;
    super::history::scan(db)
}

pub(crate) fn start() {
    let _ = std::thread::Builder::new()
        .name("memory-upkeep".into())
        .spawn(|| {
            std::thread::sleep(Duration::from_secs(60));
            loop {
                if let Err(error) = open().and_then(|db| tidy(&db)) {
                    eprintln!("memory/upkeep: {error}");
                }
                for _ in 0..288 {
                    if let Err(error) = open().and_then(|db| super::automation::tick(&db)) {
                        eprintln!("memory/automation: {error}");
                    }
                    std::thread::sleep(Duration::from_secs(300));
                }
            }
        });
}
