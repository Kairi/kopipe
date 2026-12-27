use crate::{BUSY_TIMEOUT, Store, now_ms};
use anyhow::Result;
use kopipe_core::mask_secret;
use rusqlite::params;
use std::time::Duration;

impl Store {
    // Readers can still need old pages. Never wait for them, or report a
    // committed deletion as failed if SQLite cannot truncate the WAL.
    pub(super) fn checkpoint_deletion(&self) {
        if self.ephemeral_blobs_dir.is_none() && self.conn.busy_timeout(Duration::ZERO).is_ok() {
            let _ = self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)");
            let _ = self.conn.busy_timeout(BUSY_TIMEOUT);
        }
    }

    // Releases up to v1.1.0 log a copy of each saved text. One can still be
    // running after an upgrade, so deleting for good clears the log again.
    pub(super) fn clear_sync_records(&self) -> Result<usize> {
        Ok(self.conn.execute("DELETE FROM sync_records", [])?)
    }

    pub(super) fn clean_on_open(&self) -> Result<()> {
        let version = || {
            self.conn
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
        };
        match version()? {
            0..=2 => {}
            3 | 4 => return self.purge_expired_secrets().map(|_| ()),
            _ => return Ok(()),
        }
        let changed = self.with_immediate_tx(|| {
            if !matches!(version()?, 0..=2) {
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
            changes += self
                .conn
                .execute("DELETE FROM snippets WHERE deleted_at_ms IS NOT NULL", [])?;
            changes += self.clear_sync_records()?;
            self.conn.pragma_update(None, "user_version", 3)?;
            Ok(changes > 0)
        })?;
        if changed {
            self.checkpoint_deletion();
        }
        Ok(())
    }

    /// Releases up to v1.1.0 left deleted text and secrets in unused parts of the file.
    /// Rewrite it once. If another program is using it, try again on the next open.
    pub(super) fn rebuild_once(&self) {
        let version = self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0));
        if self.ephemeral_blobs_dir.is_some() || !matches!(version, Ok(3)) {
            return;
        }
        let _ = self.conn.busy_timeout(Duration::ZERO);
        if self.conn.execute_batch("VACUUM; PRAGMA user_version = 4").is_ok() {
            self.checkpoint_deletion();
        }
        let _ = self.conn.busy_timeout(BUSY_TIMEOUT);
    }

    fn remask_legacy_secrets(&self, now: i64) -> Result<usize> {
        // Borrow one value at a time from SQLite. Keep only IDs and safe
        // previews until the read cursor closes, then update the changed rows.
        let mut read = self.conn.prepare(
            "SELECT rowid, secret_value, id FROM secrets
             WHERE deleted_at_ms IS NULL AND masked_preview <> '••••••••'
               AND (pinned = 1 OR expires_at_ms IS NULL OR expires_at_ms > ?)",
        )?;
        let previews = read
            .query_map([now], |row| {
                let decrypted;
                let value = match row.get_ref(1)? {
                    rusqlite::types::ValueRef::Blob(bytes) => {
                        decrypted = self
                            .vault()
                            .and_then(|key| key.open(&row.get::<_, String>(2)?, bytes.to_vec()))
                            .map_err(|_| rusqlite::Error::InvalidQuery)?;
                        &decrypted
                    }
                    other => other.as_str().unwrap_or_default(),
                };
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
}
