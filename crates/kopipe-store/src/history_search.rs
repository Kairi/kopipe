use super::{HISTORY_COLUMNS, Store, history_fields, read_history_item, row_to_history_item, ulid_at};
use anyhow::Result;
use kopipe_core::{HistoryItem, KopipeMatcher};
use rusqlite::{Connection, OpenFlags};
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

const MAX_CACHED_DATABASES: usize = 2;
const CANCEL_CHECK_STRIDE: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
struct SnapshotRevision {
    nonce: i64,
    rev: i64,
}

pub(super) struct SearchSnapshot {
    rev: SnapshotRevision,
    /// Active rows in canonical `(pinned DESC, last_used_at_ms DESC, rowid DESC)` order.
    items: Vec<HistoryItem>,
}

type CacheEntry = (PathBuf, Arc<SearchSnapshot>);

static SNAPSHOT_CACHE: OnceLock<Mutex<Vec<CacheEntry>>> = OnceLock::new();

fn snapshot_cache() -> &'static Mutex<Vec<CacheEntry>> {
    SNAPSHOT_CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

fn cache_key(db_path: &Path) -> PathBuf {
    std::fs::canonicalize(db_path).unwrap_or_else(|_| db_path.to_path_buf())
}

fn read_snapshot_revision(conn: &Connection) -> Option<SnapshotRevision> {
    conn.query_row(
        "SELECT
            (SELECT val FROM history_meta WHERE key = 'db_nonce'),
            (SELECT val FROM history_meta WHERE key = 'history_rev')",
        [],
        |row| Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, Option<i64>>(1)?)),
    )
    .ok()
    .and_then(|(nonce, rev)| Some(SnapshotRevision { nonce: nonce?, rev: rev? }))
}

fn load_snapshot(
    conn: &Connection,
    cancelled: &impl Fn() -> bool,
) -> Result<Option<Arc<SearchSnapshot>>> {
    conn.execute_batch("BEGIN")?;
    let loaded = (|| -> Result<Option<Arc<SearchSnapshot>>> {
        let Some(rev) = read_snapshot_revision(conn) else {
            return Ok(None);
        };
        let mut stmt = conn.prepare(&format!(
            "SELECT {HISTORY_COLUMNS} FROM history_items
             WHERE deleted_at_ms IS NULL
             ORDER BY pinned DESC, last_used_at_ms DESC, rowid DESC"
        ))?;
        let mut rows = stmt.query([])?;
        let mut items = Vec::new();
        let mut seen = 0usize;
        while let Some(row) = rows.next()? {
            if seen.is_multiple_of(CANCEL_CHECK_STRIDE) && cancelled() {
                return Ok(None);
            }
            seen += 1;
            items.push(row_to_history_item(row)?);
        }
        Ok(Some(Arc::new(SearchSnapshot { rev, items })))
    })();
    let _ = conn.execute_batch("COMMIT");
    loaded
}

fn get_cached_for_path(key: &Path, rev: SnapshotRevision) -> Option<Arc<SearchSnapshot>> {
    let mut cache = snapshot_cache().lock().unwrap_or_else(|e| e.into_inner());
    let pos = cache.iter().position(|(p, _)| p == key)?;
    if cache[pos].1.rev == rev {
        let entry = cache.remove(pos);
        let snap = Arc::clone(&entry.1);
        cache.insert(0, entry);
        Some(snap)
    } else {
        // Evict stale snapshot immediately so a cancelled reload never leaves outdated data in RAM.
        cache.remove(pos);
        None
    }
}

fn put_cached_for_path(key: PathBuf, snap: Arc<SearchSnapshot>) {
    let mut cache = snapshot_cache().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(pos) = cache.iter().position(|(p, _)| p == &key) {
        cache.remove(pos);
    }
    cache.insert(0, (key, snap));
    cache.truncate(MAX_CACHED_DATABASES);
}

pub(super) fn get_or_load_file_snapshot(
    db_path: &Path,
    conn: &Connection,
    cancelled: &impl Fn() -> bool,
) -> Result<Option<Arc<SearchSnapshot>>> {
    let Some(rev) = read_snapshot_revision(conn) else {
        return Ok(None);
    };
    let key = cache_key(db_path);
    if let Some(cached) = get_cached_for_path(&key, rev) {
        return Ok(Some(cached));
    }
    let Some(loaded) = load_snapshot(conn, cancelled)? else {
        return Ok(None);
    };
    put_cached_for_path(key, Arc::clone(&loaded));
    Ok(Some(loaded))
}

pub(super) fn get_or_load_memory_snapshot(
    slot: &Mutex<Option<Arc<SearchSnapshot>>>,
    conn: &Connection,
) -> Result<Option<Arc<SearchSnapshot>>> {
    let Some(rev) = read_snapshot_revision(conn) else {
        return Ok(None);
    };
    {
        let guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = guard.as_ref()
            && existing.rev == rev
        {
            return Ok(Some(Arc::clone(existing)));
        }
    }
    let Some(loaded) = load_snapshot(conn, &|| false)? else {
        return Ok(None);
    };
    let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(Arc::clone(&loaded));
    Ok(Some(loaded))
}

pub(super) fn search_snapshot_all(
    snapshot: &SearchSnapshot,
    matcher: &KopipeMatcher<'_>,
    cancelled: &impl Fn() -> bool,
) -> Vec<HistoryItem> {
    let mut matched: Vec<(Reverse<i64>, usize)> = Vec::new();
    for (idx, item) in snapshot.items.iter().enumerate() {
        if idx.is_multiple_of(CANCEL_CHECK_STRIDE) && cancelled() {
            return Vec::new();
        }
        if matcher.matches_item(item) {
            matched.push((Reverse(matcher.score_item(item)), idx));
        }
    }
    matched.sort_unstable();
    let mut results = Vec::with_capacity(matched.len());
    for (_, idx) in matched {
        results.push(snapshot.items[idx].clone());
    }
    results
}

pub(super) fn search_snapshot_limited(
    snapshot: &SearchSnapshot,
    matcher: &KopipeMatcher<'_>,
    limit: usize,
) -> Vec<HistoryItem> {
    let mut best: BTreeMap<(Reverse<i64>, usize), usize> = BTreeMap::new();
    for (idx, item) in snapshot.items.iter().enumerate() {
        if !matcher.matches_item(item) {
            continue;
        }
        let rank = (Reverse(matcher.score_item(item)), idx);
        if best.len() == limit
            && let Some(worst) = best.last_entry()
        {
            if rank >= *worst.key() {
                continue;
            }
            worst.remove();
        }
        best.insert(rank, idx);
    }
    let mut results = Vec::with_capacity(best.len());
    for idx in best.into_values() {
        results.push(snapshot.items[idx].clone());
    }
    results
}

impl Store {
    pub(super) fn migrate_paste_later(&self) -> Result<()> {
        let needs_column = || self.conn.query_row(
            "SELECT NOT EXISTS (SELECT 1 FROM pragma_table_info('history_items') WHERE name = 'paste_later')",
            [], |row| row.get::<_, bool>(0),
        );
        if needs_column()? {
            self.with_immediate_tx(|| {
                // The daemon and a one-shot popup can upgrade the same database.
                if needs_column()? {
                    self.conn.execute_batch(
                        "ALTER TABLE history_items ADD COLUMN paste_later INTEGER NOT NULL DEFAULT 0;
                         UPDATE history_items SET paste_later = 1
                         WHERE source_app = 'kopipe-ui' AND source_title = 'Manual Entry';",
                    )?;
                }
                Ok(())
            })?;
        }
        self.conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_history_active_hash
             ON history_items(content_hash, paste_later) WHERE deleted_at_ms IS NULL;
             DROP INDEX IF EXISTS idx_history_content_hash;
             CREATE INDEX IF NOT EXISTS idx_history_browse
             ON history_items(paste_later, last_used_at_ms) WHERE deleted_at_ms IS NULL;
             CREATE INDEX IF NOT EXISTS idx_history_retention
             ON history_items(paste_later, pinned, last_used_at_ms) WHERE deleted_at_ms IS NULL;
             CREATE TABLE IF NOT EXISTS history_meta (
                 key TEXT PRIMARY KEY,
                 val INTEGER NOT NULL
             );
             INSERT OR IGNORE INTO history_meta(key, val) VALUES ('history_rev', 1);
             INSERT OR IGNORE INTO history_meta(key, val) VALUES ('db_nonce', abs(random()));
             CREATE TRIGGER IF NOT EXISTS trg_history_items_rev_ins
             AFTER INSERT ON history_items
             BEGIN
                 UPDATE history_meta SET val = val + 1 WHERE key = 'history_rev';
             END;
             CREATE TRIGGER IF NOT EXISTS trg_history_items_rev_upd
             AFTER UPDATE ON history_items
             BEGIN
                 UPDATE history_meta SET val = val + 1 WHERE key = 'history_rev';
             END;
             CREATE TRIGGER IF NOT EXISTS trg_history_items_rev_del
             AFTER DELETE ON history_items
             BEGIN
                 UPDATE history_meta SET val = val + 1 WHERE key = 'history_rev';
             END;",
        )?;
        Ok(())
    }

    /// Each collection gets its own page. Merge row IDs before reading clip bodies.
    pub fn popup_history(&self, limit: usize) -> Result<Vec<HistoryItem>> {
        let mut stmt = self.conn.prepare(&format!(
            "WITH recent AS (
                SELECT rowid FROM history_items WHERE deleted_at_ms IS NULL AND paste_later = 0
                ORDER BY last_used_at_ms DESC, rowid DESC LIMIT ?1
             ), later AS (
                SELECT rowid FROM history_items WHERE deleted_at_ms IS NULL AND paste_later = 1
                ORDER BY last_used_at_ms DESC, rowid DESC LIMIT ?1
             ), pins AS (
                SELECT rowid FROM history_items WHERE deleted_at_ms IS NULL AND pinned = 1
                ORDER BY last_used_at_ms DESC, rowid DESC LIMIT ?1
             )
             SELECT {HISTORY_COLUMNS} FROM history_items
             WHERE rowid IN (SELECT rowid FROM recent UNION ALL SELECT rowid FROM pins
                             UNION ALL SELECT rowid FROM later)
             ORDER BY last_used_at_ms DESC, rowid DESC"
        ))?;
        let rows = stmt.query_map(
            [i64::try_from(limit).unwrap_or(i64::MAX)],
            row_to_history_item,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

/// Append safe SQL WHERE clauses for structured filters (`kind:`, `after:`, `before:`)
/// so SQLite skips non-matching rows before Rust matcher inspection.
pub(super) fn append_matcher_sql_filters(
    sql: &mut String,
    bind_values: &mut Vec<rusqlite::types::Value>,
    matcher: &KopipeMatcher<'_>,
) {
    let kinds = matcher.sql_kind_filters();
    if !kinds.is_empty() {
        sql.push_str(" AND kind IN (");
        for (i, kind) in kinds.iter().enumerate() {
            if i > 0 {
                sql.push(',');
            }
            sql.push('?');
            bind_values.push(kind.as_str().to_string().into());
        }
        sql.push(')');
    }
    if let Some(after) = matcher.sql_after_ms() {
        sql.push_str(" AND last_used_at_ms >= ?");
        bind_values.push(after.into());
    }
    if let Some(before) = matcher.sql_before_ms() {
        sql.push_str(" AND last_used_at_ms <= ?");
        bind_values.push(before.into());
    }
}

type RankedHistoryItem = (Reverse<i64>, Reverse<bool>, Reverse<i64>, HistoryItem);

/// Scan a private WAL snapshot without taking the capture daemon's store lock.
/// Reuses an in-memory snapshot validated by the DB's revision counter so
/// repeated searches (e.g. typing in the popup) avoid rescanning SQLite.
/// Empty queries use the popup's existing recent-items bootstrap instead.
pub fn search_active_history(
    dir: &Path,
    query: &str,
    romaji: bool,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<HistoryItem>> {
    let db_path = dir.join("kopipe.db");
    let conn = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let matcher = KopipeMatcher::with_romaji(query, romaji);
    if let Some(snapshot) = get_or_load_file_snapshot(&db_path, &conn, &cancelled)? {
        drop(conn);
        return Ok(search_snapshot_all(&snapshot, &matcher, &cancelled));
    }
    if cancelled() {
        return Ok(Vec::new());
    }
    let mut sql = format!("SELECT {HISTORY_COLUMNS} FROM history_items WHERE deleted_at_ms IS NULL");
    let mut bind_values: Vec<rusqlite::types::Value> = Vec::new();
    append_matcher_sql_filters(&mut sql, &mut bind_values, &matcher);
    let mut stmt = conn.prepare(&sql)?;
    let mut matches: Vec<RankedHistoryItem> = Vec::new();
    let mut rows = stmt.query(rusqlite::params_from_iter(bind_values))?;
    while let Some(row) = rows.next()? {
        if cancelled() {
            return Ok(Vec::new());
        }
        let fields = history_fields(row)?;
        if matcher.matches_fields(fields) {
            let id = ulid_at(row, 0)?;
            let score = matcher.score_fields(fields);
            let item = read_history_item(row, id, fields)?;
            matches.push((
                Reverse(score),
                Reverse(fields.pinned),
                Reverse(fields.last_used_at_ms),
                item,
            ));
        }
    }
    matches.sort_unstable_by_key(|&(score, pinned, last_used, _)| (score, pinned, last_used));
    Ok(matches.into_iter().map(|(_, _, _, item)| item).collect())
}

/// Read all recoverable rows on a private snapshot, outside the daemon's store lock.
pub fn load_trashed_history(dir: &Path, cancelled: impl Fn() -> bool) -> Result<Vec<HistoryItem>> {
    let conn =
        Connection::open_with_flags(dir.join("kopipe.db"), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    // SQLite treats a negative LIMIT as unbounded.
    read_trash(&conn, -1, cancelled)
}

pub(super) fn read_trash(
    conn: &Connection,
    limit: i64,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<HistoryItem>> {
    let mut stmt = conn.prepare(&format!(
        r#"
            SELECT {HISTORY_COLUMNS}
            FROM history_items
            WHERE deleted_at_ms IS NOT NULL
            ORDER BY deleted_at_ms DESC
            LIMIT ?1
            "#,
    ))?;
    let rows = stmt.query_map([limit], row_to_history_item)?;
    let mut items = Vec::new();
    for row in rows {
        if cancelled() {
            return Ok(Vec::new());
        }
        items.push(row?);
    }
    Ok(items)
}
