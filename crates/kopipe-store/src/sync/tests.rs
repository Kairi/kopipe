use super::*;
use kopipe_core::{NewHistoryEntry, SyncConfig};

#[test]
fn rich_text_sync_checks_markup_before_sending_or_ingesting() -> Result<()> {
    let source = Store::open_in_memory()?;
    let dest = Store::open_in_memory()?;
    let cfg = SyncConfig { enabled: true, ..Default::default() };
    let privacy = PrivacyConfig::default();
    let mut restrictive = privacy.clone();
    restrictive.secret_patterns.push("internal-only".into());
    let mut entry = NewHistoryEntry::text("browser", "Notes", "hello".into());
    entry.html_content = Some("<a href='/internal-only'>hello</a>".into());
    let item = source.record_history(entry)?;
    let seqs = dest.sync_host_seqs()?;
    assert!(source.sync_events_to_push(&seqs, &cfg, &restrictive, 100)?.is_empty());
    let events = source.sync_events_to_push(&seqs, &cfg, &privacy, 100)?;
    let result = dest.ingest_remote_events(&events, &cfg, &restrictive)?;
    assert_eq!(result.rejected_ids.len(), 1);
    assert!(dest.get_history_item(item.id)?.is_none());
    let result = dest.ingest_remote_events(&events, &cfg, &privacy)?;
    assert_eq!(result.newest_remote_history.unwrap().html_content, item.html_content);
    assert_eq!(dest.get_history_item(item.id)?.unwrap().html_content, item.html_content);
    pause();
    source.update_history_text(item.id, "updated".into())?;
    send(&source, &dest)?;
    let edited = dest.get_history_item(item.id)?.unwrap();
    assert_eq!(edited.text_content.as_deref(), Some("updated"));
    assert!(edited.html_content.is_none());
    Ok(())
}

#[test]
fn offline_sync_roundtrip_excludes_secrets_and_syncs_history_snippets_bundles() -> Result<()> {
    let omarchy = Store::open_in_memory()?;
    let omatop = Store::open_in_memory()?;
    let sync_cfg = SyncConfig {
        enabled: true,
        ..Default::default()
    };
    let privacy = PrivacyConfig::default();

    // Omarchy records a normal clip, a snippet, a notes-only shared bundle, and a secret.
    let clip = omarchy.record_history(NewHistoryEntry::text(
        "foot",
        "terminal",
        "hello from omarchy".to_string(),
    ))?;
    let snippet = omarchy.upsert_snippet(
        None,
        Some("Work"),
        "Greeting".into(),
        "Hi there!".into(),
        Some("hi".into()),
    )?;
    let mut draft = BundleDraft::new("Sync test bundle".into());
    draft.tried = "Checked tailscale".into();
    draft.next = "Verify omatop".into();
    let published = omarchy.publish_bundle(&draft, 0)?;

    // Secrets must NEVER appear in sync_events.
    let _secret = omarchy.record_secret(
        "GitHub Token".into(),
        "github_pat".into(),
        "ghp_1234567890abcdefghijklmnopqrstuvwxyz".into(),
        Some("foot".into()),
        24,
    )?;

    let hub_seqs = omatop.sync_host_seqs()?;
    let to_push = omarchy.sync_events_to_push(&hub_seqs, &sync_cfg, &privacy, 100)?;
    assert!(to_push.len() >= 3);
    // Ensure zero secret content in pushed events.
    for ev in &to_push {
        let serialized = serde_json::to_string(ev)?;
        assert!(!serialized.contains("ghp_1234567890abcdefghijklmnopqrstuvwxyz"));
    }

    // Ingest on omatop (and verify idempotency on second call).
    let first = omatop.ingest_remote_events(&to_push, &sync_cfg, &privacy)?;
    assert_eq!(first.accepted, to_push.len());
    assert_eq!(
        first.newest_remote_history.as_ref().map(|h| h.id),
        Some(clip.id)
    );
    let second = omatop.ingest_remote_events(&to_push, &sync_cfg, &privacy)?;
    assert_eq!(second.accepted, 0);
    assert_eq!(second.skipped, to_push.len());

    // Verify materialized data on omatop.
    let synced_clip = omatop.get_history_item(clip.id)?.expect("synced clip");
    assert_eq!(synced_clip.text_content.as_deref(), Some("hello from omarchy"));

    let synced_snippets = omatop.list_snippets("")?;
    assert!(synced_snippets.snippets.iter().any(|s| s.id == snippet.id));

    let share_id = published.share_id.expect("share id");
    let synced_bundle = omatop.get_shared_bundle(share_id)?.expect("synced shared bundle");
    assert_eq!(synced_bundle.name, "Sync test bundle");
    assert!(synced_bundle.entries.is_empty());

    // Verify omatop has ZERO secrets.
    assert!(omatop.list_secrets("")?.is_empty());

    // Verify shell command sync event works and rejects secrets.
    assert!(omarchy.record_shell_sync_event(
        "cargo test".into(),
        "zsh".into(),
        Some("/home/kairi/kopipe".into()),
        12345,
        &privacy,
    )?);
    assert!(!omarchy.record_shell_sync_event(
        "export GH_TOKEN=ghp_1234567890abcdefghijklmnopqrstuvwxyz".into(),
        "zsh".into(),
        None,
        12346,
        &privacy,
    )?);
    let seqs_after = omatop.sync_host_seqs()?;
    let shell_events = omarchy.sync_events_to_push(&seqs_after, &sync_cfg, &privacy, 100)?;
    let shell_ingest = omatop.ingest_remote_events(&shell_events, &sync_cfg, &privacy)?;
    assert_eq!(shell_ingest.remote_shell_commands.len(), 1);
    assert_eq!(shell_ingest.remote_shell_commands[0].command, "cargo test");
    Ok(())
}

#[test]
fn purging_history_preserves_monotonic_seq_and_ignores_text_mentions() -> Result<()> {
    let host_a = Store::open_in_memory()?;
    let host_b = Store::open_in_memory()?;
    let sync_cfg = SyncConfig {
        enabled: true,
        ..Default::default()
    };
    let privacy = PrivacyConfig::default();

    // Record clip A, then clip B whose text mentions clip A's quoted ULID.
    let clip_a = host_a.record_history(NewHistoryEntry::text(
        "foot",
        "term",
        "sensitive-to-purge".into(),
    ))?;
    let clip_b = host_a.record_history(NewHistoryEntry::text(
        "foot",
        "term",
        format!("reference log mentioning \"{}\"", clip_a.id),
    ))?;

    // Sync both to host_b first so host_b knows clip_a's seq.
    let initial_events =
        host_a.sync_events_to_push(&host_b.sync_host_seqs()?, &sync_cfg, &privacy, 100)?;
    let initial_ids: Vec<_> = initial_events.iter().map(|e| e.id).collect();
    host_b.ingest_remote_events(&initial_events, &sync_cfg, &privacy)?;
    host_a.mark_sync_events_pushed(&initial_ids)?;

    // Record clip C as the highest-seq local event, sync it, then soft-delete and purge it.
    let clip_c = host_a.record_history(NewHistoryEntry::text(
        "foot",
        "term",
        "latest-clip-to-purge".into(),
    ))?;
    let c_events =
        host_a.sync_events_to_push(&host_b.sync_host_seqs()?, &sync_cfg, &privacy, 100)?;
    let c_ids: Vec<_> = c_events.iter().map(|e| e.id).collect();
    host_b.ingest_remote_events(&c_events, &sync_cfg, &privacy)?;
    host_a.mark_sync_events_pushed(&c_ids)?;
    let seq_before_purge = host_a.sync_host_seqs()?[host_a.host_id()];

    // Soft-delete and permanently purge clip A and clip C on host_a.
    assert!(host_a.soft_delete(clip_a.id)?);
    assert!(host_a.purge_history_item(clip_a.id)?);
    assert!(host_a.soft_delete(clip_c.id)?);
    assert!(host_a.purge_history_item(clip_c.id)?);

    // Sequence number must strictly increase even after deleting the highest-seq event.
    let seq_after_purge = host_a.sync_host_seqs()?[host_a.host_id()];
    assert!(seq_after_purge > seq_before_purge);

    // Clip B's HistoryUpsert must remain intact in sync_events despite containing clip A's ULID in text.
    let remaining_payloads: Vec<String> = {
        let mut stmt = host_a.conn.prepare("SELECT payload FROM sync_events")?;
        stmt.query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    assert!(
        remaining_payloads
            .iter()
            .all(|p| !p.contains("sensitive-to-purge") && !p.contains("latest-clip-to-purge"))
    );
    assert!(
        remaining_payloads
            .iter()
            .any(|p| p.contains(&format!("reference log mentioning \\\"{}\\\"", clip_a.id)))
    );

    // Pushing the purge tombstones to host_b propagates deletion cleanly.
    let purge_events =
        host_a.sync_events_to_push(&host_b.sync_host_seqs()?, &sync_cfg, &privacy, 100)?;
    assert!(!purge_events.is_empty());
    host_b.ingest_remote_events(&purge_events, &sync_cfg, &privacy)?;
    assert!(host_b.get_history_item(clip_a.id)?.is_none());
    assert!(host_b.get_history_item(clip_c.id)?.is_none());
    assert!(host_b.get_history_item(clip_b.id)?.is_some());

    // Purging a remote-origin clip on host_b must not regress host_a's watermark on host_b.
    let remote_seq_before = host_b.sync_host_seqs()?[host_a.host_id()];
    assert!(host_b.soft_delete(clip_b.id)?);
    assert!(host_b.purge_history_item(clip_b.id)?);
    let remote_seq_after = host_b.sync_host_seqs()?[host_a.host_id()];
    assert_eq!(remote_seq_after, remote_seq_before);
    Ok(())
}

#[test]
fn compact_sync_events_prunes_old_synced_rows_protects_unsynced_and_preserves_watermarks()
-> Result<()> {
    let client = Store::open_in_memory()?;
    let remote = Store::open_in_memory()?;
    let sync_cfg = SyncConfig {
        enabled: true,
        ..Default::default()
    };
    let privacy = PrivacyConfig::default();

    // Create 5 local events on client, mark first 4 synced, leave 5th unsynced (offline).
    for i in 0..5 {
        client.record_history(NewHistoryEntry::text(
            "ghostty",
            "term",
            format!("local-clip-{i}"),
        ))?;
    }
    let all_local =
        client.sync_events_to_push(&BTreeMap::new(), &sync_cfg, &privacy, 100)?;
    assert_eq!(all_local.len(), 5);
    let synced_ids: Vec<_> = all_local[..4].iter().map(|e| e.id).collect();
    client.mark_sync_events_pushed(&synced_ids)?;

    // Backdate the first 2 synced events to 45 days ago.
    let now = now_ms();
    let old_ts = now - 45 * 86_400_000;
    for id in &synced_ids[..2] {
        client.conn.execute(
            "UPDATE sync_events SET timestamp_ms = ?1 WHERE id = ?2",
            params![old_ts, id.to_string()],
        )?;
    }

    // Also ingest 3 remote events from another machine.
    for i in 0..3 {
        remote.record_history(NewHistoryEntry::text(
            "foot",
            "hub",
            format!("remote-clip-{i}"),
        ))?;
    }
    let remote_events =
        remote.sync_events_to_push(&BTreeMap::new(), &sync_cfg, &privacy, 100)?;
    client.ingest_remote_events(&remote_events, &sync_cfg, &privacy)?;

    let seqs_before = client.sync_host_seqs()?;
    assert_eq!(client.sync_pending_count()?, 1);
    assert_eq!(client.sync_total_count()?, 8);

    // Client compaction: retention 30 days, max 2 synced events, protect unsynced local.
    let pruned = client.compact_sync_events_at(2, 30, false, now)?;
    // 2 old synced removed by age, then 5 remaining synced trimmed to 2 -> 3 more removed = 5 total.
    assert_eq!(pruned, 5);
    // 2 synced + 1 protected unsynced local = 3 total rows remaining.
    assert_eq!(client.sync_total_count()?, 3);
    assert_eq!(client.sync_pending_count()?, 1);

    // Watermarks must NOT regress after compaction!
    assert_eq!(client.sync_host_seqs()?, seqs_before);

    // New local event gets strictly monotonic seq > previous max.
    client.record_history(NewHistoryEntry::text("ghostty", "term", "after-compact".into()))?;
    let local_seq_after = client.sync_host_seqs()?[client.host_id()];
    assert_eq!(local_seq_after, seqs_before[client.host_id()] + 1);

    // Re-ingesting already-compacted remote events must be skipped (idempotent).
    let reingest = client.ingest_remote_events(&remote_events, &sync_cfg, &privacy)?;
    assert_eq!(reingest.accepted, 0);
    assert_eq!(reingest.skipped, remote_events.len());

    // Hub mode (`include_unsynced_local = true`) can also cap local rows while keeping watermarks.
    let hub_seqs_before = client.sync_host_seqs()?;
    let hub_pruned = client.compact_sync_events_at(1, 0, true, now)?;
    assert!(hub_pruned >= 1);
    assert_eq!(client.sync_total_count()?, 1);
    assert_eq!(client.sync_host_seqs()?, hub_seqs_before);
    Ok(())
}

#[test]
fn sync_peers_tracks_remote_syncs_backfills_and_survives_compaction() -> Result<()> {
    let client = Store::open_in_memory()?;
    let hub = Store::open_in_memory()?;
    let sync_cfg = SyncConfig {
        enabled: true,
        ..Default::default()
    };
    let privacy = PrivacyConfig::default();

    hub.record_history(NewHistoryEntry::text(
        "foot",
        "hub",
        "from-hub-1".into(),
    ))?;
    hub.record_history(NewHistoryEntry::text(
        "foot",
        "hub",
        "from-hub-2".into(),
    ))?;
    let hub_events = hub.sync_events_to_push(&BTreeMap::new(), &sync_cfg, &privacy, 100)?;
    assert_eq!(hub_events.len(), 2);

    // Ingesting remote events records the remote peer automatically and ignores self.
    client.ingest_remote_events(&hub_events, &sync_cfg, &privacy)?;
    let peers = client.list_sync_peers()?;
    assert_eq!(peers.len(), 1);
    assert_eq!(peers[0].host_id, hub.host_id());
    assert_eq!(peers[0].total_events, 2);

    // Recording self host_id is a no-op; recording hub role + 0-event heartbeat preserves total_events and advances timestamp.
    let later_ts = peers[0].last_synced_at_ms + 15_000;
    client.record_sync_peer(&SyncPeerUpdate {
        host_id: client.host_id(),
        hostname: client.hostname(),
        role: "client",
        synced_at_ms: later_ts,
        last_pushed_events: 5,
        last_pulled_events: 5,
        total_events_delta: 10,
    })?;
    client.record_sync_peer(&SyncPeerUpdate {
        host_id: hub.host_id(),
        hostname: "omarchy-hub",
        role: "hub",
        synced_at_ms: later_ts,
        last_pushed_events: 0,
        last_pulled_events: 0,
        total_events_delta: 0,
    })?;
    let updated = client.list_sync_peers()?;
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0].hostname, "omarchy-hub");
    assert_eq!(updated[0].role, "hub");
    assert_eq!(updated[0].last_synced_at_ms, later_ts);
    assert_eq!(updated[0].total_events, 2);

    // Re-running migration backfills remote peers from sync_events when sync_peers is empty.
    client.conn.execute("DELETE FROM sync_peers", [])?;
    assert!(client.list_sync_peers()?.is_empty());
    client.migrate_sync()?;
    let backfilled = client.list_sync_peers()?;
    assert_eq!(backfilled.len(), 1);
    assert_eq!(backfilled[0].host_id, hub.host_id());
    assert_eq!(backfilled[0].total_events, 2);

    // Compaction removes old rows from sync_events without losing sync_peers history.
    let future = now_ms() + 60 * 86_400_000;
    let pruned = client.compact_sync_events_at(100, 30, true, future)?;
    assert_eq!(pruned, 2);
    assert_eq!(client.sync_total_count()?, 0);
    let after_compact = client.list_sync_peers()?;
    assert_eq!(after_compact.len(), 1);
    assert_eq!(after_compact[0].host_id, hub.host_id());
    Ok(())
}

#[test]
fn relay_only_store_preserves_opaque_envelopes_and_blobs_without_plaintext() -> Result<()> {
    let client_a = Store::open_in_memory()?;
    let relay_hub = Store::open_in_memory()?;
    let client_b = Store::open_in_memory()?;
    let sync_cfg = SyncConfig {
        enabled: true,
        ..Default::default()
    };
    let privacy = PrivacyConfig::default();

    let key = crate::key_store::generate_random_key()?;
    let cipher = crate::SyncCipher::from_bytes(&key)?;

    // Client A records a text clip and an image blob.
    let clip = client_a.record_history(NewHistoryEntry::text(
        "foot",
        "term",
        "zero-knowledge-secret-note".into(),
    ))?;
    let png = b"\x89PNG\r\n\x1a\nopaque-image-payload";
    let plain_hash = client_a.blobs().put(png)?;
    let (wire_id, enc_blob) = cipher.encrypt_blob(&plain_hash, png)?;

    let plain_events =
        client_a.sync_events_to_push(&BTreeMap::new(), &sync_cfg, &privacy, 100)?;
    let encrypted: Vec<EncryptedSyncEvent> = plain_events
        .iter()
        .map(|e| cipher.encrypt_event(e))
        .collect::<Result<_>>()?;

    // Relay Hub ingests opaque envelopes (idempotent) + opaque blob without holding the Sync Key.
    let first = relay_hub.ingest_relay_events(&encrypted)?;
    assert_eq!(first.accepted, encrypted.len());
    let second = relay_hub.ingest_relay_events(&encrypted)?;
    assert_eq!(second.accepted, 0);
    assert_eq!(second.skipped, encrypted.len());

    relay_hub.put_opaque_relay_blob(&wire_id, &enc_blob, 0)?;
    assert!(relay_hub.has_opaque_relay_blob(&wire_id));
    // Plaintext gc_blobs must NOT remove relay blobs!
    relay_hub.gc_blobs()?;
    assert!(relay_hub.has_opaque_relay_blob(&wire_id));

    // Verify zero plaintext leaked into relay_hub tables.
    assert_eq!(relay_hub.history_count()?, 0);
    let stored_payloads: Vec<String> = {
        let mut stmt = relay_hub.conn.prepare("SELECT payload FROM sync_events")?;
        stmt.query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    assert!(stored_payloads.iter().all(|p| p.is_empty()));
    let stored_blob = relay_hub
        .get_opaque_relay_blob(&wire_id)?
        .expect("opaque blob");
    assert!(!stored_blob.windows(png.len()).any(|w| w == png));

    // Client B pulls opaque envelopes and blob from relay_hub and decrypts them.
    let (pulled, has_more) = relay_hub.relay_events_since(&BTreeMap::new(), 100)?;
    assert!(!has_more);
    assert_eq!(pulled.len(), encrypted.len());
    let decrypted: Vec<SyncEvent> = pulled
        .iter()
        .map(|e| cipher.decrypt_event(e))
        .collect::<Result<_>>()?;
    client_b.ingest_remote_events(&decrypted, &sync_cfg, &privacy)?;
    assert_eq!(
        client_b.get_history_item(clip.id)?.unwrap().text_content.as_deref(),
        Some("zero-knowledge-secret-note")
    );
    let (dec_hash, dec_png) = cipher.decrypt_blob(&wire_id, &stored_blob)?;
    assert_eq!(dec_hash, plain_hash);
    assert_eq!(dec_png, png);

    // Normal Hub blob index roundtrip.
    client_b.register_sync_blob_id(&wire_id, &plain_hash)?;
    assert_eq!(
        client_b.resolve_sync_blob_plain_hash(&wire_id)?,
        Some(plain_hash)
    );

    // Relay purge drops prior encrypted envelopes matching the keyed item_token while keeping tombstone.
    assert!(client_a.soft_delete(clip.id)?);
    assert!(client_a.purge_history_item(clip.id)?);
    let purge_plain =
        client_a.sync_events_to_push(&relay_hub.sync_host_seqs()?, &sync_cfg, &privacy, 100)?;
    let purge_enc: Vec<EncryptedSyncEvent> = purge_plain
        .iter()
        .map(|e| cipher.encrypt_event(e))
        .collect::<Result<_>>()?;
    relay_hub.ingest_relay_events(&purge_enc)?;
    let (after_purge, _) = relay_hub.relay_events_since(&BTreeMap::new(), 100)?;
    let still_has_plaintext = after_purge
        .iter()
        .filter_map(|e| cipher.decrypt_event(e).ok())
        .any(|e| serde_json::to_string(&e.payload).unwrap_or_default().contains("zero-knowledge-secret-note"));
    assert!(!still_has_plaintext, "relay hub must drop prior encrypted envelopes on purge");
    Ok(())
}

#[test]
fn push_scans_past_100_disabled_or_secret_events_and_pull_advances_cursor_past_rejected_secrets()
-> Result<()> {
    let dir = tempfile::tempdir()?;
    let sender = Store::open_in_dir(dir.path())?;
    let privacy = PrivacyConfig::default();

    // 100 disabled shell events followed by 1 enabled history event.
    for i in 0..100 {
        sender.record_shell_sync_event(format!("echo {i}"), "zsh".into(), None, i, &privacy)?;
    }
    let delete_id = Ulid::new();
    sender.append_local_sync_event(SyncPayload::HistoryDelete {
        id: delete_id,
        deleted_at_ms: 1,
    })?;
    let cfg = SyncConfig {
        sync_shell_history: false,
        sync_history: true,
        ..Default::default()
    };
    let to_push = sender.sync_events_to_push(&BTreeMap::new(), &cfg, &privacy, 100)?;
    assert_eq!(to_push.len(), 1);
    assert!(matches!(to_push[0].payload, SyncPayload::HistoryDelete { id, .. } if id == delete_id));

    // Receiver rejects 100 secret events via custom pattern -> watermark MUST advance to 100
    // AND rejected_ids MUST be distinct from duplicate_ids.
    let receiver = Store::open_in_memory()?;
    let evs: Vec<SyncEvent> = (1..=100)
        .map(|i| SyncEvent {
            id: Ulid::new(),
            host_id: "peer".into(),
            hostname: "peer".into(),
            tag: SyncTag::Shell,
            seq: i,
            timestamp_ms: i,
            payload: SyncPayload::ShellCommand {
                command: format!(
                    "export AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPL{}",
                    (b'A' + (i % 26) as u8) as char
                ),
                shell: "zsh".into(),
                cwd: None,
                timestamp_ms: i,
            },
        })
        .collect();
    let res = receiver.ingest_remote_events(&evs, &SyncConfig::default(), &privacy)?;
    assert_eq!(res.skipped, 100);
    assert_eq!(res.rejected_ids.len(), 100);
    assert!(res.duplicate_ids.is_empty());
    assert_eq!(receiver.sync_host_seqs()?.get("peer"), Some(&100));
    Ok(())
}

fn send(from: &Store, to: &Store) -> Result<()> {
    let (events, _) = from.sync_events_since(&to.sync_host_seqs()?, 500, &SyncConfig::default(), &PrivacyConfig::default())?;
    to.ingest_remote_events(&events, &SyncConfig::default(), &PrivacyConfig::default())?;
    Ok(())
}

/// Every event of the given machines, in the given order.
fn deliver(hosts: &[&Store], to: &Store) -> Result<()> {
    for host in hosts {
        let (events, _) = host.sync_events_since(&BTreeMap::new(), 500, &SyncConfig::default(), &PrivacyConfig::default())?;
        let own: Vec<_> = events.into_iter().filter(|ev| ev.host_id == host.host_id()).collect();
        to.ingest_remote_events(&own, &SyncConfig::default(), &PrivacyConfig::default())?;
    }
    Ok(())
}

fn draft(name: &str) -> BundleDraft {
    let mut draft = BundleDraft::new(name.into());
    draft.tried = "x".into();
    draft
}

fn shared_name(store: &Store, id: Ulid) -> Result<Option<String>> {
    Ok(store.get_shared_bundle(id)?.map(|bundle| bundle.name))
}

#[test]
fn a_private_draft_never_replaces_the_published_version_on_other_machines() -> Result<()> {
    let (a, b, c) = (Store::open_in_memory()?, Store::open_in_memory()?, Store::open_in_memory()?);
    let mut saved = a.publish_bundle(&draft("public"), 0)?;
    let share = saved.share_id.unwrap();
    send(&a, &b)?;
    std::thread::sleep(std::time::Duration::from_millis(5));
    saved.name = "private".into();
    a.save_bundle(&saved)?;
    send(&a, &b)?;
    // An edit on the other machine keeps the share too.
    std::thread::sleep(std::time::Duration::from_millis(5));
    let mut on_b = b.open_bundle(saved.id)?.unwrap();
    assert_eq!(on_b.name, "private");
    on_b.name = "newest".into();
    b.save_bundle(&on_b)?;
    send(&b, &a)?;
    // The newest draft can arrive before the published version.
    deliver(&[&b, &a], &c)?;
    for store in [&a, &b, &c] {
        assert_eq!(shared_name(store, share)?.as_deref(), Some("public"));
        assert_eq!(store.open_bundle(saved.id)?.unwrap().name, "newest");
    }

    // A backfill alone carries both versions.
    a.conn.execute("DELETE FROM sync_events", [])?;
    a.backfill_sync_events(&PrivacyConfig::default())?;
    let fresh = Store::open_in_memory()?;
    send(&a, &fresh)?;
    assert_eq!(shared_name(&fresh, share)?.as_deref(), Some("public"));
    assert_eq!(fresh.open_bundle(saved.id)?.unwrap().name, "newest");
    Ok(())
}

#[test]
fn published_versions_older_than_the_draft_can_be_sent_on() -> Result<()> {
    let (a, b, c) = (Store::open_in_memory()?, Store::open_in_memory()?, Store::open_in_memory()?);
    let first = a.publish_bundle(&draft("one"), 0)?;
    let second = a.publish_bundle(&BundleDraft { name: "two".into(), ..first }, 0)?;
    send(&a, &b)?;
    std::thread::sleep(std::time::Duration::from_millis(5));
    b.save_bundle(&BundleDraft { name: "draft".into(), ..b.open_bundle(second.id)?.unwrap() })?;
    deliver(&[&b, &a], &c)?;
    c.backfill_sync_events(&PrivacyConfig::default())?;
    let fresh = Store::open_in_memory()?;
    deliver(&[&c], &fresh)?;
    for store in [&c, &fresh] {
        assert_eq!(shared_name(store, second.share_id.unwrap())?.as_deref(), Some("two"));
        assert_eq!(store.open_bundle(second.id)?.unwrap().name, "draft");
    }
    Ok(())
}

#[test]
fn a_stopped_share_stays_stopped_in_any_delivery_order() -> Result<()> {
    let (a, b) = (Store::open_in_memory()?, Store::open_in_memory()?);
    let first = a.publish_bundle(&draft("n"), 0)?;
    send(&a, &b)?;
    // B replaces the share, then stops it.
    let second = b.publish_bundle(&b.open_bundle(first.id)?.unwrap(), 0)?;
    b.revoke_bundle(second.id, second.revision)?;
    send(&b, &a)?;
    let shares = [first.share_id.unwrap(), second.share_id.unwrap()];
    for order in [[&a, &b], [&b, &a]] {
        let c = Store::open_in_memory()?;
        deliver(&order, &c)?;
        deliver(&order, &c)?;
        a.backfill_sync_events(&PrivacyConfig::default())?;
        deliver(&[&a], &c)?;
        for share in shares {
            assert_eq!(shared_name(&c, share)?, None);
            assert_eq!(shared_name(&a, share)?, None);
        }
        assert!(c.open_bundle(first.id)?.is_some());
    }

    // Sharing again works, and the earlier stop does not reach the new share.
    let again = a.publish_bundle(&a.open_bundle(first.id)?.unwrap(), 0)?.share_id.unwrap();
    assert!(shares.iter().all(|old| *old < again));
    for order in [[&a, &b], [&b, &a]] {
        let c = Store::open_in_memory()?;
        deliver(&order, &c)?;
        assert!(c.get_shared_bundle(again)?.is_some());
    }

    // Deleting the bundle also wins over an old copy.
    let current = a.open_bundle(first.id)?.unwrap();
    a.delete_bundle(current.id, current.revision)?;
    b.backfill_sync_events(&PrivacyConfig::default())?;
    send(&b, &a)?;
    let c = Store::open_in_memory()?;
    deliver(&[&a, &b], &c)?;
    for store in [&a, &c] {
        assert!(store.open_bundle(first.id)?.is_none());
        assert!(store.get_shared_bundle(again)?.is_none());
    }
    Ok(())
}

#[test]
fn a_purged_clip_does_not_come_back_from_an_offline_machine() -> Result<()> {
    let (a, hub, b) = (Store::open_in_memory()?, Store::open_in_memory()?, Store::open_in_memory()?);
    let id = a
        .record_history(kopipe_core::NewHistoryEntry::text("a", "b", "gone-for-good".into()))?
        .id;
    send(&a, &hub)?;
    send(&hub, &b)?;
    std::thread::sleep(std::time::Duration::from_millis(5));
    a.soft_delete(id)?;
    assert!(a.purge_history_item(id)?);
    send(&a, &hub)?;
    // The Hub forgets the purge event itself, but not the purge.
    hub.compact_sync_events_at(0, 1, true, now_ms() + 2 * 86_400_000)?;

    b.backfill_sync_events(&PrivacyConfig::default())?;
    send(&b, &hub)?;
    send(&b, &a)?;
    let fresh = Store::open_in_memory()?;
    send(&hub, &fresh)?;
    for store in [&a, &hub, &fresh] {
        assert!(store.get_history_item(id)?.is_none());
        let logged: i64 = store.conn.query_row(
            "SELECT COUNT(*) FROM sync_events WHERE payload LIKE '%gone-for-good%'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(logged, 0);
    }
    // The skipped event still moves the cursor, so it is not sent again.
    assert_eq!(hub.sync_host_seqs()?[b.host_id()], b.sync_host_seqs()?[b.host_id()]);
    Ok(())
}

#[test]
fn a_full_relay_deletes_its_oldest_images() -> Result<()> {
    let relay = Store::open_in_memory()?;
    let id = |digit: &str| digit.repeat(64);
    let pause = || std::thread::sleep(std::time::Duration::from_millis(20));
    for digit in ["a", "b", "c"] {
        relay.put_opaque_relay_blob(&id(digit), &[0; 100], 300)?;
        pause();
    }
    // Referred to again, so "b" is now the oldest.
    assert!(relay.touch_opaque_relay_blob(&id("a")));
    pause();
    relay.put_opaque_relay_blob(&id("d"), &[0; 100], 300)?;
    let held = |relay: &Store| ["a", "b", "c", "d", "e"].map(|digit| relay.has_opaque_relay_blob(&id(digit)));
    assert_eq!(held(&relay), [true, false, true, true, false]);
    // No limit keeps everything, and a lower limit applies to the next image.
    relay.put_opaque_relay_blob(&id("b"), &[0; 100], 0)?;
    assert_eq!(held(&relay), [true, true, true, true, false]);
    pause();
    relay.put_opaque_relay_blob(&id("e"), &[0; 100], 200)?;
    assert_eq!(held(&relay), [false, true, false, false, true]);
    Ok(())
}

#[test]
fn a_relay_refuses_an_old_copy_of_a_purged_clip() -> Result<()> {
    let relay = Store::open_in_memory()?;
    let (a, b) = (Store::open_in_memory()?, Store::open_in_memory()?);
    let cipher = crate::sync_crypto::SyncCipher::from_bytes(&[7; 32])?;
    let relay_from = |store: &Store| -> Result<SyncIngestResult> {
        let (events, _) = store.sync_events_since(&BTreeMap::new(), 500, &SyncConfig::default(), &PrivacyConfig::default())?;
        let own = events.iter().filter(|ev| ev.host_id == store.host_id());
        relay.ingest_relay_events(&own.map(|ev| cipher.encrypt_event(ev)).collect::<Result<Vec<_>>>()?)
    };
    let id = a
        .record_history(kopipe_core::NewHistoryEntry::text("a", "b", "gone".into()))?
        .id;
    send(&a, &b)?;
    a.soft_delete(id)?;
    a.purge_history_item(id)?;
    relay_from(&a)?;
    b.backfill_sync_events(&PrivacyConfig::default())?;
    assert_eq!(relay_from(&b)?.accepted, 0);
    Ok(())
}

fn logged(store: &Store, text: &str) -> Result<i64> {
    Ok(store.conn.query_row(
        "SELECT COUNT(*) FROM sync_events WHERE payload LIKE '%' || ?1 || '%'",
        [text],
        |row| row.get(0),
    )?)
}

fn pause() {
    std::thread::sleep(std::time::Duration::from_millis(5));
}

#[test]
fn deleted_snippets_and_bundles_leave_every_log_and_stay_deleted() -> Result<()> {
    let (a, hub, b) = (Store::open_in_memory()?, Store::open_in_memory()?, Store::open_in_memory()?);
    let snippet = a.upsert_snippet(None, None, "t".into(), "body-gone".into(), None)?;
    let bundle = a.publish_bundle(&draft("bundle-gone"), 0)?;
    send(&a, &hub)?;
    send(&hub, &b)?;
    assert!(a.delete_snippet(snippet.id)?);
    a.delete_bundle(bundle.id, bundle.revision)?;
    send(&a, &hub)?;
    b.backfill_sync_events(&PrivacyConfig::default())?;
    send(&b, &hub)?;
    send(&b, &a)?;
    for store in [&a, &hub] {
        assert_eq!(logged(store, "body-gone")? + logged(store, "bundle-gone")?, 0);
        assert!(store.list_snippets("")?.snippets.is_empty());
        assert!(store.open_bundle(bundle.id)?.is_none());
    }
    // An editor that was still open saves a separate snippet, which syncs.
    let again = a.upsert_snippet(Some(snippet.id), None, "t".into(), "kept".into(), None)?;
    assert_ne!(again.id, snippet.id);
    send(&a, &hub)?;
    assert_eq!(hub.list_snippets("")?.snippets[0].body, "kept");
    Ok(())
}

#[test]
fn using_an_item_does_not_hide_an_edit_from_another_machine() -> Result<()> {
    let (a, b) = (Store::open_in_memory()?, Store::open_in_memory()?);
    let clip = a.record_history(kopipe_core::NewHistoryEntry::text("a", "b", "v1".into()))?.id;
    let snippet = a.upsert_snippet(None, None, "t".into(), "v1".into(), None)?.id;
    send(&a, &b)?;
    pause();
    a.update_history_text(clip, "v2".into())?;
    a.upsert_snippet(Some(snippet), None, "t".into(), "v2".into(), None)?;
    pause();
    let used = b.mark_used(clip)?.unwrap();
    b.mark_snippet_used(snippet)?;
    send(&a, &b)?;
    let after = b.get_history_item(clip)?.unwrap();
    assert_eq!(after.text_content.as_deref(), Some("v2"));
    assert_eq!((after.use_count, after.last_used_at_ms), (used.use_count, used.last_used_at_ms));
    assert_eq!(b.list_snippets("")?.snippets[0].body, "v2");
    Ok(())
}

#[test]
fn moving_snippets_and_clearing_history_reach_other_machines() -> Result<()> {
    let (a, b) = (Store::open_in_memory()?, Store::open_in_memory()?);
    let clip = a.record_history(kopipe_core::NewHistoryEntry::text("a", "b", "clear me".into()))?.id;
    let snippet = a.upsert_snippet(None, Some("Old"), "t".into(), "x".into(), None)?.id;
    send(&a, &b)?;
    pause();
    a.edit_snippet_folders(&kopipe_core::FolderEdit::Move {
        snippets: vec![snippet],
        folder: Some("New".into()),
    })?;
    assert_eq!(a.clear_unpinned()?, 1);
    send(&a, &b)?;
    let list = b.list_snippets("")?;
    let folder = list.folders.iter().find(|f| Some(f.id) == list.snippets[0].folder_id);
    assert_eq!(folder.unwrap().name, "New");
    assert!(b.list_trashed_history(10)?.iter().any(|item| item.id == clip));
    Ok(())
}

#[test]
fn a_changed_link_drops_the_old_page_details() -> Result<()> {
    let (a, b) = (Store::open_in_memory()?, Store::open_in_memory()?);
    let url = "https://example.com/old";
    let id = a.record_history(kopipe_core::NewHistoryEntry::text("a", "b", url.into()))?.id;
    send(&a, &b)?;
    b.save_page(id, url, Some("Old page".into()), None, None)?;
    pause();
    a.toggle_pin(id)?;
    send(&a, &b)?;
    assert!(b.get_history_item(id)?.unwrap().link.is_some());
    pause();
    a.update_history_text(id, "https://example.com/new".into())?;
    send(&a, &b)?;
    assert!(b.get_history_item(id)?.unwrap().link.is_none());
    Ok(())
}

#[test]
fn a_hub_keeps_its_own_disabled_items_but_relays_those_of_others() -> Result<()> {
    let (hub, client) = (Store::open_in_memory()?, Store::open_in_memory()?);
    let (all, privacy) = (SyncConfig::default(), PrivacyConfig::default());
    let off = SyncConfig { sync_history: false, ..Default::default() };
    for i in 0..5 {
        hub.record_history(kopipe_core::NewHistoryEntry::text("a", "b", format!("hub {i}")))?;
    }
    hub.upsert_snippet(None, None, "t".into(), "hub snippet".into(), None)?;
    client.record_history(kopipe_core::NewHistoryEntry::text("a", "b", "client clip".into()))?;
    let (events, _) = client.sync_events_since(&BTreeMap::new(), 500, &all, &privacy)?;
    hub.ingest_remote_events(&events, &off, &privacy)?;
    // A page smaller than the hidden events still reaches everything that is shared.
    let (mut since, mut seen) = (BTreeMap::new(), Vec::new());
    loop {
        let (events, more) = hub.sync_events_since(&since, 1, &off, &privacy)?;
        for ev in &events {
            since.insert(ev.host_id.clone(), ev.seq);
            seen.push(serde_json::to_string(&ev.payload)?);
        }
        if !more {
            break;
        }
    }
    assert_eq!(seen.len(), 2);
    assert!(seen.iter().any(|p| p.contains("hub snippet")));
    assert!(seen.iter().any(|p| p.contains("client clip")));
    Ok(())
}

#[test]
fn private_commands_never_enter_the_sync_log() -> Result<()> {
    let store = Store::open_in_memory()?;
    let privacy = PrivacyConfig { secret_detection: false, ..Default::default() };
    for command in [
        "kopipe secret add --label demo --value 'test-only'",
        "kopipe bundle get 01J00000000000000000000000 --json",
    ] {
        assert!(!store.record_shell_sync_event(command.into(), "zsh".into(), None, 1, &privacy)?);
    }
    assert_eq!(store.sync_total_count()?, 0);
    Ok(())
}

#[test]
fn forgotten_changes_are_not_shared_but_later_ones_and_a_backfill_are() {
    let store = Store::open_in_memory().unwrap();
    let everything = |store: &Store| {
        let (events, _) = store
            .sync_events_since(&BTreeMap::new(), 100, &Default::default(), &Default::default())
            .unwrap();
        events.into_iter().map(|event| event.seq).collect::<Vec<_>>()
    };
    let add = |title: &str| {
        store.record_history(NewHistoryEntry::text("foot", "terminal", title.into())).unwrap();
    };
    add("before");
    assert_eq!(store.forget_sync_events().unwrap(), 1);
    assert!(everything(&store).is_empty());
    assert_eq!(store.sync_pending_count().unwrap(), 0);
    add("after");
    assert_eq!(everything(&store), [2], "the numbers go on");
    store.backfill_sync_events(&Default::default()).unwrap();
    assert!(everything(&store).len() >= 2);
}
