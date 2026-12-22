use super::row_to_history_item;
use anyhow::Result;
use kopipe_core::{HistoryItem, KopipeMatcher};
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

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
    let mut stmt = conn.prepare(
        "SELECT id, host_id, hostname, source_app, source_title, kind, mime_types,
                text_content, blob_hash, byte_size, image_width, image_height,
                content_hash, pinned, use_count, created_at_ms, last_used_at_ms,
                updated_at_ms, deleted_at_ms
         FROM history_items WHERE deleted_at_ms IS NULL
         ORDER BY pinned DESC, last_used_at_ms DESC",
    )?;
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
    let mut stmt = conn.prepare(
        r#"
            SELECT id, host_id, hostname, source_app, source_title, kind, mime_types,
                   text_content, blob_hash, byte_size, image_width, image_height,
                   content_hash, pinned, use_count, created_at_ms, last_used_at_ms,
                   updated_at_ms, deleted_at_ms
            FROM history_items
            WHERE deleted_at_ms IS NOT NULL
            ORDER BY deleted_at_ms DESC
            LIMIT ?1
            "#,
    )?;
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
