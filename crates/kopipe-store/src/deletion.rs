use crate::{BUSY_TIMEOUT, HistoryMutationRecord, Store, now_ms};
use anyhow::Result;
use rusqlite::params;
use std::time::Duration;
use ulid::Ulid;

impl Store {
    // Readers can still need old pages. Never wait for them, or report a
    // committed deletion as failed if SQLite cannot truncate the WAL.
    pub(super) fn checkpoint_deletion(&self) {
        if self.ephemeral_blobs_dir.is_none() && self.conn.busy_timeout(Duration::ZERO).is_ok() {
            let _ = self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)");
            let _ = self.conn.busy_timeout(BUSY_TIMEOUT);
        }
    }

    // Snippets have no trash. Use their deletion timestamp to replace all
    // saved revisions, preserving the record IDs and per-host sequence.
    pub(super) fn remove_deleted_snippets(&self, id: Option<Ulid>) -> Result<usize> {
        let id = id.map(|id| id.to_string());
        self.conn.execute(
            "UPDATE sync_records
             SET payload = CAST(json_object('op','delete_snippet','id',s.id,
                                            'deleted_at_ms',s.deleted_at_ms) AS BLOB)
             FROM snippets AS s
             WHERE s.deleted_at_ms IS NOT NULL AND (?1 IS NULL OR s.id = ?1)
               AND tag = 'snippet' AND version = 'v1'
               AND (?1 IS NULL OR instr(payload, CAST(?1 AS BLOB)) > 0)
               AND CASE WHEN json_valid(CAST(payload AS TEXT))
                   THEN CASE WHEN json_extract(CAST(payload AS TEXT), '$.op') = 'upsert_snippet'
                       THEN json_extract(CAST(payload AS TEXT), '$.snippet.id') END
               END = s.id",
            [&id],
        )?;
        Ok(self.conn.execute(
            "DELETE FROM snippets WHERE deleted_at_ms IS NOT NULL AND (?1 IS NULL OR id = ?1)",
            [&id],
        )?)
    }

    pub(super) fn clean_on_open(&self) -> Result<()> {
        let version = || {
            self.conn
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
        };
        match version()? {
            0 => {} // Older releases left user_version unset.
            1 => return self.purge_expired_secrets().map(|_| ()),
            _ => return Ok(()),
        }
        let changed = self.with_immediate_tx(|| {
            if version()? != 0 {
                return Ok(false);
            }
            let secrets = self.conn.execute(
                "DELETE FROM secrets WHERE deleted_at_ms IS NOT NULL
                     OR (pinned = 0 AND expires_at_ms <= ?)",
                [now_ms()],
            )?;
            let snippets = self.remove_deleted_snippets(None)?;
            let history = self.clean_legacy_history()?;
            self.conn.pragma_update(None, "user_version", 1)?;
            Ok(secrets + snippets + history > 0)
        })?;
        if changed {
            self.checkpoint_deletion();
        }
        Ok(())
    }

    fn clean_legacy_history(&self) -> Result<usize> {
        // Older releases removed the row on purge but left its local Delete
        // record. Neither a Delete alone (Trash) nor a missing row suffices.
        self.conn.execute_batch(
            "CREATE TEMP TABLE purged_history (
                id TEXT PRIMARY KEY, last_idx INTEGER NOT NULL, tombstone BLOB NOT NULL
             )",
        )?;
        // A compact v1 Delete is under 100 bytes. Check BLOB length first
        // so that large clipboard payloads need not be read to find deletes.
        let mut records = self.conn.prepare(
            r#"SELECT idx, CAST(payload AS BLOB) FROM sync_records
             WHERE host_id = ? AND tag = 'history' AND version = 'v1'
               AND typeof(idx) = 'integer' AND length(payload) <= 256 AND instr(payload, '"delete"') > 0
             ORDER BY idx"#,
        )?;
        let mut insert = self.conn.prepare(
            "INSERT OR REPLACE INTO purged_history
             SELECT ?1, ?2, ?3 WHERE NOT EXISTS (SELECT 1 FROM history_items WHERE id = ?1)",
        )?;
        let mut rows = records.query([self.host_id()])?;
        let mut any = false;
        while let Some(row) = rows.next()? {
            let payload: Vec<u8> = row.get(1)?;
            if let Ok(record @ HistoryMutationRecord::Delete { id, .. }) =
                serde_json::from_slice(&payload)
            {
                any |= insert.execute(params![
                    id.to_string(),
                    row.get::<_, i64>(0)?,
                    serde_json::to_vec(&record)?
                ])? > 0;
            }
        }
        let count = if any {
            self.conn.execute(
                "UPDATE sync_records SET payload = d.tombstone
                 FROM purged_history AS d
                 WHERE host_id = ? AND tag = 'history' AND version = 'v1' AND idx < d.last_idx
                   AND CASE WHEN json_valid(CAST(payload AS TEXT))
                       THEN CASE WHEN json_extract(CAST(payload AS TEXT), '$.op') = 'upsert'
                           THEN json_extract(CAST(payload AS TEXT), '$.item.id') END
                   END = d.id",
                [self.host_id()],
            )?
        } else {
            0
        };
        self.conn.execute_batch("DROP TABLE temp.purged_history")?;
        Ok(count)
    }
}
