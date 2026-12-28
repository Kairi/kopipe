//! What the settings window and the daemon tell each other while two computers are connected.

use serde::{Deserialize, Serialize};

/// Who does what, as seen from the computer that asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupPlan {
    /// The other computer becomes a hub that can read synced clips.
    PeerHub,
    /// The other computer becomes a hub without the Sync Key.
    PeerRelay,
    /// The other computer becomes a client of this one, or of this one's hub.
    PeerClient,
    /// This computer joins what the other one already uses.
    Join,
}

impl SetupPlan {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PeerHub => "peer_hub",
            Self::PeerRelay => "peer_relay",
            Self::PeerClient => "peer_client",
            Self::Join => "join",
        }
    }
}

/// How far a computer is with sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupStage {
    New,
    /// Syncs and holds the Sync Key, so it can add another computer.
    Member,
    /// Relays without the Sync Key, so it cannot add another computer.
    Relay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NearbyState {
    Checking,
    Offline,
    /// Online, but its sync settings are not open.
    NoReply,
    Ready { stage: SetupStage },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NearbyMachine {
    pub ip: String,
    pub name: String,
    pub os: String,
    pub state: NearbyState,
}

/// Two computers that wait for people to compare the code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupRequest {
    pub peer: String,
    pub plan: SetupPlan,
    /// The other computer asked.
    pub incoming: bool,
    /// Empty until both computers have answered.
    pub code: String,
    pub confirmed: bool,
    /// A Sync Key stored on this computer gives way to the shared one.
    pub replaces_key: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupFailure {
    Unreachable,
    Busy,
    Declined,
    TimedOut,
    /// The other computer changed its sync settings in the meantime.
    Changed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupOutcome {
    Connected { peer: String },
    Failed { peer: String, reason: SetupFailure, detail: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncProblemKind {
    Tailscale,
    Unreachable,
    KeyMismatch,
    NoKey,
    Unauthorized,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncProblem {
    pub kind: SyncProblemKind,
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncHealth {
    pub last_success_ms: Option<i64>,
    pub problem: Option<SyncProblem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncSetupState {
    pub stage: SetupStage,
    /// Other computers can find this one right now.
    pub visible: bool,
    pub machines: Vec<NearbyMachine>,
    pub request: Option<SetupRequest>,
    pub outcome: Option<SetupOutcome>,
    pub health: SyncHealth,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum SyncSetupAction {
    /// Also keeps this computer visible to others for a few seconds.
    Poll,
    Invite { ip: String, plan: SetupPlan },
    /// `code` is what the person saw, so a request that arrives meanwhile is never approved.
    Confirm { code: String, send_existing: bool },
    Cancel,
    Dismiss,
}
