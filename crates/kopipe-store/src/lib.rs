mod history_search;
pub use history_search::{load_trashed_history, search_active_history};
pub mod blob;
mod bundle;
mod deletion;
mod enrichment;
mod folders;
mod sync;
mod vault;

pub use blob::BlobStore;
pub use sync::{RemoteShellCommand, SyncIngestResult, SyncPeerUpdate};

use anyhow::{Context, Result};
use kopipe_core::{
    ClipboardPayload, ContentKind, HistoryFields, HistoryItem, HistoryQuery, KopipeMatcher, NewHistoryEntry, SecretAuditRecord,
    SecretItem, SecretSummary, Snippet, SnippetBundle, SnippetFolder, SnippetImportItem,
    StatsSummary, classify_text, mask_secret, matches_snippet,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use ulid::Ulid;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// The columns `row_to_history_item` reads by position.
const HISTORY_COLUMNS: &str = "id, host_id, hostname, source_app, source_title, kind, mime_types,
    text_content, blob_hash, byte_size, image_width, image_height,
    content_hash, pinned, use_count, created_at_ms, last_used_at_ms,
    updated_at_ms, deleted_at_ms, paste_later,
    link_title, link_description, link_image";

pub struct Store {
    vault_key: std::sync::OnceLock<vault::VaultKey>,
    key_path: PathBuf,
    db_path: Option<PathBuf>,
    mem_search_cache: std::sync::Mutex<Option<std::sync::Arc<history_search::SearchSnapshot>>>,
    conn: Connection,
    blobs: BlobStore,
    host_id: String,
    hostname: String,
    ephemeral_blobs_dir: Option<PathBuf>,
}

impl Drop for Store {
    fn drop(&mut self) {
        if let Some(dir) = self.ephemeral_blobs_dir.take() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

impl Store {
    pub fn open_default() -> Result<Self> {
        let dir = kopipe_core::default_data_dir();
        Self::open_with_key(&dir, kopipe_core::default_config_path().with_file_name("vault.key"))
    }

    pub fn open_in_dir(dir: impl AsRef<Path>) -> Result<Self> {
        Self::open_with_key(dir.as_ref(), dir.as_ref().join("vault.key"))
    }

    fn open_with_key(dir: &Path, key_path: PathBuf) -> Result<Self> {
        fs::create_dir_all(dir)?;
        #[cfg(unix)]
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;

        let db_path = dir.join("kopipe.db");
        let conn = Connection::open(&db_path)?;
        #[cfg(unix)]
        if db_path.exists() {
            fs::set_permissions(&db_path, fs::Permissions::from_mode(0o600))?;
        }
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;

        let blobs = BlobStore::open(dir.join("blobs"))?;
        let host_id = load_or_create_host_id(&dir.join("host_id"))?;
        let hostname = detect_hostname();

        let store = Self {
            conn,
            blobs,
            host_id,
            hostname,
            vault_key: Default::default(),
            key_path,
            db_path: Some(db_path),
            mem_search_cache: std::sync::Mutex::new(None),
            ephemeral_blobs_dir: None,
        };
        store.migrate()?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self> {
        let tmp_blobs = std::env::temp_dir().join(format!("kopipe-mem-blobs-{}", Ulid::new()));
        let conn = Connection::open_in_memory()?;
        let blobs = BlobStore::open(&tmp_blobs)?;
        let store = Self {
            conn,
            blobs,
            host_id: Ulid::new().to_string(),
            hostname: detect_hostname(),
            vault_key: vault::VaultKey::ephemeral()?.into(),
            key_path: PathBuf::new(),
            db_path: None,
            mem_search_cache: std::sync::Mutex::new(None),
            ephemeral_blobs_dir: Some(tmp_blobs),
        };
        store.migrate()?;
        Ok(store)
    }

    fn with_immediate_tx<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        match f() {
            Ok(val) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(val)
            }
            Err(err) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    pub fn host_id(&self) -> &str {
        &self.host_id
    }

    pub fn hostname(&self) -> &str {
        &self.hostname
    }

    pub fn blobs(&self) -> &BlobStore {
        &self.blobs
    }

    fn migrate(&self) -> Result<()> {
        self.conn.execute_batch(
            r#"
            PRAGMA secure_delete = ON;
            CREATE TABLE IF NOT EXISTS history_items (
                id TEXT PRIMARY KEY,
                paste_later INTEGER NOT NULL DEFAULT 0,
                host_id TEXT NOT NULL,
                hostname TEXT NOT NULL,
                source_app TEXT,
                source_title TEXT,
                kind TEXT NOT NULL,
                mime_types TEXT NOT NULL,
                text_content TEXT,
                blob_hash TEXT,
                byte_size INTEGER NOT NULL,
                image_width INTEGER,
                image_height INTEGER,
                content_hash TEXT NOT NULL,
                pinned INTEGER NOT NULL DEFAULT 0,
                use_count INTEGER NOT NULL DEFAULT 0,
                created_at_ms INTEGER NOT NULL,
                last_used_at_ms INTEGER NOT NULL,
                updated_at_ms INTEGER NOT NULL,
                deleted_at_ms INTEGER
            );

            CREATE INDEX IF NOT EXISTS idx_history_active_last_used
                ON history_items(deleted_at_ms, pinned DESC, last_used_at_ms DESC);

            CREATE TABLE IF NOT EXISTS snippet_folders (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                sort_order INTEGER NOT NULL DEFAULT 0,
                updated_at_ms INTEGER NOT NULL,
                deleted_at_ms INTEGER
            );

            CREATE TABLE IF NOT EXISTS snippets (
                id TEXT PRIMARY KEY,
                folder_id TEXT,
                title TEXT NOT NULL,
                body TEXT NOT NULL,
                shortcut_keyword TEXT,
                image_blob_hash TEXT,
                use_count INTEGER NOT NULL DEFAULT 0,
                updated_at_ms INTEGER NOT NULL,
                deleted_at_ms INTEGER
            );

            CREATE TABLE IF NOT EXISTS sync_records (
                id TEXT PRIMARY KEY,
                host_id TEXT NOT NULL,
                tag TEXT NOT NULL,
                idx INTEGER NOT NULL,
                version TEXT NOT NULL,
                timestamp_ms INTEGER NOT NULL,
                payload BLOB NOT NULL,
                synced_at_ms INTEGER,
                UNIQUE(host_id, tag, idx)
            );

            CREATE TABLE IF NOT EXISTS secrets (
                id TEXT PRIMARY KEY,
                label TEXT NOT NULL,
                detector TEXT NOT NULL,
                masked_preview TEXT NOT NULL,
                secret_value TEXT NOT NULL,
                content_hash TEXT NOT NULL,
                source_app TEXT,
                pinned INTEGER NOT NULL DEFAULT 0,
                created_at_ms INTEGER NOT NULL,
                expires_at_ms INTEGER,
                deleted_at_ms INTEGER
            );

            CREATE INDEX IF NOT EXISTS idx_secrets_active
                ON secrets(deleted_at_ms, pinned DESC, created_at_ms DESC);

            CREATE INDEX IF NOT EXISTS idx_secrets_content_hash ON secrets(content_hash)
                WHERE deleted_at_ms IS NULL;

            CREATE INDEX IF NOT EXISTS idx_secrets_expiry ON secrets(expires_at_ms)
                WHERE deleted_at_ms IS NULL AND pinned = 0;

            CREATE TABLE IF NOT EXISTS secret_audit_logs (
                id TEXT PRIMARY KEY,
                secret_id TEXT NOT NULL,
                secret_label TEXT NOT NULL,
                requester TEXT NOT NULL,
                decision TEXT NOT NULL,
                created_at_ms INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_secret_audit_created
                ON secret_audit_logs(created_at_ms DESC);

            CREATE TABLE IF NOT EXISTS context_bundles (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                item_ids TEXT NOT NULL,
                combined_text TEXT NOT NULL,
                created_at_ms INTEGER NOT NULL,
                updated_at_ms INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_context_bundles_updated
                ON context_bundles(updated_at_ms DESC);
            "#,
        )?;
        self.migrate_paste_later()?;
        self.migrate_enrichment()?;
        self.migrate_bundles()?;
        self.migrate_snippet_images()?;
        self.migrate_sync()?;
        self.clean_on_open()?;
        self.encrypt_legacy_values()?;
        self.rebuild_once();
        Ok(())
    }

    pub fn record_history(&self, entry: NewHistoryEntry) -> Result<HistoryItem> {
        self.record_entry(entry, false).map(|(item, _)| item)
    }

    /// Returns the saved item and whether this write created it. An editor
    /// must never reuse a different note's ID for subsequent saves.
    pub fn record_manual_text(&self, source: &str, text: String) -> Result<(HistoryItem, bool)> {
        self.record_entry(NewHistoryEntry::text(source, "Manual Entry", text), source == "kopipe-ui")
    }

    fn record_entry(&self, entry: NewHistoryEntry, paste_later: bool) -> Result<(HistoryItem, bool)> {
        let blob_hash_pre = match entry.blob_bytes.as_deref() {
            Some(bytes) => Some(self.blobs.put(bytes)?),
            None => None,
        };

        self.with_immediate_tx(|| {
            let now = now_ms();

            // Copying a saved note should never move it back into History.
            if let Some(mut existing) = self.find_active_by_content_hash(&entry.content_hash, paste_later)? {
                existing.last_used_at_ms = now;
                existing.updated_at_ms = now;
                // The watcher reports the same text again after a restart. The user did not copy it.
                if let Some(src) = entry.source.filter(|_| !existing.written_by_program()) {
                    existing.source_app = Some(src.app_class);
                    existing.source_title = Some(src.title);
                }
                self.conn.prepare_cached(
                    r#"
                    UPDATE history_items
                    SET source_app = ?1, source_title = ?2, last_used_at_ms = ?3, updated_at_ms = ?4
                    WHERE id = ?5
                    "#,
                )?.execute(
                    params![
                        existing.source_app,
                        existing.source_title,
                        existing.last_used_at_ms,
                        existing.updated_at_ms,
                        existing.id.to_string(),
                    ],
                )?;
                self.append_local_sync_event(kopipe_core::SyncPayload::HistoryUpsert {
                    item: Box::new((&existing).into()),
                })?;
                return Ok((existing, false));
            }

            let item = HistoryItem {
                id: Ulid::new(),
                paste_later,
                host_id: self.host_id.clone(),
                hostname: self.hostname.clone(),
                source_app: entry.source.as_ref().map(|s| s.app_class.clone()),
                source_title: entry.source.as_ref().map(|s| s.title.clone()),
                kind: entry.kind,
                mime_types: entry.mime_types,
                text_content: entry.text_content,
                blob_hash: blob_hash_pre,
                byte_size: entry.byte_size,
                image_width: entry.image_width,
                image_height: entry.image_height,
                content_hash: entry.content_hash,
                pinned: false,
                use_count: 0,
                created_at_ms: now,
                last_used_at_ms: now,
                updated_at_ms: now,
                deleted_at_ms: None,
                link: None,
            };

            let mime_json = serde_json::to_string(&item.mime_types)?;
            self.conn.prepare_cached(
                r#"
                INSERT INTO history_items (
                    id, host_id, hostname, source_app, source_title, kind, mime_types,
                    text_content, blob_hash, byte_size, image_width, image_height,
                    content_hash, pinned, use_count, created_at_ms, last_used_at_ms,
                    updated_at_ms, deleted_at_ms, paste_later
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                    ?8, ?9, ?10, ?11, ?12,
                    ?13, ?14, ?15, ?16, ?17,
                    ?18, NULL, ?19
                )
                "#,
            )?.execute(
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
                    item.paste_later,
                ],
            )?;
            self.append_local_sync_event(kopipe_core::SyncPayload::HistoryUpsert {
                item: Box::new((&item).into()),
            })?;
            Ok((item, true))
        })
    }

    pub fn get_history_item(&self, id: Ulid) -> Result<Option<HistoryItem>> {
        self.get_item_for_paste(id, false)
    }

    pub fn get_item_for_paste(&self, id: Ulid, from_trash: bool) -> Result<Option<HistoryItem>> {
        self.conn
            .query_row(
                &format!(r#"
                SELECT {HISTORY_COLUMNS}
                FROM history_items
                WHERE id = ?1 AND (deleted_at_ms IS NOT NULL) = ?2
                "#),
                params![id.to_string(), from_trash],
                row_to_history_item,
            )
            .optional()
            .map_err(Into::into)
    }

    /// Reads a clip and what copying it again puts on the clipboard.
    pub fn clip_for_paste(&self, id: Ulid, from_trash: bool) -> Result<(HistoryItem, ClipboardPayload)> {
        let item = self.get_item_for_paste(id, from_trash)?.context("item not found")?;
        let payload = match item.kind {
            ContentKind::Image => {
                let hash = item.blob_hash.as_deref().context("the image was not saved")?;
                let bytes = self.blobs.get(hash)?.filter(|bytes| !bytes.is_empty()).context("the image is missing")?;
                let mime = item.mime_types.iter().find(|mime| mime.starts_with("image/"));
                let mime = mime.map_or("image/png", String::as_str).to_string();
                ClipboardPayload { entries: [(mime, bytes)].into() }
            }
            ContentKind::File => ClipboardPayload::files(item.text_content.as_deref().context("the item is empty")?),
            _ => ClipboardPayload::text(item.text_content.as_deref().context("the item is empty")?),
        };
        Ok((item, payload))
    }

    pub fn search_history(&self, query: &HistoryQuery) -> Result<Vec<HistoryItem>> {
        self.search_history_with_romaji(query, true)
    }

    pub fn search_history_with_romaji(
        &self,
        query: &HistoryQuery,
        romaji_search: bool,
    ) -> Result<Vec<HistoryItem>> {
        let matcher = KopipeMatcher::with_romaji(&query.query, romaji_search);
        let limit = if query.limit == 0 { 200 } else { query.limit };

        if matcher.is_empty() {
            let mut sql = format!(
                "SELECT {HISTORY_COLUMNS} FROM history_items WHERE deleted_at_ms IS NULL"
            );
            let mut bind_values: Vec<rusqlite::types::Value> = Vec::new();
            if !query.pinned_only {
                sql.push_str(" AND paste_later = 0");
            }
            if query.pinned_only {
                sql.push_str(" AND pinned = 1");
            }
            if let Some(kind) = query.kind {
                sql.push_str(" AND kind = ?");
                bind_values.push(kind.as_str().to_string().into());
            }
            if let Some(app) = &query.source_app {
                sql.push_str(" AND LOWER(source_app) = LOWER(?)");
                bind_values.push(app.clone().into());
            }
            if let Some(host_id) = &query.host_id {
                sql.push_str(" AND host_id = ?");
                bind_values.push(host_id.clone().into());
            }
            sql.push_str(" ORDER BY pinned DESC, last_used_at_ms DESC LIMIT ?");
            bind_values.push(i64::try_from(limit).unwrap_or(i64::MAX).into());
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query(rusqlite::params_from_iter(bind_values))?;
            return Ok(rows.mapped(row_to_history_item).collect::<rusqlite::Result<_>>()?);
        }

        if !query.pinned_only
            && query.kind.is_none()
            && query.source_app.is_none()
            && query.host_id.is_none()
        {
            let snapshot = match &self.db_path {
                Some(path) => history_search::get_or_load_file_snapshot(path, &self.conn, &|| false)?,
                None => history_search::get_or_load_memory_snapshot(&self.mem_search_cache, &self.conn)?,
            };
            if let Some(snapshot) = snapshot {
                return Ok(history_search::search_snapshot_limited(&snapshot, &matcher, limit));
            }
        }

        // Phase 1: scan only the columns needed for integrity, matching & scoring (no SQL sort, no full row decode).
        let mut sql = String::from(
            "SELECT rowid, id, text_content, link_title, link_description, source_app, source_title,
                    hostname, kind, use_count, last_used_at_ms, pinned
             FROM history_items
             WHERE deleted_at_ms IS NULL",
        );
        let mut bind_values: Vec<rusqlite::types::Value> = Vec::new();
        if query.pinned_only {
            sql.push_str(" AND pinned = 1");
        }
        if let Some(kind) = query.kind {
            sql.push_str(" AND kind = ?");
            bind_values.push(kind.as_str().to_string().into());
        }
        if let Some(app) = &query.source_app {
            sql.push_str(" AND LOWER(source_app) = LOWER(?)");
            bind_values.push(app.clone().into());
        }
        if let Some(host_id) = &query.host_id {
            sql.push_str(" AND host_id = ?");
            bind_values.push(host_id.clone().into());
        }
        history_search::append_matcher_sql_filters(&mut sql, &mut bind_values, &matcher);

        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(bind_values))?;

        // Keep only the top `limit` matching rowids in rank order.
        type RowRank = (Reverse<i64>, Reverse<bool>, Reverse<i64>, Reverse<i64>);
        let mut best: BTreeMap<RowRank, i64> = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let _ = ulid_at(row, 1)?;
            let fields = HistoryFields {
                text_content: row.get_ref(2)?.as_str_or_null()?,
                link_title: row.get_ref(3)?.as_str_or_null()?,
                link_description: row.get_ref(4)?.as_str_or_null()?,
                source_app: row.get_ref(5)?.as_str_or_null()?,
                source_title: row.get_ref(6)?.as_str_or_null()?,
                hostname: row.get_ref(7)?.as_str()?,
                kind: ContentKind::parse(row.get_ref(8)?.as_str()?),
                use_count: row.get::<_, i64>(9)?.max(0) as u64,
                last_used_at_ms: row.get(10)?,
                pinned: row.get::<_, i64>(11)? != 0,
            };
            if !matcher.matches_fields(fields) {
                continue;
            }
            let rowid: i64 = row.get(0)?;
            let rank = (
                Reverse(matcher.score_fields(fields)),
                Reverse(fields.pinned),
                Reverse(fields.last_used_at_ms),
                Reverse(rowid),
            );
            if best.len() == limit
                && let Some(worst) = best.last_entry()
            {
                if rank >= *worst.key() {
                    continue;
                }
                worst.remove();
            }
            best.insert(rank, rowid);
        }
        drop(rows);
        drop(stmt);

        // Phase 2: fetch full row payloads only for the winning `<= limit` rows.
        let mut fetch = self.conn.prepare(&format!(
            "SELECT {HISTORY_COLUMNS} FROM history_items WHERE rowid = ?1"
        ))?;
        let mut results = Vec::with_capacity(best.len());
        for rowid in best.into_values() {
            if let Some(item) = fetch.query_row([rowid], row_to_history_item).optional()? {
                results.push(item);
            }
        }
        Ok(results)
    }

    pub fn toggle_pin(&self, id: Ulid) -> Result<Option<bool>> {
        self.with_immediate_tx(|| {
            let Some(item) = self.get_history_item(id)? else {
                return Ok(None);
            };
            let new_pinned = !item.pinned;
            let now = now_ms();
            self.conn.execute(
                "UPDATE history_items SET pinned = ?1, updated_at_ms = ?2 WHERE id = ?3",
                params![if new_pinned { 1i64 } else { 0i64 }, now, id.to_string()],
            )?;
            self.append_local_sync_event(kopipe_core::SyncPayload::HistoryPin {
                id,
                pinned: new_pinned,
                updated_at_ms: now,
            })?;
            Ok(Some(new_pinned))
        })
    }

    pub fn mark_used(&self, id: Ulid) -> Result<Option<HistoryItem>> {
        self.with_immediate_tx(|| {
            let Some(mut item) = self.get_history_item(id)? else {
                return Ok(None);
            };
            let now = now_ms();
            item.use_count += 1;
            item.last_used_at_ms = now;
            item.updated_at_ms = now;
            self.conn.execute(
                "UPDATE history_items SET use_count = ?1, last_used_at_ms = ?2, updated_at_ms = ?3 WHERE id = ?4",
                params![item.use_count as i64, now, now, id.to_string()],
            )?;
            Ok(Some(item))
        })
    }

    pub fn list_trashed_history(&self, limit: usize) -> Result<Vec<HistoryItem>> {
        let limit = if limit == 0 { 200 } else { limit };
        history_search::read_trash(&self.conn, limit as i64, || false)
    }

    pub fn restore_history_item(&self, id: Ulid) -> Result<bool> {
        self.with_immediate_tx(|| {
            let now = now_ms();
            let affected = self.conn.execute(
                "UPDATE history_items SET deleted_at_ms = NULL, updated_at_ms = ?1, last_used_at_ms = ?1
                 WHERE id = ?2 AND deleted_at_ms IS NOT NULL",
                params![now, id.to_string()],
            )?;
            if affected > 0 {
                self.append_local_sync_event(kopipe_core::SyncPayload::HistoryRestore {
                    id,
                    updated_at_ms: now,
                })?;
            }
            Ok(affected > 0)
        })
    }

    pub fn purge_history_item(&self, id: Ulid) -> Result<bool> {
        let removed = self.with_immediate_tx(|| {
            let affected = self.conn.execute(
                "DELETE FROM history_items WHERE id = ?1 AND deleted_at_ms IS NOT NULL",
                params![id.to_string()],
            )?;
            if affected == 0 {
                return Ok(false);
            }

            self.clear_sync_records()?;
            self.purge_history_sync_events(id)?;
            Ok(true)
        })?;
        if removed {
            self.checkpoint_deletion();
            let _ = self.gc_blobs();
        }
        Ok(removed)
    }

    pub fn soft_delete(&self, id: Ulid) -> Result<bool> {
        self.with_immediate_tx(|| {
            let now = now_ms();
            let affected = self.conn.execute(
                "UPDATE history_items SET deleted_at_ms = ?1, updated_at_ms = ?1 WHERE id = ?2 AND deleted_at_ms IS NULL",
                params![now, id.to_string()],
            )?;
            if affected > 0 {
                self.append_local_sync_event(kopipe_core::SyncPayload::HistoryDelete {
                    id,
                    deleted_at_ms: now,
                })?;
                Ok(true)
            } else {
                Ok(false)
            }
        })
    }

    pub fn update_history_text(&self, id: Ulid, new_text: String) -> Result<Option<HistoryItem>> {
        self.update_history_text_if_current(id, new_text, None)
    }

    pub fn update_history_text_if_current(
        &self,
        id: Ulid,
        new_text: String,
        expected_hash: Option<&str>,
    ) -> Result<Option<HistoryItem>> {
        self.with_immediate_tx(|| {
            let Some(mut item) = self.get_history_item(id)? else {
                return Ok(None);
            };
            if expected_hash.is_some_and(|hash| hash != item.content_hash) {
                return Ok(None);
            }
            let now = now_ms();
            let new_hash = kopipe_core::history_text_hash(&new_text);
            item.kind = classify_text(&new_text);
            item.byte_size = new_text.len() as u64;
            item.text_content = Some(new_text);
            item.content_hash = new_hash;
            item.updated_at_ms = now;
            item.last_used_at_ms = now;
            item.link = None;

            self.conn.execute(
                r#"
                UPDATE history_items
                SET kind = ?1, text_content = ?2, byte_size = ?3, content_hash = ?4,
                    updated_at_ms = ?5, last_used_at_ms = ?6,
                    link_title = NULL, link_description = NULL, link_image = NULL
                WHERE id = ?7
                "#,
                params![
                    item.kind.as_str(),
                    item.text_content,
                    item.byte_size as i64,
                    item.content_hash,
                    item.updated_at_ms,
                    item.last_used_at_ms,
                    id.to_string(),
                ],
            )?;
            self.append_local_sync_event(kopipe_core::SyncPayload::HistoryUpsert {
                item: Box::new((&item).into()),
            })?;
            Ok(Some(item))
        })
    }

    fn migrate_snippet_images(&self) -> Result<()> {
        let has_col: bool = self
            .conn
            .prepare("PRAGMA table_info(snippets)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .filter_map(|r| r.ok())
            .any(|name| name == "image_blob_hash");
        if !has_col {
            self.conn
                .execute_batch("ALTER TABLE snippets ADD COLUMN image_blob_hash TEXT;")?;
        }
        Ok(())
    }

    pub fn upsert_snippet(
        &self,
        id: Option<Ulid>,
        folder_name: Option<&str>,
        title: String,
        body: String,
        shortcut_keyword: Option<String>,
    ) -> Result<Snippet> {
        self.upsert_snippet_with_image(id, folder_name, title, body, shortcut_keyword, None)
    }

    pub fn upsert_snippet_with_image(
        &self,
        id: Option<Ulid>,
        folder_name: Option<&str>,
        title: String,
        body: String,
        shortcut_keyword: Option<String>,
        image_blob_hash: Option<String>,
    ) -> Result<Snippet> {
        self.with_immediate_tx(|| {
            let folder_id = match folder_name {
                Some(name) if !name.trim().is_empty() => {
                    Some(self.ensure_snippet_folder(name)?.id)
                }
                _ => None,
            };
            let now = now_ms();
            let id = match id {
                Some(id) => id,
                None => Ulid::new(),
            };
            let use_count = self.conn.query_row(
                r#"
                INSERT INTO snippets (id, folder_id, title, body, shortcut_keyword, image_blob_hash, use_count, updated_at_ms, deleted_at_ms)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, NULL)
                ON CONFLICT(id) DO UPDATE SET
                    folder_id = excluded.folder_id,
                    title = excluded.title,
                    body = excluded.body,
                    shortcut_keyword = excluded.shortcut_keyword,
                    image_blob_hash = excluded.image_blob_hash,
                    updated_at_ms = excluded.updated_at_ms,
                    deleted_at_ms = NULL
                RETURNING use_count
                "#,
                params![
                    id.to_string(),
                    folder_id.map(|f| f.to_string()),
                    title,
                    body,
                    shortcut_keyword,
                    image_blob_hash,
                    now
                ],
                |row| row.get(0),
            )?;
            let saved = Snippet {
                id,
                folder_id,
                title,
                body,
                shortcut_keyword,
                image_blob_hash,
                use_count,
                updated_at_ms: now,
                deleted_at_ms: None,
            };
            self.append_local_sync_event(kopipe_core::SyncPayload::SnippetUpsert {
                snippet: saved.clone(),
            })?;
            Ok(saved)
        })
    }

    pub fn list_snippets(&self, query: &str) -> Result<SnippetBundle> {
        self.list_snippets_with_romaji(query, true)
    }

    pub fn list_snippets_with_romaji(
        &self,
        query: &str,
        romaji_search: bool,
    ) -> Result<SnippetBundle> {
        let folders = self.list_snippet_folders()?;
        let folder_names: std::collections::HashMap<Ulid, &str> =
            folders.iter().map(|f| (f.id, f.name.as_str())).collect();

        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, folder_id, title, body, shortcut_keyword, image_blob_hash, use_count, updated_at_ms, deleted_at_ms
            FROM snippets
            WHERE deleted_at_ms IS NULL
            ORDER BY use_count DESC, updated_at_ms DESC
            "#,
        )?;
        let rows = stmt.query_map([], row_to_snippet)?;
        let mut snippets = Vec::new();
        for row in rows {
            let mut snippet = row?;
            snippet.folder_id = snippet.folder_id.filter(|id| folder_names.contains_key(id));
            snippets.push(snippet);
        }

        let matcher = KopipeMatcher::with_romaji(query, romaji_search);
        if !matcher.is_empty() {
            snippets.retain(|s| {
                let folder = s.folder_id.and_then(|id| folder_names.get(&id).copied());
                matches_snippet(&matcher, s, folder)
            });
        }

        Ok(SnippetBundle { folders, snippets })
    }

    pub fn delete_snippet(&self, id: Ulid) -> Result<bool> {
        let removed = self.with_immediate_tx(|| {
            let affected = self.conn.execute(
                "DELETE FROM snippets WHERE id = ?1 AND deleted_at_ms IS NULL",
                [id.to_string()],
            )?;
            if affected == 0 {
                return Ok(false);
            }
            self.clear_sync_records()?;
            self.append_local_sync_event(kopipe_core::SyncPayload::SnippetDelete {
                id,
                deleted_at_ms: now_ms(),
            })?;
            Ok(true)
        })?;
        if removed {
            self.checkpoint_deletion();
        }
        Ok(removed)
    }

    pub fn mark_snippet_used(&self, id: Ulid) -> Result<bool> {
        let now = now_ms();
        let affected = self.conn.execute(
            "UPDATE snippets SET use_count = use_count + 1, updated_at_ms = ?1 WHERE id = ?2 AND deleted_at_ms IS NULL",
            params![now, id.to_string()],
        )?;
        Ok(affected > 0)
    }

    pub fn import_snippets(&self, items: &[SnippetImportItem]) -> Result<usize> {
        let mut count = 0usize;
        for item in items {
            self.upsert_snippet(
                None,
                Some(&item.folder),
                item.title.clone(),
                item.body.clone(),
                item.shortcut_keyword.clone(),
            )?;
            count += 1;
        }
        Ok(count)
    }

    pub fn clear_unpinned(&self) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE history_items SET deleted_at_ms = ?1, updated_at_ms = ?1
             WHERE deleted_at_ms IS NULL AND pinned = 0 AND paste_later = 0",
            [now_ms()],
        )?)
    }

    pub fn enforce_retention(&self, max_items: usize, retention_days: u64) -> Result<usize> {
        let now = now_ms();
        let age = retention_days.saturating_mul(86_400_000);
        let cutoff = now.saturating_sub(i64::try_from(age).unwrap_or(i64::MAX));
        let expired = self.conn.execute(
            "UPDATE history_items SET deleted_at_ms = ?1, updated_at_ms = ?1
             WHERE deleted_at_ms IS NULL AND pinned = 0 AND paste_later = 0 AND last_used_at_ms < ?2",
            [now, cutoff],
        )?;
        let overflow = self.conn.execute(
            "UPDATE history_items SET deleted_at_ms = ?1, updated_at_ms = ?1
             WHERE rowid IN (SELECT rowid FROM history_items
                          WHERE deleted_at_ms IS NULL AND pinned = 0 AND paste_later = 0
                          ORDER BY last_used_at_ms DESC, rowid DESC LIMIT -1 OFFSET ?2)",
            [now, i64::try_from(max_items).unwrap_or(i64::MAX)],
        )?;
        self.blobs.sweep_outboxes()?;
        Ok(expired + overflow)
    }

    pub fn gc_blobs(&self) -> Result<usize> {
        let mut stmt = self.conn.prepare(
            "SELECT blob_hash FROM history_items WHERE blob_hash IS NOT NULL
             UNION SELECT link_image FROM history_items WHERE link_image IS NOT NULL
             UNION SELECT image_blob_hash FROM snippets WHERE image_blob_hash IS NOT NULL",
        )?;
        let hashes: HashSet<String> = stmt
            .query_map([], |row| row.get(0))?
            .collect::<std::result::Result<_, _>>()?;
        self.blobs.gc_unreferenced(&hashes)
    }

    pub fn history_count(&self) -> Result<u64> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM history_items WHERE deleted_at_ms IS NULL",
            [],
            |row| row.get(0),
        )?;
        Ok(count as u64)
    }

    pub fn sync_record_count(&self) -> Result<u64> {
        let count: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM sync_records", [], |row| row.get(0))?;
        Ok(count as u64)
    }

    pub fn stats(&self) -> Result<StatsSummary> {
        let total_items = self.history_count()?;
        let pinned_items: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM history_items WHERE deleted_at_ms IS NULL AND pinned = 1",
            [],
            |row| row.get(0),
        )?;
        let total_blob_bytes: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(byte_size), 0) FROM history_items WHERE deleted_at_ms IS NULL",
            [],
            |row| row.get(0),
        )?;
        let sync_record_count = self.sync_record_count()?;

        let mut stmt = self.conn.prepare(
            r#"
            SELECT COALESCE(source_app, 'unknown') AS app, COUNT(*) AS cnt
            FROM history_items
            WHERE deleted_at_ms IS NULL
            GROUP BY app
            ORDER BY cnt DESC
            LIMIT 8
            "#,
        )?;
        let top_apps: Vec<(String, u64)> = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as u64))
            })?
            .collect::<std::result::Result<_, _>>()?;

        Ok(StatsSummary {
            total_items,
            pinned_items: pinned_items as u64,
            total_blob_bytes: total_blob_bytes as u64,
            sync_record_count,
            top_apps,
        })
    }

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
        let key = self.vault()?;
        let content_hash = kopipe_core::history_text_hash(&value);
        let masked_preview = mask_secret(&value);
        let expires_at_ms = if ttl_hours == 0 {
            None
        } else {
            let ttl = i64::try_from(ttl_hours)?.checked_mul(3_600_000);
            Some(ttl.and_then(|ms| now.checked_add(ms)).context("Secret expiry is out of range")?)
        };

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

    fn find_active_by_content_hash(&self, hash: &str, paste_later: bool) -> Result<Option<HistoryItem>> {
        self.conn
            .prepare_cached(&format!(r#"
                SELECT {HISTORY_COLUMNS}
                FROM history_items
                WHERE content_hash = ?1 AND deleted_at_ms IS NULL AND paste_later = ?2
                LIMIT 1
                "#))?
            .query_row(
                params![hash, paste_later],
                row_to_history_item,
            )
            .optional()
            .map_err(Into::into)
    }
}

fn ulid_at(row: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Ulid> {
    row.get_ref(idx)?.as_str()?.parse().map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(
            idx,
            rusqlite::types::Type::Text,
            Box::new(err),
        )
    })
}

fn history_fields<'a>(row: &'a rusqlite::Row<'_>) -> rusqlite::Result<HistoryFields<'a>> {
    Ok(HistoryFields {
        hostname: row.get_ref(2)?.as_str()?,
        source_app: row.get_ref(3)?.as_str_or_null()?,
        source_title: row.get_ref(4)?.as_str_or_null()?,
        kind: ContentKind::parse(row.get_ref(5)?.as_str()?),
        text_content: row.get_ref(7)?.as_str_or_null()?,
        link_title: row.get_ref(20)?.as_str_or_null()?,
        link_description: row.get_ref(21)?.as_str_or_null()?,
        pinned: row.get(13)?,
        use_count: row.get::<_, i64>(14)? as u64,
        last_used_at_ms: row.get(16)?,
    })
}

fn row_to_history_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryItem> {
    read_history_item(row, ulid_at(row, 0)?, history_fields(row)?)
}

fn parse_mime_types(mime_json: &str) -> Vec<String> {
    match mime_json {
        "[\"text/plain;charset=utf-8\"]" => vec!["text/plain;charset=utf-8".to_string()],
        "[\"text/plain\"]" => vec!["text/plain".to_string()],
        "[\"image/png\"]" => vec!["image/png".to_string()],
        "[]" => Vec::new(),
        other => serde_json::from_str(other).unwrap_or_default(),
    }
}

fn read_history_item(
    row: &rusqlite::Row<'_>,
    id: Ulid,
    fields: HistoryFields<'_>,
) -> rusqlite::Result<HistoryItem> {
    let mime_json = row.get_ref(6)?.as_str()?;
    Ok(HistoryItem {
        id,
        paste_later: row.get(19)?,
        host_id: row.get(1)?,
        hostname: fields.hostname.to_owned(),
        source_app: fields.source_app.map(str::to_owned),
        source_title: fields.source_title.map(str::to_owned),
        kind: fields.kind,
        mime_types: parse_mime_types(mime_json),
        text_content: fields.text_content.map(str::to_owned),
        blob_hash: row.get(8)?,
        byte_size: row.get::<_, i64>(9)? as u64,
        image_width: row.get::<_, Option<i64>>(10)?.map(|v| v as u32),
        image_height: row.get::<_, Option<i64>>(11)?.map(|v| v as u32),
        content_hash: row.get(12)?,
        pinned: fields.pinned,
        use_count: fields.use_count,
        created_at_ms: row.get(15)?,
        last_used_at_ms: fields.last_used_at_ms,
        updated_at_ms: row.get(17)?,
        deleted_at_ms: row.get(18)?,
        link: enrichment::read_link(row)?,
    })
}

fn row_to_snippet_folder(row: &rusqlite::Row<'_>) -> rusqlite::Result<SnippetFolder> {
    let id = ulid_at(row, 0)?;
    Ok(SnippetFolder {
        id,
        name: row.get(1)?,
        sort_order: row.get::<_, i64>(2)? as i32,
        updated_at_ms: row.get(3)?,
        deleted_at_ms: row.get(4)?,
    })
}

fn row_to_snippet(row: &rusqlite::Row<'_>) -> rusqlite::Result<Snippet> {
    let id = ulid_at(row, 0)?;
    let folder_id = row.get_ref(1)?.as_str_or_null()?.map(|_| ulid_at(row, 1)).transpose()?;
    Ok(Snippet {
        id,
        folder_id,
        title: row.get(2)?,
        body: row.get(3)?,
        shortcut_keyword: row.get(4)?,
        image_blob_hash: row.get(5)?,
        use_count: row.get::<_, i64>(6)? as u64,
        updated_at_ms: row.get(7)?,
        deleted_at_ms: row.get(8)?,
    })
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

fn load_or_create_host_id(path: &PathBuf) -> Result<String> {
    if path.exists() {
        let raw = fs::read_to_string(path).context("read host_id")?;
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    let id = Ulid::new().to_string();
    fs::write(path, &id)?;
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(id)
}

fn detect_hostname() -> String {
    #[cfg(unix)]
    if let Ok(raw) = fs::read_to_string("/etc/hostname") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    for key in ["HOSTNAME", "COMPUTERNAME"] {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    "localhost".to_string()
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    mod deletion;
    mod enrichment;
    mod folders;
    mod vault;
    mod history_queries;
    use super::*;
    use kopipe_core::{ClipboardPayload, WindowContext, classify_text};

    fn make_text_entry(text: &str, app: &str) -> NewHistoryEntry {
        let payload = ClipboardPayload::text(text);
        NewHistoryEntry {
            source: Some(WindowContext {
                address: None,
                app_class: app.to_string(),
                title: "test window".to_string(),
            }),
            kind: classify_text(text),
            mime_types: vec!["text/plain;charset=utf-8".to_string()],
            text_content: Some(text.to_string()),
            blob_bytes: None,
            image_width: None,
            image_height: None,
            content_hash: payload.content_hash(),
            byte_size: text.len() as u64,
        }
    }

    #[test]
    fn records_deduplicates_and_searches_with_romaji() {
        let store = Store::open_in_memory().expect("open store");

        let item1 = store
            .record_history(make_text_entry("日本語の検索テスト", "ghostty"))
            .expect("insert 1");
        let item2 = store
            .record_history(make_text_entry("https://atuin.sh/", "firefox"))
            .expect("insert 2");
        // Duplicate copy of item1 should reuse the same ID rather than creating a second row.
        let item1_dup = store
            .record_history(make_text_entry("日本語の検索テスト", "Alacritty"))
            .expect("insert dup");

        assert_eq!(item1.id, item1_dup.id);
        assert_eq!(store.history_count().unwrap(), 2);

        // Romaji query "kensaku" and yomigana query "けんさく" match Kanji "検索"
        for query in ["kensaku", "けんさく"] {
            let hits = store
                .search_history(&HistoryQuery {
                    query: query.to_string(),
                    ..Default::default()
                })
                .expect("romaji/yomigana search");
            assert_eq!(hits.len(), 1, "expected '{query}' to match item1");
            assert_eq!(hits[0].id, item1.id);
        }

        // Pin item2 and verify pinned filter
        assert_eq!(store.toggle_pin(item2.id).unwrap(), Some(true));
        let pinned = store
            .search_history(&HistoryQuery {
                pinned_only: true,
                ..Default::default()
            })
            .expect("pinned search");
        assert_eq!(pinned.len(), 1);
        assert_eq!(pinned[0].id, item2.id);

        // Retention max_items=0 keeps pinned item2 and prunes unpinned item1
        let pruned = store.enforce_retention(0, 30).expect("retention");
        assert_eq!(pruned, 1);
        assert_eq!(store.history_count().unwrap(), 1);
        assert!(store.get_history_item(item2.id).unwrap().is_some());
        assert!(store.get_history_item(item1.id).unwrap().is_none());
    }

    #[test]
    fn retention_and_clear_trash_the_oldest_clips_but_never_pins() -> Result<()> {
        let store = Store::open_in_memory()?;
        let mut ids = Vec::new();
        for i in 1..=6 {
            let id = store.record_history(make_text_entry(&format!("clip {i}"), "app"))?.id;
            // Clips 1 and 2 are past the age limit, the rest differ by a few ms.
            let used = if i <= 2 { i } else { now_ms() + i };
            store.conn.execute(
                "UPDATE history_items SET last_used_at_ms = ?1 WHERE id = ?2",
                params![used, id.to_string()],
            )?;
            ids.push(id);
        }
        store.toggle_pin(ids[0])?;
        store.toggle_pin(ids[2])?;
        let active = || -> Result<Vec<Ulid>> {
            let items = store.search_history(&HistoryQuery::default())?;
            Ok(items.into_iter().map(|item| item.id).collect())
        };
        // Clip 2 is too old and clip 4 exceeds the count.
        assert_eq!(store.enforce_retention(2, 30)?, 2);
        assert_eq!(active()?, [ids[2], ids[0], ids[5], ids[4]]);
        assert_eq!(store.enforce_retention(2, 30)?, 0);
        assert_eq!(store.clear_unpinned()?, 2);
        assert_eq!(active()?, [ids[2], ids[0]]);
        assert_eq!(store.list_trashed_history(10)?.len(), 4);
        Ok(())
    }

    #[test]
    fn manages_snippets_inline_edit_and_romaji_snippet_search() {
        let store = Store::open_in_memory().expect("open store");

        let item = store
            .record_history(make_text_entry("original text", "ghostty"))
            .expect("insert");
        let updated = store
            .update_history_text(item.id, "https://kopipe.dev".to_string())
            .expect("edit")
            .expect("exists");
        assert_eq!(updated.kind, ContentKind::Url);
        assert_eq!(updated.text_content.as_deref(), Some("https://kopipe.dev"));

        let s = store
            .upsert_snippet(
                None,
                Some("Work"),
                "お礼メール定型文".to_string(),
                "お疲れ様です、{{name}}です。".to_string(),
                Some("orei".to_string()),
            )
            .expect("upsert snippet");
        let bundle = store.list_snippets("orei").expect("search snippet");
        assert_eq!(bundle.folders.len(), 1);
        assert_eq!(bundle.snippets.len(), 1);
        assert_eq!(bundle.snippets[0].id, s.id);

        assert!(store.delete_snippet(s.id).expect("delete snippet"));
        assert_eq!(store.list_snippets("").expect("list after delete").snippets.len(), 0);
    }

    #[test]
    fn image_snippet_survives_blob_gc_after_history_purge() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("kopipe-img-snip-{}", Ulid::new()));
        let store = Store::open_in_dir(&dir)?;
        let bytes = b"\x89PNG\r\n\x1a\nfake-png-payload".to_vec();
        let hash = store.blobs().put(&bytes)?;
        let saved = store.upsert_snippet_with_image(
            None,
            Some("Brand"),
            "Company Logo".into(),
            String::new(),
            None,
            Some(hash.clone()),
        )?;
        assert!(saved.is_image());
        assert_eq!(saved.image_blob_hash.as_deref(), Some(hash.as_str()));

        let listed = store.list_snippets("logo")?;
        assert_eq!(listed.snippets.len(), 1);
        assert_eq!(listed.snippets[0].image_blob_hash.as_deref(), Some(hash.as_str()));

        assert_eq!(store.gc_blobs()?, 0);
        assert_eq!(store.blobs().get(&hash)?.as_deref(), Some(bytes.as_slice()));

        assert!(store.delete_snippet(saved.id)?);
        assert_eq!(store.gc_blobs()?, 1);
        assert!(store.blobs().get(&hash)?.is_none());
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn vault_hash_lookup_survives_reopen_and_observes_expiry_without_purging() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("kopipe-vault-{}", Ulid::new()));
        let store = Store::open_in_dir(&dir)?;
        let value = "winter orchard";
        let hash = kopipe_core::history_text_hash(value);
        let saved = store.record_secret("note".into(), "manual".into(), value.into(), None, 0)?;
        drop(store);

        let store = Store::open_in_dir(&dir)?;
        assert!(store.has_active_secret_hash(&hash, false)?);
        store
            .conn
            .execute("UPDATE secrets SET expires_at_ms = 1", [])?;
        assert!(!store.has_active_secret_hash(&hash, true)?);
        store.conn.execute("UPDATE secrets SET pinned = 1", [])?;
        assert!(store.has_active_secret_hash(&hash, false)?);
        store
            .conn
            .execute("UPDATE secrets SET deleted_at_ms = 1", [])?;
        assert!(!store.has_active_secret_hash(&hash, true)?);
        assert!(store.get_secret_item(saved.id)?.is_none());
        drop(store);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn stores_secrets_separately_with_audit_logs() {
        let store = Store::open_in_memory().expect("open in-memory store");
        let summary = store
            .record_secret(
                "OpenAI Key".to_string(),
                "openai_key".to_string(),
                "sk-proj-1234567890abcdefghijklmnopqrstuvwxyz".to_string(),
                Some("ghostty".to_string()),
                24,
            )
            .expect("record secret");
        assert!(summary.masked_preview.starts_with("sk-proj-"));
        assert!(!summary.masked_preview.contains("1234567890"));

        let list = store.list_secrets("openai").expect("list secrets");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, summary.id);

        let full = store
            .get_secret_item(summary.id)
            .expect("get secret")
            .expect("exists");
        assert_eq!(
            full.secret_value,
            "sk-proj-1234567890abcdefghijklmnopqrstuvwxyz"
        );

        store
            .record_secret_audit(
                summary.id,
                summary.label.clone(),
                "claude-code".to_string(),
                "approved_once".to_string(),
            )
            .expect("audit");
        let audits = store.list_secret_audits(10).expect("list audits");
        assert_eq!(audits.len(), 1);
        assert_eq!(audits[0].decision, "approved_once");

        assert!(store.delete_secret(summary.id).expect("delete secret"));
        assert!(store.list_secrets("").expect("after delete").is_empty());
    }

    #[test]
    fn secret_search_reaches_values_older_than_the_newest_two_hundred() -> Result<()> {
        let store = Store::open_in_memory()?;
        let oldest = store.record_secret("oldest".into(), "manual".into(), "v".into(), None, 0)?;
        store.conn.execute("UPDATE secrets SET created_at_ms = 1", [])?;
        for i in 0..200 {
            store.record_secret("newer".into(), "manual".into(), format!("v{i}"), None, 0)?;
        }
        assert_eq!(store.list_secrets("oldest")?, [SecretSummary { created_at_ms: 1, ..oldest }]);
        Ok(())
    }

    #[test]
    fn concurrent_connections_record_every_copy() {
        let tmp_dir = std::env::temp_dir().join(format!("kopipe-conc-test-{}", Ulid::new()));
        let _init = Store::open_in_dir(&tmp_dir).expect("init store");

        let dir1 = tmp_dir.clone();
        let dir2 = tmp_dir.clone();
        let t1 = std::thread::spawn(move || {
            let store = Store::open_in_dir(&dir1).expect("open 1");
            for i in 0..20 {
                store
                    .record_history(make_text_entry(&format!("worker1-{i}"), "app1"))
                    .expect("record 1");
            }
        });
        let t2 = std::thread::spawn(move || {
            let store = Store::open_in_dir(&dir2).expect("open 2");
            for i in 0..20 {
                store
                    .record_history(make_text_entry(&format!("worker2-{i}"), "app2"))
                    .expect("record 2");
            }
        });
        t1.join().expect("join 1");
        t2.join().expect("join 2");

        let verify = Store::open_in_dir(&tmp_dir).expect("verify");
        assert_eq!(verify.history_count().unwrap(), 40);
        let _ = fs::remove_dir_all(&tmp_dir);
    }
}
