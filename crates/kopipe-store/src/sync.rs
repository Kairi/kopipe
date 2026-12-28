use crate::{Store, now_ms};
use anyhow::Result;
use kopipe_core::{
    BundleContent, BundleDraft, BundleEntry, HistoryItem, PrivacyConfig, Snippet,
    SyncBundleContent, SyncBundleEntry, SyncBundleRecord, SyncConfig, SyncEvent, SyncHistoryItem,
    SyncPayload, SyncPeerRecord, SyncTag,
};
use rusqlite::{OptionalExtension, params};
use std::collections::BTreeMap;
use ulid::Ulid;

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
    pub newest_remote_history: Option<HistoryItem>,
    pub remote_shell_commands: Vec<RemoteShellCommand>,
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
            "#,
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
        let next_seq = events_max.max(watermark_max) + 1;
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

    /// Remove prior History payloads targeting a permanently purged clip so purged text
    /// does not linger in the sync log, while preserving per-host sequence watermarks and
    /// ignoring unrelated clips whose text merely mentions the ULID, then append a purge tombstone.
    pub(super) fn purge_history_sync_events(&self, id: Ulid) -> Result<()> {
        let pattern = format!("%\"{id}\"%");
        let candidates: Vec<(String, String, i64, String)> = {
            let mut stmt = self.conn.prepare(
                "SELECT id, host_id, seq, payload FROM sync_events WHERE tag = 'history' AND payload LIKE ?1",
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
            if history_payload_target_id(&payload) == Some(id) {
                self.record_sync_watermark(&host_id, seq, seq)?;
                self.conn
                    .execute("DELETE FROM sync_events WHERE id = ?1", [&event_id])?;
            }
        }
        self.append_local_sync_event(SyncPayload::HistoryPurge {
            id,
            purged_at_ms: now_ms(),
        })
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
                if let Some(draft) = self.open_bundle(summary.id)? {
                    let record = draft_to_sync_record(&draft, summary.updated_at_ms);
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

    /// Fetch local events from this host with `seq > hub_seq` to push to the hub.
    pub fn sync_events_to_push(
        &self,
        hub_seqs: &BTreeMap<String, i64>,
        sync_cfg: &SyncConfig,
        privacy: &PrivacyConfig,
        limit: usize,
    ) -> Result<Vec<SyncEvent>> {
        let after_seq = hub_seqs.get(&self.host_id).copied().unwrap_or(0);
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, host_id, hostname, tag, seq, timestamp_ms, payload
            FROM sync_events
            WHERE host_id = ?1 AND seq > ?2
            ORDER BY seq ASC
            LIMIT ?3
            "#,
        )?;
        let rows = stmt.query_map(
            params![self.host_id, after_seq, limit.max(1) as i64],
            parse_sync_event_row,
        )?;
        let mut events = Vec::new();
        for row in rows {
            let event = row?;
            if !tag_enabled(event.tag, sync_cfg) {
                continue;
            }
            if event.payload.contains_secret_content(privacy) {
                continue;
            }
            events.push(event);
        }
        Ok(events)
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
    pub fn sync_events_since(
        &self,
        since: &BTreeMap<String, i64>,
        limit: usize,
    ) -> Result<(Vec<SyncEvent>, bool)> {
        let cap = limit.clamp(1, 500);
        let all_hosts = self.sync_host_seqs()?;
        let mut collected = Vec::new();
        let mut has_more = false;

        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, host_id, hostname, tag, seq, timestamp_ms, payload
            FROM sync_events
            WHERE host_id = ?1 AND seq > ?2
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
            // Fetch one extra row to detect whether more events remain.
            let rows = stmt.query_map(
                params![host_id, cursor, (remaining + 1) as i64],
                parse_sync_event_row,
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

    /// Ingest remote events (used both by the hub receiving client pushes and by clients pulling from the hub).
    /// Completely idempotent, never ingests secrets, and never triggers recursive local sync events.
    pub fn ingest_remote_events(
        &self,
        events: &[SyncEvent],
        sync_cfg: &SyncConfig,
        privacy: &PrivacyConfig,
    ) -> Result<SyncIngestResult> {
        let mut result = SyncIngestResult::default();
        if events.is_empty() {
            return Ok(result);
        }
        let now = now_ms();
        self.with_immediate_tx(|| {
            let mut per_peer: BTreeMap<String, (String, u64)> = BTreeMap::new();
            for event in events {
                // Defense-in-depth: never accept or persist secret content.
                if event.payload.contains_secret_content(privacy) {
                    result.skipped += 1;
                    continue;
                }
                // Check if already recorded or previously compacted (idempotent by (host_id, seq) or id).
                let compacted_seq: i64 = self
                    .conn
                    .query_row(
                        "SELECT compacted_seq FROM sync_watermarks WHERE host_id = ?1",
                        [&event.host_id],
                        |row| row.get(0),
                    )
                    .optional()?
                    .unwrap_or(0);
                if event.seq <= compacted_seq {
                    result.skipped += 1;
                    continue;
                }
                let exists: bool = self.conn.query_row(
                    "SELECT EXISTS (SELECT 1 FROM sync_events WHERE (host_id = ?1 AND seq = ?2) OR id = ?3)",
                    params![event.host_id, event.seq, event.id.to_string()],
                    |row| row.get(0),
                )?;
                if exists {
                    result.skipped += 1;
                    continue;
                }

                let json = serde_json::to_string(&event.payload)?;
                self.conn.execute(
                    r#"
                    INSERT INTO sync_events (id, host_id, hostname, tag, seq, timestamp_ms, payload, synced_at_ms)
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                    "#,
                    params![
                        event.id.to_string(),
                        event.host_id,
                        event.hostname,
                        event.tag.as_str(),
                        event.seq,
                        event.timestamp_ms,
                        json,
                        now,
                    ],
                )?;
                self.record_sync_watermark(&event.host_id, event.seq, 0)?;

                if tag_enabled(event.tag, sync_cfg) {
                    self.apply_remote_payload(&event.payload, &mut result)?;
                }
                if event.host_id != self.host_id {
                    let entry = per_peer
                        .entry(event.host_id.clone())
                        .or_insert_with(|| (event.hostname.clone(), 0));
                    if !event.hostname.trim().is_empty() {
                        entry.0 = event.hostname.clone();
                    }
                    entry.1 += 1;
                }
                result.accepted += 1;
            }
            for (peer_host_id, (peer_hostname, count)) in per_peer {
                self.record_sync_peer_in_tx(&SyncPeerUpdate {
                    host_id: &peer_host_id,
                    hostname: &peer_hostname,
                    role: "",
                    synced_at_ms: now,
                    last_pushed_events: 0,
                    last_pulled_events: count,
                    total_events_delta: count,
                })?;
            }
            Ok(())
        })?;
        Ok(result)
    }

    fn apply_remote_payload(
        &self,
        payload: &SyncPayload,
        result: &mut SyncIngestResult,
    ) -> Result<()> {
        match payload {
            SyncPayload::HistoryUpsert { item } => {
                self.apply_remote_history_upsert(item, result)?;
            }
            SyncPayload::HistoryPin {
                id,
                pinned,
                updated_at_ms,
            } => {
                self.conn.execute(
                    "UPDATE history_items SET pinned = ?1, updated_at_ms = ?2
                     WHERE id = ?3 AND updated_at_ms < ?2",
                    params![if *pinned { 1i64 } else { 0i64 }, updated_at_ms, id.to_string()],
                )?;
            }
            SyncPayload::HistoryDelete { id, deleted_at_ms } => {
                self.conn.execute(
                    "UPDATE history_items SET deleted_at_ms = ?1, updated_at_ms = ?1
                     WHERE id = ?2 AND updated_at_ms < ?1",
                    params![deleted_at_ms, id.to_string()],
                )?;
            }
            SyncPayload::HistoryRestore { id, updated_at_ms } => {
                self.conn.execute(
                    "UPDATE history_items SET deleted_at_ms = NULL, updated_at_ms = ?1, last_used_at_ms = MAX(last_used_at_ms, ?1)
                     WHERE id = ?2 AND updated_at_ms < ?1",
                    params![updated_at_ms, id.to_string()],
                )?;
            }
            SyncPayload::HistoryPurge { id, .. } => {
                self.conn.execute(
                    "DELETE FROM history_items WHERE id = ?1",
                    [id.to_string()],
                )?;
            }
            SyncPayload::SnippetFolderUpsert {
                id,
                name,
                sort_order,
                updated_at_ms,
                deleted_at_ms,
            } => {
                let existing_updated: Option<i64> = self
                    .conn
                    .query_row(
                        "SELECT updated_at_ms FROM snippet_folders WHERE id = ?1",
                        [id.to_string()],
                        |r| r.get(0),
                    )
                    .optional()?;
                if existing_updated.is_none_or(|prev| prev < *updated_at_ms) {
                    self.conn.execute(
                        r#"
                        INSERT INTO snippet_folders (id, name, sort_order, updated_at_ms, deleted_at_ms)
                        VALUES (?1, ?2, ?3, ?4, ?5)
                        ON CONFLICT(id) DO UPDATE SET
                            name = excluded.name,
                            sort_order = excluded.sort_order,
                            updated_at_ms = excluded.updated_at_ms,
                            deleted_at_ms = excluded.deleted_at_ms
                        "#,
                        params![
                            id.to_string(),
                            name,
                            sort_order,
                            updated_at_ms,
                            deleted_at_ms,
                        ],
                    )?;
                }
            }
            SyncPayload::SnippetUpsert { snippet } => {
                self.apply_remote_snippet_upsert(snippet)?;
            }
            SyncPayload::SnippetDelete { id, .. } => {
                self.conn
                    .execute("DELETE FROM snippets WHERE id = ?1", [id.to_string()])?;
            }
            SyncPayload::BundleUpsert { bundle } => {
                self.apply_remote_bundle_upsert(bundle)?;
            }
            SyncPayload::BundleRevoke {
                bundle_id,
                updated_at_ms,
                ..
            } => {
                self.conn.execute(
                    "DELETE FROM bundle_shares WHERE bundle_id = ?1",
                    [bundle_id.to_string()],
                )?;
                self.conn.execute(
                    "UPDATE bundle_versions SET updated_at_ms = MAX(updated_at_ms, ?1) WHERE bundle_id = ?2",
                    params![updated_at_ms, bundle_id.to_string()],
                )?;
            }
            SyncPayload::BundleDelete { bundle_id, .. } => {
                self.conn.execute(
                    "DELETE FROM bundle_versions WHERE bundle_id = ?1",
                    [bundle_id.to_string()],
                )?;
            }
            SyncPayload::ShellCommand {
                command,
                shell,
                cwd,
                timestamp_ms,
            } => {
                result.remote_shell_commands.push(RemoteShellCommand {
                    command: command.clone(),
                    shell: shell.clone(),
                    cwd: cwd.clone(),
                    timestamp_ms: *timestamp_ms,
                });
            }
        }
        Ok(())
    }

    fn apply_remote_history_upsert(
        &self,
        item: &SyncHistoryItem,
        result: &mut SyncIngestResult,
    ) -> Result<()> {
        let existing_updated: Option<i64> = self
            .conn
            .query_row(
                "SELECT updated_at_ms FROM history_items WHERE id = ?1",
                [item.id.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        if existing_updated.is_some_and(|prev| prev >= item.updated_at_ms) {
            return Ok(());
        }

        let mime_json = serde_json::to_string(&item.mime_types)?;
        let (link_title, link_description, link_image) = match &item.link {
            Some(link) => (
                link.title.as_deref(),
                link.description.as_deref(),
                link.image.as_deref(),
            ),
            None => (None, None, None),
        };

        self.conn.execute(
            r#"
            INSERT INTO history_items (
                id, host_id, hostname, source_app, source_title, kind, mime_types,
                text_content, blob_hash, byte_size, image_width, image_height,
                content_hash, pinned, use_count, created_at_ms, last_used_at_ms,
                updated_at_ms, deleted_at_ms, paste_later,
                link_title, link_description, link_image
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                ?8, ?9, ?10, ?11, ?12,
                ?13, ?14, ?15, ?16, ?17,
                ?18, ?19, ?20,
                ?21, ?22, ?23
            )
            ON CONFLICT(id) DO UPDATE SET
                source_app = excluded.source_app,
                source_title = excluded.source_title,
                kind = excluded.kind,
                mime_types = excluded.mime_types,
                text_content = excluded.text_content,
                blob_hash = excluded.blob_hash,
                byte_size = excluded.byte_size,
                image_width = excluded.image_width,
                image_height = excluded.image_height,
                content_hash = excluded.content_hash,
                pinned = excluded.pinned,
                use_count = MAX(history_items.use_count, excluded.use_count),
                last_used_at_ms = MAX(history_items.last_used_at_ms, excluded.last_used_at_ms),
                updated_at_ms = excluded.updated_at_ms,
                deleted_at_ms = excluded.deleted_at_ms,
                paste_later = excluded.paste_later,
                link_title = COALESCE(excluded.link_title, history_items.link_title),
                link_description = COALESCE(excluded.link_description, history_items.link_description),
                link_image = COALESCE(excluded.link_image, history_items.link_image)
            "#,
            params![
                item.id.to_string(),
                item.host_id,
                item.hostname,
                item.source_app,
                item.source_title,
                item.kind.as_str(),
                mime_json,
                item.text_content,
                item.blob_hash,
                item.byte_size as i64,
                item.image_width.map(|v| v as i64),
                item.image_height.map(|v| v as i64),
                item.content_hash,
                if item.pinned { 1i64 } else { 0i64 },
                item.use_count as i64,
                item.created_at_ms,
                item.last_used_at_ms,
                item.updated_at_ms,
                item.deleted_at_ms,
                item.paste_later,
                link_title,
                link_description,
                link_image,
            ],
        )?;

        if item.host_id != self.host_id && item.deleted_at_ms.is_none() && !item.paste_later {
            let candidate = HistoryItem {
                id: item.id,
                paste_later: item.paste_later,
                host_id: item.host_id.clone(),
                hostname: item.hostname.clone(),
                source_app: item.source_app.clone(),
                source_title: item.source_title.clone(),
                kind: item.kind,
                mime_types: item.mime_types.clone(),
                text_content: item.text_content.clone(),
                blob_hash: item.blob_hash.clone(),
                byte_size: item.byte_size,
                image_width: item.image_width,
                image_height: item.image_height,
                content_hash: item.content_hash.clone(),
                pinned: item.pinned,
                use_count: item.use_count,
                created_at_ms: item.created_at_ms,
                last_used_at_ms: item.last_used_at_ms,
                updated_at_ms: item.updated_at_ms,
                deleted_at_ms: item.deleted_at_ms,
                link: item.link.clone(),
            };
            let replace = result
                .newest_remote_history
                .as_ref()
                .is_none_or(|prev| candidate.last_used_at_ms >= prev.last_used_at_ms);
            if replace {
                result.newest_remote_history = Some(candidate);
            }
        }
        Ok(())
    }

    fn apply_remote_snippet_upsert(&self, snippet: &Snippet) -> Result<()> {
        let existing_updated: Option<i64> = self
            .conn
            .query_row(
                "SELECT updated_at_ms FROM snippets WHERE id = ?1",
                [snippet.id.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        if existing_updated.is_some_and(|prev| prev >= snippet.updated_at_ms) {
            return Ok(());
        }
        self.conn.execute(
            r#"
            INSERT INTO snippets (id, folder_id, title, body, shortcut_keyword, image_blob_hash, use_count, updated_at_ms, deleted_at_ms)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ON CONFLICT(id) DO UPDATE SET
                folder_id = excluded.folder_id,
                title = excluded.title,
                body = excluded.body,
                shortcut_keyword = excluded.shortcut_keyword,
                image_blob_hash = excluded.image_blob_hash,
                use_count = MAX(snippets.use_count, excluded.use_count),
                updated_at_ms = excluded.updated_at_ms,
                deleted_at_ms = excluded.deleted_at_ms
            "#,
            params![
                snippet.id.to_string(),
                snippet.folder_id.map(|f| f.to_string()),
                snippet.title,
                snippet.body,
                snippet.shortcut_keyword,
                snippet.image_blob_hash,
                snippet.use_count,
                snippet.updated_at_ms,
                snippet.deleted_at_ms,
            ],
        )?;
        Ok(())
    }

    fn apply_remote_bundle_upsert(&self, bundle: &SyncBundleRecord) -> Result<()> {
        let id = bundle.id.to_string();
        let existing: Option<(u64, i64)> = self
            .conn
            .query_row(
                "SELECT revision, updated_at_ms FROM bundle_drafts WHERE bundle_id = ?1",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((rev, updated)) = existing
            && (updated > bundle.updated_at_ms || (updated == bundle.updated_at_ms && rev >= bundle.revision))
        {
            return Ok(());
        }
        let next_rev = existing.map_or(bundle.revision.max(1), |(rev, _)| rev.max(bundle.revision) + 1);
        let snapshot: i64 = self.conn.query_row(
            "INSERT INTO bundle_versions
             (bundle_id, revision, entry_count, name, tried, next,
              created_at_ms, updated_at_ms, legacy_item_ids)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL) RETURNING snapshot",
            params![
                id,
                next_rev,
                bundle.entries.len(),
                bundle.name,
                bundle.tried,
                bundle.next,
                bundle.updated_at_ms,
                bundle.updated_at_ms,
            ],
            |row| row.get(0),
        )?;
        let mut insert = self.conn.prepare(
            "INSERT INTO bundle_entries (snapshot, ordinal, history_id, kind, body, png)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for (i, entry) in bundle.entries.iter().enumerate() {
            match &entry.content {
                SyncBundleContent::Text { kind, text } => {
                    insert.execute(params![
                        snapshot,
                        i,
                        entry.history_id.map(|v| v.to_string()),
                        kind.as_str(),
                        Some(text.as_str()),
                        Option::<&[u8]>::None,
                    ])?;
                }
                SyncBundleContent::Image { png_bytes } => {
                    insert.execute(params![
                        snapshot,
                        i,
                        entry.history_id.map(|v| v.to_string()),
                        kopipe_core::ContentKind::Image.as_str(),
                        Option::<&str>::None,
                        Some(png_bytes.as_slice()),
                    ])?;
                }
            }
        }
        if let Some(share_id) = bundle.share_id {
            self.conn.execute(
                "INSERT INTO bundle_shares (id, bundle_id, snapshot) VALUES (?1, ?2, ?3)
                 ON CONFLICT (bundle_id) DO UPDATE SET
                 id = excluded.id, snapshot = excluded.snapshot",
                params![share_id.to_string(), id, snapshot],
            )?;
        }
        self.conn.execute(
            "DELETE FROM bundle_versions WHERE bundle_id = ?1
             AND revision < (SELECT MAX(revision) FROM bundle_versions WHERE bundle_id = ?1)
             AND snapshot NOT IN (SELECT snapshot FROM bundle_shares WHERE bundle_id = ?1)",
            [&id],
        )?;
        Ok(())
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

fn history_payload_target_id(payload: &SyncPayload) -> Option<Ulid> {
    match payload {
        SyncPayload::HistoryUpsert { item } => Some(item.id),
        SyncPayload::HistoryPin { id, .. }
        | SyncPayload::HistoryDelete { id, .. }
        | SyncPayload::HistoryRestore { id, .. }
        | SyncPayload::HistoryPurge { id, .. } => Some(*id),
        _ => None,
    }
}

fn tag_enabled(tag: SyncTag, cfg: &SyncConfig) -> bool {
    match tag {
        SyncTag::History => cfg.sync_history,
        SyncTag::Snippet | SyncTag::Folder => cfg.sync_snippets,
        SyncTag::Bundle => cfg.sync_bundles,
        SyncTag::Shell => cfg.sync_shell_history,
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use kopipe_core::{NewHistoryEntry, SyncConfig};

    #[test]
    fn offline_sync_roundtrip_excludes_secrets_and_syncs_history_snippets_bundles() -> Result<()> {
        let omarchy = Store::open_in_memory()?;
        let omatop = Store::open_in_memory()?;
        let sync_cfg = SyncConfig {
            enabled: true,
            ..Default::default()
        };
        let privacy = PrivacyConfig::default();

        // Omarchy records a normal clip, a snippet, a notes-only shared bundle, and a secret.
        let clip = omarchy.record_history(NewHistoryEntry::text(
            "foot",
            "terminal",
            "hello from omarchy".to_string(),
        ))?;
        let snippet = omarchy.upsert_snippet(
            None,
            Some("Work"),
            "Greeting".into(),
            "Hi there!".into(),
            Some("hi".into()),
        )?;
        let mut draft = BundleDraft::new("Sync test bundle".into());
        draft.tried = "Checked tailscale".into();
        draft.next = "Verify omatop".into();
        let published = omarchy.publish_bundle(&draft, 0)?;

        // Secrets must NEVER appear in sync_events.
        let _secret = omarchy.record_secret(
            "GitHub Token".into(),
            "github_pat".into(),
            "ghp_1234567890abcdefghijklmnopqrstuvwxyz".into(),
            Some("foot".into()),
            24,
        )?;

        let hub_seqs = omatop.sync_host_seqs()?;
        let to_push = omarchy.sync_events_to_push(&hub_seqs, &sync_cfg, &privacy, 100)?;
        assert!(to_push.len() >= 3);
        // Ensure zero secret content in pushed events.
        for ev in &to_push {
            let serialized = serde_json::to_string(ev)?;
            assert!(!serialized.contains("ghp_1234567890abcdefghijklmnopqrstuvwxyz"));
        }

        // Ingest on omatop (and verify idempotency on second call).
        let first = omatop.ingest_remote_events(&to_push, &sync_cfg, &privacy)?;
        assert_eq!(first.accepted, to_push.len());
        assert_eq!(
            first.newest_remote_history.as_ref().map(|h| h.id),
            Some(clip.id)
        );
        let second = omatop.ingest_remote_events(&to_push, &sync_cfg, &privacy)?;
        assert_eq!(second.accepted, 0);
        assert_eq!(second.skipped, to_push.len());

        // Verify materialized data on omatop.
        let synced_clip = omatop.get_history_item(clip.id)?.expect("synced clip");
        assert_eq!(synced_clip.text_content.as_deref(), Some("hello from omarchy"));

        let synced_snippets = omatop.list_snippets("")?;
        assert!(synced_snippets.snippets.iter().any(|s| s.id == snippet.id));

        let share_id = published.share_id.expect("share id");
        let synced_bundle = omatop.get_shared_bundle(share_id)?.expect("synced shared bundle");
        assert_eq!(synced_bundle.name, "Sync test bundle");
        assert!(synced_bundle.entries.is_empty());

        // Verify omatop has ZERO secrets.
        assert!(omatop.list_secrets("")?.is_empty());

        // Verify shell command sync event works and rejects secrets.
        assert!(omarchy.record_shell_sync_event(
            "cargo test".into(),
            "zsh".into(),
            Some("/home/kairi/kopipe".into()),
            12345,
            &privacy,
        )?);
        assert!(!omarchy.record_shell_sync_event(
            "export GH_TOKEN=ghp_1234567890abcdefghijklmnopqrstuvwxyz".into(),
            "zsh".into(),
            None,
            12346,
            &privacy,
        )?);
        let seqs_after = omatop.sync_host_seqs()?;
        let shell_events = omarchy.sync_events_to_push(&seqs_after, &sync_cfg, &privacy, 100)?;
        let shell_ingest = omatop.ingest_remote_events(&shell_events, &sync_cfg, &privacy)?;
        assert_eq!(shell_ingest.remote_shell_commands.len(), 1);
        assert_eq!(shell_ingest.remote_shell_commands[0].command, "cargo test");
        Ok(())
    }

    #[test]
    fn purge_history_sync_events_preserves_monotonic_seq_and_ignores_text_mentions() -> Result<()> {
        let host_a = Store::open_in_memory()?;
        let host_b = Store::open_in_memory()?;
        let sync_cfg = SyncConfig {
            enabled: true,
            ..Default::default()
        };
        let privacy = PrivacyConfig::default();

        // Record clip A, then clip B whose text mentions clip A's quoted ULID.
        let clip_a = host_a.record_history(NewHistoryEntry::text(
            "foot",
            "term",
            "sensitive-to-purge".into(),
        ))?;
        let clip_b = host_a.record_history(NewHistoryEntry::text(
            "foot",
            "term",
            format!("reference log mentioning \"{}\"", clip_a.id),
        ))?;

        // Sync both to host_b first so host_b knows clip_a's seq.
        let initial_events =
            host_a.sync_events_to_push(&host_b.sync_host_seqs()?, &sync_cfg, &privacy, 100)?;
        let initial_ids: Vec<_> = initial_events.iter().map(|e| e.id).collect();
        host_b.ingest_remote_events(&initial_events, &sync_cfg, &privacy)?;
        host_a.mark_sync_events_pushed(&initial_ids)?;

        // Record clip C as the highest-seq local event, sync it, then soft-delete and purge it.
        let clip_c = host_a.record_history(NewHistoryEntry::text(
            "foot",
            "term",
            "latest-clip-to-purge".into(),
        ))?;
        let c_events =
            host_a.sync_events_to_push(&host_b.sync_host_seqs()?, &sync_cfg, &privacy, 100)?;
        let c_ids: Vec<_> = c_events.iter().map(|e| e.id).collect();
        host_b.ingest_remote_events(&c_events, &sync_cfg, &privacy)?;
        host_a.mark_sync_events_pushed(&c_ids)?;
        let seq_before_purge = host_a.sync_host_seqs()?[host_a.host_id()];

        // Soft-delete and permanently purge clip A and clip C on host_a.
        assert!(host_a.soft_delete(clip_a.id)?);
        assert!(host_a.purge_history_item(clip_a.id)?);
        assert!(host_a.soft_delete(clip_c.id)?);
        assert!(host_a.purge_history_item(clip_c.id)?);

        // Sequence number must strictly increase even after deleting the highest-seq event.
        let seq_after_purge = host_a.sync_host_seqs()?[host_a.host_id()];
        assert!(seq_after_purge > seq_before_purge);

        // Clip B's HistoryUpsert must remain intact in sync_events despite containing clip A's ULID in text.
        let remaining_payloads: Vec<String> = {
            let mut stmt = host_a.conn.prepare("SELECT payload FROM sync_events")?;
            stmt.query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        assert!(
            remaining_payloads
                .iter()
                .all(|p| !p.contains("sensitive-to-purge") && !p.contains("latest-clip-to-purge"))
        );
        assert!(
            remaining_payloads
                .iter()
                .any(|p| p.contains(&format!("reference log mentioning \\\"{}\\\"", clip_a.id)))
        );

        // Pushing the purge tombstones to host_b propagates deletion cleanly.
        let purge_events =
            host_a.sync_events_to_push(&host_b.sync_host_seqs()?, &sync_cfg, &privacy, 100)?;
        assert!(!purge_events.is_empty());
        host_b.ingest_remote_events(&purge_events, &sync_cfg, &privacy)?;
        assert!(host_b.get_history_item(clip_a.id)?.is_none());
        assert!(host_b.get_history_item(clip_c.id)?.is_none());
        assert!(host_b.get_history_item(clip_b.id)?.is_some());

        // Purging a remote-origin clip on host_b must not regress host_a's watermark on host_b.
        let remote_seq_before = host_b.sync_host_seqs()?[host_a.host_id()];
        assert!(host_b.soft_delete(clip_b.id)?);
        assert!(host_b.purge_history_item(clip_b.id)?);
        let remote_seq_after = host_b.sync_host_seqs()?[host_a.host_id()];
        assert_eq!(remote_seq_after, remote_seq_before);
        Ok(())
    }

    #[test]
    fn compact_sync_events_prunes_old_synced_rows_protects_unsynced_and_preserves_watermarks()
    -> Result<()> {
        let client = Store::open_in_memory()?;
        let remote = Store::open_in_memory()?;
        let sync_cfg = SyncConfig {
            enabled: true,
            ..Default::default()
        };
        let privacy = PrivacyConfig::default();

        // Create 5 local events on client, mark first 4 synced, leave 5th unsynced (offline).
        for i in 0..5 {
            client.record_history(NewHistoryEntry::text(
                "ghostty",
                "term",
                format!("local-clip-{i}"),
            ))?;
        }
        let all_local =
            client.sync_events_to_push(&BTreeMap::new(), &sync_cfg, &privacy, 100)?;
        assert_eq!(all_local.len(), 5);
        let synced_ids: Vec<_> = all_local[..4].iter().map(|e| e.id).collect();
        client.mark_sync_events_pushed(&synced_ids)?;

        // Backdate the first 2 synced events to 45 days ago.
        let now = now_ms();
        let old_ts = now - 45 * 86_400_000;
        for id in &synced_ids[..2] {
            client.conn.execute(
                "UPDATE sync_events SET timestamp_ms = ?1 WHERE id = ?2",
                params![old_ts, id.to_string()],
            )?;
        }

        // Also ingest 3 remote events from another machine.
        for i in 0..3 {
            remote.record_history(NewHistoryEntry::text(
                "foot",
                "hub",
                format!("remote-clip-{i}"),
            ))?;
        }
        let remote_events =
            remote.sync_events_to_push(&BTreeMap::new(), &sync_cfg, &privacy, 100)?;
        client.ingest_remote_events(&remote_events, &sync_cfg, &privacy)?;

        let seqs_before = client.sync_host_seqs()?;
        assert_eq!(client.sync_pending_count()?, 1);
        assert_eq!(client.sync_total_count()?, 8);

        // Client compaction: retention 30 days, max 2 synced events, protect unsynced local.
        let pruned = client.compact_sync_events_at(2, 30, false, now)?;
        // 2 old synced removed by age, then 5 remaining synced trimmed to 2 -> 3 more removed = 5 total.
        assert_eq!(pruned, 5);
        // 2 synced + 1 protected unsynced local = 3 total rows remaining.
        assert_eq!(client.sync_total_count()?, 3);
        assert_eq!(client.sync_pending_count()?, 1);

        // Watermarks must NOT regress after compaction!
        assert_eq!(client.sync_host_seqs()?, seqs_before);

        // New local event gets strictly monotonic seq > previous max.
        client.record_history(NewHistoryEntry::text("ghostty", "term", "after-compact".into()))?;
        let local_seq_after = client.sync_host_seqs()?[client.host_id()];
        assert_eq!(local_seq_after, seqs_before[client.host_id()] + 1);

        // Re-ingesting already-compacted remote events must be skipped (idempotent).
        let reingest = client.ingest_remote_events(&remote_events, &sync_cfg, &privacy)?;
        assert_eq!(reingest.accepted, 0);
        assert_eq!(reingest.skipped, remote_events.len());

        // Hub mode (`include_unsynced_local = true`) can also cap local rows while keeping watermarks.
        let hub_seqs_before = client.sync_host_seqs()?;
        let hub_pruned = client.compact_sync_events_at(1, 0, true, now)?;
        assert!(hub_pruned >= 1);
        assert_eq!(client.sync_total_count()?, 1);
        assert_eq!(client.sync_host_seqs()?, hub_seqs_before);
        Ok(())
    }

    #[test]
    fn sync_peers_tracks_remote_syncs_backfills_and_survives_compaction() -> Result<()> {
        let client = Store::open_in_memory()?;
        let hub = Store::open_in_memory()?;
        let sync_cfg = SyncConfig {
            enabled: true,
            ..Default::default()
        };
        let privacy = PrivacyConfig::default();

        hub.record_history(NewHistoryEntry::text(
            "foot",
            "hub",
            "from-hub-1".into(),
        ))?;
        hub.record_history(NewHistoryEntry::text(
            "foot",
            "hub",
            "from-hub-2".into(),
        ))?;
        let hub_events = hub.sync_events_to_push(&BTreeMap::new(), &sync_cfg, &privacy, 100)?;
        assert_eq!(hub_events.len(), 2);

        // Ingesting remote events records the remote peer automatically and ignores self.
        client.ingest_remote_events(&hub_events, &sync_cfg, &privacy)?;
        let peers = client.list_sync_peers()?;
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].host_id, hub.host_id());
        assert_eq!(peers[0].total_events, 2);

        // Recording self host_id is a no-op; recording hub role + 0-event heartbeat preserves total_events and advances timestamp.
        let later_ts = peers[0].last_synced_at_ms + 15_000;
        client.record_sync_peer(&SyncPeerUpdate {
            host_id: client.host_id(),
            hostname: client.hostname(),
            role: "client",
            synced_at_ms: later_ts,
            last_pushed_events: 5,
            last_pulled_events: 5,
            total_events_delta: 10,
        })?;
        client.record_sync_peer(&SyncPeerUpdate {
            host_id: hub.host_id(),
            hostname: "omarchy-hub",
            role: "hub",
            synced_at_ms: later_ts,
            last_pushed_events: 0,
            last_pulled_events: 0,
            total_events_delta: 0,
        })?;
        let updated = client.list_sync_peers()?;
        assert_eq!(updated.len(), 1);
        assert_eq!(updated[0].hostname, "omarchy-hub");
        assert_eq!(updated[0].role, "hub");
        assert_eq!(updated[0].last_synced_at_ms, later_ts);
        assert_eq!(updated[0].total_events, 2);

        // Re-running migration backfills remote peers from sync_events when sync_peers is empty.
        client.conn.execute("DELETE FROM sync_peers", [])?;
        assert!(client.list_sync_peers()?.is_empty());
        client.migrate_sync()?;
        let backfilled = client.list_sync_peers()?;
        assert_eq!(backfilled.len(), 1);
        assert_eq!(backfilled[0].host_id, hub.host_id());
        assert_eq!(backfilled[0].total_events, 2);

        // Compaction removes old rows from sync_events without losing sync_peers history.
        let future = now_ms() + 60 * 86_400_000;
        let pruned = client.compact_sync_events_at(100, 30, true, future)?;
        assert_eq!(pruned, 2);
        assert_eq!(client.sync_total_count()?, 0);
        let after_compact = client.list_sync_peers()?;
        assert_eq!(after_compact.len(), 1);
        assert_eq!(after_compact[0].host_id, hub.host_id());
        Ok(())
    }
}
