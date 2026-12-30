use super::{
    RemoteShellCommand, SyncIngestResult, SyncPeerUpdate, retirable_target,
};
use crate::{Store, now_ms};
use anyhow::Result;
use kopipe_core::{
    EncryptedSyncEvent, HistoryItem, PrivacyConfig, Snippet, SyncBundleContent, SyncBundleRecord,
    SyncConfig, SyncEvent, SyncHistoryItem, SyncPayload,
};
use rusqlite::{OptionalExtension, params};
use std::collections::BTreeMap;

impl Store {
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
                // Still advance max_seq (leaving compacted_seq untouched) so pull loops never
                // re-fetch the same rejected page forever while Hub retries remain possible if
                // policy is later relaxed.
                if matches!(&event.payload, SyncPayload::HistoryUpsert { item }
                    if item.html_content.as_ref().is_some_and(|html| html.len() > kopipe_core::MAX_HTML_CONTENT_BYTES))
                    || event.payload.contains_secret_content(privacy)
                {
                    if event.host_id != self.host_id {
                        self.record_sync_watermark(&event.host_id, event.seq, 0)?;
                    }
                    result.rejected_ids.push(event.id);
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
                    result.duplicate_ids.push(event.id);
                    result.skipped += 1;
                    continue;
                }
                let exists: bool = self.conn.query_row(
                    "SELECT EXISTS (SELECT 1 FROM sync_events WHERE (host_id = ?1 AND seq = ?2) OR id = ?3)",
                    params![event.host_id, event.seq, event.id.to_string()],
                    |row| row.get(0),
                )?;
                if exists {
                    // The same event can come back under a newer number after a Hub was reset.
                    if event.host_id != self.host_id {
                        self.record_sync_watermark(&event.host_id, event.seq, 0)?;
                    }
                    result.duplicate_ids.push(event.id);
                    result.skipped += 1;
                    continue;
                }

                // An old copy of something permanently removed. Do not store or pass it on.
                if let Some(id) = retirable_target(&event.payload)
                    && self.has_tombstone(&id.to_string())?
                {
                    self.record_sync_watermark(&event.host_id, event.seq, 0)?;
                    result.duplicate_ids.push(event.id);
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

                if sync_cfg.allows(event.tag) {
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
                result.accepted_ids.push(event.id);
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

    /// Relay-only ingestion: stores opaque encrypted envelopes verbatim without decrypting
    /// or writing to `history_items`, `snippets`, `bundles`, or `secrets`.
    /// When a purge tombstone arrives with a keyed `item_token`, deletes earlier encrypted
    /// envelopes matching that `item_token` while preserving per-host sequence watermarks.
    pub fn ingest_relay_events(
        &self,
        events: &[EncryptedSyncEvent],
    ) -> Result<SyncIngestResult> {
        let mut result = SyncIngestResult::default();
        if events.is_empty() {
            return Ok(result);
        }
        let now = now_ms();
        self.with_immediate_tx(|| {
            let mut per_peer: BTreeMap<String, (String, u64)> = BTreeMap::new();
            for event in events {
                if event.key_id.trim().is_empty() || event.ciphertext.trim().is_empty() {
                    result.rejected_ids.push(event.id);
                    result.skipped += 1;
                    continue;
                }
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
                    result.duplicate_ids.push(event.id);
                    result.skipped += 1;
                    continue;
                }
                let exists: bool = self.conn.query_row(
                    "SELECT EXISTS (SELECT 1 FROM sync_events WHERE (host_id = ?1 AND seq = ?2) OR id = ?3)",
                    params![event.host_id, event.seq, event.id.to_string()],
                    |row| row.get(0),
                )?;
                if exists {
                    // The same event can come back under a newer number after a Hub was reset.
                    if event.host_id != self.host_id {
                        self.record_sync_watermark(&event.host_id, event.seq, 0)?;
                    }
                    result.duplicate_ids.push(event.id);
                    result.skipped += 1;
                    continue;
                }

                let token = event.item_token.as_deref().filter(|s| !s.is_empty());
                if !event.is_purge
                    && let Some(tok) = token
                    && self.has_tombstone(tok)?
                {
                    self.record_sync_watermark(&event.host_id, event.seq, 0)?;
                    result.duplicate_ids.push(event.id);
                    result.skipped += 1;
                    continue;
                }

                // If this envelope is a history purge tombstone carrying a keyed `item_token`,
                // drop prior encrypted envelopes for the same item before inserting the tombstone.
                if event.is_purge
                    && let Some(tok) = token
                {
                    self.add_tombstone(tok)?;
                    let doomed: Vec<(String, String, i64)> = {
                        let mut stmt = self.conn.prepare(
                            "SELECT id, host_id, seq FROM sync_events WHERE item_token = ?1 AND is_purge = 0",
                        )?;
                        let rows = stmt.query_map([tok], |row| {
                            Ok((
                                row.get::<_, String>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, i64>(2)?,
                            ))
                        })?;
                        rows.collect::<rusqlite::Result<Vec<_>>>()?
                    };
                    for (old_id, old_host, old_seq) in doomed {
                        self.record_sync_watermark(&old_host, old_seq, old_seq)?;
                        self.conn
                            .execute("DELETE FROM sync_events WHERE id = ?1", [&old_id])?;
                    }
                }

                self.conn.execute(
                    r#"
                    INSERT INTO sync_events (
                        id, host_id, hostname, tag, seq, timestamp_ms,
                        payload, synced_at_ms, key_id, ciphertext, item_token, is_purge
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, '', ?7, ?8, ?9, ?10, ?11)
                    "#,
                    params![
                        event.id.to_string(),
                        event.host_id,
                        event.hostname,
                        event.tag.as_str(),
                        event.seq,
                        event.timestamp_ms,
                        now,
                        event.key_id,
                        event.ciphertext,
                        event.item_token,
                        if event.is_purge { 1i64 } else { 0i64 },
                    ],
                )?;
                self.record_sync_watermark(&event.host_id, event.seq, 0)?;

                if event.host_id != self.host_id {
                    let entry = per_peer
                        .entry(event.host_id.clone())
                        .or_insert_with(|| (event.hostname.clone(), 0));
                    if !event.hostname.trim().is_empty() {
                        entry.0 = event.hostname.clone();
                    }
                    entry.1 += 1;
                }
                result.accepted_ids.push(event.id);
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
                self.retire_sync_item(*id)?;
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
                self.retire_sync_item(*id)?;
            }
            SyncPayload::BundleUpsert { bundle } => {
                self.apply_remote_bundle_upsert(bundle)?;
            }
            SyncPayload::BundleRevoke {
                bundle_id,
                share_id,
                updated_at_ms,
                ..
            } => {
                let id = bundle_id.to_string();
                self.raise_bundle_share_floor(&id, *share_id)?;
                // A share published after this one stays.
                self.conn.execute(
                    "DELETE FROM bundle_shares WHERE bundle_id = ?1 AND id <= ?2",
                    params![id, share_id.to_string()],
                )?;
                self.conn.execute(
                    "UPDATE bundle_versions SET updated_at_ms = MAX(updated_at_ms, ?1) WHERE bundle_id = ?2",
                    params![updated_at_ms, id],
                )?;
                self.prune_bundle_versions(&id)?;
            }
            SyncPayload::BundleDelete { bundle_id, .. } => {
                self.conn.execute(
                    "DELETE FROM bundle_versions WHERE bundle_id = ?1",
                    [bundle_id.to_string()],
                )?;
                self.retire_sync_item(*bundle_id)?;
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
                link_title, link_description, link_image, html_content
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                ?8, ?9, ?10, ?11, ?12,
                ?13, ?14, ?15, ?16, ?17,
                ?18, ?19, ?20,
                ?21, ?22, ?23, ?24
            )
            ON CONFLICT(id) DO UPDATE SET
                source_app = excluded.source_app,
                source_title = excluded.source_title,
                kind = excluded.kind,
                mime_types = excluded.mime_types,
                text_content = excluded.text_content,
                html_content = COALESCE(excluded.html_content, IIF(history_items.text_content IS excluded.text_content, history_items.html_content, NULL)),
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
                link_title = COALESCE(excluded.link_title, IIF(history_items.text_content IS excluded.text_content, history_items.link_title, NULL)),
                link_description = COALESCE(excluded.link_description, IIF(history_items.text_content IS excluded.text_content, history_items.link_description, NULL)),
                link_image = COALESCE(excluded.link_image, IIF(history_items.text_content IS excluded.text_content, history_items.link_image, NULL))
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
                item.html_content,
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
                html_content: item.html_content.clone(),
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
        let stale_draft = existing.is_some_and(|(rev, updated)| {
            updated > bundle.updated_at_ms
                || (updated == bundle.updated_at_ms && rev >= bundle.revision)
        });
        let floor = self.bundle_share_floor(&id)?;
        let new_share = bundle.share_id.filter(|share| Some(*share) > floor);
        if stale_draft && new_share.is_none() {
            return Ok(());
        }
        let next_rev: i64 = if stale_draft {
            // Keep the published version below the newer draft, which has the highest revision.
            self.conn.query_row(
                "SELECT MIN(revision) - 1 FROM bundle_versions WHERE bundle_id = ?1",
                [&id],
                |row| row.get(0),
            )?
        } else {
            existing.map_or(bundle.revision.max(1), |(rev, _)| rev.max(bundle.revision) + 1) as i64
        };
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
        if let Some(share_id) = new_share {
            self.raise_bundle_share_floor(&id, share_id)?;
            self.conn.execute(
                "INSERT INTO bundle_shares (id, bundle_id, snapshot) VALUES (?1, ?2, ?3)
                 ON CONFLICT (bundle_id) DO UPDATE SET
                 id = excluded.id, snapshot = excluded.snapshot",
                params![share_id.to_string(), id, snapshot],
            )?;
        }
        self.prune_bundle_versions(&id)?;
        Ok(())
    }
}
