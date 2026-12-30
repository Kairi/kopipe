use crate::{Store, now_ms};
use anyhow::{Context, Result, ensure};
use kopipe_core::{
    BundleContent, BundleDraft, BundleEntry, BundleSummary, ContentKind, ContextBundle,
    KopipeMatcher, SharedBundle, SyncBundleRecord,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, params};
use std::path::Path;
use std::time::Duration;
use ulid::Ulid;

impl Store {
    pub(super) fn migrate_bundles(&self) -> Result<()> {
        self.conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS bundle_versions (
                 snapshot INTEGER PRIMARY KEY,
                 bundle_id TEXT NOT NULL,
                 revision INTEGER NOT NULL,
                 entry_count INTEGER NOT NULL,
                 name TEXT NOT NULL,
                 tried TEXT NOT NULL DEFAULT '',
                 next TEXT NOT NULL DEFAULT '',
                 created_at_ms INTEGER NOT NULL,
                 updated_at_ms INTEGER NOT NULL,
                 legacy_item_ids TEXT,
                 UNIQUE (bundle_id, revision)
             );
             CREATE TABLE IF NOT EXISTS bundle_entries (
                 snapshot INTEGER NOT NULL REFERENCES bundle_versions ON DELETE CASCADE,
                 ordinal INTEGER NOT NULL,
                 history_id TEXT,
                 kind TEXT NOT NULL,
                 body TEXT,
                 png BLOB,
                 PRIMARY KEY (snapshot, ordinal),
                 CHECK ((kind = 'image' AND png IS NOT NULL AND body IS NULL)
                     OR (kind <> 'image' AND body IS NOT NULL AND png IS NULL))
             );
             CREATE TABLE IF NOT EXISTS bundle_shares (
                 id TEXT PRIMARY KEY,
                 bundle_id TEXT NOT NULL UNIQUE,
                 snapshot INTEGER NOT NULL UNIQUE REFERENCES bundle_versions ON DELETE CASCADE
             );
             CREATE VIEW IF NOT EXISTS bundle_drafts AS
             SELECT v.*, s.id AS share_id
             FROM bundle_versions v LEFT JOIN bundle_shares s USING (bundle_id)
             WHERE v.revision = (SELECT MAX(revision) FROM bundle_versions
                                 WHERE bundle_id = v.bundle_id);",
        )?;
        let legacy: bool =
            self.conn
                .query_row("SELECT EXISTS (SELECT 1 FROM context_bundles)", [], |row| {
                    row.get(0)
                })?;
        if legacy {
            self.with_immediate_tx(|| {
                self.conn.execute_batch(
                    "INSERT INTO bundle_versions
                     (bundle_id, revision, entry_count, name, created_at_ms, updated_at_ms, legacy_item_ids)
                     SELECT id, 1, 1, name, created_at_ms, updated_at_ms, item_ids FROM context_bundles;
                     INSERT INTO bundle_entries (snapshot, ordinal, kind, body)
                     SELECT snapshot, 0, 'text', combined_text FROM context_bundles c
                     JOIN bundle_versions v ON v.bundle_id = c.id AND v.revision = 1;
                     DELETE FROM context_bundles;"
                )?;
                Ok(())
            })?;
        }
        Ok(())
    }

    pub fn create_context_bundle(
        &self,
        name: String,
        item_ids: Vec<Ulid>,
        combined_text: String,
    ) -> Result<ContextBundle> {
        let mut draft = BundleDraft::new(name.clone());
        draft.entries.push(BundleEntry {
            history_id: None,
            content: BundleContent::Text {
                kind: ContentKind::Text,
                text: combined_text.clone(),
            },
        });
        self.save_bundle(&draft)?;
        let now = now_ms();
        Ok(ContextBundle {
            id: draft.id,
            name,
            item_ids,
            combined_text,
            created_at_ms: now,
            updated_at_ms: now,
        })
    }

    pub fn save_bundle(&self, draft: &BundleDraft) -> Result<BundleDraft> {
        draft.validate_for_save()?;
        self.write_bundle(draft, false)
    }

    pub fn publish_bundle(
        &self,
        draft: &BundleDraft,
        max_image_bytes: usize,
    ) -> Result<BundleDraft> {
        draft.validate_for_share(max_image_bytes)?;
        self.write_bundle(draft, true)
    }

    fn write_bundle(&self, draft: &BundleDraft, publish: bool) -> Result<BundleDraft> {
        let id = draft.id.to_string();
        self.with_immediate_tx(|| {
            let previous = self
                .conn
                .query_row(
                    "SELECT revision, created_at_ms, share_id, legacy_item_ids FROM bundle_drafts
                     WHERE bundle_id = ?",
                    [&id],
                    |row| {
                        Ok((
                            row.get::<_, u64>(0)?,
                            row.get::<_, i64>(1)?,
                            row.get::<_, Option<String>>(2)?,
                            row.get::<_, Option<String>>(3)?,
                        ))
                    },
                )
                .optional()?;
            let now = now_ms();
            let (revision, created, old_share, legacy) = previous.unwrap_or((0, now, None, None));
            ensure!(
                revision == draft.revision,
                "Bundle changed or was deleted. Reopen it to continue."
            );
            if revision == 0 {
                let is_share: bool = self.conn.query_row(
                    "SELECT EXISTS (SELECT 1 FROM bundle_shares WHERE id = ?)",
                    [&id],
                    |row| row.get(0),
                )?;
                ensure!(!is_share, "Invalid private bundle ID");
            }

            let snapshot: i64 = self.conn.query_row(
                "INSERT INTO bundle_versions
                 (bundle_id, revision, entry_count, name, tried, next,
                  created_at_ms, updated_at_ms, legacy_item_ids)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING snapshot",
                params![
                    id,
                    revision + 1,
                    draft.entries.len(),
                    draft.name,
                    draft.tried,
                    draft.next,
                    created,
                    now,
                    legacy
                ],
                |row| row.get(0),
            )?;
            let mut insert = self.conn.prepare(
                "INSERT INTO bundle_entries (snapshot, ordinal, history_id, kind, body, png)
                 VALUES (?, ?, ?, ?, ?, ?)",
            )?;
            for (i, entry) in draft.entries.iter().enumerate() {
                let (kind, body, png) = match &entry.content {
                    BundleContent::Text { kind, text } => (*kind, Some(text), None),
                    BundleContent::Image { png } => (ContentKind::Image, None, Some(png.as_ref())),
                };
                insert.execute(params![
                    snapshot,
                    i,
                    entry.history_id.map(|v| v.to_string()),
                    kind.as_str(),
                    body,
                    png
                ])?;
            }
            let publish = if publish {
                let mut share = Ulid::new();
                // Share IDs order by time. Stay above the last one even if this clock is behind.
                if let Some(floor) = self.bundle_share_floor(&id)?
                    && share <= floor
                {
                    share = Ulid::from_parts(floor.timestamp_ms() + 1, share.random());
                }
                self.raise_bundle_share_floor(&id, share)?;
                Some(share)
            } else {
                None
            };
            if let Some(share) = publish {
                self.conn.execute(
                    "INSERT INTO bundle_shares (id, bundle_id, snapshot) VALUES (?, ?, ?)
                     ON CONFLICT (bundle_id) DO UPDATE SET
                     id = excluded.id, snapshot = excluded.snapshot",
                    params![share.to_string(), id, snapshot],
                )?;
            }
            self.prune_bundle_versions(&id)?;
            let saved = BundleDraft {
                revision: revision + 1,
                share_id: publish.or(old_share.map(|s| s.parse()).transpose()?),
                ..draft.clone()
            };
            self.append_local_sync_event(kopipe_core::SyncPayload::BundleUpsert {
                bundle: SyncBundleRecord {
                    share_id: publish,
                    ..crate::sync::draft_to_sync_record(&saved, now)
                },
            })?;
            Ok(saved)
        })
    }

    pub(super) fn prune_bundle_versions(&self, id: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM bundle_versions WHERE bundle_id = ?1
             AND revision < (SELECT MAX(revision) FROM bundle_versions WHERE bundle_id = ?1)
             AND snapshot NOT IN (SELECT snapshot FROM bundle_shares WHERE bundle_id = ?1)",
            [id],
        )?;
        Ok(())
    }

    pub fn open_bundle(&self, id: Ulid) -> Result<Option<BundleDraft>> {
        let mut stmt = self.conn.prepare(
            "SELECT revision, name, tried, next, share_id, ordinal, kind, body, png, history_id,
                    entry_count
             FROM bundle_drafts LEFT JOIN bundle_entries USING (snapshot)
             WHERE bundle_id = ? ORDER BY ordinal",
        )?;
        let mut rows = stmt.query([id.to_string()])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let mut draft = BundleDraft {
            id,
            revision: row.get(0)?,
            name: row.get(1)?,
            tried: row.get(2)?,
            next: row.get(3)?,
            share_id: row
                .get::<_, Option<String>>(4)?
                .map(|s| s.parse())
                .transpose()?,
            entries: Vec::new(),
        };
        let count: usize = row.get("entry_count")?;
        if row.get::<_, Option<usize>>(5)?.is_some() {
            draft.entries.push(read_entry(row, draft.entries.len())?);
            while let Some(row) = rows.next()? {
                draft.entries.push(read_entry(row, draft.entries.len())?);
            }
        }
        ensure!(draft.entries.len() == count, "Incomplete bundle");
        Ok(Some(draft))
    }

    /// The published version of a bundle and its update time, for sending to other machines.
    pub(super) fn published_bundle(&self, id: Ulid) -> Result<Option<(BundleDraft, i64)>> {
        let found = self
            .conn
            .query_row(
                "SELECT s.id, v.revision, v.updated_at_ms
                 FROM bundle_shares s JOIN bundle_versions v USING (snapshot)
                 WHERE s.bundle_id = ?",
                [id.to_string()],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((share_id, revision, updated_at_ms)) = found else {
            return Ok(None);
        };
        let share_id = share_id.parse()?;
        Ok(load_share(&self.conn, share_id)?.map(|shared| {
            let entries = shared.entries.into_iter();
            let version = BundleDraft {
                id,
                // A version received after a newer draft is stored below zero.
                revision: revision.max(0) as u64,
                name: shared.name,
                tried: shared.tried,
                next: shared.next,
                share_id: Some(share_id),
                entries: entries
                    .map(|content| BundleEntry { history_id: None, content })
                    .collect(),
            };
            (version, updated_at_ms)
        }))
    }

    pub fn get_shared_bundle(&self, id: Ulid) -> Result<Option<SharedBundle>> {
        load_share(&self.conn, id)
    }

    /// Reads a validated share without creating a profile or migrating private data.
    pub fn read_shared_bundle(id: Ulid, max_image_bytes: usize) -> Result<Option<SharedBundle>> {
        read_share_in_dir(&kopipe_core::default_data_dir(), id, max_image_bytes)
    }

    pub fn find_bundles(&self, query: &str, romaji: bool) -> Result<Vec<BundleSummary>> {
        let matcher = KopipeMatcher::with_romaji(query, romaji);
        let mut stmt = self.conn.prepare(
            "SELECT bundle_id, name, tried, next, updated_at_ms, share_id,
                    entry_count, revision,
                    CASE WHEN ? THEN (SELECT group_concat(body, char(10)) FROM bundle_entries
                                      WHERE snapshot = d.snapshot) END
             FROM bundle_drafts d",
        )?;
        let mut rows = stmt.query([!matcher.is_empty()])?;
        let mut results = Vec::new();
        while let Some(row) = rows.next()? {
            let name: String = row.get(1)?;
            let tried: String = row.get(2)?;
            let next: String = row.get(3)?;
            if !matcher.is_empty() {
                let body = row.get_ref(8)?.as_str_or_null()?.unwrap_or_default();
                if !matcher.matches_text(&format!("{name}\n{tried}\n{next}\n{body}")) {
                    continue;
                }
            }
            results.push(BundleSummary {
                id: row.get::<_, String>(0)?.parse()?,
                name,
                tried,
                next,
                entry_count: row.get(6)?,
                revision: row.get(7)?,
                updated_at_ms: row.get(4)?,
                share_id: row
                    .get::<_, Option<String>>(5)?
                    .map(|s| s.parse())
                    .transpose()?,
            });
        }
        results.sort_unstable_by_key(|item| std::cmp::Reverse((item.updated_at_ms, item.id)));
        Ok(results)
    }

    pub fn revoke_bundle(&self, id: Ulid, revision: u64) -> Result<()> {
        let id = id.to_string();
        self.with_immediate_tx(|| {
            let share_id: Option<String> = self
                .conn
                .query_row(
                    "DELETE FROM bundle_shares WHERE id =
                     (SELECT share_id FROM bundle_drafts WHERE bundle_id = ? AND revision = ?)
                     RETURNING id",
                    params![id, revision],
                    |row| row.get(0),
                )
                .optional()?;
            let share_id: Ulid = share_id
                .context("Bundle changed or is no longer shared")?
                .parse()?;
            self.raise_bundle_share_floor(&id, share_id)?;
            let now = now_ms();
            self.conn.execute(
                "UPDATE bundle_versions SET revision = revision + 1, updated_at_ms = ?
                 WHERE bundle_id = ? AND revision = ?",
                params![now, id, revision],
            )?;
            self.prune_bundle_versions(&id)?;
            self.append_local_sync_event(kopipe_core::SyncPayload::BundleRevoke {
                bundle_id: id.parse()?,
                share_id,
                revision: revision + 1,
                updated_at_ms: now,
            })
        })
    }

    pub fn delete_bundle(&self, id: Ulid, revision: u64) -> Result<()> {
        self.with_immediate_tx(|| {
            let changed = self.conn.execute(
                "DELETE FROM bundle_versions WHERE bundle_id = ?1 AND
                 (SELECT MAX(revision) FROM bundle_versions WHERE bundle_id = ?1) = ?2",
                params![id.to_string(), revision],
            )?;
            ensure!(changed > 0, "Bundle changed or was deleted");
            self.retire_sync_item(id)?;
            self.append_local_sync_event(kopipe_core::SyncPayload::BundleDelete {
                bundle_id: id,
                deleted_at_ms: now_ms(),
            })
        })
    }
}

fn read_share_in_dir(dir: &Path, id: Ulid, max_image_bytes: usize) -> Result<Option<SharedBundle>> {
    let path = dir.join("kopipe.db");
    if !path.try_exists()? {
        return Ok(None);
    }
    let mut conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    let tx = conn.transaction()?;
    let supports_shares: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'bundle_shares')",
        [], |row| row.get(0),
    )?;
    if !supports_shares {
        return Ok(None);
    }

    // SQLite can measure BLOBs without loading them. Keep both queries in one WAL snapshot.
    let bytes: usize = tx.query_row(
        "SELECT COALESCE(SUM(length(png)), 0)
         FROM bundle_shares JOIN bundle_entries USING (snapshot) WHERE id = ?",
        [id.to_string()],
        |row| row.get(0),
    )?;
    ensure!(
        bytes <= max_image_bytes,
        "Bundle images exceed the configured size limit"
    );
    let bundle = load_share(&tx, id)?;
    tx.commit()?;
    if let Some(bundle) = &bundle {
        bundle.validate(max_image_bytes)?;
    }
    Ok(bundle)
}

fn load_share(conn: &Connection, id: Ulid) -> Result<Option<SharedBundle>> {
    let mut stmt = conn.prepare(
        "SELECT name, tried, next, kind, body, png, entry_count, ordinal
             FROM bundle_shares JOIN bundle_versions USING (snapshot, bundle_id)
             LEFT JOIN bundle_entries USING (snapshot) WHERE id = ? ORDER BY ordinal",
    )?;
    let mut rows = stmt.query([id.to_string()])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let count: usize = row.get("entry_count")?;
    let mut bundle = SharedBundle {
        id,
        name: row.get(0)?,
        tried: row.get(1)?,
        next: row.get(2)?,
        entries: Vec::new(),
    };
    if row.get::<_, Option<usize>>("ordinal")?.is_some() {
        bundle.entries.push(read_content(row, 0)?);
        while let Some(row) = rows.next()? {
            bundle
                .entries
                .push(read_content(row, bundle.entries.len())?);
        }
    }
    ensure!(bundle.entries.len() == count, "Incomplete shared bundle");
    Ok(Some(bundle))
}

fn read_entry(row: &Row<'_>, ordinal: usize) -> Result<BundleEntry> {
    Ok(BundleEntry {
        history_id: row
            .get::<_, Option<String>>("history_id")?
            .map(|s| s.parse())
            .transpose()?,
        content: read_content(row, ordinal)?,
    })
}

fn read_content(row: &Row<'_>, ordinal: usize) -> Result<BundleContent> {
    ensure!(
        row.get::<_, usize>("ordinal")? == ordinal,
        "Invalid bundle order"
    );
    let raw = row.get_ref("kind")?.as_str()?;
    let kind = ContentKind::parse(raw);
    ensure!(kind.as_str() == raw, "Unknown bundle content type");
    Ok(if kind == ContentKind::Image {
        BundleContent::Image {
            png: row.get_ref("png")?.as_blob()?.into(),
        }
    } else {
        BundleContent::Text {
            kind,
            text: row.get("body")?,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kopipe_core::NewHistoryEntry;

    fn entry(text: &str) -> BundleEntry {
        BundleEntry {
            history_id: None,
            content: BundleContent::Text {
                kind: ContentKind::Text,
                text: text.into(),
            },
        }
    }

    fn draft() -> BundleDraft {
        let mut draft = BundleDraft::new("検索テスト".into());
        draft.tried = "英語では成功".into();
        draft.next = "日本語で再現".into();
        draft.entries = vec![entry("hello"), entry("cargo test")];
        draft
    }

    #[test]
    fn legacy_and_compatibility_bundles_stay_private() -> Result<()> {
        let store = Store::open_in_memory()?;
        let id = Ulid::new();
        let text = "  log\n\n---\n\n### example\n";
        store.conn.execute(
            "INSERT INTO context_bundles VALUES (?, '検索', ?, ?, 100, 200)",
            params![id.to_string(), format!("[\"{}\"]", Ulid::new()), text],
        )?;
        store.migrate()?;
        store.migrate()?;
        let items = store.find_bundles("", false)?;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].updated_at_ms, 200);
        let migrated = store.open_bundle(id)?.unwrap();
        assert_eq!(migrated.entries, [entry(text)]);
        assert!(migrated.share_id.is_none());
        assert!(store.get_shared_bundle(id)?.is_none());
        store.delete_bundle(id, migrated.revision)?;
        store.migrate()?;
        assert!(store.open_bundle(id)?.is_none());

        let created = store.create_context_bundle("Private".into(), Vec::new(), text.into())?;
        assert_eq!(
            store.open_bundle(created.id)?.unwrap().entries,
            [entry(text)]
        );
        assert!(store.get_shared_bundle(created.id)?.is_none());
        Ok(())
    }

    #[test]
    fn read_only_share_lookup_does_not_initialize_or_migrate_legacy_profiles() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("kopipe-upgrade-{}", Ulid::new()));
        let id = Ulid::new();
        assert!(read_share_in_dir(&dir, id, 0)?.is_none());
        assert!(!dir.exists());
        std::fs::create_dir(&dir)?;
        let db = dir.join("kopipe.db");
        {
            let legacy = Connection::open(&db)?;
            legacy.execute_batch(
                "CREATE TABLE context_bundles (
                    id TEXT PRIMARY KEY, name TEXT NOT NULL, item_ids TEXT NOT NULL,
                    combined_text TEXT NOT NULL, created_at_ms INTEGER NOT NULL,
                    updated_at_ms INTEGER NOT NULL);",
            )?;
            legacy.execute(
                "INSERT INTO context_bundles VALUES (?, 'old', '[]', 'verbatim', 1, 2)",
                [id.to_string()],
            )?;
        }
        let before = std::fs::read(&db)?;
        assert!(read_share_in_dir(&dir, id, 0)?.is_none());
        assert_eq!(std::fs::read(&db)?, before);
        assert!(!dir.join("host_id").exists());
        assert!(!dir.join("blobs").exists());
        let share;
        {
            let store = Store::open_in_dir(&dir)?;
            let migrated = store.open_bundle(id)?.unwrap();
            assert_eq!(migrated.entries, [entry("verbatim")]);
            assert!(read_share_in_dir(&dir, id, 0)?.is_none());
            share = store.publish_bundle(&migrated, 0)?.share_id.unwrap();
            let expected = store.get_shared_bundle(share)?;
            assert!(expected.is_some());
            assert_eq!(read_share_in_dir(&dir, share, 0)?, expected);
        }
        assert!(read_share_in_dir(&dir, share, 0)?.is_some());
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn private_changes_do_not_publish_until_confirmed_and_shares_can_be_revoked() -> Result<()> {
        let store = Store::open_in_memory()?;
        let mut pending = draft();
        pending.share_id = Some(Ulid::new());
        let saved = store.save_bundle(&pending)?;
        assert!(saved.share_id.is_none());
        assert!(store.get_shared_bundle(saved.id)?.is_none());
        assert!(
            store
                .get_shared_bundle(pending.share_id.unwrap())?
                .is_none()
        );
        let mut published = store.publish_bundle(&saved, 0)?;
        let first = published.share_id.unwrap();
        assert_ne!(first, saved.id);
        assert!(store.get_shared_bundle(saved.id)?.is_none());
        assert!(store.open_bundle(first)?.is_none());

        published.name = "private change".into();
        published.next.clear();
        published.entries.reverse();
        published.share_id = None;
        let updated = store.save_bundle(&published)?;
        assert_eq!(updated.share_id, Some(first));
        assert_eq!(store.open_bundle(updated.id)?.as_ref(), Some(&updated));
        let shared = store.get_shared_bundle(first)?.unwrap();
        assert_eq!(shared.name, "検索テスト");
        assert_eq!(shared.next, "日本語で再現");
        assert_eq!(
            shared.entries,
            [entry("hello").content, entry("cargo test").content]
        );
        assert!(store.find_bundles("検索", true)?.is_empty());

        let second = store.publish_bundle(&updated, 0)?;
        assert!(store.get_shared_bundle(first)?.is_none());
        let current = second.share_id.unwrap();
        assert_eq!(
            store.get_shared_bundle(current)?.unwrap().entries[0],
            entry("cargo test").content
        );
        let unshared_changes = store.save_bundle(&second)?;
        store.revoke_bundle(second.id, unshared_changes.revision)?;
        assert!(store.get_shared_bundle(current)?.is_none());
        let revoked = store.open_bundle(second.id)?.unwrap();
        assert!(revoked.revision > unshared_changes.revision);
        assert!(revoked.share_id.is_none());
        assert!(store.publish_bundle(&unshared_changes, 0).is_err());
        let published = store.publish_bundle(&revoked, 0)?;
        let saved = store.save_bundle(&published)?;
        store.delete_bundle(saved.id, saved.revision)?;
        assert!(
            store
                .get_shared_bundle(published.share_id.unwrap())?
                .is_none()
        );
        assert!(store.open_bundle(saved.id)?.is_none());
        assert!(store.save_bundle(&saved).is_err());
        Ok(())
    }

    #[test]
    fn invalid_positions_block_reads_but_library_can_revoke_and_delete() -> Result<()> {
        let store = Store::open_in_memory()?;
        let published = store.publish_bundle(&draft(), 0)?;
        let share = published.share_id.unwrap();
        store.conn.execute(
            "UPDATE bundle_entries SET ordinal = 2 WHERE ordinal = 0",
            [],
        )?;
        assert!(store.open_bundle(published.id).is_err());
        assert!(store.get_shared_bundle(share).is_err());
        let summary = store.find_bundles("", false)?.remove(0);
        assert_eq!(summary.share_id, Some(share));
        store.revoke_bundle(summary.id, summary.revision)?;
        assert!(store.get_shared_bundle(share)?.is_none());
        assert!(store.delete_bundle(summary.id, summary.revision).is_err());
        let revoked = store.find_bundles("", false)?.remove(0);
        assert!(revoked.share_id.is_none());
        store.delete_bundle(revoked.id, revoked.revision)?;
        assert!(store.find_bundles("", false)?.is_empty());
        Ok(())
    }

    #[test]
    fn damaged_snapshots_do_not_return_partial_or_mislabeled_materials() -> Result<()> {
        let store = Store::open_in_memory()?;
        let saved = store.publish_bundle(&draft(), 0)?;
        let share = saved.share_id.unwrap();
        store.conn.execute(
            "UPDATE bundle_entries SET kind = 'image/jpg' WHERE ordinal = 0",
            [],
        )?;
        assert!(store.get_shared_bundle(share).is_err());
        store
            .conn
            .execute("DELETE FROM bundle_entries WHERE ordinal = 0", [])?;
        assert!(store.get_shared_bundle(share).is_err());
        assert!(store.open_bundle(saved.id).is_err());
        Ok(())
    }

    #[test]
    fn failed_publication_rolls_back_draft_and_old_share() -> Result<()> {
        let store = Store::open_in_memory()?;
        let saved = store.publish_bundle(&draft(), 0)?;
        let id = saved.share_id.unwrap();
        let original = store.get_shared_bundle(id)?.unwrap();
        store.conn.execute_batch(
            "CREATE TEMP TRIGGER simulate_write_failure BEFORE INSERT ON bundle_shares
             BEGIN SELECT RAISE(ABORT, 'simulated write failure'); END;",
        )?;
        let mut newer = saved.clone();
        newer.name = "edited".into();
        newer.entries.remove(0);
        assert!(store.publish_bundle(&newer, 0).is_err());
        assert_eq!(store.open_bundle(saved.id)?.unwrap(), saved);
        assert_eq!(store.get_shared_bundle(id)?.unwrap(), original);
        Ok(())
    }

    #[test]
    fn simultaneous_editors_cannot_overwrite_a_newer_revision() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("kopipe-edit-{}", Ulid::new()));
        {
            let first = Store::open_in_dir(&dir)?;
            let second = Store::open_in_dir(&dir)?;
            let original = first.publish_bundle(&draft(), 0)?;
            let stale = second.open_bundle(original.id)?.unwrap();
            let mut changed = original.clone();
            changed.tried = "new finding".into();
            let latest = first.save_bundle(&changed)?;
            assert!(second.save_bundle(&stale).is_err());
            assert!(second.publish_bundle(&stale, 0).is_err());
            assert!(second.delete_bundle(stale.id, stale.revision).is_err());
            assert!(second.revoke_bundle(stale.id, stale.revision).is_err());
            assert_eq!(first.open_bundle(original.id)?.unwrap(), latest);
            assert!(
                second
                    .get_shared_bundle(original.share_id.unwrap())?
                    .is_some()
            );
        }
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn search_reopen_and_share_survive_history_purge_and_blob_collection() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("kopipe-library-{}", Ulid::new()));
        let gif =
            b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
        let image = BundleContent::from_image(gif)?;
        let mut draft = draft();
        {
            let store = Store::open_in_dir(&dir)?;
            let source = store.record_history(NewHistoryEntry {
                source: None,
                kind: ContentKind::Image,
                mime_types: vec!["image/gif".into()],
                text_content: Some("private label".into()),
                html_content: None,
                blob_bytes: Some(gif.to_vec()),
                image_width: Some(1),
                image_height: Some(1),
                byte_size: gif.len() as u64,
                content_hash: "source".into(),
            })?;
            draft.entries.insert(
                1,
                BundleEntry {
                    history_id: Some(source.id),
                    content: image.clone(),
                },
            );
            draft = store.save_bundle(&draft)?;
            assert!(store.soft_delete(source.id)?);
            assert!(store.purge_history_item(source.id)?);
            assert!(store.blobs().get(&source.blob_hash.unwrap())?.is_none());
            store.save_bundle(&BundleDraft::new("other work".into()))?;
        }
        {
            let store = Store::open_in_dir(&dir)?;
            for query in ["kensaku", "へっぉ", "英語", "日本語", "cargo 検索"] {
                let found = store.find_bundles(query, true)?;
                assert_eq!(found.len(), 1, "{query}");
                assert_eq!(found[0].id, draft.id);
                assert_eq!(found[0].entry_count, 3);
            }
            assert!(store.find_bundles("kensaku", false)?.is_empty());
            assert_eq!(store.open_bundle(draft.id)?.unwrap(), draft);
            assert!(store.publish_bundle(&draft, 0).is_err());
            assert_eq!(store.open_bundle(draft.id)?.unwrap(), draft);
            draft = store.publish_bundle(&draft, 1024)?;
        }
        {
            let store = Store::open_in_dir(&dir)?;
            let id = draft.share_id.unwrap();
            assert!(read_share_in_dir(&dir, id, 0).is_err());
            let shared = read_share_in_dir(&dir, id, 1024)?.unwrap();
            store.conn.execute(
                "UPDATE bundle_entries SET png = zeroblob(10) WHERE kind = 'image'",
                [],
            )?;
            assert!(read_share_in_dir(&dir, id, 1024).is_err());
            assert_eq!(
                shared.entries,
                [entry("hello").content, image, entry("cargo test").content]
            );
            assert_eq!(shared.tried, "英語では成功");
            assert_eq!(shared.next, "日本語で再現");
        }
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn notes_only_bundle_without_entries_can_be_shared_and_read() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("kopipe-bundle-empty-{}", Ulid::new()));
        let store = Store::open_in_dir(&dir)?;
        let mut notes = BundleDraft::new("Handoff note".into());
        notes.tried = "Checked daemon logs".into();
        notes.next = "Enable Tailscale sync".into();
        let published = store.publish_bundle(&notes, 0)?;
        let share_id = published.share_id.expect("share id");
        let shared = store.get_shared_bundle(share_id)?.expect("shared bundle");
        assert_eq!(shared.name, "Handoff note");
        assert_eq!(shared.tried, "Checked daemon logs");
        assert_eq!(shared.next, "Enable Tailscale sync");
        assert!(shared.entries.is_empty());

        let readonly = read_share_in_dir(&dir, share_id, 0)?.expect("readonly shared bundle");
        assert_eq!(readonly, shared);
        drop(store);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
}
