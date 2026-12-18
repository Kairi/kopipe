use anyhow::Result;
use rusqlite::Connection;
use std::path::Path;

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let store = Self { conn };
        store.migrate()?;
        Ok(store)
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        let store = Self { conn };
        store.migrate()?;
        Ok(store)
    }

    fn migrate(&self) -> Result<()> {
        self.conn.execute_batch(
            r#"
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
            "#,
        )?;
        Ok(())
    }

    pub fn history_count(&self) -> Result<i64> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM history_items WHERE deleted_at_ms IS NULL",
            [],
            |row| row.get(0),
        )?;
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_migrates_cleanly() {
        let store = Store::open_in_memory().expect("open in-memory store");
        assert_eq!(store.history_count().expect("history_count"), 0);
    }
}
