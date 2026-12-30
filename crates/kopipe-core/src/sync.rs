use crate::{ContentKind, HistoryItem, LinkInfo, PrivacyConfig, Snippet, contains_secret};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ulid::Ulid;

pub const SYNC_PROTOCOL_VERSION: &str = "v2";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncTag {
    History,
    Snippet,
    Folder,
    Bundle,
    Shell,
}

impl SyncTag {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::History => "history",
            Self::Snippet => "snippet",
            Self::Folder => "folder",
            Self::Bundle => "bundle",
            Self::Shell => "shell",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "history" => Some(Self::History),
            "snippet" => Some(Self::Snippet),
            "folder" => Some(Self::Folder),
            "bundle" => Some(Self::Bundle),
            "shell" => Some(Self::Shell),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncHistoryItem {
    pub id: Ulid,
    #[serde(default)]
    pub paste_later: bool,
    pub host_id: String,
    pub hostname: String,
    pub source_app: Option<String>,
    pub source_title: Option<String>,
    pub kind: ContentKind,
    pub mime_types: Vec<String>,
    pub text_content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html_content: Option<String>,
    pub blob_hash: Option<String>,
    pub byte_size: u64,
    pub image_width: Option<u32>,
    pub image_height: Option<u32>,
    pub content_hash: String,
    pub pinned: bool,
    pub use_count: u64,
    pub created_at_ms: i64,
    pub last_used_at_ms: i64,
    pub updated_at_ms: i64,
    pub deleted_at_ms: Option<i64>,
    #[serde(default)]
    pub link: Option<LinkInfo>,
}

impl From<&HistoryItem> for SyncHistoryItem {
    fn from(item: &HistoryItem) -> Self {
        Self {
            id: item.id,
            paste_later: item.paste_later,
            host_id: item.host_id.clone(),
            hostname: item.hostname.clone(),
            source_app: item.source_app.clone(),
            source_title: item.source_title.clone(),
            kind: item.kind,
            mime_types: item.mime_types.clone(),
            text_content: item.text_content.clone(),
            html_content: item.html_content.clone(),
            blob_hash: item.blob_hash.clone(),
            byte_size: item.byte_size,
            image_width: item.image_width,
            image_height: item.image_height,
            content_hash: item.content_hash.clone(),
            pinned: item.pinned,
            use_count: item.use_count,
            created_at_ms: item.created_at_ms,
            last_used_at_ms: item.last_used_at_ms,
            updated_at_ms: item.updated_at_ms,
            deleted_at_ms: item.deleted_at_ms,
            link: item.link.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SyncBundleContent {
    Text {
        kind: ContentKind,
        text: String,
    },
    Image {
        #[serde(with = "serde_base64_bytes")]
        png_bytes: Vec<u8>,
    },
}

mod serde_base64_bytes {
    use serde::{Deserializer, Serializer, de};

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&crate::base64::encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        struct BytesOrBase64;
        impl<'de> de::Visitor<'de> for BytesOrBase64 {
            type Value = Vec<u8>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "a base64 string or byte sequence")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Vec<u8>, E> {
                crate::base64::decode(v).map_err(E::custom)
            }
            // Events already queued in a local database hold a number array.
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<u8>, A::Error> {
                let mut out = Vec::new();
                while let Some(b) = seq.next_element::<u8>()? {
                    out.push(b);
                }
                Ok(out)
            }
        }
        d.deserialize_any(BytesOrBase64)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncBundleEntry {
    pub history_id: Option<Ulid>,
    pub content: SyncBundleContent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncBundleRecord {
    pub id: Ulid,
    pub revision: u64,
    pub name: String,
    pub tried: String,
    pub next: String,
    pub entries: Vec<SyncBundleEntry>,
    /// Set only when this record is the published version. Draft saves leave it empty.
    pub share_id: Option<Ulid>,
    pub updated_at_ms: i64,
}

/// Atuin-inspired append-only sync event payload.
/// By design, Secrets / Vault items have NO variant here and are never synced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SyncPayload {
    HistoryUpsert {
        item: Box<SyncHistoryItem>,
    },
    HistoryPin {
        id: Ulid,
        pinned: bool,
        updated_at_ms: i64,
    },
    HistoryDelete {
        id: Ulid,
        deleted_at_ms: i64,
    },
    HistoryRestore {
        id: Ulid,
        updated_at_ms: i64,
    },
    HistoryPurge {
        id: Ulid,
        purged_at_ms: i64,
    },
    SnippetFolderUpsert {
        id: Ulid,
        name: String,
        sort_order: i64,
        updated_at_ms: i64,
        deleted_at_ms: Option<i64>,
    },
    SnippetUpsert {
        snippet: Snippet,
    },
    SnippetDelete {
        id: Ulid,
        deleted_at_ms: i64,
    },
    BundleUpsert {
        bundle: SyncBundleRecord,
    },
    BundleRevoke {
        bundle_id: Ulid,
        /// This share and every earlier share of the bundle stop working.
        share_id: Ulid,
        revision: u64,
        updated_at_ms: i64,
    },
    BundleDelete {
        bundle_id: Ulid,
        deleted_at_ms: i64,
    },
    ShellCommand {
        command: String,
        shell: String,
        cwd: Option<String>,
        timestamp_ms: i64,
    },
}

impl crate::SyncConfig {
    pub fn allows(&self, tag: SyncTag) -> bool {
        match tag {
            SyncTag::History => self.sync_history,
            SyncTag::Snippet | SyncTag::Folder => self.sync_snippets,
            SyncTag::Bundle => self.sync_bundles,
            SyncTag::Shell => self.sync_shell_history,
        }
    }
}

impl SyncPayload {
    pub fn tag(&self) -> SyncTag {
        match self {
            Self::HistoryUpsert { .. }
            | Self::HistoryPin { .. }
            | Self::HistoryDelete { .. }
            | Self::HistoryRestore { .. }
            | Self::HistoryPurge { .. } => SyncTag::History,
            Self::SnippetFolderUpsert { .. } => SyncTag::Folder,
            Self::SnippetUpsert { .. } | Self::SnippetDelete { .. } => SyncTag::Snippet,
            Self::BundleUpsert { .. }
            | Self::BundleRevoke { .. }
            | Self::BundleDelete { .. } => SyncTag::Bundle,
            Self::ShellCommand { .. } => SyncTag::Shell,
        }
    }

    /// Defense-in-depth check: never sync text that matches configured secret detectors,
    /// kopipe exported keys (`kopipe-vk1:` / `kopipe-sk1:`), or private key/secret commands.
    pub fn contains_secret_content(&self, privacy: &PrivacyConfig) -> bool {
        let check = |t: &str| contains_secret(t, privacy) || crate::contains_private_command(t);
        match self {
            Self::HistoryUpsert { item } => {
                item.text_content.as_deref().is_some_and(check)
                    || item.html_content.as_deref().is_some_and(|html| {
                        crate::contains_sensitive_html(html, &privacy.secret_patterns)
                    })
            }
            Self::SnippetUpsert { snippet } => check(&snippet.title) || check(&snippet.body),
            Self::ShellCommand { command, cwd, .. } => {
                check(command) || cwd.as_deref().is_some_and(check)
            }
            Self::BundleUpsert { bundle } => {
                check(&bundle.name)
                    || check(&bundle.tried)
                    || check(&bundle.next)
                    || bundle.entries.iter().any(|e| match &e.content {
                        SyncBundleContent::Text { text, .. } => check(text),
                        SyncBundleContent::Image { .. } => false,
                    })
            }
            _ => false,
        }
    }

    /// The clip, snippet or bundle this event belongs to, and whether the event removes it for good.
    /// Relay-Only Hubs get this as a keyed token, so they can drop the ciphertext of removed items.
    pub fn item_target(&self) -> Option<(Ulid, bool)> {
        match self {
            Self::HistoryUpsert { item } => Some((item.id, false)),
            Self::HistoryPin { id, .. }
            | Self::HistoryDelete { id, .. }
            | Self::HistoryRestore { id, .. } => Some((*id, false)),
            Self::SnippetUpsert { snippet } => Some((snippet.id, false)),
            Self::BundleUpsert { bundle } => Some((bundle.id, false)),
            Self::BundleRevoke { bundle_id, .. } => Some((*bundle_id, false)),
            Self::HistoryPurge { id, .. } | Self::SnippetDelete { id, .. } => Some((*id, true)),
            Self::BundleDelete { bundle_id, .. } => Some((*bundle_id, true)),
            Self::SnippetFolderUpsert { .. } | Self::ShellCommand { .. } => None,
        }
    }

    /// Referenced image blob hashes that should accompany this event.
    pub fn referenced_blob_hashes(&self) -> Vec<String> {
        match self {
            Self::HistoryUpsert { item } => {
                let mut hashes = Vec::new();
                if let Some(h) = &item.blob_hash {
                    hashes.push(h.clone());
                }
                if let Some(link) = &item.link
                    && let Some(h) = &link.image
                {
                    hashes.push(h.clone());
                }
                hashes
            }
            Self::SnippetUpsert { snippet } => snippet.image_blob_hash.iter().cloned().collect(),
            _ => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncEvent {
    pub id: Ulid,
    pub host_id: String,
    pub hostname: String,
    pub tag: SyncTag,
    pub seq: i64,
    pub timestamp_ms: i64,
    pub payload: SyncPayload,
}

/// E2EE wire envelope for Sync Protocol v2.
/// `ciphertext` holds Base64(12-byte random nonce || AES-256-GCM(JSON(`SyncPayload`)) || 16-byte tag)
/// authenticated with unambiguous length-prefixed AAD bound to every envelope metadata field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedSyncEvent {
    pub id: Ulid,
    pub host_id: String,
    pub hostname: String,
    pub tag: SyncTag,
    pub seq: i64,
    pub timestamp_ms: i64,
    pub key_id: String,
    pub ciphertext: String,
    /// Optional keyed BLAKE3 token for a history item ID so a Relay-Only Hub can drop
    /// prior encrypted envelopes when a purge tombstone arrives, without learning the ULID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_token: Option<String>,
    /// True only for events that remove an item for good; authenticated inside AAD.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_purge: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncStatusResponse {
    pub protocol_version: String,
    pub hub_host_id: String,
    pub hub_hostname: String,
    #[serde(default)]
    pub relay_only: bool,
    /// Public 16-hex-char Sync Key fingerprint (on a relay-only Hub, of the envelopes it holds).
    #[serde(default)]
    pub key_id: Option<String>,
    /// Map of `host_id -> max_seq` known by the hub.
    pub host_seqs: BTreeMap<String, i64>,
    pub total_events: u64,
    /// The computers that sync with this hub, so that every client can show all of them.
    #[serde(default)]
    pub peers: Vec<SyncPeerRecord>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPushRequest {
    pub protocol_version: String,
    pub events: Vec<EncryptedSyncEvent>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPushResponse {
    pub protocol_version: String,
    pub accepted: usize,
    pub skipped: usize,
    /// Event IDs accepted or already present (duplicate/compacted) on the Hub.
    #[serde(default)]
    pub acknowledged_ids: Vec<Ulid>,
    /// Event IDs rejected by Hub policy (e.g. secret detector); not treated as synced.
    #[serde(default)]
    pub rejected_ids: Vec<Ulid>,
    pub host_seqs: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPeerRecord {
    pub host_id: String,
    pub hostname: String,
    /// `"hub"`, `"client"`, or `""` when inferred only from synced events.
    #[serde(default)]
    pub role: String,
    pub last_synced_at_ms: i64,
    pub last_pushed_events: u64,
    pub last_pulled_events: u64,
    pub total_events: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPullRequest {
    /// Map of `host_id -> last_seen_seq` on the requesting client.
    pub since: BTreeMap<String, i64>,
    pub limit: usize,
    #[serde(default)]
    pub client_host_id: Option<String>,
    #[serde(default)]
    pub client_hostname: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPullResponse {
    pub protocol_version: String,
    pub events: Vec<EncryptedSyncEvent>,
    pub has_more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TailscalePeer {
    pub host_name: String,
    pub dns_name: String,
    pub tailscale_ips: Vec<String>,
    pub os: String,
    pub online: bool,
    pub active: bool,
    pub is_self: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TailscaleStatus {
    pub available: bool,
    pub online: bool,
    pub backend_state: String,
    pub self_node: Option<TailscalePeer>,
    pub peers: Vec<TailscalePeer>,
}

impl TailscaleStatus {
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            available: false,
            online: false,
            backend_state: reason.into(),
            self_node: None,
            peers: Vec::new(),
        }
    }

    pub fn self_ipv4(&self) -> Option<&str> {
        self.self_node.as_ref().and_then(|n| {
            n.tailscale_ips
                .iter()
                .find(|ip| !ip.contains(':'))
                .or_else(|| n.tailscale_ips.first())
                .map(String::as_str)
        })
    }

    /// Resolve a Tailscale hostname, MagicDNS name, or direct IP to a Tailscale IP.
    pub fn resolve_peer_ip(&self, target: &str) -> Option<String> {
        let needle = target.trim().trim_end_matches('.').to_ascii_lowercase();
        if needle.is_empty() {
            return None;
        }
        let all = self.self_node.iter().chain(self.peers.iter());
        for peer in all {
            let host = peer.host_name.trim().to_ascii_lowercase();
            let dns = peer.dns_name.trim().trim_end_matches('.').to_ascii_lowercase();
            let short_dns = dns.split('.').next().unwrap_or("");
            if host == needle
                || dns == needle
                || short_dns == needle
                || peer.tailscale_ips.iter().any(|ip| ip.eq_ignore_ascii_case(&needle))
            {
                return peer
                    .tailscale_ips
                    .iter()
                    .find(|ip| !ip.contains(':'))
                    .or_else(|| peer.tailscale_ips.first())
                    .cloned();
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_payload_is_flagged_by_defense_in_depth() {
        let privacy = PrivacyConfig::default();
        let secret_item = SyncHistoryItem {
            id: Ulid::new(),
            paste_later: false,
            host_id: "h1".into(),
            hostname: "omarchy".into(),
            source_app: None,
            source_title: None,
            kind: ContentKind::Text,
            mime_types: vec!["text/plain".into()],
            html_content: None,
            text_content: Some("ghp_1234567890abcdefghijklmnopqrstuvwxyz".into()),
            blob_hash: None,
            byte_size: 40,
            image_width: None,
            image_height: None,
            content_hash: "abc".into(),
            pinned: false,
            use_count: 0,
            created_at_ms: 1,
            last_used_at_ms: 1,
            updated_at_ms: 1,
            deleted_at_ms: None,
            link: None,
        };
        let payload = SyncPayload::HistoryUpsert {
            item: Box::new(secret_item),
        };
        assert!(payload.contains_secret_content(&privacy));

        let safe = SyncPayload::ShellCommand {
            command: "cargo test --workspace".into(),
            shell: "zsh".into(),
            cwd: Some("/home/kairi/kopipe".into()),
            timestamp_ms: 1,
        };
        assert!(!safe.contains_secret_content(&privacy));
    }

    #[test]
    fn tailscale_status_resolves_hostname_and_magic_dns() {
        let status = TailscaleStatus {
            available: true,
            online: true,
            backend_state: "Running".into(),
            self_node: Some(TailscalePeer {
                host_name: "omatop".into(),
                dns_name: "omatop.tail1234.ts.net.".into(),
                tailscale_ips: vec!["100.64.0.2".into(), "fd7a:115c:a1e0::2".into()],
                os: "linux".into(),
                online: true,
                active: true,
                is_self: true,
            }),
            peers: vec![TailscalePeer {
                host_name: "omarchy".into(),
                dns_name: "omarchy.tail1234.ts.net.".into(),
                tailscale_ips: vec!["100.64.0.1".into()],
                os: "linux".into(),
                online: true,
                active: true,
                is_self: false,
            }],
        };
        assert_eq!(status.self_ipv4(), Some("100.64.0.2"));
        assert_eq!(status.resolve_peer_ip("omarchy").as_deref(), Some("100.64.0.1"));
        assert_eq!(
            status.resolve_peer_ip("omarchy.tail1234.ts.net").as_deref(),
            Some("100.64.0.1")
        );
        assert_eq!(status.resolve_peer_ip("100.64.0.1").as_deref(), Some("100.64.0.1"));
        assert_eq!(status.resolve_peer_ip("unknown"), None);
    }
}
