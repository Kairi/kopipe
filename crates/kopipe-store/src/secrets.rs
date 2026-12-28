use crate::{Store, now_ms, ulid_at};
use anyhow::{Context, Result};
use kopipe_core::{SecretAuditRecord, SecretItem, SecretSummary, mask_secret};
use rusqlite::{OptionalExtension, params};
use ulid::Ulid;

impl Store {
    pub fn purge_expired_secrets(&self) -> Result<usize> {
        let now = now_ms();
        // Opening a store for search must not take a write lock just to check TTLs.
        let expired: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM secrets
             WHERE deleted_at_ms IS NULL AND pinned = 0 AND expires_at_ms <= ?)",
            [now],
            |row| row.get(0),
        )?;
        if !expired {
            return Ok(0);
        }
        let changed = self.conn.execute(
            "DELETE FROM secrets WHERE deleted_at_ms IS NULL AND pinned = 0 AND expires_at_ms <= ?",
            [now],
        )?;
        if changed > 0 {
            self.checkpoint_deletion();
        }
        Ok(changed)
    }

    /// Check exact text matches without loading values or refreshing their expiry.
    pub fn has_active_secret_hash(
        &self,
        content_hash: &str,
        include_detected: bool,
    ) -> Result<bool> {
        let mut query = self.conn.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM secrets
             WHERE content_hash = ?1 AND deleted_at_ms IS NULL
               AND (pinned = 1 OR expires_at_ms IS NULL OR expires_at_ms > ?2)
               AND (detector = 'manual' OR ?3))",
        )?;
        let args = params![content_hash, now_ms(), include_detected];
        Ok(query.query_row(args, |row| row.get(0))?)
    }

    pub fn record_secret(
        &self,
        label: String,
        detector: String,
        value: String,
        source_app: Option<String>,
        ttl_hours: u64,
    ) -> Result<SecretSummary> {
        self.purge_expired_secrets()?;
        let now = now_ms();
        let content_hash = kopipe_core::history_text_hash(&value);
        let masked_preview = mask_secret(&value);
        let expires_at_ms = if ttl_hours == 0 {
            None
        } else {
            let ttl = i64::try_from(ttl_hours)?.checked_mul(3_600_000);
            Some(ttl.and_then(|ms| now.checked_add(ms)).context("Secret expiry is out of range")?)
        };

        // Import takes the key lock before the database, so load the key before taking the database.
        self.vault()?;

        // Resolve/verify the Vault key and seal inside the SAME immediate write transaction as
        // the DB fingerprint check so a concurrent import_vault_key can never cause a stale-key seal.
        self.with_immediate_tx(|| {
            let key = self.vault()?;

            // Only an explicit save can convert a detected value into a manual one.
            if let Some(existing) = self
                .conn
                .query_row(
                    r#"
                    UPDATE secrets
                    SET created_at_ms = ?1, expires_at_ms = ?2, source_app = COALESCE(?3, source_app),
                        label = CASE WHEN ?4 = 'manual' AND detector <> 'manual' THEN ?5 ELSE label END,
                        detector = CASE WHEN ?4 = 'manual' THEN 'manual' ELSE detector END
                    WHERE id = (SELECT id FROM secrets
                                WHERE content_hash = ?6 AND deleted_at_ms IS NULL LIMIT 1)
                    RETURNING id, label, detector, masked_preview, source_app, pinned, created_at_ms, expires_at_ms
                    "#,
                    params![now, expires_at_ms, source_app, detector, label, content_hash],
                    row_to_secret_summary,
                )
                .optional()?
            {
                return Ok(existing);
            }

            let id = Ulid::new();
            self.conn.execute(
                r#"
                INSERT INTO secrets (
                    id, label, detector, masked_preview, secret_value, content_hash,
                    source_app, pinned, created_at_ms, expires_at_ms, deleted_at_ms
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, ?9, NULL)
                "#,
                params![
                    id.to_string(),
                    label,
                    detector,
                    masked_preview,
                    key.seal(&id.to_string(), &value)?,
                    content_hash,
                    source_app,
                    now,
                    expires_at_ms,
                ],
            )?;

            Ok(SecretSummary {
                id,
                label,
                detector,
                masked_preview,
                source_app,
                pinned: false,
                created_at_ms: now,
                expires_at_ms,
            })
        })
    }

    pub fn list_secrets(&self, query: &str) -> Result<Vec<SecretSummary>> {
        self.purge_expired_secrets()?;
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, label, detector, masked_preview, source_app, pinned, created_at_ms, expires_at_ms
            FROM secrets
            WHERE deleted_at_ms IS NULL
            ORDER BY pinned DESC, created_at_ms DESC
            "#,
        )?;
        let rows: Vec<SecretSummary> = stmt
            .query_map([], row_to_secret_summary)?
            .collect::<std::result::Result<_, _>>()?;
        Ok(rows.into_iter().filter(|s| s.matches(query)).collect())
    }

    pub fn get_secret_item(&self, id: Ulid) -> Result<Option<SecretItem>> {
        self.purge_expired_secrets()?;
        self.conn
            .query_row(
                r#"
                SELECT id, label, detector, masked_preview, secret_value, source_app,
                       pinned, created_at_ms, expires_at_ms
                FROM secrets
                WHERE id = ?1 AND deleted_at_ms IS NULL
                LIMIT 1
                "#,
                params![id.to_string()],
                |row| Ok((row_to_secret_item(row)?, row.get::<_, Vec<u8>>(4)?)),
            )
            .optional()?
            .map(|(mut item, encrypted)| {
                item.secret_value = self.vault()?.open(&id.to_string(), encrypted)?;
                Ok(item)
            })
            .transpose()
    }

    pub fn toggle_secret_pin(&self, id: Ulid) -> Result<Option<bool>> {
        // An expired value cannot be pinned again. Unpinning it completes expiry.
        let (pinned, removed) = self.with_immediate_tx(|| {
            let expired = self
                .conn
                .query_row(
                    "DELETE FROM secrets WHERE id = ? AND deleted_at_ms IS NULL
                     AND expires_at_ms <= ? RETURNING pinned",
                    params![id.to_string(), now_ms()],
                    |r| r.get::<_, bool>(0),
                )
                .optional()?;
            if let Some(was_pinned) = expired {
                return Ok((was_pinned.then_some(false), true));
            }
            let pinned = self
                .conn
                .query_row(
                    "UPDATE secrets SET pinned = NOT pinned
                     WHERE id = ? AND deleted_at_ms IS NULL RETURNING pinned",
                    [id.to_string()],
                    |r| r.get(0),
                )
                .optional()?;
            Ok((pinned, false))
        })?;
        if removed {
            self.checkpoint_deletion();
        }
        Ok(pinned)
    }

    pub fn delete_secret(&self, id: Ulid) -> Result<bool> {
        let changed = self.conn.execute(
            "DELETE FROM secrets WHERE id = ?1 AND deleted_at_ms IS NULL",
            [id.to_string()],
        )?;
        if changed > 0 {
            self.checkpoint_deletion();
        }
        Ok(changed > 0)
    }

    pub fn record_secret_audit(
        &self,
        secret_id: Ulid,
        secret_label: String,
        requester: String,
        decision: String,
    ) -> Result<SecretAuditRecord> {
        let id = Ulid::new();
        let now = now_ms();
        self.conn.execute(
            r#"
            INSERT INTO secret_audit_logs (
                id, secret_id, secret_label, requester, decision, created_at_ms
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            "#,
            params![
                id.to_string(),
                secret_id.to_string(),
                secret_label,
                requester,
                decision,
                now,
            ],
        )?;
        Ok(SecretAuditRecord {
            id,
            secret_id,
            secret_label,
            requester,
            decision,
            created_at_ms: now,
        })
    }

    pub fn list_secret_audits(&self, limit: usize) -> Result<Vec<SecretAuditRecord>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, secret_id, secret_label, requester, decision, created_at_ms
            FROM secret_audit_logs
            ORDER BY created_at_ms DESC
            LIMIT ?1
            "#,
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |row| {
                let id_s: String = row.get(0)?;
                let sid_s: String = row.get(1)?;
                Ok(SecretAuditRecord {
                    id: Ulid::from_string(&id_s).unwrap_or_else(|_| Ulid::new()),
                    secret_id: Ulid::from_string(&sid_s).unwrap_or_else(|_| Ulid::new()),
                    secret_label: row.get(2)?,
                    requester: row.get(3)?,
                    decision: row.get(4)?,
                    created_at_ms: row.get(5)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

}

fn row_to_secret_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<SecretSummary> {
    let id = ulid_at(row, 0)?;
    Ok(SecretSummary {
        id,
        label: row.get(1)?,
        detector: row.get(2)?,
        masked_preview: row.get(3)?,
        source_app: row.get(4)?,
        pinned: row.get::<_, i64>(5)? != 0,
        created_at_ms: row.get(6)?,
        expires_at_ms: row.get(7)?,
    })
}

fn row_to_secret_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<SecretItem> {
    let id = ulid_at(row, 0)?;
    Ok(SecretItem {
        id,
        label: row.get(1)?,
        detector: row.get(2)?,
        masked_preview: row.get(3)?,
        secret_value: String::new(),
        source_app: row.get(5)?,
        pinned: row.get::<_, i64>(6)? != 0,
        created_at_ms: row.get(7)?,
        expires_at_ms: row.get(8)?,
    })
}

