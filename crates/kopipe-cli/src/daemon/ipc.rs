use super::workers::handle_sync_now;
use super::{ClipboardEcho, DaemonState, Paste};
use anyhow::{Context, Result};
use kopipe_core::{
    ClipboardPayload, ContentKind, HistoryItem, KopipeConfig, NewHistoryEntry,
    PasswordManagerPolicy, PasteStep, PasteStrategy, SecretAccessPolicy, WindowContext,
    PROGRAM_WRITE_TITLE, detect_secret_with_policy, has_sensitive_mime_hint,
};
use kopipe_ipc::{IpcRequest, IpcResponse, UiCommand, default_ui_socket_path, send_ui_command};
use kopipe_platform::{PlatformWindowBackend, paste_in_order};
use kopipe_store::Store;
use std::collections::BTreeMap;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

fn with_store(state: &DaemonState, run: impl FnOnce(&Store) -> Result<IpcResponse>) -> IpcResponse {
    state.store().and_then(|store| run(&store)).unwrap_or_else(|err| IpcResponse::Error {
        message: err.to_string(),
    })
}

/// Pastes what the clipboard holds now, then each of `rest`.
fn auto_paste(
    state: &Arc<DaemonState>,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
    rest: impl IntoIterator<Item = Paste> + Send + 'static,
) {
    if strategy == PasteStrategy::CopyOnly {
        return;
    }
    let state = state.clone();
    thread::spawn(move || {
        let window = PlatformWindowBackend::new(state.current_config());
        if let Err(err) = paste_in_order(&window, target.as_ref(), strategy, rest, |paste| state.copy(paste)) {
            tracing::warn!("auto-paste failed: {err:#}");
        }
    });
}

pub(super) fn dispatch_request(state: &Arc<DaemonState>, req: IpcRequest) -> IpcResponse {
    match req {
        IpcRequest::Ping => IpcResponse::Pong,
        IpcRequest::Pause => {
            state.recording.pause();
            if let Ok(mut pause) = state.config_pause.lock()
                && pause.is_some()
            {
                *pause = Some(false);
            }
            if let Ok(mut pending) = state.pending_echoes.lock() {
                pending.retain(ClipboardEcho::is_vault);
            }
            IpcResponse::Ok
        }
        IpcRequest::Resume => {
            if state.config_invalid()
                && let Err(err) = state.reload_config()
            {
                return IpcResponse::Error {
                    message: format!("fix config.toml before recording: {err:#}"),
                };
            }
            if let Some(&failure) = state.recorder_error.get() {
                return IpcResponse::Error {
                    message: crate::setup::recorder_hint(failure).into(),
                };
            }
            match state.recording.resume() {
                Ok(()) => IpcResponse::Ok,
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::Status => with_store(state, |store| {
            let stats = store.stats()?;
            Ok(IpcResponse::Status {
                paused: state.recording.is_paused(),
                recorder_error: state.recorder_error.get().copied(),
                history_count: stats.total_items,
                pinned_count: stats.pinned_items,
                sync_record_count: stats.sync_record_count,
                host_id: store.host_id().to_string(),
                hostname: store.hostname().to_string(),
            })
        }),
        IpcRequest::Bootstrap { history_limit } => with_store(state, |store| {
            // Older clients use zero to request the default history page.
            let items = store.popup_history(if history_limit == 0 { 200 } else { history_limit })?;
            let snippets = store.list_snippets("")?;
            Ok(IpcResponse::Bootstrap {
                paused: state.recording.is_paused(),
                recorder_error: state.recorder_error.get().copied(),
                host_id: store.host_id().to_string(),
                hostname: store.hostname().to_string(),
                items,
                trashed_items: Vec::new(),
                snippets,
            })
        }),
        IpcRequest::Search { query } => {
            let romaji = state.current_config().features.romaji_search;
            with_store(state, |store| {
                let items = store.search_history_with_romaji(&query, romaji)?;
                Ok(IpcResponse::HistoryList { items })
            })
        }
        IpcRequest::GetItem { id } => with_store(state, |store| {
            let item = match id {
                Some(ulid) => store.get_history_item(ulid),
                None => store
                    .search_history(&kopipe_core::HistoryQuery {
                        limit: 1,
                        ..Default::default()
                    })
                    .map(|mut list| list.pop()),
            }?;
            Ok(IpcResponse::HistoryItemDetail { item })
        }),
        IpcRequest::WriteClipboard {
            text,
            record,
            source_app,
        } => handle_write_clipboard(state, text, record, source_app),
        IpcRequest::TogglePin { id } => with_store(state, |store| {
            let pinned = store.toggle_pin(id)?.context("item not found")?;
            Ok(IpcResponse::PinState { pinned })
        }),
        IpcRequest::Delete { id } => with_store(state, |store| {
            Ok(IpcResponse::Deleted { deleted: store.soft_delete(id)? })
        }),
        IpcRequest::ListTrash { limit } => with_store(state, |store| {
            Ok(IpcResponse::HistoryList { items: store.list_trashed_history(limit)? })
        }),
        IpcRequest::RestoreHistoryItem { id } => with_store(state, |store| {
            Ok(IpcResponse::Deleted { deleted: store.restore_history_item(id)? })
        }),
        IpcRequest::PurgeHistoryItem { id } => with_store(state, |store| {
            Ok(IpcResponse::Deleted { deleted: store.purge_history_item(id)? })
        }),
        IpcRequest::ClearUnpinned => with_store(state, |store| {
            Ok(IpcResponse::Cleared { count: store.clear_unpinned()? })
        }),
        IpcRequest::Stats => with_store(state, |store| {
            Ok(IpcResponse::Stats { summary: store.stats()? })
        }),
        IpcRequest::ReloadConfig => match state.reload_config() {
            Ok(()) => IpcResponse::Ok,
            Err(err) => IpcResponse::Error {
                message: err.to_string(),
            },
        },
        IpcRequest::SyncNow => handle_sync_now(state),
        IpcRequest::SyncSetup { action } => super::sync_setup::handle(state, action),
        IpcRequest::ListSecrets { query } => with_store(state, |store| {
            Ok(IpcResponse::SecretList { secrets: store.list_secrets(&query)? })
        }),
        IpcRequest::AddSecret {
            label,
            value,
            source_app,
        } => {
            if state.config_invalid() {
                return IpcResponse::Error {
                    message: "fix config.toml before adding secrets".to_string(),
                };
            }
            if let Err(err) = state.ensure_vault_key_unlocked() {
                return IpcResponse::Error {
                    message: err.to_string(),
                };
            }
            let cfg = state.current_config();
            with_store(state, |store| {
                let secret = store.record_secret(
                    label,
                    "manual".to_string(),
                    value,
                    source_app,
                    cfg.privacy.secret_ttl_hours,
                )?;
                Ok(IpcResponse::SecretSaved { secret })
            })
        }
        IpcRequest::DeleteSecret { id } => with_store(state, |store| {
            Ok(IpcResponse::Deleted { deleted: store.delete_secret(id)? })
        }),
        IpcRequest::ToggleSecretPin { id } => with_store(state, |store| {
            let pinned = store
                .toggle_secret_pin(id)?
                .with_context(|| format!("secret {id} not found"))?;
            Ok(IpcResponse::PinState { pinned })
        }),
        IpcRequest::CopySecret {
            id,
            strategy,
            target,
        } => {
            if let Err(err) = state.ensure_vault_key_unlocked() {
                return IpcResponse::Error {
                    message: err.to_string(),
                };
            }
            let item = {
                let Ok(store) = state.store.lock() else {
                    return IpcResponse::Error {
                        message: "store lock poisoned".to_string(),
                    };
                };
                match store.get_secret_item(id) {
                    Ok(Some(item)) => item,
                    Ok(None) => {
                        return IpcResponse::Error {
                            message: format!("secret {id} not found"),
                        };
                    }
                    Err(err) => {
                        return IpcResponse::Error {
                            message: err.to_string(),
                        };
                    }
                }
            };
            let hash = blake3::hash(item.secret_value.as_bytes()).to_hex().to_string();
            let payload = ClipboardPayload::text(item.secret_value);
            if let Err(err) = state.write_clipboard(&payload, ClipboardEcho::Vault(hash)) {
                return IpcResponse::Error {
                    message: format!("failed to set clipboard: {err}"),
                };
            }
            auto_paste(state, strategy, target, None);
            IpcResponse::Ok
        }
        IpcRequest::SubmitSecretApproval {
            request_id,
            decision,
        } => {
            if let Ok(mut map) = state.pending_approvals.lock()
                && let Some(tx) = map.remove(&request_id)
            {
                let _ = tx.send(decision);
            }
            IpcResponse::Ok
        }
        IpcRequest::RequestSecretAccess {
            id,
            requester,
            reason,
            session,
        } => handle_request_secret_access(state, id, requester, reason, &session),
        IpcRequest::ListSecretAudits { limit } => with_store(state, |store| {
            Ok(IpcResponse::SecretAuditList { records: store.list_secret_audits(limit)? })
        }),
        IpcRequest::PasteItem {
            id,
            from_trash,
            strategy,
            target,
        } => handle_paste(state, vec![PasteStep::Item { id, from_trash }], strategy, target),
        IpcRequest::PasteText {
            text,
            strategy,
            target,
        } => handle_paste(state, vec![PasteStep::Text { text }], strategy, target),
        IpcRequest::PasteFileUri {
            file_uri,
            strategy,
            target,
        } => handle_paste(state, vec![PasteStep::Files { uris: file_uri }], strategy, target),
        IpcRequest::PasteSteps {
            steps,
            strategy,
            target,
        } => handle_paste(state, steps, strategy, target),
        IpcRequest::PasteImageFile {
            png_path,
            strategy,
            target,
            save_to_history,
        } => handle_paste_image_file(state, png_path, strategy, target, save_to_history),
        IpcRequest::RecordColor { hex } => with_store(state, |store| {
            let item = store.record_history(color_entry(hex.trim().to_string()))?;
            Ok(IpcResponse::HistoryUpdated { item })
        }),
        IpcRequest::UpdateHistoryText { id, text, expected_hash } => with_store(state, |store| {
            let item = store.update_history_text_if_current(id, text, expected_hash.as_deref())?
                .context("item changed or missing")?;
            state.new_work.notify();
            Ok(IpcResponse::HistoryUpdated { item })
        }),
        IpcRequest::ListSnippets { query } => {
            let romaji = state.current_config().features.romaji_search;
            with_store(state, |store| {
                let bundle = store.list_snippets_with_romaji(&query, romaji)?;
                Ok(IpcResponse::SnippetList { bundle })
            })
        }
        IpcRequest::UpsertSnippet {
            id,
            folder_name,
            title,
            body,
            shortcut_keyword,
            image_blob_hash,
        } => with_store(state, |store| {
            let folder = folder_name.as_deref();
            let snippet = store.upsert_snippet_with_image(
                id,
                folder,
                title,
                body,
                shortcut_keyword,
                image_blob_hash,
            )?;
            Ok(IpcResponse::SnippetSaved { snippet })
        }),
        IpcRequest::EditSnippetFolders { edit } => with_store(state, |store| {
            Ok(IpcResponse::SnippetList { bundle: store.edit_snippet_folders(&edit)? })
        }),
        IpcRequest::DeleteSnippet { id } => with_store(state, |store| {
            Ok(IpcResponse::Deleted { deleted: store.delete_snippet(id)? })
        }),
        IpcRequest::MarkSnippetUsed { id } => with_store(state, |store| {
            store.mark_snippet_used(id)?;
            Ok(IpcResponse::Ok)
        }),
    }
}

pub(crate) fn record_entry(
    store: &Store,
    cfg: &KopipeConfig,
    mut entry: NewHistoryEntry,
) -> Result<Option<HistoryItem>> {
    let text = entry.text_content.as_deref();
    if text.is_some_and(kopipe_core::contains_private_command) {
        return Ok(None);
    }
    if protected_source(cfg, &entry)
        && (cfg.privacy.password_manager_policy == PasswordManagerPolicy::Skip || text.is_none())
    {
        return Ok(None);
    }
    if let Some(value) = text {
        let quarantine = should_quarantine_entry(cfg, &entry);
        // Manual entries always keep their original expiry. Re-detected secrets
        // still refresh below, but an ordinary copy can lose its source hint.
        let include_detected = cfg.privacy.secret_detection && quarantine.is_none();
        if entry.kind != ContentKind::Image
            && store.has_active_secret_hash(&entry.content_hash, include_detected)?
        {
            return Ok(None);
        }
        if let Some((detector, label)) = quarantine {
            store.record_secret(
                label,
                detector,
                value.to_owned(),
                entry.source.map(|source| source.app_class),
                cfg.privacy.secret_ttl_hours,
            )?;
            return Ok(None);
        }
    }
    if !cfg.features.rich_text {
        entry.html_content = None;
    }
    store.record_history_with_patterns(entry, &cfg.privacy.secret_patterns).map(Some)
}

pub(super) fn protected_source(cfg: &KopipeConfig, entry: &NewHistoryEntry) -> bool {
    has_sensitive_mime_hint(&entry.mime_types)
        || entry.source.as_ref().is_some_and(|s| cfg.is_app_excluded(&s.app_class))
}

pub(super) fn should_quarantine_entry(
    cfg: &KopipeConfig,
    entry: &NewHistoryEntry,
) -> Option<(String, String)> {
    let text = entry.text_content.as_deref()?;
    if let Some(m) = detect_secret_with_policy(text, &cfg.privacy) {
        return Some((m.detector, m.label));
    }
    if cfg.privacy.password_manager_policy == PasswordManagerPolicy::Quarantine
        && protected_source(cfg, entry)
    {
        let app = entry
            .source
            .as_ref()
            .map(|s| s.app_class.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("password_manager");
        return Some((
            "password_manager".to_string(),
            format!("Password Manager ({app})"),
        ));
    }
    None
}


pub(super) fn handle_write_clipboard(
    state: &DaemonState,
    text: String,
    record: bool,
    source_app: Option<String>,
) -> IpcResponse {
    let payload = ClipboardPayload::text(&text);
    let text_hash = kopipe_core::history_text_hash(&text);

    if record && !state.config_invalid() {
        let cfg = state.current_config();
        let app = source_app.unwrap_or_else(|| "mcp-agent".to_string());
        let entry = NewHistoryEntry::text(app, PROGRAM_WRITE_TITLE, text);
        let vault_ok = if should_quarantine_entry(&cfg, &entry).is_some() {
            state.ensure_vault_key_unlocked().is_ok()
        } else {
            true
        };
        if vault_ok
            && let Ok(store) = state.store.lock()
            && let Ok(Some(_)) = record_entry(&store, &cfg, entry)
        {
            let _ = store.enforce_retention(cfg.history.max_history_items, cfg.history.retention_days);
        }
    }

    if let Err(err) = state.write_clipboard(&payload, ClipboardEcho::Paste(text_hash)) {
        return IpcResponse::Error {
            message: format!("failed to set clipboard: {err}"),
        };
    }
    IpcResponse::Ok
}

pub(super) fn handle_paste(
    state: &Arc<DaemonState>,
    steps: Vec<PasteStep>,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) -> IpcResponse {
    let app = target.as_ref().map(|window| window.app_class.as_str());
    let strategy = match strategy {
        PasteStrategy::Auto => state.current_config().effective_paste_strategy(app),
        chosen => chosen,
    };
    let copy_first = || {
        anyhow::ensure!(
            steps.len() == 1 || strategy != PasteStrategy::CopyOnly,
            "the clipboard holds one of these at a time"
        );
        // Read everything first. A missing image must not leave half of a selection pasted.
        let mut pastes = steps.into_iter().map(|step| state.prepare(step)).collect::<Result<Vec<_>>>()?.into_iter();
        state.copy(pastes.next().context("nothing to paste")?).context("failed to set clipboard")?;
        Ok(pastes)
    };
    match copy_first() {
        Ok(rest) => auto_paste(state, strategy, target, rest),
        Err(err) => return IpcResponse::Error { message: format!("{err:#}") },
    }
    IpcResponse::Ok
}

pub(super) fn handle_paste_image_file(
    state: &Arc<DaemonState>,
    png_path: String,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
    save_to_history: bool,
) -> IpcResponse {
    let bytes = match std::fs::read(&png_path) {
        Ok(b) if !b.is_empty() => b,
        Ok(_) => {
            return IpcResponse::Error {
                message: "edited image file is empty".to_string(),
            };
        }
        Err(err) => {
            return IpcResponse::Error {
                message: format!("failed to read edited image: {err}"),
            };
        }
    };

    let hash = blake3::hash(&bytes).to_hex().to_string();
    if save_to_history
        && let Ok(store) = state.store.lock()
    {
        let (width, height) = imagesize::blob_size(&bytes)
            .map(|sz| (Some(sz.width as u32), Some(sz.height as u32)))
            .unwrap_or((None, None));
        let label = match (width, height) {
            (Some(w), Some(h)) => format!("Edited Image {w}x{h} (image/png)"),
            _ => "Edited Image (image/png)".to_string(),
        };
        let _ = store.record_history(kopipe_core::NewHistoryEntry {
            source: Some(WindowContext {
                address: None,
                app_class: "kopipe".to_string(),
                title: "Image Editor".to_string(),
            }),
            kind: ContentKind::Image,
            mime_types: vec!["image/png".to_string()],
            text_content: Some(label),
            html_content: None,
            byte_size: bytes.len() as u64,
            blob_bytes: Some(bytes.clone()),
            image_width: width,
            image_height: height,
            content_hash: hash.clone(),
        });
        state.new_work.notify();
    }

    let mut entries = BTreeMap::new();
    entries.insert("image/png".to_string(), bytes);
    let payload = ClipboardPayload { entries };
    if let Err(err) = state.write_clipboard(&payload, ClipboardEcho::Paste(hash)) {
        return IpcResponse::Error {
            message: format!("failed to copy edited image: {err}"),
        };
    }

    auto_paste(state, strategy, target, None);
    IpcResponse::Ok
}

pub(crate) fn color_entry(hex: String) -> NewHistoryEntry {
    let app = if cfg!(target_os = "linux") { "hyprpicker" } else { "color-picker" };
    NewHistoryEntry {
        kind: ContentKind::Color,
        ..NewHistoryEntry::text(app, "Color Picker", hex)
    }
}

/// An approval given earlier for the session, for 15 minutes or for one command.
pub(super) fn remembered_approval(
    state: &DaemonState,
    grantee: &str,
    timed_key: &str,
    command_key: Option<&str>,
) -> Option<&'static str> {
    if state.session_secret_grants.lock().is_ok_and(|grants| grants.contains(grantee)) {
        return Some("approved_session");
    }
    if let Ok(mut timed) = state.timed_secret_grants.lock()
        && let Some(&expires) = timed.get(timed_key)
    {
        if Instant::now() < expires {
            return Some("approved_15m");
        }
        timed.remove(timed_key);
    }
    let command_key = command_key?;
    (state.command_secret_grants.lock().is_ok_and(|grants| grants.contains(command_key)))
        .then_some("approved_command")
}

pub(super) fn handle_request_secret_access(
    state: &DaemonState,
    id: ulid::Ulid,
    requester: String,
    reason: Option<String>,
    session: &str,
) -> IpcResponse {
    if let Err(err) = state.ensure_vault_key_unlocked() {
        return IpcResponse::Error {
            message: err.to_string(),
        };
    }
    let cfg = state.current_config();
    let item = {
        let Ok(store) = state.store.lock() else {
            return IpcResponse::Error {
                message: "store lock poisoned".to_string(),
            };
        };
        match store.get_secret_item(id) {
            Ok(Some(item)) => item,
            Ok(None) => {
                return IpcResponse::SecretAccessDenied {
                    reason: format!("secret {id} not found or expired"),
                };
            }
            Err(err) => {
                return IpcResponse::Error {
                    message: err.to_string(),
                };
            }
        }
    };

    let record_audit = |decision: &str| {
        if let Ok(store) = state.store.lock() {
            let _ = store.record_secret_audit(
                item.id,
                item.label.clone(),
                requester.clone(),
                decision.to_string(),
            );
        }
    };

    if cfg.mcp.secret_access_policy == SecretAccessPolicy::Deny {
        record_audit("denied");
        return IpcResponse::SecretAccessDenied {
            reason: "secret access is disabled by mcp.secret_access_policy = \"deny\"".to_string(),
        };
    }

    if cfg.mcp.secret_access_policy == SecretAccessPolicy::AllowSession {
        record_audit("approved_policy");
        return IpcResponse::SecretAccessGranted {
            item,
            decision: "approved_policy".to_string(),
        };
    }

    // An agent chooses the name it gives, so rules only look at the secret itself.
    let label_lower = item.label.to_lowercase();
    let det_lower = item.detector.to_lowercase();
    let matches_rule = cfg.mcp.secret_allow_rules.iter().any(|rule| {
        let r = rule.trim().to_lowercase();
        !r.is_empty()
            && (r == "*"
                || label_lower.contains(&r)
                || det_lower.contains(&r))
    });
    if matches_rule {
        record_audit("approved_rule");
        return IpcResponse::SecretAccessGranted {
            item,
            decision: "approved_rule".to_string(),
        };
    }

    // A lasting approval also needs the same connection.
    let grantee = format!("{}:{session}", requester.to_lowercase());
    let timed_key = format!("{}:{grantee}", item.id);
    let command_key = reason
        .as_deref()
        .map(|r| r.trim().to_ascii_lowercase())
        .filter(|r| !r.is_empty())
        .map(|scope| format!("{}:{grantee}:{scope}", item.id));
    if let Some(decision) =
        remembered_approval(state, &grantee, &timed_key, command_key.as_deref())
    {
        record_audit(decision);
        return IpcResponse::SecretAccessGranted {
            item,
            decision: decision.to_string(),
        };
    }

    // Interactive Just-in-Time approval via resident GPUI overlay
    let request_id = ulid::Ulid::new().to_string();
    let (tx, rx) = mpsc::channel::<String>();
    if let Ok(mut map) = state.pending_approvals.lock() {
        map.insert(request_id.clone(), tx);
    }

    let ui_sock = default_ui_socket_path();
    let prompt_cmd = UiCommand::PromptSecretApproval {
        request_id: request_id.clone(),
        secret_id: item.id,
        secret_label: item.label.clone(),
        masked_preview: item.masked_preview.clone(),
        requester: requester.clone(),
        reason,
    };

    if send_ui_command(&ui_sock, &prompt_cmd).is_err() {
        if let Ok(mut map) = state.pending_approvals.lock() {
            map.remove(&request_id);
        }
        record_audit("denied");
        return IpcResponse::SecretAccessDenied {
            reason: "approval UI is not running; start kopipe daemon/ui or configure mcp.secret_access_policy".to_string(),
        };
    }

    let decision = match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(d) => d,
        Err(_) => "timeout".to_string(),
    };
    if let Ok(mut map) = state.pending_approvals.lock() {
        map.remove(&request_id);
    }

    match decision.as_str() {
        "once" => {
            record_audit("approved_once");
            IpcResponse::SecretAccessGranted {
                item,
                decision: "approved_once".to_string(),
            }
        }
        "15m" => {
            if let Ok(mut timed) = state.timed_secret_grants.lock() {
                timed.insert(timed_key, Instant::now() + Duration::from_secs(15 * 60));
            }
            record_audit("approved_15m");
            IpcResponse::SecretAccessGranted {
                item,
                decision: "approved_15m".to_string(),
            }
        }
        "command" => {
            if let Some(key) = command_key
                && let Ok(mut cmd_grants) = state.command_secret_grants.lock()
            {
                cmd_grants.insert(key);
            }
            record_audit("approved_command");
            IpcResponse::SecretAccessGranted {
                item,
                decision: "approved_command".to_string(),
            }
        }
        "session" => {
            if let Ok(mut grants) = state.session_secret_grants.lock() {
                grants.insert(grantee);
            }
            record_audit("approved_session");
            IpcResponse::SecretAccessGranted {
                item,
                decision: "approved_session".to_string(),
            }
        }
        "timeout" => {
            record_audit("timeout");
            IpcResponse::SecretAccessDenied {
                reason: "secret approval request timed out after 30s".to_string(),
            }
        }
        _ => {
            record_audit("denied");
            IpcResponse::SecretAccessDenied {
                reason: "user denied secret access".to_string(),
            }
        }
    }
}

