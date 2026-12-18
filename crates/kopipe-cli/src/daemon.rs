use anyhow::{Context, Result};
use kopipe_core::{
    ClipboardBackend, ClipboardPayload, ContentKind, HistoryItem, KopipeConfig, PasteBackend,
    PasteStrategy, WindowContext,
};
use kopipe_ipc::{IpcRequest, IpcResponse, bind_listener, default_socket_path, handle_connection};
use kopipe_platform_linux::{
    HyprlandBackend, WaylandClipboardBackend, run_wayland_clipboard_watcher,
};
use kopipe_store::Store;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

struct DaemonState {
    store: Mutex<Store>,
    config: KopipeConfig,
    paused: Arc<AtomicBool>,
    ignore_hash: Mutex<Option<String>>,
    clipboard: WaylandClipboardBackend,
    hyprland: HyprlandBackend,
}

pub fn run_daemon() -> Result<()> {
    let config = KopipeConfig::default();
    let store = Store::open_default().context("open kopipe store")?;
    let socket_path = default_socket_path();
    let listener = bind_listener(&socket_path)?;

    // Warm the embedded Japanese Romaji dictionary in the background so first search is instant.
    thread::spawn(kopipe_core::warm_romaji_dictionary);

    let paused = Arc::new(AtomicBool::new(false));
    let state = Arc::new(DaemonState {
        store: Mutex::new(store),
        config: config.clone(),
        paused: paused.clone(),
        ignore_hash: Mutex::new(None),
        clipboard: WaylandClipboardBackend,
        hyprland: HyprlandBackend::new(config.clone()),
    });

    // Spawn native Wayland clipboard watcher thread.
    let (tx, rx) = mpsc::channel();
    let watcher_config = config.clone();
    let watcher_paused = paused.clone();
    thread::spawn(move || {
        if let Err(err) = run_wayland_clipboard_watcher(watcher_config, watcher_paused, tx) {
            tracing::error!("Wayland clipboard watcher exited: {err:#}");
        }
    });

    // Spawn store-ingestion thread for observed clipboard entries.
    let ingest_state = state.clone();
    thread::spawn(move || {
        while let Ok(entry) = rx.recv() {
            // Avoid recording our own paste write back into history as a new copy event.
            if let Ok(mut guard) = ingest_state.ignore_hash.lock()
                && guard.as_deref() == Some(entry.content_hash.as_str())
            {
                *guard = None;
                continue;
            }
            if let Ok(store) = ingest_state.store.lock() {
                match store.record_history(entry) {
                    Ok(item) => {
                        tracing::debug!(
                            id = %item.id,
                            kind = item.kind.as_str(),
                            app = item.source_app.as_deref().unwrap_or("unknown"),
                            "recorded clipboard item"
                        );
                        let _ = store.enforce_retention(
                            ingest_state.config.max_history_items,
                            ingest_state.config.retention_days,
                        );
                    }
                    Err(err) => tracing::warn!("failed to store clipboard entry: {err:#}"),
                }
            }
        }
    });

    tracing::info!("kopipe daemon listening on {}", socket_path.display());
    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                let st = state.clone();
                thread::spawn(move || {
                    if let Err(err) = handle_connection(stream, |req| dispatch_request(&st, req)) {
                        tracing::debug!("IPC connection error: {err}");
                    }
                });
            }
            Err(err) => {
                tracing::warn!("IPC accept error: {err}");
            }
        }
    }

    Ok(())
}

fn dispatch_request(state: &DaemonState, req: IpcRequest) -> IpcResponse {
    match req {
        IpcRequest::Ping => IpcResponse::Pong,
        IpcRequest::Pause => {
            state.paused.store(true, Ordering::Relaxed);
            IpcResponse::Ok
        }
        IpcRequest::Resume => {
            state.paused.store(false, Ordering::Relaxed);
            IpcResponse::Ok
        }
        IpcRequest::Status => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.stats() {
                Ok(stats) => IpcResponse::Status {
                    paused: state.paused.load(Ordering::Relaxed),
                    history_count: stats.total_items,
                    pinned_count: stats.pinned_items,
                    sync_record_count: stats.sync_record_count,
                    host_id: store.host_id().to_string(),
                    hostname: store.hostname().to_string(),
                },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::Search { query } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.search_history(&query) {
                Ok(items) => IpcResponse::HistoryList { items },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::GetItem { id } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            let res = match id {
                Some(ulid) => store.get_history_item(ulid),
                None => store
                    .search_history(&kopipe_core::HistoryQuery {
                        limit: 1,
                        ..Default::default()
                    })
                    .map(|mut list| list.pop()),
            };
            match res {
                Ok(item) => IpcResponse::HistoryItemDetail { item },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::WriteClipboard {
            text,
            record,
            source_app,
        } => handle_write_clipboard(state, text, record, source_app),
        IpcRequest::TogglePin { id } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.toggle_pin(id) {
                Ok(Some(pinned)) => IpcResponse::PinState { pinned },
                Ok(None) => IpcResponse::Error {
                    message: "item not found".to_string(),
                },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::Delete { id } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.soft_delete(id) {
                Ok(_) => IpcResponse::Ok,
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::ClearUnpinned => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.clear_unpinned() {
                Ok(count) => IpcResponse::Cleared { count },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::Stats => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.stats() {
                Ok(summary) => IpcResponse::Stats { summary },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::PasteItem {
            id,
            strategy,
            target,
        } => handle_paste_item(state, id, strategy, target),
        IpcRequest::PasteText {
            text,
            strategy,
            target,
        } => handle_paste_text(state, text, strategy, target),
        IpcRequest::PasteFileUri {
            file_uri,
            strategy,
            target,
        } => handle_paste_file_uri(state, file_uri, strategy, target),
        IpcRequest::PasteImageFile {
            png_path,
            strategy,
            target,
            save_to_history,
        } => handle_paste_image_file(state, png_path, strategy, target, save_to_history),
        IpcRequest::RecordColor { hex } => handle_record_color(state, hex),
        IpcRequest::UpdateHistoryText { id, text } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.update_history_text(id, text) {
                Ok(Some(item)) => IpcResponse::HistoryUpdated { item },
                Ok(None) => IpcResponse::Error {
                    message: "item not found".to_string(),
                },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::ListSnippets { query } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.list_snippets(&query) {
                Ok(bundle) => IpcResponse::SnippetList { bundle },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::UpsertSnippet {
            id,
            folder_name,
            title,
            body,
            shortcut_keyword,
        } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.upsert_snippet(id, folder_name.as_deref(), title, body, shortcut_keyword) {
                Ok(snippet) => IpcResponse::SnippetSaved { snippet },
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::DeleteSnippet { id } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.delete_snippet(id) {
                Ok(_) => IpcResponse::Ok,
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::MarkSnippetUsed { id } => {
            let Ok(store) = state.store.lock() else {
                return IpcResponse::Error {
                    message: "store lock poisoned".to_string(),
                };
            };
            match store.mark_snippet_used(id) {
                Ok(_) => IpcResponse::Ok,
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
    }
}

fn handle_write_clipboard(
    state: &DaemonState,
    text: String,
    record: bool,
    source_app: Option<String>,
) -> IpcResponse {
    let payload = ClipboardPayload::text(&text);
    let text_hash = blake3::hash(text.as_bytes()).to_hex().to_string();

    if record {
        let app = source_app.unwrap_or_else(|| "mcp-agent".to_string());
        let entry = kopipe_core::NewHistoryEntry {
            source: Some(WindowContext {
                address: None,
                app_class: app,
                title: "MCP Write".to_string(),
            }),
            kind: kopipe_core::classify_text(&text),
            mime_types: vec!["text/plain;charset=utf-8".to_string()],
            byte_size: text.len() as u64,
            content_hash: text_hash.clone(),
            text_content: Some(text.clone()),
            blob_bytes: None,
            image_width: None,
            image_height: None,
        };
        if let Ok(store) = state.store.lock() {
            let _ = store.record_history(entry);
        }
    }

    if let Ok(mut guard) = state.ignore_hash.lock() {
        *guard = Some(text_hash);
    }
    if let Err(err) = state.clipboard.set_content(&payload) {
        return IpcResponse::Error {
            message: format!("failed to set clipboard: {err}"),
        };
    }
    IpcResponse::Ok
}

fn handle_paste_text(
    state: &DaemonState,
    text: String,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) -> IpcResponse {
    let payload = ClipboardPayload::text(&text);
    let text_hash = blake3::hash(text.as_bytes()).to_hex().to_string();
    if let Ok(mut guard) = state.ignore_hash.lock() {
        *guard = Some(text_hash);
    }
    if let Err(err) = state.clipboard.set_content(&payload) {
        return IpcResponse::Error {
            message: format!("failed to set clipboard: {err}"),
        };
    }
    if strategy != PasteStrategy::CopyOnly {
        let hypr = state.hyprland.clone();
        thread::spawn(move || {
            if let Err(err) = hypr.paste_into(target.as_ref(), strategy) {
                tracing::warn!("auto-paste failed: {err:#}");
            }
        });
    }
    IpcResponse::Ok
}

fn handle_paste_file_uri(
    state: &DaemonState,
    file_uri: String,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) -> IpcResponse {
    let mut entries = BTreeMap::new();
    entries.insert("text/uri-list".to_string(), file_uri.as_bytes().to_vec());
    let payload = ClipboardPayload { entries };
    let uri_hash = blake3::hash(file_uri.as_bytes()).to_hex().to_string();
    if let Ok(mut guard) = state.ignore_hash.lock() {
        *guard = Some(uri_hash);
    }
    if let Err(err) = state.clipboard.set_content(&payload) {
        return IpcResponse::Error {
            message: format!("failed to set file clipboard: {err}"),
        };
    }
    if strategy != PasteStrategy::CopyOnly {
        let hypr = state.hyprland.clone();
        thread::spawn(move || {
            if let Err(err) = hypr.paste_into(target.as_ref(), strategy) {
                tracing::warn!("auto-paste file failed: {err:#}");
            }
        });
    }
    IpcResponse::Ok
}

fn handle_paste_image_file(
    state: &DaemonState,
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
            byte_size: bytes.len() as u64,
            blob_bytes: Some(bytes.clone()),
            image_width: width,
            image_height: height,
            content_hash: hash.clone(),
        });
    }

    if let Ok(mut guard) = state.ignore_hash.lock() {
        *guard = Some(hash);
    }

    let mut entries = BTreeMap::new();
    entries.insert("image/png".to_string(), bytes);
    if let Err(err) = state.clipboard.set_content(&ClipboardPayload { entries }) {
        return IpcResponse::Error {
            message: format!("failed to copy edited image: {err}"),
        };
    }

    if strategy != PasteStrategy::CopyOnly {
        let hypr = state.hyprland.clone();
        thread::spawn(move || {
            if let Err(err) = hypr.paste_into(target.as_ref(), strategy) {
                tracing::warn!("auto-paste edited image failed: {err:#}");
            }
        });
    }
    IpcResponse::Ok
}

fn handle_record_color(state: &DaemonState, hex: String) -> IpcResponse {
    let trimmed = hex.trim().to_string();
    let entry = kopipe_core::NewHistoryEntry {
        source: Some(WindowContext {
            address: None,
            app_class: "hyprpicker".to_string(),
            title: "Color Picker".to_string(),
        }),
        kind: ContentKind::Color,
        mime_types: vec!["text/plain;charset=utf-8".to_string()],
        byte_size: trimmed.len() as u64,
        content_hash: blake3::hash(trimmed.as_bytes()).to_hex().to_string(),
        text_content: Some(trimmed),
        blob_bytes: None,
        image_width: None,
        image_height: None,
    };
    let Ok(store) = state.store.lock() else {
        return IpcResponse::Error {
            message: "store lock poisoned".to_string(),
        };
    };
    match store.record_history(entry) {
        Ok(item) => IpcResponse::HistoryUpdated { item },
        Err(err) => IpcResponse::Error {
            message: err.to_string(),
        },
    }
}

fn handle_paste_item(
    state: &DaemonState,
    id: ulid::Ulid,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
) -> IpcResponse {
    let (item, blob_bytes) = {
        let Ok(store) = state.store.lock() else {
            return IpcResponse::Error {
                message: "store lock poisoned".to_string(),
            };
        };
        let item = match store.mark_used(id) {
            Ok(Some(it)) => it,
            Ok(None) => {
                return IpcResponse::Error {
                    message: "item not found".to_string(),
                };
            }
            Err(err) => {
                return IpcResponse::Error {
                    message: err.to_string(),
                };
            }
        };
        let blob_bytes = if let Some(hash) = item.blob_hash.as_deref() {
            match store.blobs().get(hash) {
                Ok(b) => b,
                Err(err) => {
                    return IpcResponse::Error {
                        message: format!("failed to load blob: {err}"),
                    };
                }
            }
        } else {
            None
        };
        (item, blob_bytes)
    };

    let Some(payload) = item_to_clipboard_payload(&item, blob_bytes) else {
        return IpcResponse::Error {
            message: "item has no clipboard payload".to_string(),
        };
    };

    if let Ok(mut guard) = state.ignore_hash.lock() {
        *guard = Some(item.content_hash.clone());
    }
    if let Err(err) = state.clipboard.set_content(&payload) {
        return IpcResponse::Error {
            message: format!("failed to set clipboard: {err}"),
        };
    }

    if strategy != PasteStrategy::CopyOnly {
        let hypr = state.hyprland.clone();
        thread::spawn(move || {
            if let Err(err) = hypr.paste_into(target.as_ref(), strategy) {
                tracing::warn!("auto-paste failed: {err:#}");
            }
        });
    }

    IpcResponse::Ok
}

fn item_to_clipboard_payload(item: &HistoryItem, blob: Option<Vec<u8>>) -> Option<ClipboardPayload> {
    let mut entries = BTreeMap::new();
    match item.kind {
        ContentKind::Image => {
            let bytes = blob?;
            let mime = item
                .mime_types
                .iter()
                .find(|m| m.starts_with("image/"))
                .cloned()
                .unwrap_or_else(|| "image/png".to_string());
            entries.insert(mime, bytes);
        }
        ContentKind::File => {
            let text = item.text_content.as_deref()?;
            entries.insert("text/uri-list".to_string(), text.as_bytes().to_vec());
        }
        _ => {
            let text = item.text_content.as_deref()?;
            entries.insert(
                "text/plain;charset=utf-8".to_string(),
                text.as_bytes().to_vec(),
            );
        }
    }
    Some(ClipboardPayload { entries })
}
