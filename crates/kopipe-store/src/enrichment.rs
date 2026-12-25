//! Details added to a clip after it was copied: the page behind a link and the
//! text inside an image. The rows without them are the daemon's work queue.
use super::{HISTORY_COLUMNS, Store, now_ms, row_to_history_item};
use anyhow::Result;
use kopipe_core::{HistoryItem, LinkInfo};
use rusqlite::{OptionalExtension, params};
use ulid::Ulid;

impl Store {
    pub(super) fn migrate_enrichment(&self) -> Result<()> {
        let needs_columns = || self.conn.query_row(
            "SELECT NOT EXISTS (SELECT 1 FROM pragma_table_info('history_items') WHERE name = 'ocr_langs')",
            [], |row| row.get::<_, bool>(0),
        );
        if needs_columns()? {
            self.with_immediate_tx(|| {
                // The daemon and a one-shot popup can upgrade the same database.
                if needs_columns()? {
                    self.conn.execute_batch(
                        "ALTER TABLE history_items ADD COLUMN link_title TEXT;
                         ALTER TABLE history_items ADD COLUMN link_description TEXT;
                         ALTER TABLE history_items ADD COLUMN link_image TEXT;
                         ALTER TABLE history_items ADD COLUMN ocr_langs TEXT;",
                    )?;
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    /// Those of the newest `limit` links whose page hasn't been read.
    pub fn unread_links(&self, limit: usize) -> Result<Vec<HistoryItem>> {
        let mut links = self.newest("kind = 'url' AND ?2 = ''", limit, "")?;
        links.retain(|item| item.link.is_none());
        Ok(links)
    }

    /// Images whose text hasn't been read in these languages, newest first.
    pub fn unread_images(&self, langs: &str, limit: usize) -> Result<Vec<HistoryItem>> {
        self.newest("kind = 'image' AND blob_hash IS NOT NULL AND ocr_langs IS NOT ?2", limit, langs)
    }

    fn newest(&self, condition: &str, limit: usize, value: &str) -> Result<Vec<HistoryItem>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {HISTORY_COLUMNS} FROM history_items
             WHERE deleted_at_ms IS NULL AND {condition}
             ORDER BY last_used_at_ms DESC, rowid DESC LIMIT ?1"
        ))?;
        let rows = stmt.query_map(
            params![i64::try_from(limit).unwrap_or(i64::MAX), value],
            row_to_history_item,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Keeps what a page said about itself, with its picture as a blob.
    pub fn save_page(
        &self,
        id: Ulid,
        url: &str,
        title: Option<String>,
        description: Option<String>,
        picture: Option<&[u8]>,
    ) -> Result<Option<HistoryItem>> {
        let image = picture.map(|bytes| self.blobs().put(bytes)).transpose()?;
        self.set_link_info(id, url, &LinkInfo { title, description, image })
    }

    /// Nothing changes when the clip was edited while its page was loading.
    pub(super) fn set_link_info(&self, id: Ulid, url: &str, link: &LinkInfo) -> Result<Option<HistoryItem>> {
        self.updated_item(
            "UPDATE history_items SET link_title = ?1, link_description = ?2, link_image = ?3
             WHERE id = ?4 AND text_content = ?5 AND deleted_at_ms IS NULL",
            // An empty title marks a page that was read and had none.
            params![link.title.as_deref().unwrap_or(""), link.description, link.image, id.to_string(), url],
        )
    }

    /// Records which languages were tried even when the image has no text.
    pub fn set_image_text(&self, id: Ulid, text: &str, langs: &str) -> Result<Option<HistoryItem>> {
        self.updated_item(
            "UPDATE history_items
             SET text_content = COALESCE(NULLIF(?1, ''), text_content), ocr_langs = ?2, updated_at_ms = ?3
             WHERE id = ?4 AND kind = 'image' AND deleted_at_ms IS NULL",
            params![text.trim(), langs, now_ms(), id.to_string()],
        )
    }

    fn updated_item(&self, update: &str, args: &[&dyn rusqlite::ToSql]) -> Result<Option<HistoryItem>> {
        Ok(self
            .conn
            .prepare_cached(&format!("{update} RETURNING {HISTORY_COLUMNS}"))?
            .query_row(args, row_to_history_item)
            .optional()?)
    }
}

pub(super) fn read_link(row: &rusqlite::Row<'_>) -> rusqlite::Result<Option<LinkInfo>> {
    let Some(title) = row.get::<_, Option<String>>(20)? else { return Ok(None) };
    Ok(Some(LinkInfo {
        title: Some(title).filter(|title| !title.is_empty()),
        description: row.get(21)?,
        image: row.get(22)?,
    }))
}
