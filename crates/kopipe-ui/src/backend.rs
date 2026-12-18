use kopipe_core::{
    ClipboardBackend, ClipboardPayload, ContentKind, HistoryItem, HistoryQuery, KopipeConfig,
    PasteBackend, PasteStrategy, Snippet, SnippetBundle, WindowContext,
};
use kopipe_ipc::{IpcRequest, IpcResponse, default_socket_path, send_request};
use kopipe_platform_linux::{
    HyprlandBackend, RecentFile, WaylandClipboardBackend, scan_recent_files,
};
use kopipe_store::{BlobStore, Store};
use std::collections::BTreeMap;
use std::process::Command;
use ulid::Ulid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaemonStatus {
    Live,
    Paused,
    Offline,
}

impl DaemonStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Live => "Live",
            Self::Paused => "Paused",
            Self::Offline => "Offline",
        }
    }
}

pub struct InitialData {
    pub status: DaemonStatus,
    pub host_id: String,
    pub hostname: String,
    pub items: Vec<HistoryItem>,
    pub snippets: SnippetBundle,
    pub recent_files: Vec<RecentFile>,
}

pub fn load_initial_data() -> InitialData {
    let sock = default_socket_path();
    let (status, host_id, hostname) = match send_request(&sock, &IpcRequest::Status) {
        Ok(IpcResponse::Status {
            paused,
            host_id,
            hostname,
            ..
        }) => (
            if paused {
                DaemonStatus::Paused
            } else {
                DaemonStatus::Live
            },
            host_id,
            hostname,
        ),
        _ => {
            let (hid, hname) = Store::open_default()
                .map(|s| (s.host_id().to_string(), s.hostname().to_string()))
                .unwrap_or_else(|_| (String::new(), "local".to_string()));
            (DaemonStatus::Offline, hid, hname)
        }
    };

    let query = HistoryQuery {
        limit: 500,
        ..Default::default()
    };

    let items = if status != DaemonStatus::Offline {
        match send_request(&sock, &IpcRequest::Search { query: query.clone() }) {
            Ok(IpcResponse::HistoryList { items }) => items,
            _ => Store::open_default()
                .and_then(|s| s.search_history(&query))
                .unwrap_or_default(),
        }
    } else {
        Store::open_default()
            .and_then(|s| s.search_history(&query))
            .unwrap_or_default()
    };

    let snippets = if status != DaemonStatus::Offline {
        match send_request(
            &sock,
            &IpcRequest::ListSnippets {
                query: String::new(),
            },
        ) {
            Ok(IpcResponse::SnippetList { bundle }) => bundle,
            _ => Store::open_default()
                .and_then(|s| s.list_snippets(""))
                .unwrap_or(SnippetBundle {
                    folders: Vec::new(),
                    snippets: Vec::new(),
                }),
        }
    } else {
        Store::open_default()
            .and_then(|s| s.list_snippets(""))
            .unwrap_or(SnippetBundle {
                folders: Vec::new(),
                snippets: Vec::new(),
            })
    };

    let config = KopipeConfig::default();
    let recent_files = scan_recent_files(&config.recent_file_dirs, 80);

    InitialData {
        status,
        host_id,
        hostname,
        items,
        snippets,
        recent_files,
    }
}

pub fn toggle_pin(id: Ulid) -> Option<bool> {
    let sock = default_socket_path();
    if let Ok(IpcResponse::PinState { pinned }) =
        send_request(&sock, &IpcRequest::TogglePin { id })
    {
        return Some(pinned);
    }
    Store::open_default()
        .ok()
        .and_then(|s| s.toggle_pin(id).ok().flatten())
}

pub fn delete_history_item(id: Ulid) {
    let sock = default_socket_path();
    if send_request(&sock, &IpcRequest::Delete { id }).is_ok() {
        return;
    }
    if let Ok(store) = Store::open_default() {
        let _ = store.soft_delete(id);
    }
}

pub fn update_history_text(id: Ulid, text: String) -> Option<HistoryItem> {
    let sock = default_socket_path();
    if let Ok(IpcResponse::HistoryUpdated { item }) =
        send_request(&sock, &IpcRequest::UpdateHistoryText { id, text: text.clone() })
    {
        return Some(item);
    }
    Store::open_default()
        .ok()
        .and_then(|s| s.update_history_text(id, text).ok().flatten())
}

pub fn upsert_snippet(
    folder_name: Option<String>,
    title: String,
    body: String,
) -> Option<Snippet> {
    let sock = default_socket_path();
    let req = IpcRequest::UpsertSnippet {
        id: None,
        folder_name: folder_name.clone(),
        title: title.clone(),
        body: body.clone(),
        shortcut_keyword: None,
    };
    if let Ok(IpcResponse::SnippetSaved { snippet }) = send_request(&sock, &req) {
        return Some(snippet);
    }
    Store::open_default()
        .ok()
        .and_then(|s| s.upsert_snippet(None, folder_name.as_deref(), title, body, None).ok())
}

pub fn delete_snippet(id: Ulid) {
    let sock = default_socket_path();
    if send_request(&sock, &IpcRequest::DeleteSnippet { id }).is_ok() {
        return;
    }
    if let Ok(store) = Store::open_default() {
        let _ = store.delete_snippet(id);
    }
}

pub fn reload_snippets() -> SnippetBundle {
    let sock = default_socket_path();
    if let Ok(IpcResponse::SnippetList { bundle }) = send_request(
        &sock,
        &IpcRequest::ListSnippets {
            query: String::new(),
        },
    ) {
        return bundle;
    }
    Store::open_default()
        .and_then(|s| s.list_snippets(""))
        .unwrap_or(SnippetBundle {
            folders: Vec::new(),
            snippets: Vec::new(),
        })
}

pub fn mark_snippet_used(id: Ulid) {
    let sock = default_socket_path();
    if send_request(&sock, &IpcRequest::MarkSnippetUsed { id }).is_ok() {
        return;
    }
    if let Ok(store) = Store::open_default() {
        let _ = store.mark_snippet_used(id);
    }
}

pub fn paste_item(item: &HistoryItem, strategy: PasteStrategy, target: Option<WindowContext>) {
    let sock = default_socket_path();
    let req = IpcRequest::PasteItem {
        id: item.id,
        strategy,
        target: target.clone(),
    };
    if matches!(send_request(&sock, &req), Ok(IpcResponse::Ok)) {
        return;
    }

    let mut entries = BTreeMap::new();
    match item.kind {
        ContentKind::Image => {
            if let Some(hash) = item.blob_hash.as_deref()
                && let Ok(blobs) = BlobStore::open(kopipe_core::default_data_dir().join("blobs"))
                && let Ok(Some(bytes)) = blobs.get(hash)
            {
                let mime = item
                    .mime_types
                    .iter()
                    .find(|m| m.starts_with("image/"))
                    .cloned()
                    .unwrap_or_else(|| "image/png".to_string());
                entries.insert(mime, bytes);
            }
        }
        ContentKind::File => {
            if let Some(text) = item.text_content.as_deref() {
                entries.insert("text/uri-list".to_string(), text.as_bytes().to_vec());
            }
        }
        _ => {
            if let Some(text) = item.text_content.as_deref() {
                entries.insert(
                    "text/plain;charset=utf-8".to_string(),
                    text.as_bytes().to_vec(),
                );
            }
        }
    }
    if entries.is_empty() {
        return;
    }
    let _ = WaylandClipboardBackend.set_content(&ClipboardPayload { entries });
    if strategy != PasteStrategy::CopyOnly {
        let hypr = HyprlandBackend::new(KopipeConfig::default());
        let _ = hypr.paste_into(target.as_ref(), strategy);
    }
}

pub fn paste_text(text: String, strategy: PasteStrategy, target: Option<WindowContext>) {
    let sock = default_socket_path();
    let req = IpcRequest::PasteText {
        text: text.clone(),
        strategy,
        target: target.clone(),
    };
    if matches!(send_request(&sock, &req), Ok(IpcResponse::Ok)) {
        return;
    }

    let _ = WaylandClipboardBackend.set_content(&ClipboardPayload::text(text));
    if strategy != PasteStrategy::CopyOnly {
        let hypr = HyprlandBackend::new(KopipeConfig::default());
        let _ = hypr.paste_into(target.as_ref(), strategy);
    }
}

pub fn paste_file_uri(file_uri: String, strategy: PasteStrategy, target: Option<WindowContext>) {
    let sock = default_socket_path();
    let req = IpcRequest::PasteFileUri {
        file_uri: file_uri.clone(),
        strategy,
        target: target.clone(),
    };
    if matches!(send_request(&sock, &req), Ok(IpcResponse::Ok)) {
        return;
    }

    let mut entries = BTreeMap::new();
    entries.insert("text/uri-list".to_string(), file_uri.as_bytes().to_vec());
    let _ = WaylandClipboardBackend.set_content(&ClipboardPayload { entries });
    if strategy != PasteStrategy::CopyOnly {
        let hypr = HyprlandBackend::new(KopipeConfig::default());
        let _ = hypr.paste_into(target.as_ref(), strategy);
    }
}

pub fn spawn_color_picker_and_reopen() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe)
            .args(["pick-color", "--reopen-ui"])
            .spawn();
    }
}

pub fn paste_image_file(
    png_path: String,
    strategy: PasteStrategy,
    target: Option<WindowContext>,
    save_to_history: bool,
) {
    let sock = default_socket_path();
    let req = IpcRequest::PasteImageFile {
        png_path: png_path.clone(),
        strategy,
        target: target.clone(),
        save_to_history,
    };
    if matches!(send_request(&sock, &req), Ok(IpcResponse::Ok)) {
        return;
    }

    if let Ok(bytes) = std::fs::read(&png_path)
        && !bytes.is_empty()
    {
        let mut entries = BTreeMap::new();
        entries.insert("image/png".to_string(), bytes);
        let _ = WaylandClipboardBackend.set_content(&ClipboardPayload { entries });
        if strategy != PasteStrategy::CopyOnly {
            let hypr = HyprlandBackend::new(KopipeConfig::default());
            let _ = hypr.paste_into(target.as_ref(), strategy);
        }
    }
}
