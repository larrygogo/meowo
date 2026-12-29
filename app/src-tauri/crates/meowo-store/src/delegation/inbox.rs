use super::*;
use meowo_protocol::delegation::{DelegationEvent, DeliveryOutcome};

// 查询和实际领取用同一条件。第二个宿主即使缓存了过时的可投递目标，也必须重查身份与用户队列。
const AVAILABLE:&str="
    JOIN delegation_dispatches d USING(dispatch_id)
    JOIN delegation_runs r USING(task_id)
    JOIN delegation_models m USING(task_id)
    JOIN sessions c ON c.id=d.child_id
    JOIN sessions p ON p.id=r.parent_id
    WHERE e.delivery='pending' AND e.version=d.version AND d.terminated_at IS NULL
      AND r.protocol=1 AND r.accepted_at IS NULL AND r.retired_at IS NULL
      AND c.cc_session_id=d.child_native_id AND c.provider=m.provider AND c.profile IS r.profile_id
      AND c.cwd=r.cwd AND c.superseded_by IS NULL AND p.superseded_by IS NULL
      AND ((e.target_id=d.child_id AND d.state='running' AND e.kind IN ('request','answer','resume','revise'))
        OR (e.target_id=r.parent_id AND (
          (d.state='idle' AND e.kind='idle')
          OR (d.state='waiting' AND e.kind='question') OR (d.state='submitted' AND e.kind='result')
          OR (d.state='failed' AND e.kind='failure'))))
      AND NOT EXISTS (SELECT 1 FROM delegation_events a
          WHERE a.target_id=e.target_id AND a.dispatch_id=e.dispatch_id AND a.delivery='claimed')
      AND NOT EXISTS (SELECT 1 FROM prompt_queue q
          WHERE q.session_id=e.target_id AND q.state IN ('held','delivering'))";

impl Store {
    // 已有委派的库也可能在首次重派前收到回执。仅在需要保存或核对旧领取时建表。
    pub(super) fn ensure_late_claims(&self) -> Result<(), StoreError> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS delegation_late_claims (
                event_seq INTEGER PRIMARY KEY REFERENCES delegation_events(seq) ON DELETE CASCADE,
                claim_id TEXT NOT NULL UNIQUE
             ) STRICT;",
        )?;
        Ok(())
    }

    pub(super) fn invalidate(&self, dispatch: &str) -> Result<(), StoreError> {
        // 同一回合内可能先答复，再收到原问题的送达确认。释放在途位置，单独保留原领取凭据。
        self.ensure_late_claims()?;
        self.conn.execute(
            "INSERT INTO delegation_late_claims(event_seq,claim_id)
             SELECT seq,claim_id FROM delegation_events WHERE dispatch_id=?1 AND delivery='claimed'",
            [dispatch],
        )?;
        self.conn.execute(
            "UPDATE delegation_events SET delivery='stale',claim_id=NULL
             WHERE dispatch_id=?1 AND delivery IN ('pending','claimed')",
            [dispatch],
        )?;
        Ok(())
    }

    pub fn delegate_targets(&self) -> Result<Vec<i64>, StoreError> {
        self.pending_targets(None, None)
    }

    /// 切回账号时复用领取条件。按任务绑定的账号找，不把默认账号当成全账号。
    pub fn delegate_profile_targets(
        &self,
        provider: &str,
        profile: Option<&str>,
    ) -> Result<Vec<i64>, StoreError> {
        self.pending_targets(Some(provider), profile)
    }

    fn pending_targets(
        &self,
        provider: Option<&str>,
        profile: Option<&str>,
    ) -> Result<Vec<i64>, StoreError> {
        if !self.has_delegation_models()? {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare(&format!(
            "SELECT DISTINCT e.target_id FROM delegation_events e {AVAILABLE}
             AND (?1 IS NULL OR (m.provider=?1 AND r.profile_id IS ?2)) ORDER BY e.target_id"
        ))?;
        let ids = stmt
            .query_map(params![provider, profile], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(ids)
    }

    pub fn delegate_pending(&self, target: i64) -> Result<bool, StoreError> {
        if !self.has_delegation_models()? {
            return Ok(false);
        }
        Ok(self.conn.query_row(
            &format!(
                "SELECT EXISTS(SELECT 1 FROM delegation_events e {AVAILABLE} AND e.target_id=?1)"
            ),
            [target],
            |r| r.get(0),
        )?)
    }

    /// 下一条要投递的消息属于哪次派发。领取前要按它自己的账号和模型核对，不能拿别的任务代替。
    pub fn delegate_next(&self, target: i64) -> Result<Option<String>, StoreError> {
        if !self.has_delegation_models()? {
            return Ok(None);
        }
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT e.dispatch_id FROM delegation_events e {AVAILABLE} AND e.target_id=?1
                     ORDER BY e.seq LIMIT 1"
                ),
                [target],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn delegate_claim(&self, target: i64) -> Result<Option<DelegationEvent>, StoreError> {
        if !self.delegate_pending(target)? {
            return Ok(None);
        }
        let tx = ImmediateTx::begin(&self.conn)?;
        let seq:Option<i64>=self.conn.query_row(&format!(
            "SELECT e.seq FROM delegation_events e {AVAILABLE} AND e.target_id=?1 ORDER BY e.seq LIMIT 1"
        ),[target],|r|r.get(0)).optional()?;
        let Some(seq) = seq else { return Ok(None) };
        self.conn.execute(
            "UPDATE delegation_events SET delivery='claimed',claim_id=lower(hex(randomblob(16))) WHERE seq=?1",
            [seq],
        )?;
        // 与 snapshot 保持同一字段集合，避免带附件事件在投递前的等值校验里被退回。
        let event = if self.has_delegation_event_attachments()? {
            self.conn.query_row(
                &format!(
                    "{} LEFT JOIN delegation_event_attachments a ON a.event_seq=e.seq WHERE e.seq=?1",
                    read::EVENT_WITH_ATTACHMENTS
                ),
                [seq],
                read::event_with_attachments,
            )?
        } else {
            self.conn.query_row(
                &format!("{} WHERE e.seq=?1", read::EVENT),
                [seq],
                read::event,
            )?
        };
        tx.commit()?;
        Ok(Some(event))
    }

    pub fn delegate_settle(
        &self,
        target: i64,
        event_id: &str,
        claim_id: &str,
        outcome: DeliveryOutcome,
    ) -> Result<(), StoreError> {
        let next = match outcome {
            DeliveryOutcome::Delivered => "acked",
            DeliveryOutcome::NotDelivered => "pending",
            DeliveryOutcome::Unknown => "claimed",
        };
        let rows=self.conn.execute(
            "UPDATE delegation_events SET delivery=?1,claim_id=CASE WHEN ?1='claimed' THEN claim_id END
             WHERE target_id=?2 AND id=?3 AND claim_id=?4 AND delivery='claimed'",
            params![next,target,event_id,claim_id],
        )?;
        if rows == 1 {
            return Ok(());
        }
        require(outcome != DeliveryOutcome::Unknown, "stale_claim")?;
        let tx = ImmediateTx::begin(&self.conn)?;
        self.ensure_late_claims()?;
        let seq: Option<i64> = self
            .conn
            .query_row(
                "DELETE FROM delegation_late_claims WHERE claim_id=?1 AND event_seq IN (
               SELECT seq FROM delegation_events WHERE target_id=?2 AND id=?3 AND delivery='stale'
             ) RETURNING event_seq",
                params![claim_id, target, event_id],
                |r| r.get(0),
            )
            .optional()?;
        let seq = seq.ok_or_else(|| invalid("stale_claim"))?;
        // 明确未送也消耗领取凭据，不能让失效消息重排或事后再改成送达。
        if outcome == DeliveryOutcome::Delivered {
            self.conn.execute(
                "UPDATE delegation_events SET delivery='acked' WHERE seq=?1",
                [seq],
            )?;
        }
        tx.commit()?;
        require(outcome == DeliveryOutcome::Delivered, "stale_claim")
    }
}
