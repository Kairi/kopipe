//! Snippet folders. There is one level, and a snippet can have no folder.
use super::{Store, now_ms, row_to_snippet_folder};
use anyhow::{Result, ensure};
use kopipe_core::{FolderEdit, SnippetBundle, SnippetFolder};
use rusqlite::{OptionalExtension, params};
use ulid::Ulid;

impl Store {
    /// Applies one change and returns the folders and snippets as they are now.
    pub fn edit_snippet_folders(&self, edit: &FolderEdit) -> Result<SnippetBundle> {
        self.with_immediate_tx(|| match edit {
            FolderEdit::Create { name } => {
                ensure!(!name.trim().is_empty(), "Enter a folder name");
                self.ensure_snippet_folder(name).map(|_| ())
            }
            FolderEdit::Rename { id, name } => {
                let name = name.trim();
                ensure!(!name.is_empty(), "Enter a folder name");
                let same = self.find_snippet_folder(name)?;
                ensure!(same.is_none_or(|folder| folder.id == *id), "A folder named {name} already exists");
                let now = now_ms();
                let renamed = self.conn.execute(
                    "UPDATE snippet_folders SET name = ?1, updated_at_ms = ?2
                     WHERE id = ?3 AND deleted_at_ms IS NULL",
                    params![name, now, id.to_string()],
                )?;
                ensure!(renamed > 0, "Folder not found");
                if let Some(folder) = self.get_snippet_folder(*id)? {
                    self.append_local_sync_event(kopipe_core::SyncPayload::SnippetFolderUpsert {
                        id: folder.id,
                        name: folder.name,
                        sort_order: folder.sort_order as i64,
                        updated_at_ms: folder.updated_at_ms,
                        deleted_at_ms: folder.deleted_at_ms,
                    })?;
                }
                Ok(())
            }
            // The snippets keep their link. It counts again when the folder comes back.
            FolderEdit::Delete { id } => {
                let now = now_ms();
                self.conn.execute(
                    "UPDATE snippet_folders SET deleted_at_ms = ?1, updated_at_ms = ?1 WHERE id = ?2 AND deleted_at_ms IS NULL",
                    params![now, id.to_string()],
                )?;
                if let Some(folder) = self.get_snippet_folder(*id)? {
                    self.append_local_sync_event(kopipe_core::SyncPayload::SnippetFolderUpsert {
                        id: folder.id,
                        name: folder.name,
                        sort_order: folder.sort_order as i64,
                        updated_at_ms: folder.updated_at_ms,
                        deleted_at_ms: folder.deleted_at_ms,
                    })?;
                }
                Ok(())
            }
            FolderEdit::Restore { id } => {
                let id_str = id.to_string();
                let name: String =
                    self.conn.query_row("SELECT name FROM snippet_folders WHERE id = ?1", [&id_str], |row| row.get(0))?;
                ensure!(self.find_snippet_folder(&name)?.is_none(), "A folder named {name} already exists");
                let now = now_ms();
                self.conn.execute("UPDATE snippet_folders SET deleted_at_ms = NULL, updated_at_ms = ?1 WHERE id = ?2", params![now, &id_str])?;
                if let Some(folder) = self.get_snippet_folder(*id)? {
                    self.append_local_sync_event(kopipe_core::SyncPayload::SnippetFolderUpsert {
                        id: folder.id,
                        name: folder.name,
                        sort_order: folder.sort_order as i64,
                        updated_at_ms: folder.updated_at_ms,
                        deleted_at_ms: folder.deleted_at_ms,
                    })?;
                }
                Ok(())
            }
            FolderEdit::Move { snippets, folder } => {
                let folder = match folder.as_deref().map(str::trim).filter(|name| !name.is_empty()) {
                    Some(name) => Some(self.ensure_snippet_folder(name)?.id.to_string()),
                    None => None,
                };
                let mut update = self
                    .conn
                    .prepare(
                        "UPDATE snippets SET folder_id = ?1, updated_at_ms = ?2
                         WHERE id = ?3 AND deleted_at_ms IS NULL AND folder_id IS NOT ?1
                         RETURNING id, folder_id, title, body, shortcut_keyword, image_blob_hash,
                                   use_count, updated_at_ms, deleted_at_ms",
                    )?;
                let now = now_ms();
                for id in snippets {
                    let moved = update
                        .query_row(params![folder, now, id.to_string()], crate::snippets::row_to_snippet)
                        .optional()?;
                    if let Some(snippet) = moved {
                        self.append_local_sync_event(kopipe_core::SyncPayload::SnippetUpsert { snippet })?;
                    }
                }
                Ok(())
            }
        })?;
        self.list_snippets("")
    }

    fn find_snippet_folder(&self, name: &str) -> Result<Option<SnippetFolder>> {
        Ok(self
            .conn
            .query_row(
                r#"
                SELECT id, name, sort_order, updated_at_ms, deleted_at_ms
                FROM snippet_folders
                WHERE deleted_at_ms IS NULL AND LOWER(name) = LOWER(?1)
                LIMIT 1
                "#,
                params![name],
                row_to_snippet_folder,
            )
            .optional()?)
    }

    pub(super) fn ensure_snippet_folder(&self, name: &str) -> Result<SnippetFolder> {
        let trimmed = name.trim();
        let target_name = if trimmed.is_empty() { "General" } else { trimmed };
        if let Some(existing) = self.find_snippet_folder(target_name)? {
            return Ok(existing);
        }

        let now = now_ms();
        let next_order: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM snippet_folders",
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
        self.append_local_sync_event(kopipe_core::SyncPayload::SnippetFolderUpsert {
            id: folder.id,
            name: folder.name.clone(),
            sort_order: folder.sort_order as i64,
            updated_at_ms: folder.updated_at_ms,
            deleted_at_ms: None,
        })?;
        Ok(folder)
    }

    fn get_snippet_folder(&self, id: Ulid) -> Result<Option<SnippetFolder>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, name, sort_order, updated_at_ms, deleted_at_ms FROM snippet_folders WHERE id = ?1",
                [id.to_string()],
                row_to_snippet_folder,
            )
            .optional()?)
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
}
