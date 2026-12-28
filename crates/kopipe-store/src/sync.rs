mod apply;
#[cfg(test)]
mod tests;

use crate::{Store, now_ms};
use anyhow::Result;
use kopipe_core::{
    BundleContent, BundleDraft, BundleEntry, HistoryItem, PrivacyConfig,
    SyncBundleContent, SyncBundleEntry, SyncBundleRecord, SyncConfig, SyncEvent,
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

pub(super) fn tag_enabled(tag: SyncTag, cfg: &SyncConfig) -> bool {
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

