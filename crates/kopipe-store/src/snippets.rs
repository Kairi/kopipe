use crate::{Store, now_ms, ulid_at};
use anyhow::Result;
use kopipe_core::{KopipeMatcher, Snippet, SnippetBundle, SnippetFolder, SnippetImportItem, matches_snippet};
use rusqlite::params;
use ulid::Ulid;

impl Store {
    pub(super) fn migrate_snippet_images(&self) -> Result<()> {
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
                Some(id) if !self.has_tombstone(&id.to_string())? => id,
                // A snippet deleted while its editor was open is saved as a new one.
                _ => Ulid::new(),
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
            self.retire_sync_item(id)?;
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
        // The update time orders edits between machines. Using a snippet is not an edit.
        let affected = self.conn.execute(
            "UPDATE snippets SET use_count = use_count + 1 WHERE id = ?1 AND deleted_at_ms IS NULL",
            [id.to_string()],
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

}

pub(super) fn row_to_snippet_folder(row: &rusqlite::Row<'_>) -> rusqlite::Result<SnippetFolder> {
    let id = ulid_at(row, 0)?;
    Ok(SnippetFolder {
        id,
        name: row.get(1)?,
        sort_order: row.get::<_, i64>(2)? as i32,
        updated_at_ms: row.get(3)?,
        deleted_at_ms: row.get(4)?,
    })
}

pub(super) fn row_to_snippet(row: &rusqlite::Row<'_>) -> rusqlite::Result<Snippet> {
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

