use super::{HISTORY_COLUMNS, Store, history_fields, read_history_item, row_to_history_item, ulid_at};
use anyhow::Result;
use kopipe_core::{HistoryItem, KopipeMatcher};
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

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
             ON history_items(paste_later, pinned, last_used_at_ms) WHERE deleted_at_ms IS NULL;",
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

/// Scan a private WAL snapshot without taking the capture daemon's store lock.
/// Empty queries use the popup's existing recent-items bootstrap instead.
pub fn search_active_history(
    dir: &Path,
    query: &str,
    romaji: bool,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<HistoryItem>> {
    let conn =
        Connection::open_with_flags(dir.join("kopipe.db"), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let matcher = KopipeMatcher::with_romaji(query, romaji);
    let mut stmt = conn.prepare(&format!(
        "SELECT {HISTORY_COLUMNS}
         FROM history_items WHERE deleted_at_ms IS NULL
         ORDER BY pinned DESC, last_used_at_ms DESC",
    ))?;
    let mut matches = Vec::new();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        if cancelled() {
            return Ok(Vec::new());
        }
        let id = ulid_at(row, 0)?;
        let fields = history_fields(row)?;
        if matcher.matches_fields(fields) {
            matches.push(read_history_item(row, id, fields)?);
        }
    }
    matches.sort_by_cached_key(|item| std::cmp::Reverse(matcher.score_item(item)));
    Ok(matches)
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
