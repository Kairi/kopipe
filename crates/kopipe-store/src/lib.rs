mod history_search;
pub use history_search::{load_trashed_history, search_active_history};
pub mod blob;
mod bundle;
mod deletion;

pub use blob::BlobStore;

use anyhow::{Context, Result};
use kopipe_core::{
    ContentKind, HistoryItem, HistoryQuery, KopipeMatcher, NewHistoryEntry, SecretAuditRecord,
    SecretItem, SecretSummary, Snippet, SnippetBundle, SnippetFolder, SnippetImportItem,
    StatsSummary, SyncTag, classify_text, mask_secret, matches_snippet,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use ulid::Ulid;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
const SYNC_SCHEMA_VERSION: &str = "v1";

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum HistoryMutationRecord {
    Upsert { item: HistoryItem },
    SetPinned { id: Ulid, pinned: bool, updated_at_ms: i64 },
    MarkUsed { id: Ulid, use_count: u64, last_used_at_ms: i64 },
    Delete { id: Ulid, deleted_at_ms: i64 },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum SnippetMutationRecord {
    UpsertFolder { folder: SnippetFolder },
    UpsertSnippet { snippet: Snippet },
    DeleteSnippet { id: Ulid, deleted_at_ms: i64 },
}

pub struct Store {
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
        Self::open_in_dir(dir)
    }

    pub fn open_in_dir(dir: impl AsRef<Path>) -> Result<Self> {
        let dir = dir.as_ref();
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
            CREATE INDEX IF NOT EXISTS idx_history_content_hash
                ON history_items(content_hash, deleted_at_ms);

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
        self.migrate_bundles()?;
        self.clean_on_open()
    }

    pub fn record_history(&self, entry: NewHistoryEntry) -> Result<HistoryItem> {
        let blob_hash_pre = match entry.blob_bytes.as_deref() {
            Some(bytes) => Some(self.blobs.put(bytes)?),
            None => None,
        };

        self.with_immediate_tx(|| {
            let now = now_ms();

            // Deduplicate: if an active item with the exact same content_hash exists, bump it.
            if let Some(mut existing) = self.find_active_by_content_hash(&entry.content_hash)? {
                existing.last_used_at_ms = now;
                existing.updated_at_ms = now;
                if let Some(src) = entry.source {
                    existing.source_app = Some(src.app_class);
                    existing.source_title = Some(src.title);
                }
                self.conn.execute(
                    r#"
                    UPDATE history_items
                    SET source_app = ?1, source_title = ?2, last_used_at_ms = ?3, updated_at_ms = ?4
                    WHERE id = ?5
                    "#,
                    params![
                        existing.source_app,
                        existing.source_title,
                        existing.last_used_at_ms,
                        existing.updated_at_ms,
                        existing.id.to_string(),
                    ],
                )?;
                self.append_sync_record(
                    SyncTag::History,
                    now,
                    &HistoryMutationRecord::Upsert {
                        item: existing.clone(),
                    },
                )?;
                return Ok(existing);
            }

            let item = HistoryItem {
                id: Ulid::new(),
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
            };

            let mime_json = serde_json::to_string(&item.mime_types)?;
            self.conn.execute(
                r#"
                INSERT INTO history_items (
                    id, host_id, hostname, source_app, source_title, kind, mime_types,
                    text_content, blob_hash, byte_size, image_width, image_height,
                    content_hash, pinned, use_count, created_at_ms, last_used_at_ms,
                    updated_at_ms, deleted_at_ms
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                    ?8, ?9, ?10, ?11, ?12,
                    ?13, ?14, ?15, ?16, ?17,
                    ?18, NULL
                )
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
                ],
            )?;

            self.append_sync_record(
                SyncTag::History,
                now,
                &HistoryMutationRecord::Upsert { item: item.clone() },
            )?;

            Ok(item)
        })
    }

    pub fn get_history_item(&self, id: Ulid) -> Result<Option<HistoryItem>> {
        self.get_item_for_paste(id, false)
    }

    pub fn get_item_for_paste(&self, id: Ulid, from_trash: bool) -> Result<Option<HistoryItem>> {
        self.conn
            .query_row(
                r#"
                SELECT id, host_id, hostname, source_app, source_title, kind, mime_types,
                       text_content, blob_hash, byte_size, image_width, image_height,
                       content_hash, pinned, use_count, created_at_ms, last_used_at_ms,
                       updated_at_ms, deleted_at_ms
                FROM history_items
                WHERE id = ?1 AND (deleted_at_ms IS NOT NULL) = ?2
                "#,
                params![id.to_string(), from_trash],
                row_to_history_item,
            )
            .optional()
            .map_err(Into::into)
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

        let mut sql = String::from(
            r#"
            SELECT id, host_id, hostname, source_app, source_title, kind, mime_types,
                   text_content, blob_hash, byte_size, image_width, image_height,
                   content_hash, pinned, use_count, created_at_ms, last_used_at_ms,
                   updated_at_ms, deleted_at_ms
            FROM history_items
            WHERE deleted_at_ms IS NULL
            "#,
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
        sql.push_str(" ORDER BY pinned DESC, last_used_at_ms DESC");
        if matcher.is_empty() {
            sql.push_str(" LIMIT ?");
            bind_values.push(i64::try_from(limit).unwrap_or(i64::MAX).into());
        }

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(bind_values), row_to_history_item)?;
        if matcher.is_empty() {
            return Ok(rows.collect::<rusqlite::Result<_>>()?);
        }

        // Keep the best matches in rank order, using SQL order to break score ties.
        let mut best = BTreeMap::new();
        for (position, row) in rows.enumerate() {
            let item = row?;
            if !matcher.matches_item(&item) {
                continue;
            }
            let rank = (Reverse(matcher.score_item(&item)), position);
            if best.len() == limit
                && let Some(worst) = best.last_entry()
            {
                if rank >= *worst.key() {
                    continue;
                }
                worst.remove();
            }
            best.insert(rank, item);
        }
        Ok(best.into_values().collect())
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
            self.append_sync_record(
                SyncTag::History,
                now,
                &HistoryMutationRecord::SetPinned {
                    id,
                    pinned: new_pinned,
                    updated_at_ms: now,
                },
            )?;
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
            self.append_sync_record(
                SyncTag::History,
                now,
                &HistoryMutationRecord::MarkUsed {
                    id,
                    use_count: item.use_count,
                    last_used_at_ms: now,
                },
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

            // V1 stores each revision as a JSON BLOB. Replace upserts in place
            // so old readers can replay the same contiguous per-host indices.
            let tombstone = serde_json::to_vec(&HistoryMutationRecord::Delete {
                id,
                deleted_at_ms: now_ms(),
            })?;
            self.conn.execute(
                "UPDATE sync_records SET payload = ?2
                 WHERE tag = 'history' AND version = 'v1'
                   AND instr(payload, CAST(?1 AS BLOB)) > 0
                   AND CASE WHEN json_valid(CAST(payload AS TEXT))
                       THEN json_extract(CAST(payload AS TEXT), '$.op') = 'upsert'
                        AND json_extract(CAST(payload AS TEXT), '$.item.id') = ?1
                   END",
                params![id.to_string(), tombstone],
            )?;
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
                self.append_sync_record(
                    SyncTag::History,
                    now,
                    &HistoryMutationRecord::Delete {
                        id,
                        deleted_at_ms: now,
                    },
                )?;
                Ok(true)
            } else {
                Ok(false)
            }
        })
    }

    pub fn update_history_text(&self, id: Ulid, new_text: String) -> Result<Option<HistoryItem>> {
        self.with_immediate_tx(|| {
            let Some(mut item) = self.get_history_item(id)? else {
                return Ok(None);
            };
            let now = now_ms();
            let new_hash = blake3::hash(new_text.as_bytes()).to_hex().to_string();
            item.kind = classify_text(&new_text);
            item.byte_size = new_text.len() as u64;
            item.text_content = Some(new_text);
            item.content_hash = new_hash;
            item.updated_at_ms = now;
            item.last_used_at_ms = now;

            self.conn.execute(
                r#"
                UPDATE history_items
                SET kind = ?1, text_content = ?2, byte_size = ?3, content_hash = ?4,
                    updated_at_ms = ?5, last_used_at_ms = ?6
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
            self.append_sync_record(
                SyncTag::History,
                now,
                &HistoryMutationRecord::Upsert { item: item.clone() },
            )?;
            Ok(Some(item))
        })
    }

    pub fn ensure_snippet_folder(&self, name: &str) -> Result<SnippetFolder> {
        self.with_immediate_tx(|| self.ensure_snippet_folder_inner(name))
    }

    fn ensure_snippet_folder_inner(&self, name: &str) -> Result<SnippetFolder> {
        let trimmed = name.trim();
        let target_name = if trimmed.is_empty() { "General" } else { trimmed };
        if let Some(existing) = self
            .conn
            .query_row(
                r#"
                SELECT id, name, sort_order, updated_at_ms, deleted_at_ms
                FROM snippet_folders
                WHERE deleted_at_ms IS NULL AND LOWER(name) = LOWER(?1)
                LIMIT 1
                "#,
                params![target_name],
                row_to_snippet_folder,
            )
            .optional()?
        {
            return Ok(existing);
        }

        let now = now_ms();
        let next_order: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM snippet_folders WHERE deleted_at_ms IS NULL",
            [],
            |row| row.get(0),
        )?;
        let folder = SnippetFolder {
            id: Ulid::new(),
            name: target_name.to_string(),
            sort_order: next_order as i32,
            updated_at_ms: now,
            deleted_at_ms: None,
        };
        self.conn.execute(
            r#"
            INSERT INTO snippet_folders (id, name, sort_order, updated_at_ms, deleted_at_ms)
            VALUES (?1, ?2, ?3, ?4, NULL)
            "#,
            params![
                folder.id.to_string(),
                folder.name,
                folder.sort_order,
                folder.updated_at_ms,
            ],
        )?;
        self.append_sync_record(
            SyncTag::Folder,
            now,
            &SnippetMutationRecord::UpsertFolder {
                folder: folder.clone(),
            },
        )?;
        Ok(folder)
    }

    pub fn list_snippet_folders(&self) -> Result<Vec<SnippetFolder>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, name, sort_order, updated_at_ms, deleted_at_ms
            FROM snippet_folders
            WHERE deleted_at_ms IS NULL
            ORDER BY sort_order ASC, name ASC
            "#,
        )?;
        let rows = stmt.query_map([], row_to_snippet_folder)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn upsert_snippet(
        &self,
        id: Option<Ulid>,
        folder_name: Option<&str>,
        title: String,
        body: String,
        shortcut_keyword: Option<String>,
    ) -> Result<Snippet> {
        self.with_immediate_tx(|| {
            let folder_id = match folder_name {
                Some(name) if !name.trim().is_empty() => {
                    Some(self.ensure_snippet_folder_inner(name)?.id)
                }
                _ => None,
            };
            let now = now_ms();
            let snip_id = id.unwrap_or_else(Ulid::new);

            let existing_use_count: u64 = self
                .conn
                .query_row(
                    "SELECT use_count FROM snippets WHERE id = ?1",
                    params![snip_id.to_string()],
                    |row| row.get::<_, i64>(0),
                )
                .optional()?
                .unwrap_or(0) as u64;

            let snippet = Snippet {
                id: snip_id,
                folder_id,
                title,
                body,
                shortcut_keyword,
                use_count: existing_use_count,
                updated_at_ms: now,
                deleted_at_ms: None,
            };

            self.conn.execute(
                r#"
                INSERT INTO snippets (id, folder_id, title, body, shortcut_keyword, use_count, updated_at_ms, deleted_at_ms)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL)
                ON CONFLICT(id) DO UPDATE SET
                    folder_id = excluded.folder_id,
                    title = excluded.title,
                    body = excluded.body,
                    shortcut_keyword = excluded.shortcut_keyword,
                    updated_at_ms = excluded.updated_at_ms,
                    deleted_at_ms = NULL
                "#,
                params![
                    snippet.id.to_string(),
                    snippet.folder_id.map(|f| f.to_string()),
                    snippet.title,
                    snippet.body,
                    snippet.shortcut_keyword,
                    snippet.use_count as i64,
                    snippet.updated_at_ms,
                ],
            )?;
            self.append_sync_record(
                SyncTag::Snippet,
                now,
                &SnippetMutationRecord::UpsertSnippet {
                    snippet: snippet.clone(),
                },
            )?;
            Ok(snippet)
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
            SELECT id, folder_id, title, body, shortcut_keyword, use_count, updated_at_ms, deleted_at_ms
            FROM snippets
            WHERE deleted_at_ms IS NULL
            ORDER BY use_count DESC, updated_at_ms DESC
            "#,
        )?;
        let rows = stmt.query_map([], row_to_snippet)?;
        let mut snippets = Vec::new();
        for row in rows {
            snippets.push(row?);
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
            let now = now_ms();
            let affected = self.conn.execute(
                "UPDATE snippets SET deleted_at_ms = ?1 WHERE id = ?2 AND deleted_at_ms IS NULL",
                params![now, id.to_string()],
            )?;
            if affected == 0 {
                return Ok(false);
            }
            self.remove_deleted_snippets(Some(id))?;
            self.append_sync_record(
                SyncTag::Snippet,
                now,
                &SnippetMutationRecord::DeleteSnippet {
                    id,
                    deleted_at_ms: now,
                },
            )?;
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
        let mut stmt = self.conn.prepare(
            "SELECT id FROM history_items WHERE deleted_at_ms IS NULL AND pinned = 0",
        )?;
        let ids: Vec<String> = stmt
            .query_map([], |row| row.get(0))?
            .collect::<std::result::Result<_, _>>()?;
        let mut count = 0usize;
        for id_str in ids {
            if let Ok(id) = Ulid::from_string(&id_str)
                && self.soft_delete(id)?
            {
                count += 1;
            }
        }
        self.gc_blobs()?;
        Ok(count)
    }

    pub fn enforce_retention(&self, max_items: usize, retention_days: u64) -> Result<usize> {
        let now = now_ms();
        let cutoff = now - (retention_days as i64) * 24 * 60 * 60 * 1000;
        let mut removed = 0usize;

        // 1) Delete unpinned items older than retention cutoff.
        {
            let mut stmt = self.conn.prepare(
                "SELECT id FROM history_items WHERE deleted_at_ms IS NULL AND pinned = 0 AND last_used_at_ms < ?1",
            )?;
            let old_ids: Vec<String> = stmt
                .query_map(params![cutoff], |row| row.get(0))?
                .collect::<std::result::Result<_, _>>()?;
            for id_str in old_ids {
                if let Ok(id) = Ulid::from_string(&id_str)
                    && self.soft_delete(id)?
                {
                    removed += 1;
                }
            }
        }

        // 2) Delete oldest unpinned items beyond max_items.
        {
            let mut stmt = self.conn.prepare(
                r#"
                SELECT id FROM history_items
                WHERE deleted_at_ms IS NULL AND pinned = 0
                ORDER BY last_used_at_ms DESC
                LIMIT -1 OFFSET ?1
                "#,
            )?;
            let overflow_ids: Vec<String> = stmt
                .query_map(params![max_items as i64], |row| row.get(0))?
                .collect::<std::result::Result<_, _>>()?;
            for id_str in overflow_ids {
                if let Ok(id) = Ulid::from_string(&id_str)
                    && self.soft_delete(id)?
                {
                    removed += 1;
                }
            }
        }

        if removed > 0 {
            self.gc_blobs()?;
        }
        Ok(removed)
    }

    pub fn gc_blobs(&self) -> Result<usize> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT blob_hash FROM history_items WHERE blob_hash IS NOT NULL",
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
        let content_hash = kopipe_core::history_text_hash(&value);
        let masked_preview = mask_secret(&value);
        let expires_at_ms = if ttl_hours == 0 {
            None
        } else {
            Some(now + (ttl_hours as i64) * 60 * 60 * 1000)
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
                value,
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
            LIMIT 200
            "#,
        )?;
        let rows: Vec<SecretSummary> = stmt
            .query_map([], row_to_secret_summary)?
            .collect::<std::result::Result<_, _>>()?;
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Ok(rows);
        }
        Ok(rows
            .into_iter()
            .filter(|s| {
                s.label.to_lowercase().contains(&q)
                    || s.detector.to_lowercase().contains(&q)
                    || s.source_app
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&q)
            })
            .collect())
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
                row_to_secret_item,
            )
            .optional()
            .map_err(Into::into)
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

    pub fn set_image_ocr_text(&self, id: Ulid, ocr_text: &str) -> Result<bool> {
        let trimmed = ocr_text.trim();
        if trimmed.is_empty() {
            return Ok(false);
        }
        let now = now_ms();
        let updated = self.conn.execute(
            r#"
            UPDATE history_items
            SET text_content = ?1, updated_at_ms = ?2
            WHERE id = ?3 AND kind = 'image' AND deleted_at_ms IS NULL
            "#,
            params![trimmed, now, id.to_string()],
        )?;
        Ok(updated > 0)
    }

    fn find_active_by_content_hash(&self, hash: &str) -> Result<Option<HistoryItem>> {
        self.conn
            .query_row(
                r#"
                SELECT id, host_id, hostname, source_app, source_title, kind, mime_types,
                       text_content, blob_hash, byte_size, image_width, image_height,
                       content_hash, pinned, use_count, created_at_ms, last_used_at_ms,
                       updated_at_ms, deleted_at_ms
                FROM history_items
                WHERE content_hash = ?1 AND deleted_at_ms IS NULL
                LIMIT 1
                "#,
                params![hash],
                row_to_history_item,
            )
            .optional()
            .map_err(Into::into)
    }

    fn append_sync_record<T: Serialize>(
        &self,
        tag: SyncTag,
        timestamp_ms: i64,
        record: &T,
    ) -> Result<()> {
        let tag_str = serde_json::to_string(&tag)?.trim_matches('"').to_string();
        let next_idx: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(idx) + 1, 0) FROM sync_records WHERE host_id = ?1 AND tag = ?2",
            params![self.host_id, tag_str],
            |row| row.get(0),
        )?;
        let payload = serde_json::to_vec(record)?;
        self.conn.execute(
            r#"
            INSERT INTO sync_records (id, host_id, tag, idx, version, timestamp_ms, payload, synced_at_ms)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL)
            "#,
            params![
                Ulid::new().to_string(),
                self.host_id,
                tag_str,
                next_idx,
                SYNC_SCHEMA_VERSION,
                timestamp_ms,
                payload,
            ],
        )?;
        Ok(())
    }
}

fn row_to_history_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryItem> {
    let id_str: String = row.get(0)?;
    let id = Ulid::from_string(&id_str).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(err))
    })?;
    let kind_str: String = row.get(5)?;
    let mime_json: String = row.get(6)?;
    let mime_types: Vec<String> = serde_json::from_str(&mime_json).unwrap_or_default();

    Ok(HistoryItem {
        id,
        host_id: row.get(1)?,
        hostname: row.get(2)?,
        source_app: row.get(3)?,
        source_title: row.get(4)?,
        kind: ContentKind::parse(&kind_str),
        mime_types,
        text_content: row.get(7)?,
        blob_hash: row.get(8)?,
        byte_size: row.get::<_, i64>(9)? as u64,
        image_width: row.get::<_, Option<i64>>(10)?.map(|v| v as u32),
        image_height: row.get::<_, Option<i64>>(11)?.map(|v| v as u32),
        content_hash: row.get(12)?,
        pinned: row.get::<_, i64>(13)? != 0,
        use_count: row.get::<_, i64>(14)? as u64,
        created_at_ms: row.get(15)?,
        last_used_at_ms: row.get(16)?,
        updated_at_ms: row.get(17)?,
        deleted_at_ms: row.get(18)?,
    })
}

fn row_to_snippet_folder(row: &rusqlite::Row<'_>) -> rusqlite::Result<SnippetFolder> {
    let id_str: String = row.get(0)?;
    let id = Ulid::from_string(&id_str).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(err))
    })?;
    Ok(SnippetFolder {
        id,
        name: row.get(1)?,
        sort_order: row.get::<_, i64>(2)? as i32,
        updated_at_ms: row.get(3)?,
        deleted_at_ms: row.get(4)?,
    })
}

fn row_to_snippet(row: &rusqlite::Row<'_>) -> rusqlite::Result<Snippet> {
    let id_str: String = row.get(0)?;
    let id = Ulid::from_string(&id_str).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(err))
    })?;
    let folder_id_str: Option<String> = row.get(1)?;
    let folder_id = match folder_id_str {
        Some(raw) => Some(Ulid::from_string(&raw).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(
                1,
                rusqlite::types::Type::Text,
                Box::new(err),
            )
        })?),
        None => None,
    };
    Ok(Snippet {
        id,
        folder_id,
        title: row.get(2)?,
        body: row.get(3)?,
        shortcut_keyword: row.get(4)?,
        use_count: row.get::<_, i64>(5)? as u64,
        updated_at_ms: row.get(6)?,
        deleted_at_ms: row.get(7)?,
    })
}

fn row_to_secret_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<SecretSummary> {
    let id_str: String = row.get(0)?;
    let id = Ulid::from_string(&id_str).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(err))
    })?;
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
    let id_str: String = row.get(0)?;
    let id = Ulid::from_string(&id_str).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(err))
    })?;
    Ok(SecretItem {
        id,
        label: row.get(1)?,
        detector: row.get(2)?,
        masked_preview: row.get(3)?,
        secret_value: row.get(4)?,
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
    fn purge_scrubs_all_saved_versions_without_rewriting_other_entries() -> Result<()> {
        use kopipe_core::{BundleContent, BundleDraft, BundleEntry};

        let dir = std::env::temp_dir().join(format!("kopipe-purge-{}", Ulid::new()));
        let store = Store::open_in_dir(&dir)?;
        let original = "最初の本文";
        let edited = "edited version";
        let id = store
            .record_history(make_text_entry(original, "editor"))?
            .id;
        assert_eq!(
            store
                .record_history(make_text_entry(original, "browser"))?
                .id,
            id
        );
        store.update_history_text(id, edited.into())?;
        store.toggle_pin(id)?;
        store.mark_used(id)?;
        let other =
            store.record_history(make_text_entry(&format!("reference to {id}"), "editor"))?;
        store.upsert_snippet(None, None, "note".into(), format!("clip {id}"), None)?;
        let mut draft = BundleDraft::new("saved independently".into());
        draft.entries.push(BundleEntry {
            history_id: Some(id),
            content: BundleContent::Text {
                kind: ContentKind::Text,
                text: edited.into(),
            },
        });
        let saved = store.publish_bundle(&draft, 0)?;
        let share = saved.share_id.unwrap();
        let snapshot = store.get_shared_bundle(share)?.unwrap();

        assert!(!store.purge_history_item(id)?);
        assert!(store.soft_delete(id)?);
        drop(store);
        let store = Store::open_in_dir(&dir)?;
        type Record = (String, String, i64, Vec<u8>);
        let records = || -> Result<Vec<Record>> {
            let mut stmt = store
                .conn
                .prepare("SELECT id, tag, idx, payload FROM sync_records ORDER BY tag, idx")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        let before = records()?;
        assert!(store.purge_history_item(id)?);
        assert!(!store.purge_history_item(id)?);
        let after = records()?;
        assert_eq!(before.len(), after.len());
        let mut scrubbed = 0;
        for ((rid, tag, idx, payload), (new_rid, new_tag, new_idx, replacement)) in
            before.iter().zip(&after)
        {
            assert_eq!((rid, tag, idx), (new_rid, new_tag, new_idx));
            if tag == "history"
                && matches!(
                    serde_json::from_slice::<HistoryMutationRecord>(payload)?,
                    HistoryMutationRecord::Upsert { item } if item.id == id
                )
            {
                scrubbed += 1;
                assert!(matches!(
                    serde_json::from_slice::<HistoryMutationRecord>(replacement)?,
                    HistoryMutationRecord::Delete { id: deleted, .. } if deleted == id
                ));
            } else {
                assert_eq!(payload, replacement);
            }
        }
        assert_eq!(scrubbed, 3);
        assert!(store.list_trashed_history(10)?.is_empty());
        assert_eq!(store.get_history_item(other.id)?, Some(other));
        assert_eq!(store.open_bundle(saved.id)?, Some(saved));
        assert_eq!(store.get_shared_bundle(share)?, Some(snapshot));
        store.record_history(make_text_entry("next", "editor"))?;
        let indices = records()?
            .into_iter()
            .filter(|r| r.1 == "history")
            .map(|r| r.2)
            .collect::<Vec<_>>();
        assert_eq!(indices, (0..indices.len() as i64).collect::<Vec<_>>());
        drop(store);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn purge_accepts_old_v1_payloads_and_leaves_unrelated_invalid_records_alone() -> Result<()> {
        let store = Store::open_in_memory()?;
        let id = store
            .record_history(make_text_entry("old copy", "editor"))?
            .id;
        let old = format!(r#"{{"item":{{"text_content":"old body","id":"{id}"}},"op":"upsert"}}"#);
        let invalid = format!("damaged entry referencing {id}");
        for (idx, body) in [old, invalid.clone()].iter().enumerate() {
            store.conn.execute(
                "INSERT INTO sync_records(id, host_id, tag, idx, version, timestamp_ms, payload)
                 VALUES (?, 'legacy', 'history', ?, 'v1', 1000, ?)",
                params![Ulid::new().to_string(), idx, body.as_bytes()],
            )?;
        }
        store.soft_delete(id)?;
        assert!(store.purge_history_item(id)?);
        let mut stmt = store
            .conn
            .prepare("SELECT payload FROM sync_records WHERE host_id = 'legacy' ORDER BY idx")?;
        let rows: Vec<Vec<u8>> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        assert!(matches!(
            serde_json::from_slice::<HistoryMutationRecord>(&rows[0])?,
            HistoryMutationRecord::Delete { id: deleted, .. } if deleted == id
        ));
        assert_eq!(rows[1], invalid.as_bytes());
        Ok(())
    }

    #[test]
    fn purge_rolls_back_when_a_sync_record_cannot_be_scrubbed() -> Result<()> {
        let store = Store::open_in_memory()?;
        let item = store.record_history(make_text_entry("restorable", "editor"))?;
        store.soft_delete(item.id)?;
        store.conn.execute_batch(
            "CREATE TEMP TRIGGER fail_scrub BEFORE UPDATE OF payload ON sync_records
             BEGIN SELECT RAISE(ABORT, 'simulated write failure'); END;",
        )?;
        assert!(store.purge_history_item(item.id).is_err());
        assert!(store.restore_history_item(item.id)?);
        assert_eq!(
            store.get_history_item(item.id)?.unwrap().text_content,
            item.text_content
        );
        Ok(())
    }

    #[test]
    fn records_deduplicates_searches_with_romaji_and_logs_sync_records() {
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
        assert_eq!(store.sync_record_count().unwrap(), 3);

        // Romaji query "kensaku" matches Kanji "検索"
        let hits = store
            .search_history(&HistoryQuery {
                query: "kensaku".to_string(),
                ..Default::default()
            })
            .expect("romaji search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, item1.id);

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
    fn concurrent_connections_do_not_race_on_sync_records() {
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
        assert_eq!(verify.sync_record_count().unwrap(), 40);
        let _ = fs::remove_dir_all(&tmp_dir);
    }
}
