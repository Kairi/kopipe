use crate::bundle;
use anyhow::{Context, Result};
use kopipe_core::{
    ClipboardBackend, ClipboardPayload, ContextBundle, HistoryItem, HistoryQuery,
    KopipeConfig, NewHistoryEntry, PROGRAM_WRITE_TITLE, SecretItem, SecretSummary,
    SharedBundle, SnippetBundle, StatsSummary,
};
use kopipe_ipc::{
    IpcRequest, IpcResponse, default_socket_path, send_request, send_request_if_running,
    send_request_with_timeout,
};
use kopipe_platform::{PlatformClipboardBackend, ShellHistoryEntry, scan_shell_history};
use kopipe_store::{BlobStore, Store};
use std::path::{Path, PathBuf};
use ulid::Ulid;

pub trait McpBackend {
    fn history_config(&self) -> Result<KopipeConfig>;
    fn search_history(&self, query: HistoryQuery, romaji: bool) -> Result<Vec<HistoryItem>>;
    fn get_item(&self, id: Option<Ulid>) -> Result<Option<HistoryItem>>;
    fn load_blob(&self, hash: &str) -> Result<Option<Vec<u8>>>;
    fn write_clipboard(&self, text: String, record: bool, source_app: Option<String>)
    -> Result<()>;
    fn list_snippets(&self, query: &str) -> Result<SnippetBundle>;
    fn save_snippet(
        &self,
        folder: Option<String>,
        title: String,
        body: String,
        keyword: Option<String>,
    ) -> Result<kopipe_core::Snippet>;
    fn delete_snippet(&self, id: Ulid) -> Result<bool>;
    fn toggle_pin(&self, id: Ulid) -> Result<Option<bool>>;
    fn search_shell_history(
        &self,
        query: &str,
        limit: usize,
        cfg: &KopipeConfig,
    ) -> Result<Vec<ShellHistoryEntry>>;
    fn list_secrets(&self, query: &str) -> Result<Vec<SecretSummary>>;
    fn request_secret_access(
        &self,
        id: Ulid,
        requester: String,
        reason: Option<String>,
    ) -> Result<Result<(SecretItem, String), String>>;
    fn stats(&self) -> Result<StatsSummary>;
    fn hostname(&self) -> Result<String>;
    fn get_shared_bundle(&self, id: Ulid) -> Result<SharedBundle>;
    fn create_bundle(
        &self,
        name: String,
        item_ids: Vec<Ulid>,
        combined_text: String,
    ) -> Result<ContextBundle>;
}

/// Only an absent daemon permits a local change. A lost reply can follow a completed one.
pub fn request_or_local<T>(
    sock: &Path,
    req: &IpcRequest,
    expect: impl FnOnce(IpcResponse) -> Option<T>,
    local: impl FnOnce(Store) -> Result<T>,
) -> Result<T> {
    match send_request_if_running(sock, req) {
        Ok(None) => local(Store::open_default()?),
        Ok(Some(IpcResponse::Error { message })) => anyhow::bail!(message),
        reply => reply
            .ok()
            .flatten()
            .and_then(expect)
            .context("change unconfirmed, check before retrying"),
    }
}

pub struct LiveMcpBackend {
    socket_path: PathBuf,
    blobs_dir: PathBuf,
    session: String,
}

impl LiveMcpBackend {
    pub fn default_live() -> Self {
        Self {
            socket_path: default_socket_path(),
            blobs_dir: kopipe_core::default_data_dir().join("blobs"),
            session: Ulid::new().to_string(),
        }
    }
}

impl McpBackend for LiveMcpBackend {
    fn history_config(&self) -> Result<KopipeConfig> {
        KopipeConfig::load()
    }

    fn search_history(&self, query: HistoryQuery, romaji: bool) -> Result<Vec<HistoryItem>> {
        if let Ok(IpcResponse::HistoryList { items }) = send_request(
            &self.socket_path,
            &IpcRequest::Search {
                query: query.clone(),
            },
        ) {
            return Ok(items);
        }
        Store::open_default()?.search_history_with_romaji(&query, romaji)
    }

    fn get_item(&self, id: Option<Ulid>) -> Result<Option<HistoryItem>> {
        if let Ok(IpcResponse::HistoryItemDetail { item }) =
            send_request(&self.socket_path, &IpcRequest::GetItem { id })
        {
            return Ok(item);
        }
        let store = Store::open_default()?;
        match id {
            Some(ulid) => store.get_history_item(ulid),
            None => Ok(store
                .search_history(&HistoryQuery {
                    limit: 1,
                    ..Default::default()
                })?
                .into_iter()
                .next()),
        }
    }

    fn load_blob(&self, hash: &str) -> Result<Option<Vec<u8>>> {
        BlobStore::open(&self.blobs_dir)?.get(hash)
    }

    fn write_clipboard(
        &self,
        text: String,
        record: bool,
        source_app: Option<String>,
    ) -> Result<()> {
        let req = IpcRequest::WriteClipboard {
            text: text.clone(),
            record,
            source_app: source_app.clone(),
        };
        kopipe_ipc::write_clipboard_or_local(&self.socket_path, &req, || {
            if record {
                let store = Store::open_default()?;
                let app = source_app.unwrap_or_else(|| "mcp-agent".to_string());
                let entry = NewHistoryEntry::text(app, PROGRAM_WRITE_TITLE, text.clone());
                crate::daemon::record_entry(&store, &KopipeConfig::load()?, entry)?;
            }
            PlatformClipboardBackend.set_content(&ClipboardPayload::text(text))
        })?;
        Ok(())
    }

    fn list_snippets(&self, query: &str) -> Result<SnippetBundle> {
        if let Ok(IpcResponse::SnippetList { bundle }) = send_request(
            &self.socket_path,
            &IpcRequest::ListSnippets {
                query: query.to_string(),
            },
        ) {
            return Ok(bundle);
        }
        let romaji = KopipeConfig::load_or_default().features.romaji_search;
        Store::open_default()?.list_snippets_with_romaji(query, romaji)
    }

    fn save_snippet(
        &self,
        folder: Option<String>,
        title: String,
        body: String,
        keyword: Option<String>,
    ) -> Result<kopipe_core::Snippet> {
        let req = IpcRequest::UpsertSnippet {
            id: None,
            folder_name: folder.clone(),
            title: title.clone(),
            body: body.clone(),
            shortcut_keyword: keyword.clone(),
            image_blob_hash: None,
        };
        request_or_local(
            &self.socket_path,
            &req,
            |reply| match reply {
                IpcResponse::SnippetSaved { snippet } => Some(snippet),
                _ => None,
            },
            |store| store.upsert_snippet(None, folder.as_deref(), title, body, keyword),
        )
    }

    fn delete_snippet(&self, id: Ulid) -> Result<bool> {
        request_or_local(
            &self.socket_path,
            &IpcRequest::DeleteSnippet { id },
            |reply| match reply {
                IpcResponse::Deleted { deleted } => Some(deleted),
                _ => None,
            },
            |store| store.delete_snippet(id),
        )
    }

    fn toggle_pin(&self, id: Ulid) -> Result<Option<bool>> {
        request_or_local(
            &self.socket_path,
            &IpcRequest::TogglePin { id },
            |reply| match reply {
                IpcResponse::PinState { pinned } => Some(Some(pinned)),
                _ => None,
            },
            |store| store.toggle_pin(id),
        )
    }

    fn search_shell_history(
        &self,
        query: &str,
        limit: usize,
        cfg: &KopipeConfig,
    ) -> Result<Vec<ShellHistoryEntry>> {
        let all = scan_shell_history(cfg.sources.shell_history_limit.max(limit));
        let matcher = kopipe_core::KopipeMatcher::with_romaji(query, cfg.features.romaji_search);
        let filtered: Vec<ShellHistoryEntry> = all
            .into_iter()
            .filter(|e| {
                matcher.is_empty()
                    || matcher.matches_shell_entry(
                        &e.command,
                        &e.shell,
                        e.cwd.as_deref(),
                        e.timestamp_ms,
                    )
            })
            .take(limit)
            .collect();
        Ok(filtered)
    }

    fn list_secrets(&self, query: &str) -> Result<Vec<SecretSummary>> {
        if let Ok(IpcResponse::SecretList { secrets }) = send_request(
            &self.socket_path,
            &IpcRequest::ListSecrets {
                query: query.to_string(),
            },
        ) {
            return Ok(secrets);
        }
        Store::open_default()?.list_secrets(query)
    }

    fn request_secret_access(
        &self,
        id: Ulid,
        requester: String,
        reason: Option<String>,
    ) -> Result<Result<(SecretItem, String), String>> {
        let resp = send_request_with_timeout(
            &self.socket_path,
            &IpcRequest::RequestSecretAccess {
                id,
                requester,
                reason,
                session: self.session.clone(),
            },
            std::time::Duration::from_secs(35),
        )?;
        match resp {
            IpcResponse::SecretAccessGranted { item, decision } => Ok(Ok((item, decision))),
            IpcResponse::SecretAccessDenied { reason } => Ok(Err(reason)),
            IpcResponse::Error { message } => Ok(Err(message)),
            other => Ok(Err(format!("unexpected IPC response: {other:?}"))),
        }
    }

    fn stats(&self) -> Result<StatsSummary> {
        if let Ok(IpcResponse::Stats { summary }) =
            send_request(&self.socket_path, &IpcRequest::Stats)
        {
            return Ok(summary);
        }
        Store::open_default()?.stats()
    }

    fn hostname(&self) -> Result<String> {
        Ok(Store::open_default()?.hostname().to_string())
    }

    fn get_shared_bundle(&self, id: Ulid) -> Result<SharedBundle> {
        bundle::read_share(id)
    }

    fn create_bundle(
        &self,
        name: String,
        item_ids: Vec<Ulid>,
        combined_text: String,
    ) -> Result<ContextBundle> {
        Store::open_default()?.create_context_bundle(name, item_ids, combined_text)
    }
}

