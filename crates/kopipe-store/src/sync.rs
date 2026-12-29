mod apply;
#[cfg(test)]
mod tests;

use crate::{Store, now_ms};
use anyhow::{Result, ensure};
use kopipe_core::{
    BundleContent, BundleDraft, BundleEntry, EncryptedSyncEvent, HistoryItem, PrivacyConfig,
    SyncBundleContent, SyncBundleEntry, SyncBundleRecord, SyncConfig, SyncEvent, SyncPayload,
    SyncPeerRecord, SyncTag,
};
use rusqlite::{OptionalExtension, params};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use ulid::Ulid;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

#[derive(Debug, Clone, Default)]
pub struct RemoteShellCommand {
    pub command: String,
    pub shell: String,
    pub cwd: Option<String>,
    pub timestamp_ms: i64,
}

#[derive(Debug, Clone, Default)]
pub struct SyncIngestResult {
    pub accepted: usize,
    pub skipped: usize,
    pub accepted_ids: Vec<Ulid>,
    pub duplicate_ids: Vec<Ulid>,
    pub rejected_ids: Vec<Ulid>,
    pub newest_remote_history: Option<HistoryItem>,
    pub remote_shell_commands: Vec<RemoteShellCommand>,
}

#[derive(Debug, Clone, Default)]
pub struct PushBatch {
    pub events: Vec<SyncEvent>,
    pub scanned_through_seq: i64,
    pub has_more: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct SyncPeerUpdate<'a> {
    pub host_id: &'a str,
    pub hostname: &'a str,
    pub role: &'a str,
    pub synced_at_ms: i64,
    pub last_pushed_events: u64,
    pub last_pulled_events: u64,
    pub total_events_delta: u64,
}

impl Store {
    pub(super) fn migrate_sync(&self) -> Result<()> {
        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS sync_events (
                id TEXT PRIMARY KEY,
                host_id TEXT NOT NULL,
                hostname TEXT NOT NULL,
                tag TEXT NOT NULL,
                seq INTEGER NOT NULL,
                timestamp_ms INTEGER NOT NULL,
                payload TEXT NOT NULL,
                synced_at_ms INTEGER,
                UNIQUE(host_id, seq)
            );
            CREATE INDEX IF NOT EXISTS idx_sync_events_pending
                ON sync_events(synced_at_ms) WHERE synced_at_ms IS NULL;
            CREATE INDEX IF NOT EXISTS idx_sync_events_host_seq
                ON sync_events(host_id, seq);
            CREATE TABLE IF NOT EXISTS sync_watermarks (
                host_id TEXT PRIMARY KEY,
                max_seq INTEGER NOT NULL,
                compacted_seq INTEGER NOT NULL DEFAULT 0
            );
            INSERT INTO sync_watermarks (host_id, max_seq, compacted_seq)
            SELECT host_id, MAX(seq), 0 FROM sync_events GROUP BY host_id
            ON CONFLICT(host_id) DO UPDATE SET
                max_seq = MAX(sync_watermarks.max_seq, excluded.max_seq);
            CREATE TABLE IF NOT EXISTS sync_peers (
                host_id TEXT PRIMARY KEY,
                hostname TEXT NOT NULL,
                role TEXT NOT NULL DEFAULT '',
                last_synced_at_ms INTEGER NOT NULL,
                last_pushed_events INTEGER NOT NULL DEFAULT 0,
                last_pulled_events INTEGER NOT NULL DEFAULT 0,
                total_events INTEGER NOT NULL DEFAULT 0
            );
            -- IDs (relay: keyed tokens) of purged clips and deleted snippets and bundles.
            -- Kept after log compaction so that an old copy cannot come back.
            CREATE TABLE IF NOT EXISTS sync_tombstones (id TEXT PRIMARY KEY) WITHOUT ROWID;
            -- The newest share ID seen for each bundle. Older or equal IDs are never revived.
            CREATE TABLE IF NOT EXISTS bundle_share_floor (
                bundle_id TEXT PRIMARY KEY,
                share_id TEXT NOT NULL
            );
            INSERT OR IGNORE INTO bundle_share_floor (bundle_id, share_id)
            SELECT bundle_id, id FROM bundle_shares;
            CREATE TABLE IF NOT EXISTS sync_blob_index (
                wire_id TEXT PRIMARY KEY,
                plain_hash TEXT NOT NULL
            );
            "#,
        )?;
        let existing_cols: Vec<String> = {
            let mut stmt = self.conn.prepare("PRAGMA table_info(sync_events)")?;
            stmt.query_map([], |row| row.get::<_, String>(1))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        if !existing_cols.iter().any(|c| c == "key_id") {
            self.conn
                .execute("ALTER TABLE sync_events ADD COLUMN key_id TEXT", [])?;
        }
        if !existing_cols.iter().any(|c| c == "ciphertext") {
            self.conn
                .execute("ALTER TABLE sync_events ADD COLUMN ciphertext TEXT", [])?;
        }
        if !existing_cols.iter().any(|c| c == "item_token") {
            self.conn
                .execute("ALTER TABLE sync_events ADD COLUMN item_token TEXT", [])?;
        }
        if !existing_cols.iter().any(|c| c == "is_purge") {
            self.conn.execute(
                "ALTER TABLE sync_events ADD COLUMN is_purge INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_sync_events_item_token ON sync_events(item_token) WHERE item_token IS NOT NULL",
            [],
        )?;
        self.conn.execute(
            r#"
            INSERT OR IGNORE INTO sync_peers (
                host_id, hostname, role, last_synced_at_ms, last_pushed_events, last_pulled_events, total_events
            )
            SELECT
                host_id,
                MAX(hostname),
                '',
                MAX(COALESCE(synced_at_ms, timestamp_ms)),
                0,
                COUNT(*),
                COUNT(*)
            FROM sync_events
            WHERE host_id != ?1
            GROUP BY host_id
            "#,
            [&self.host_id],
        )?;
        Ok(())
    }

    fn record_sync_peer_in_tx(&self, update: &SyncPeerUpdate<'_>) -> Result<()> {
        let host_id = update.host_id.trim();
        if host_id.is_empty() || host_id == self.host_id {
            return Ok(());
        }
        let hostname = update.hostname.trim();
        let display_host = if hostname.is_empty() { host_id } else { hostname };
        let role = update.role.trim();
        self.conn.execute(
            r#"
            INSERT INTO sync_peers (
                host_id, hostname, role, last_synced_at_ms,
                last_pushed_events, last_pulled_events, total_events
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(host_id) DO UPDATE SET
                hostname = CASE
                    WHEN excluded.hostname != '' THEN excluded.hostname
                    ELSE sync_peers.hostname
                END,
                role = CASE
                    WHEN excluded.role != '' THEN excluded.role
                    ELSE sync_peers.role
                END,
                last_synced_at_ms = MAX(sync_peers.last_synced_at_ms, excluded.last_synced_at_ms),
                last_pushed_events = excluded.last_pushed_events,
                last_pulled_events = excluded.last_pulled_events,
                total_events = sync_peers.total_events + excluded.total_events
            "#,
            params![
                host_id,
                display_host,
                role,
                update.synced_at_ms,
                update.last_pushed_events as i64,
                update.last_pulled_events as i64,
                update.total_events_delta as i64,
            ],
        )?;
        Ok(())
    }

    /// Record or refresh a remote machine's last sync timestamp and event counts.
    /// Persisted independently of `sync_events` so compaction never erases peer sync history.
    pub fn record_sync_peer(&self, update: &SyncPeerUpdate<'_>) -> Result<()> {
        self.with_immediate_tx(|| self.record_sync_peer_in_tx(update))
    }

    /// List all remote machines that have synced with this store, newest first.
    pub fn list_sync_peers(&self) -> Result<Vec<SyncPeerRecord>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT host_id, hostname, role, last_synced_at_ms,
                   last_pushed_events, last_pulled_events, total_events
            FROM sync_peers
            WHERE host_id != ?1
            ORDER BY last_synced_at_ms DESC, hostname ASC
            "#,
        )?;
        let rows = stmt.query_map([&self.host_id], |row| {
            Ok(SyncPeerRecord {
                host_id: row.get(0)?,
                hostname: row.get(1)?,
                role: row.get(2)?,
                last_synced_at_ms: row.get(3)?,
                last_pushed_events: row.get::<_, i64>(4)?.max(0) as u64,
                last_pulled_events: row.get::<_, i64>(5)?.max(0) as u64,
                total_events: row.get::<_, i64>(6)?.max(0) as u64,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    fn record_sync_watermark(
        &self,
        host_id: &str,
        max_seq: i64,
        compacted_seq: i64,
    ) -> Result<()> {
        self.conn.execute(
            r#"
            INSERT INTO sync_watermarks (host_id, max_seq, compacted_seq)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(host_id) DO UPDATE SET
                max_seq = MAX(sync_watermarks.max_seq, excluded.max_seq),
                compacted_seq = MAX(sync_watermarks.compacted_seq, excluded.compacted_seq)
            "#,
            params![host_id, max_seq, compacted_seq],
        )?;
        Ok(())
    }

    /// Append a local change to the offline-first sync log.
    /// Runs inside the caller's SQLite transaction (or standalone) with zero network I/O.
    pub(super) fn append_local_sync_event(&self, payload: SyncPayload) -> Result<()> {
        let now = now_ms();
        let next_seq = self.next_local_sync_seq()?;
        let json = serde_json::to_string(&payload)?;
        self.conn.execute(
            r#"
            INSERT INTO sync_events (id, host_id, hostname, tag, seq, timestamp_ms, payload, synced_at_ms)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL)
            "#,
            params![
                Ulid::new().to_string(),
                self.host_id,
                self.hostname,
                payload.tag().as_str(),
                next_seq,
                now,
                json,
            ],
        )?;
        self.record_sync_watermark(&self.host_id, next_seq, 0)?;
        Ok(())
    }

    /// Record a shell command in the offline-first sync log (never blocks on network).
    pub fn record_shell_sync_event(
        &self,
        command: String,
        shell: String,
        cwd: Option<String>,
        timestamp_ms: i64,
        privacy: &PrivacyConfig,
    ) -> Result<bool> {
        let payload = SyncPayload::ShellCommand {
            command,
            shell,
            cwd,
            timestamp_ms,
        };
        if payload.contains_secret_content(privacy) {
            return Ok(false);
        }
        self.with_immediate_tx(|| self.append_local_sync_event(payload))?;
        Ok(true)
    }

    pub(super) fn add_tombstone(&self, id: &str) -> Result<()> {
        self.conn
            .execute("INSERT OR IGNORE INTO sync_tombstones (id) VALUES (?1)", [id])?;
        Ok(())
    }

    pub(super) fn has_tombstone(&self, id: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sync_tombstones WHERE id = ?1)",
            [id],
            |row| row.get(0),
        )?)
    }

    pub(super) fn bundle_share_floor(&self, bundle_id: &str) -> Result<Option<Ulid>> {
        let floor: Option<String> = self
            .conn
            .query_row(
                "SELECT share_id FROM bundle_share_floor WHERE bundle_id = ?1",
                [bundle_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(floor.map(|id| id.parse()).transpose()?)
    }

    pub(super) fn raise_bundle_share_floor(&self, bundle_id: &str, share_id: Ulid) -> Result<()> {
        self.conn.execute(
            "INSERT INTO bundle_share_floor (bundle_id, share_id) VALUES (?1, ?2)
             ON CONFLICT (bundle_id) DO UPDATE SET share_id = MAX(share_id, excluded.share_id)",
            params![bundle_id, share_id.to_string()],
        )?;
        Ok(())
    }

    /// Permanently retire a purged clip or a deleted snippet or bundle: remember its ID and remove its logged
    /// payloads, while preserving per-host sequence watermarks and ignoring unrelated clips whose
    /// text merely mentions the ULID. The events that announce the removal stay in the log.
    pub(super) fn retire_sync_item(&self, id: Ulid) -> Result<()> {
        self.add_tombstone(&id.to_string())?;
        let pattern = format!("%\"{id}\"%");
        let candidates: Vec<(String, String, i64, String)> = {
            let mut stmt = self.conn.prepare(
                "SELECT id, host_id, seq, payload FROM sync_events WHERE tag IN ('history', 'snippet', 'bundle') AND payload LIKE ?1",
            )?;
            let rows = stmt.query_map([&pattern], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };

        for (event_id, host_id, seq, payload_str) in candidates {
            let Ok(payload) = serde_json::from_str::<SyncPayload>(&payload_str) else {
                continue;
            };
            if retirable_target(&payload) == Some(id) {
                self.record_sync_watermark(&host_id, seq, seq)?;
                self.conn
                    .execute("DELETE FROM sync_events WHERE id = ?1", [&event_id])?;
            }
        }
        Ok(())
    }

    /// Safely prune old or excess rows from `sync_events` while preserving per-host
    /// monotonic sequence watermarks (`sync_watermarks`).
    /// When `include_unsynced_local` is `false` (client mode), unsynced local events
    /// (`synced_at_ms IS NULL`) are never pruned so offline edits are never lost.
    pub fn compact_sync_events(
        &self,
        max_events: usize,
        retention_days: u64,
        include_unsynced_local: bool,
    ) -> Result<usize> {
        self.compact_sync_events_at(max_events, retention_days, include_unsynced_local, now_ms())
    }

    pub fn compact_sync_events_at(
        &self,
        max_events: usize,
        retention_days: u64,
        include_unsynced_local: bool,
        now_ms: i64,
    ) -> Result<usize> {
        if max_events == 0 && retention_days == 0 {
            return Ok(0);
        }
        let mut removed = 0usize;
        self.with_immediate_tx(|| {
            // 1. Age-based compaction
            if retention_days > 0 {
                let cutoff_ms =
                    now_ms.saturating_sub((retention_days as i64).saturating_mul(86_400_000));
                let sql = if include_unsynced_local {
                    "SELECT id, host_id, seq FROM sync_events WHERE timestamp_ms < ?1"
                } else {
                    "SELECT id, host_id, seq FROM sync_events WHERE synced_at_ms IS NOT NULL AND timestamp_ms < ?1"
                };
                let stale: Vec<(String, String, i64)> = {
                    let mut stmt = self.conn.prepare(sql)?;
                    let rows = stmt.query_map([cutoff_ms], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, i64>(2)?,
                        ))
                    })?;
                    rows.collect::<rusqlite::Result<Vec<_>>>()?
                };
                for (event_id, host_id, seq) in stale {
                    self.record_sync_watermark(&host_id, seq, seq)?;
                    removed += self
                        .conn
                        .execute("DELETE FROM sync_events WHERE id = ?1", [&event_id])?;
                }
            }

            // 2. Count-based retention cap
            if max_events > 0 {
                let count_sql = if include_unsynced_local {
                    "SELECT COUNT(*) FROM sync_events"
                } else {
                    "SELECT COUNT(*) FROM sync_events WHERE synced_at_ms IS NOT NULL"
                };
                let current_count: i64 =
                    self.conn.query_row(count_sql, [], |row| row.get(0))?;
                let excess = (current_count as usize).saturating_sub(max_events);
                if excess > 0 {
                    let select_sql = if include_unsynced_local {
                        "SELECT id, host_id, seq FROM sync_events ORDER BY timestamp_ms ASC, seq ASC LIMIT ?1"
                    } else {
                        "SELECT id, host_id, seq FROM sync_events WHERE synced_at_ms IS NOT NULL ORDER BY timestamp_ms ASC, seq ASC LIMIT ?1"
                    };
                    let oldest: Vec<(String, String, i64)> = {
                        let mut stmt = self.conn.prepare(select_sql)?;
                        let rows = stmt.query_map([excess as i64], |row| {
                            Ok((
                                row.get::<_, String>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, i64>(2)?,
                            ))
                        })?;
                        rows.collect::<rusqlite::Result<Vec<_>>>()?
                    };
                    for (event_id, host_id, seq) in oldest {
                        self.record_sync_watermark(&host_id, seq, seq)?;
                        removed += self
                            .conn
                            .execute("DELETE FROM sync_events WHERE id = ?1", [&event_id])?;
                    }
                }
            }
            Ok(())
        })?;
        Ok(removed)
    }

    /// Backfill existing non-secret local history, folders, snippets, and bundles
    /// into `sync_events` so a machine enabling sync for the first time shares its existing state.
    pub fn backfill_sync_events(&self, privacy: &PrivacyConfig) -> Result<usize> {
        let mut added = 0usize;
        self.with_immediate_tx(|| {
            // 1. Active history items (including Later notes)
            let items = {
                let mut stmt = self.conn.prepare(&format!(
                    "SELECT {} FROM history_items WHERE deleted_at_ms IS NULL ORDER BY created_at_ms ASC",
                    crate::HISTORY_COLUMNS
                ))?;
                stmt.query_map([], crate::row_to_history_item)?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
            for item in items {
                let payload = SyncPayload::HistoryUpsert {
                    item: Box::new((&item).into()),
                };
                if !payload.contains_secret_content(privacy) {
                    self.append_local_sync_event(payload)?;
                    added += 1;
                }
            }

            // 2. Snippet folders
            for folder in self.list_snippet_folders()? {
                self.append_local_sync_event(SyncPayload::SnippetFolderUpsert {
                    id: folder.id,
                    name: folder.name,
                    sort_order: folder.sort_order as i64,
                    updated_at_ms: folder.updated_at_ms,
                    deleted_at_ms: folder.deleted_at_ms,
                })?;
                added += 1;
            }

            // 3. Snippets
            let snippets = self.list_snippets_with_romaji("", false)?.snippets;
            for snippet in snippets {
                let payload = SyncPayload::SnippetUpsert { snippet };
                if !payload.contains_secret_content(privacy) {
                    self.append_local_sync_event(payload)?;
                    added += 1;
                }
            }

            // 4. Bundles
            for summary in self.find_bundles("", false)? {
                let Some(mut draft) = self.open_bundle(summary.id)? else {
                    continue;
                };
                let published = self.published_bundle(summary.id)?;
                // Send the published version as well when the draft has moved past it.
                draft.share_id = published
                    .as_ref()
                    .filter(|(version, _)| version.revision == draft.revision)
                    .and_then(|(version, _)| version.share_id);
                let published = published.filter(|_| draft.share_id.is_none());
                for (version, updated_at_ms) in
                    published.into_iter().chain([(draft, summary.updated_at_ms)])
                {
                    let record = draft_to_sync_record(&version, updated_at_ms);
                    let payload = SyncPayload::BundleUpsert { bundle: record };
                    if !payload.contains_secret_content(privacy) {
                        self.append_local_sync_event(payload)?;
                        added += 1;
                    }
                }
            }
            Ok(())
        })?;
        Ok(added)
    }

    /// Return `{ host_id -> max_seq }` across all known sync events and compacted watermarks.
    pub fn sync_host_seqs(&self) -> Result<BTreeMap<String, i64>> {
        let mut map = BTreeMap::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT host_id, max_seq FROM sync_watermarks")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (host_id, seq) = row?;
                map.insert(host_id, seq);
            }
        }
        {
            let mut stmt = self
                .conn
                .prepare("SELECT host_id, MAX(seq) FROM sync_events GROUP BY host_id")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (host_id, seq) = row?;
                map.entry(host_id)
                    .and_modify(|prev| *prev = (*prev).max(seq))
                    .or_insert(seq);
            }
        }
        Ok(map)
    }

    /// Forget the recorded changes, also those from computers it synced with before, so only
    /// later ones are shared. The items stay, and `backfill_sync_events` can still share them.
    pub fn forget_sync_events(&self) -> Result<usize> {
        self.with_immediate_tx(|| {
            for (host_id, seq) in self.sync_host_seqs()? {
                self.record_sync_watermark(&host_id, seq, seq)?;
            }
            Ok(self.conn.execute("DELETE FROM sync_events", [])?)
        })
    }

    pub fn sync_pending_count(&self) -> Result<u64> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM sync_events WHERE synced_at_ms IS NULL AND host_id = ?1",
            [&self.host_id],
            |row| row.get(0),
        )?;
        Ok(count as u64)
    }

    pub fn sync_total_count(&self) -> Result<u64> {
        let count: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM sync_events", [], |row| row.get(0))?;
        Ok(count as u64)
    }

    /// Advance the watermark for a remote `(host_id, seq)` without storing any payload
    /// (used when skipping an oversized remote blob event so subsequent clips are never blocked).
    pub fn advance_remote_sync_watermark(&self, host_id: &str, seq: i64) -> Result<()> {
        self.with_immediate_tx(|| self.record_sync_watermark(host_id, seq, 0))
    }

    /// Fetch local events from this host to push to the hub.
    /// Filters enabled tags in SQL and scans forward past locally excluded (secret) rows
    /// so a run of 100+ disabled or secret rows never stalls syncing.
    pub fn sync_events_to_push(
        &self,
        hub_seqs: &BTreeMap<String, i64>,
        sync_cfg: &SyncConfig,
        privacy: &PrivacyConfig,
        limit: usize,
    ) -> Result<Vec<SyncEvent>> {
        let hub_seq = hub_seqs.get(&self.host_id).copied().unwrap_or(0);
        Ok(self
            .sync_events_to_push_batch(0, i64::MAX, hub_seq, sync_cfg, privacy, limit)?
            .events)
    }

    /// Cursor-separated push batch query: scans strictly past `scan_after_seq` for local rows
    /// that are either unsynced (`synced_at_ms IS NULL`) or newer than `hub_seq`.
    /// `scan_through_seq` keeps rows renumbered during a cycle out of that same cycle.
    pub fn sync_events_to_push_batch(
        &self,
        scan_after_seq: i64,
        scan_through_seq: i64,
        hub_seq: i64,
        sync_cfg: &SyncConfig,
        privacy: &PrivacyConfig,
        limit: usize,
    ) -> Result<PushBatch> {
        let enabled_tags = enabled_tag_names(sync_cfg);
        if enabled_tags.is_empty() {
            return Ok(PushBatch {
                events: Vec::new(),
                scanned_through_seq: scan_after_seq,
                has_more: false,
            });
        }

        let target = limit.max(1);
        let tag_list = enabled_tags
            .iter()
            .map(|t| format!("'{t}'"))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            r#"
            SELECT id, host_id, hostname, tag, seq, timestamp_ms, payload
            FROM sync_events
            WHERE host_id = ?1
              AND seq > ?2
              AND (synced_at_ms IS NULL OR seq > ?3)
              AND seq <= ?5
              AND payload != ''
              AND tag IN ({tag_list})
            ORDER BY seq ASC
            LIMIT ?4
            "#
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let mut cursor = scan_after_seq;
        let mut events = Vec::new();
        let page_size = (target + 1) as i64;

        loop {
            let rows: Vec<SyncEvent> = stmt
                .query_map(params![self.host_id, cursor, hub_seq, page_size, scan_through_seq], parse_sync_event_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if rows.is_empty() {
                return Ok(PushBatch {
                    events,
                    scanned_through_seq: cursor,
                    has_more: false,
                });
            }
            let page_full = rows.len() as i64 == page_size;
            for (idx, event) in rows.into_iter().enumerate() {
                if events.len() == target {
                    return Ok(PushBatch {
                        events,
                        scanned_through_seq: cursor,
                        has_more: true,
                    });
                }
                cursor = cursor.max(event.seq);
                if event.payload.contains_secret_content(privacy) {
                    continue;
                }
                events.push(event);
                if events.len() == target && page_full && idx + 1 < page_size as usize {
                    return Ok(PushBatch {
                        events,
                        scanned_through_seq: cursor,
                        has_more: true,
                    });
                }
            }
            if !page_full {
                return Ok(PushBatch {
                    events,
                    scanned_through_seq: cursor,
                    has_more: false,
                });
            }
        }
    }

    fn next_local_sync_seq(&self) -> Result<i64> {
        let events_max: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM sync_events WHERE host_id = ?1",
            [&self.host_id],
            |row| row.get(0),
        )?;
        let watermark_max: i64 = self
            .conn
            .query_row(
                "SELECT max_seq FROM sync_watermarks WHERE host_id = ?1",
                [&self.host_id],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(0);
        Ok(events_max.max(watermark_max) + 1)
    }

    /// Give late events a new sequence number. Peers pull by highest sequence, so an event sent
    /// after a newer one would otherwise never reach a peer that already passed it.
    /// `events` must be in ascending order; they stay ascending and all end up above `hub_seq`.
    pub fn renumber_late_sync_events(&self, events: &mut [SyncEvent], hub_seq: i64) -> Result<()> {
        let mut floor = hub_seq;
        if events.iter().all(|ev| {
            let in_order = ev.seq > floor;
            floor = floor.max(ev.seq);
            in_order
        }) {
            return Ok(());
        }
        self.with_immediate_tx(|| {
            let mut floor = hub_seq;
            for ev in events.iter_mut() {
                if ev.seq <= floor {
                    let next = self.next_local_sync_seq()?.max(floor + 1);
                    self.conn.execute(
                        "UPDATE sync_events SET seq = ?1 WHERE id = ?2",
                        params![next, ev.id.to_string()],
                    )?;
                    self.record_sync_watermark(&self.host_id, next, 0)?;
                    ev.seq = next;
                }
                floor = ev.seq;
            }
            Ok(())
        })
    }

    /// Keep events in the queue even if an earlier Hub had already acknowledged them.
    pub fn mark_sync_events_pending(&self, ids: &[Ulid]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        self.with_immediate_tx(|| {
            let mut stmt = self.conn.prepare(
                "UPDATE sync_events SET synced_at_ms = NULL WHERE id = ?1 AND synced_at_ms IS NOT NULL",
            )?;
            for id in ids {
                stmt.execute([id.to_string()])?;
            }
            Ok(())
        })
    }

    /// The Sync Key fingerprint of the envelopes on this Relay-Only Hub, if it holds any.
    pub fn relay_key_id(&self) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT key_id FROM sync_events WHERE ciphertext != '' LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Drop every relayed envelope and blob so peers can start again with another Sync Key.
    /// Local history, snippets, bundles and secrets are not touched.
    pub fn reset_relay(&self) -> Result<usize> {
        let removed = self.with_immediate_tx(|| {
            let removed = self
                .conn
                .execute("DELETE FROM sync_events WHERE ciphertext != ''", [])?;
            self.conn.execute(
                "DELETE FROM sync_watermarks WHERE host_id != ?1
                 AND host_id NOT IN (SELECT host_id FROM sync_events)",
                [&self.host_id],
            )?;
            Ok(removed)
        })?;
        if self.relay_blobs_dir.exists() {
            fs::remove_dir_all(&self.relay_blobs_dir)?;
        }
        Ok(removed)
    }

    /// Mark events as synced to the hub.
    pub fn mark_sync_events_pushed(&self, ids: &[Ulid]) -> Result<usize> {
        if ids.is_empty() {
            return Ok(0);
        }
        let now = now_ms();
        self.with_immediate_tx(|| {
            let mut stmt = self
                .conn
                .prepare("UPDATE sync_events SET synced_at_ms = ?1 WHERE id = ?2")?;
            let mut updated = 0usize;
            for id in ids {
                updated += stmt.execute(params![now, id.to_string()])?;
            }
            Ok(updated)
        })
    }

    /// Hub-side query: return events newer than the client's `since` map.
    /// This machine's own events follow its sync switches and secret rules. Relayed ones pass through.
    pub fn sync_events_since(
        &self,
        since: &BTreeMap<String, i64>,
        limit: usize,
        sync_cfg: &SyncConfig,
        privacy: &PrivacyConfig,
    ) -> Result<(Vec<SyncEvent>, bool)> {
        let cap = limit.clamp(1, 500);
        let all_hosts = self.sync_host_seqs()?;
        let mut collected = Vec::new();
        let mut has_more = false;

        let own_tags = enabled_tag_names(sync_cfg)
            .iter()
            .map(|tag| format!("'{tag}'"))
            .collect::<Vec<_>>()
            .join(",");
        let mut stmt = self.conn.prepare(&format!(
            r#"
            SELECT id, host_id, hostname, tag, seq, timestamp_ms, payload
            FROM sync_events
            WHERE host_id = ?1 AND seq > ?2 AND payload != ''
              AND (host_id != ?3 OR tag IN ({own_tags}))
            ORDER BY seq ASC
            "#,
        ))?;

        for (host_id, max_seq) in all_hosts {
            let cursor = since.get(&host_id).copied().unwrap_or(0);
            if max_seq <= cursor {
                continue;
            }
            let rows = stmt.query_map(
                params![host_id, cursor, self.host_id],
                parse_sync_event_row,
            )?;
            for row in rows {
                let event = row?;
                if event.host_id == self.host_id && event.payload.contains_secret_content(privacy) {
                    continue;
                }
                if collected.len() == cap {
                    has_more = true;
                    break;
                }
                collected.push(event);
            }
            if has_more {
                break;
            }
        }
        Ok((collected, has_more))
    }

    /// Relay-only Hub query: return opaque encrypted envelopes newer than `since`
    /// without ever decrypting or inspecting payload contents.
    pub fn relay_events_since(
        &self,
        since: &BTreeMap<String, i64>,
        limit: usize,
    ) -> Result<(Vec<EncryptedSyncEvent>, bool)> {
        let cap = limit.clamp(1, 500);
        let all_hosts = self.sync_host_seqs()?;
        let mut collected = Vec::new();
        let mut has_more = false;

        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, host_id, hostname, tag, seq, timestamp_ms, key_id, ciphertext, item_token, is_purge
            FROM sync_events
            WHERE host_id = ?1 AND seq > ?2 AND key_id IS NOT NULL AND ciphertext IS NOT NULL
            ORDER BY seq ASC
            LIMIT ?3
            "#,
        )?;

        for (host_id, max_seq) in all_hosts {
            let cursor = since.get(&host_id).copied().unwrap_or(0);
            if max_seq <= cursor {
                continue;
            }
            let remaining = cap.saturating_sub(collected.len());
            if remaining == 0 {
                has_more = true;
                break;
            }
            let rows = stmt.query_map(
                params![host_id, cursor, (remaining + 1) as i64],
                parse_encrypted_sync_event_row,
            )?;
            for (count_for_host, row) in rows.enumerate() {
                let event = row?;
                if count_for_host == remaining {
                    has_more = true;
                    break;
                }
                collected.push(event);
            }
            if has_more {
                break;
            }
        }
        Ok((collected, has_more))
    }

    /// Record a mapping from encrypted sync blob `wire_id` to local plaintext `plain_hash`
    /// on a normal (non-relay) Hub so `GET /api/v2/sync/blobs/<wire_id>` resolves in O(1).
    pub fn register_sync_blob_id(&self, wire_id: &str, plain_hash: &str) -> Result<()> {
        ensure!(is_valid_hex_id(wire_id), "Invalid sync blob wire_id");
        ensure!(is_valid_hex_id(plain_hash), "Invalid sync blob plain_hash");
        self.conn.execute(
            "INSERT OR REPLACE INTO sync_blob_index (wire_id, plain_hash) VALUES (?1, ?2)",
            params![wire_id, plain_hash],
        )?;
        Ok(())
    }

    pub fn resolve_sync_blob_plain_hash(&self, wire_id: &str) -> Result<Option<String>> {
        if !is_valid_hex_id(wire_id) {
            return Ok(None);
        }
        self.conn
            .query_row(
                "SELECT plain_hash FROM sync_blob_index WHERE wire_id = ?1",
                [wire_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    fn relay_blob_path(&self, wire_id: &str) -> Result<PathBuf> {
        ensure!(is_valid_hex_id(wire_id), "Invalid relay blob wire_id");
        let prefix = &wire_id[..2];
        Ok(self.relay_blobs_dir.join(prefix).join(wire_id))
    }

    /// Store an opaque encrypted blob on a Relay-Only Hub without decrypting it.
    /// Deletes the oldest blobs first when all of them would exceed `max_total` (0 = unlimited).
    pub fn put_opaque_relay_blob(
        &self,
        wire_id: &str,
        encrypted_bytes: &[u8],
        max_total: u64,
    ) -> Result<()> {
        let path = self.relay_blob_path(wire_id)?;
        if self.touch_opaque_relay_blob(wire_id) {
            return Ok(());
        }
        if max_total > 0 {
            self.trim_relay_blobs(max_total.saturating_sub(encrypted_bytes.len() as u64))?;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
            #[cfg(unix)]
            {
                let _ = fs::set_permissions(&self.relay_blobs_dir, fs::Permissions::from_mode(0o700));
                let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
            }
        }
        let tmp = path.with_extension(format!("tmp-{}", Ulid::new()));
        fs::write(&tmp, encrypted_bytes)?;
        #[cfg(unix)]
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    pub fn get_opaque_relay_blob(&self, wire_id: &str) -> Result<Option<Vec<u8>>> {
        let path = self.relay_blob_path(wire_id)?;
        if !path.is_file() {
            return Ok(None);
        }
        Ok(Some(fs::read(path)?))
    }

    fn trim_relay_blobs(&self, max_total: u64) -> Result<()> {
        if !self.relay_blobs_dir.exists() {
            return Ok(());
        }
        let mut blobs = Vec::new();
        for dir in fs::read_dir(&self.relay_blobs_dir)? {
            let dir = dir?.path();
            if !dir.is_dir() {
                continue;
            }
            for file in fs::read_dir(dir)? {
                let file = file?;
                let meta = file.metadata()?;
                blobs.push((meta.modified()?, meta.len(), file.path()));
            }
        }
        let mut total: u64 = blobs.iter().map(|(_, len, _)| len).sum();
        blobs.sort();
        for (_, len, path) in blobs {
            if total <= max_total {
                break;
            }
            fs::remove_file(path)?;
            total -= len;
        }
        Ok(())
    }

    /// Whether the relay holds this blob. A computer that is about to refer to it asks this,
    /// so the blob then counts as new.
    pub fn touch_opaque_relay_blob(&self, wire_id: &str) -> bool {
        let Ok(path) = self.relay_blob_path(wire_id) else {
            return false;
        };
        if let Ok(file) = fs::OpenOptions::new().write(true).open(&path) {
            let _ = file.set_modified(std::time::SystemTime::now());
        }
        path.is_file()
    }

    pub fn has_opaque_relay_blob(&self, wire_id: &str) -> bool {
        self.relay_blob_path(wire_id)
            .is_ok_and(|path| path.is_file())
    }
}

pub(super) fn draft_to_sync_record(draft: &BundleDraft, updated_at_ms: i64) -> SyncBundleRecord {
    let entries = draft
        .entries
        .iter()
        .map(|entry: &BundleEntry| SyncBundleEntry {
            history_id: entry.history_id,
            content: match &entry.content {
                BundleContent::Text { kind, text } => SyncBundleContent::Text {
                    kind: *kind,
                    text: text.clone(),
                },
                BundleContent::Image { png } => SyncBundleContent::Image {
                    png_bytes: png.to_vec(),
                },
            },
        })
        .collect();
    SyncBundleRecord {
        id: draft.id,
        revision: draft.revision,
        name: draft.name.clone(),
        tried: draft.tried.clone(),
        next: draft.next.clone(),
        entries,
        share_id: draft.share_id,
        updated_at_ms,
    }
}

/// The item an event belongs to, unless the event announces its permanent removal.
fn retirable_target(payload: &SyncPayload) -> Option<Ulid> {
    payload
        .item_target()
        .and_then(|(id, removed)| (!removed).then_some(id))
}

fn enabled_tag_names(cfg: &SyncConfig) -> Vec<&'static str> {
    let mut tags = Vec::with_capacity(5);
    if cfg.sync_history {
        tags.push("history");
    }
    if cfg.sync_snippets {
        tags.push("snippet");
        tags.push("folder");
    }
    if cfg.sync_bundles {
        tags.push("bundle");
    }
    if cfg.sync_shell_history {
        tags.push("shell");
    }
    tags
}

fn is_valid_hex_id(raw: &str) -> bool {
    raw.len() == 64 && raw.bytes().all(|b| b.is_ascii_hexdigit())
}

fn parse_encrypted_sync_event_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<EncryptedSyncEvent> {
    let id_str: String = row.get(0)?;
    let host_id: String = row.get(1)?;
    let hostname: String = row.get(2)?;
    let tag_str: String = row.get(3)?;
    let seq: i64 = row.get(4)?;
    let timestamp_ms: i64 = row.get(5)?;
    let key_id: String = row.get(6)?;
    let ciphertext: String = row.get(7)?;
    let item_token: Option<String> = row.get(8)?;
    let is_purge: i64 = row.get(9)?;

    let id = Ulid::from_string(&id_str)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e)))?;
    let tag = SyncTag::parse(&tag_str).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            3,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unknown sync tag: {tag_str}"),
            )),
        )
    })?;
    Ok(EncryptedSyncEvent {
        id,
        host_id,
        hostname,
        tag,
        seq,
        timestamp_ms,
        key_id,
        ciphertext,
        item_token,
        is_purge: is_purge != 0,
    })
}

fn parse_sync_event_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SyncEvent> {
    let id_str: String = row.get(0)?;
    let host_id: String = row.get(1)?;
    let hostname: String = row.get(2)?;
    let tag_str: String = row.get(3)?;
    let seq: i64 = row.get(4)?;
    let timestamp_ms: i64 = row.get(5)?;
    let payload_str: String = row.get(6)?;

    let id = Ulid::from_string(&id_str)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e)))?;
    let tag = SyncTag::parse(&tag_str).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            3,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unknown sync tag: {tag_str}"),
            )),
        )
    })?;
    let payload: SyncPayload = serde_json::from_str(&payload_str)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(e)))?;

    Ok(SyncEvent {
        id,
        host_id,
        hostname,
        tag,
        seq,
        timestamp_ms,
        payload,
    })
}

