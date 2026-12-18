use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ulid::Ulid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncTag {
    History,
    Snippet,
    Folder,
    Settings,
}

/// Atuin-inspired immutable append-only record log entry.
/// In v1 this is recorded locally; in v2 it is wrapped in an E2E encrypted envelope for sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncRecord {
    pub id: Ulid,
    pub host_id: String,
    pub tag: SyncTag,
    pub idx: u64,
    pub version: String,
    pub timestamp_ms: i64,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedRecord {
    pub id: Ulid,
    pub host_id: String,
    pub tag: SyncTag,
    pub idx: u64,
    pub version: String,
    pub timestamp_ms: i64,
    pub ciphertext: Vec<u8>,
}

pub type HostCursors = BTreeMap<(String, SyncTag), u64>;

pub trait SyncTransport: Send + Sync {
    fn push(&self, records: &[EncryptedRecord]) -> Result<()>;
    fn pull(&self, cursors: &HostCursors) -> Result<Vec<EncryptedRecord>>;
}

#[derive(Debug, Default)]
pub struct LocalOnlySyncTransport;

impl SyncTransport for LocalOnlySyncTransport {
    fn push(&self, _records: &[EncryptedRecord]) -> Result<()> {
        Ok(())
    }

    fn pull(&self, _cursors: &HostCursors) -> Result<Vec<EncryptedRecord>> {
        Ok(Vec::new())
    }
}
