use crate::{Store, StoreError};
use rusqlite::params;

/// 启动计划只在内存里保留。账号和选项来自同一行快照，避免接通时拼出两个版本的配置。
pub struct ResumeArchive {
    database: Option<String>,
    pub sid: i64,
    pub session: String,
    pub provider: String,
    pub profile: Option<String>,
    pub args: Option<String>,
    pub target: Option<String>,
    pub next_args: Option<String>,
}

impl ResumeArchive {
    pub fn same_session(&self, other: &Self) -> bool {
        self.database == other.database
            && self.sid == other.sid
            && self.session == other.session
            && self.provider == other.provider
    }

    pub fn belongs_to(&self, store: &Store) -> bool {
        self.database.as_deref() == store.conn.path()
    }
}

impl Store {
    pub fn resume_archive(
        &self,
        sid: i64,
        target: Option<&str>,
    ) -> Result<ResumeArchive, StoreError> {
        Ok(self.conn.query_row(
            "SELECT cc_session_id, provider, profile, launch_args FROM sessions WHERE id = ?1",
            [sid],
            |row| {
                Ok(ResumeArchive {
                    database: self.conn.path().map(str::to_owned),
                    sid,
                    session: row.get(0)?,
                    provider: row.get(1)?,
                    profile: row.get(2)?,
                    args: row.get(3)?,
                    target: target.map(str::to_owned),
                    next_args: None,
                })
            },
        )?)
    }

    /// 启动等待期间只要账号或选项有一项被改过，整份旧计划都作废，换号历史也不能多记。
    pub fn commit_resume(&self, plan: &ResumeArchive, external: bool) -> Result<bool, StoreError> {
        if !plan.belongs_to(self) {
            return Ok(false);
        }
        let tx = self.conn.unchecked_transaction()?;
        let updated = tx.execute(
            "UPDATE sessions SET launch_args = COALESCE(?1, launch_args), created_in_meowo = 1,
                 launched_by_meowo = CASE WHEN ?2 THEN 1 ELSE launched_by_meowo END
             WHERE id = ?3 AND cc_session_id = ?4 AND provider = ?5 AND profile IS ?6 AND launch_args IS ?7",
            params![plan.next_args, external, plan.sid, plan.session, plan.provider, plan.profile, plan.args],
        )?;
        if updated == 0 {
            return Ok(false);
        }
        if plan.target != plan.profile {
            Self::set_profile_in(&tx, plan.sid, plan.target.as_deref(), crate::now_ms())?;
        }
        tx.commit()?;
        Ok(true)
    }
}
