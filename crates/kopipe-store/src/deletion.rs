use crate::{BUSY_TIMEOUT, HistoryMutationRecord, Store, now_ms};
use anyhow::Result;
use kopipe_core::mask_secret;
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
            0 | 1 => {}
            2 => return self.purge_expired_secrets().map(|_| ()),
            _ => return Ok(()),
        }
        let changed = self.with_immediate_tx(|| {
            let from = version()?;
            if !matches!(from, 0 | 1) {
                return Ok(false);
            }
            // Repair linked audit labels before expiring their Vault entries.
            let now = now_ms();
            let mut changes = self.remask_legacy_secrets(now)?;
            changes += self.conn.execute(
                "DELETE FROM secrets WHERE deleted_at_ms IS NOT NULL
                     OR (pinned = 0 AND expires_at_ms <= ?)",
                [now],
            )?;
            if from == 0 {
                changes += self.remove_deleted_snippets(None)?;
                changes += self.clean_legacy_history()?;
            }
            self.conn.pragma_update(None, "user_version", 2)?;
            Ok(changes > 0)
        })?;
        if changed {
            self.checkpoint_deletion();
        }
        Ok(())
    }

    fn remask_legacy_secrets(&self, now: i64) -> Result<usize> {
        // Borrow one value at a time from SQLite. Keep only IDs and safe
        // previews until the read cursor closes, then update the changed rows.
        let mut read = self.conn.prepare(
            "SELECT rowid, secret_value FROM secrets
             WHERE deleted_at_ms IS NULL AND masked_preview <> '••••••••'
               AND (pinned = 1 OR expires_at_ms IS NULL OR expires_at_ms > ?)",
        )?;
        let previews = read
            .query_map([now], |row| {
                let value = row.get_ref(1)?.as_str().unwrap_or_default();
                Ok((row.get::<_, i64>(0)?, mask_secret(value)))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut write = self.conn.prepare(
            "UPDATE secrets SET masked_preview = ?1 WHERE rowid = ?2 AND masked_preview <> ?1",
        )?;
        let mut changes = 0;
        for (id, preview) in previews {
            changes += write.execute(params![preview, id])?;
        }

        // A manual label can have exactly the same spelling. Require both
        // the original detector and the matching secret ID for audit records.
        changes += self.conn.execute(
            "UPDATE secret_audit_logs AS a SET secret_label = 'Custom Secret'
             FROM secrets AS s
             WHERE a.secret_id = s.id AND a.secret_label = s.label
               AND s.detector = 'custom_pattern' AND s.label GLOB 'Custom Secret (*)'",
            [],
        )?;
        changes += self.conn.execute(
            "UPDATE secrets SET label = 'Custom Secret'
             WHERE detector = 'custom_pattern' AND label GLOB 'Custom Secret (*)'",
            [],
        )?;
        Ok(changes)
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
