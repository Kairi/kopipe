mod history_search;
pub use history_search::{load_trashed_history, search_active_history};
pub mod blob;
mod bundle;
mod deletion;
mod enrichment;
mod folders;
pub mod key_store;
mod secrets;
mod snippets;
mod sync;
pub mod pairing_crypto;
pub mod sync_crypto;
mod vault;

pub use blob::BlobStore;
pub use key_store::{
    KeyLocation, KeyPurpose, KeyStatus, KeyStoreError, KeyringBackend, MemoryKeyring, OsKeyring,
};
pub use sync::{PushBatch, RemoteShellCommand, SyncIngestResult, SyncPeerUpdate};
pub use sync_crypto::SyncCipher;
pub use vault::{VaultUnlockPlan, resolve_vault_key_bytes_unlocked};

use anyhow::{Context, Result};
use kopipe_core::{
    ClipboardPayload, ContentKind, HistoryFields, HistoryItem, HistoryQuery, KopipeMatcher,
    NewHistoryEntry, StatsSummary, VaultKeyStorage, classify_text,
};
use snippets::row_to_snippet_folder;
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
    link_title, link_description, link_image, html_content";

pub struct Store {
    vault_key: std::sync::Mutex<Option<std::sync::Arc<vault::VaultKey>>>,
    key_path: PathBuf,
    key_storage: std::sync::Mutex<Option<VaultKeyStorage>>,
    db_path: Option<PathBuf>,
    mem_search_cache: std::sync::Mutex<Option<std::sync::Arc<history_search::SearchSnapshot>>>,
    conn: Connection,
    blobs: BlobStore,
    relay_blobs_dir: PathBuf,
    host_id: String,
    hostname: String,
    ephemeral_dir: Option<PathBuf>,
}

impl Drop for Store {
    fn drop(&mut self) {
        if let Some(dir) = self.ephemeral_dir.take() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

impl Store {
    pub fn open_default() -> Result<Self> {
        // An invalid config.toml blocks Vault keys only. History must stay readable.
        let config = kopipe_core::KopipeConfig::load().ok();
        Self::open_default_with_policy(config.map(|c| c.privacy.vault_key_storage))
    }

    /// Open the default store with an explicitly loaded policy (`None` when config.toml failed to parse
    /// so the daemon can stay paused and reject Vault key creation/migration until config.toml is fixed).
    pub fn open_default_with_policy(policy: Option<VaultKeyStorage>) -> Result<Self> {
        let dir = kopipe_core::default_data_dir();
        Self::open_with_key(
            &dir,
            kopipe_core::default_config_path().with_file_name("vault.key"),
            policy,
        )
    }

    pub fn open_in_dir(dir: impl AsRef<Path>) -> Result<Self> {
        Self::open_with_key(
            dir.as_ref(),
            dir.as_ref().join("vault.key"),
            Some(VaultKeyStorage::File),
        )
    }

    pub fn open_in_dir_with_policy(
        dir: impl AsRef<Path>,
        key_storage: VaultKeyStorage,
    ) -> Result<Self> {
        Self::open_with_key(
            dir.as_ref(),
            dir.as_ref().join("vault.key"),
            Some(key_storage),
        )
    }

    fn open_with_key(
        dir: &Path,
        key_path: PathBuf,
        key_storage: Option<VaultKeyStorage>,
    ) -> Result<Self> {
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
        let relay_blobs_dir = dir.join("relay_blobs");
        let host_id = load_or_create_host_id(&dir.join("host_id"))?;
        let hostname = detect_hostname();

        let store = Self {
            conn,
            blobs,
            relay_blobs_dir,
            host_id,
            hostname,
            vault_key: std::sync::Mutex::new(None),
            key_path,
            key_storage: std::sync::Mutex::new(key_storage),
            db_path: Some(db_path),
            mem_search_cache: std::sync::Mutex::new(None),
            ephemeral_dir: None,
        };
        store.migrate()?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self> {
        let tmp_root = std::env::temp_dir().join(format!("kopipe-mem-{}", Ulid::new()));
        let conn = Connection::open_in_memory()?;
        let blobs = BlobStore::open(tmp_root.join("blobs"))?;
        let relay_blobs_dir = tmp_root.join("relay_blobs");
        let store = Self {
            conn,
            blobs,
            relay_blobs_dir,
            host_id: Ulid::new().to_string(),
            hostname: detect_hostname(),
            vault_key: std::sync::Mutex::new(Some(std::sync::Arc::new(vault::VaultKey::ephemeral()?))),
            key_path: PathBuf::new(),
            key_storage: std::sync::Mutex::new(Some(VaultKeyStorage::File)),
            db_path: None,
            mem_search_cache: std::sync::Mutex::new(None),
            ephemeral_dir: Some(tmp_root),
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

    pub fn data_dir(&self) -> Option<&Path> {
        self.db_path.as_deref().and_then(Path::parent)
    }

    pub fn key_storage(&self) -> Option<VaultKeyStorage> {
        *self.key_storage.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn vault_key_path(&self) -> &Path {
        &self.key_path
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
                html_content TEXT,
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
        self.migrate_html_content()?;
        self.migrate_enrichment()?;
        self.migrate_bundles()?;
        self.migrate_snippet_images()?;
        self.migrate_sync()?;
        self.clean_on_open()?;
        self.encrypt_legacy_values()?;
        self.rebuild_once();
        Ok(())
    }

    fn migrate_html_content(&self) -> Result<()> {
        let missing = || self.conn.query_row(
            "SELECT NOT EXISTS (SELECT 1 FROM pragma_table_info('history_items') WHERE name = 'html_content')",
            [], |row| row.get::<_, bool>(0),
        );
        if missing()? {
            self.with_immediate_tx(|| {
                // Another process may have upgraded the database while we waited.
                if missing()? {
                    self.conn.execute_batch("ALTER TABLE history_items ADD COLUMN html_content TEXT")?;
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    pub fn record_history(&self, entry: NewHistoryEntry) -> Result<HistoryItem> {
        self.record_history_with_patterns(entry, &[])
    }

    pub fn record_history_with_patterns(&self, mut entry: NewHistoryEntry, patterns: &[String]) -> Result<HistoryItem> {
        // Keep a safe plain copy even if its hidden attributes contain credentials.
        entry.html_content = entry.html_content.filter(|html| {
            html.len() <= kopipe_core::MAX_HTML_CONTENT_BYTES
                && !html.trim().is_empty()
                && !kopipe_core::contains_sensitive_html(html, patterns)
        });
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
                // Formatting can change without changing the plain-text hash.
                if entry.html_content.is_some() {
                    existing.html_content = entry.html_content;
                    existing.mime_types = entry.mime_types;
                }
                // The watcher reports the same text again after a restart. The user did not copy it.
                if let Some(src) = entry.source.filter(|_| !existing.written_by_program()) {
                    existing.source_app = Some(src.app_class);
                    existing.source_title = Some(src.title);
                }
                self.conn.prepare_cached(
                    r#"
                    UPDATE history_items
                    SET source_app = ?1, source_title = ?2, last_used_at_ms = ?3, updated_at_ms = ?4,
                        html_content = ?6, mime_types = ?7
                    WHERE id = ?5
                    "#,
                )?.execute(
                    params![
                        existing.source_app,
                        existing.source_title,
                        existing.last_used_at_ms,
                        existing.updated_at_ms,
                        existing.id.to_string(),
                        existing.html_content,
                        serde_json::to_string(&existing.mime_types)?,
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
                html_content: entry.html_content,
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
                    updated_at_ms, deleted_at_ms, paste_later, html_content
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                    ?8, ?9, ?10, ?11, ?12,
                    ?13, ?14, ?15, ?16, ?17,
                    ?18, NULL, ?19, ?20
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
                    item.html_content,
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
            sql.push_str(" ORDER BY pinned DESC, last_used_at_ms DESC, rowid DESC LIMIT ?");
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
            // The update time orders edits between machines. Using a clip is not an edit.
            self.conn.execute(
                "UPDATE history_items SET use_count = ?1, last_used_at_ms = ?2 WHERE id = ?3",
                params![item.use_count as i64, now, id.to_string()],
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
            self.retire_sync_item(id)?;
            self.append_local_sync_event(kopipe_core::SyncPayload::HistoryPurge {
                id,
                purged_at_ms: now_ms(),
            })?;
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
            item.html_content = None;
            item.content_hash = new_hash;
            item.updated_at_ms = now;
            item.last_used_at_ms = now;
            item.link = None;

            self.conn.execute(
                r#"
                UPDATE history_items
                SET kind = ?1, text_content = ?2, byte_size = ?3, content_hash = ?4,
                    updated_at_ms = ?5, last_used_at_ms = ?6,
                    link_title = NULL, link_description = NULL, link_image = NULL, html_content = NULL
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

    pub fn clear_unpinned(&self) -> Result<usize> {
        self.with_immediate_tx(|| {
            let now = now_ms();
            let ids = self
                .conn
                .prepare(
                    "UPDATE history_items SET deleted_at_ms = ?1, updated_at_ms = ?1
                     WHERE deleted_at_ms IS NULL AND pinned = 0 AND paste_later = 0 RETURNING id",
                )?
                .query_map([now], |row| ulid_at(row, 0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for &id in &ids {
                self.append_local_sync_event(kopipe_core::SyncPayload::HistoryDelete {
                    id,
                    deleted_at_ms: now,
                })?;
            }
            Ok(ids.len())
        })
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
        html_content: row.get(23)?,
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
    mod store_ops;

    fn make_text_entry(text: &str, app: &str) -> NewHistoryEntry {
        NewHistoryEntry::text(app, "window", text.to_string())
    }
}
