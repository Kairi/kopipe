use super::{HISTORY_COLUMNS, Store, row_to_history_item};
use anyhow::Result;
use kopipe_core::{HistoryItem, KopipeMatcher};
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

impl Store {
    /// Load a page of recent clips and a page of pins in one snapshot. A pin
    /// can be in both pages, so merge row IDs before reading the clip bodies.
    pub fn popup_history(&self, limit: usize) -> Result<Vec<HistoryItem>> {
        let mut stmt = self.conn.prepare(&format!(
            "WITH recent AS (
                SELECT rowid FROM history_items WHERE deleted_at_ms IS NULL
                ORDER BY last_used_at_ms DESC, rowid DESC LIMIT ?1
             ), pins AS (
                SELECT rowid FROM history_items WHERE deleted_at_ms IS NULL AND pinned = 1
                ORDER BY last_used_at_ms DESC, rowid DESC LIMIT ?1
             )
             SELECT {HISTORY_COLUMNS} FROM history_items
             WHERE rowid IN (SELECT rowid FROM recent UNION SELECT rowid FROM pins)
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
    for row in stmt.query_map([], row_to_history_item)? {
        if cancelled() {
            return Ok(Vec::new());
        }
        let item = row?;
        if matcher.matches_item(&item) {
            matches.push(item);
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
