use super::DaemonState;
use crate::pairing::{self, Pairing, PairingHost};
use anyhow::Result;
use kopipe_core::{
    KopipeConfig, SyncConfig, SyncProblem, SyncProblemKind, SyncSetupAction, SyncSetupState,
};
use kopipe_ipc::IpcResponse;
use kopipe_store::sync_crypto;
use std::sync::Arc;

impl PairingHost for DaemonState {
    fn pairing(&self) -> &Pairing {
        &self.pairing
    }

    fn sync_config(&self) -> SyncConfig {
        self.current_config().sync
    }

    fn has_sync_key(&self) -> bool {
        let policy = self.current_config().privacy.vault_key_storage;
        sync_crypto::sync_key_status(policy, &self.sync_key_path).fingerprint.is_some()
    }

    fn shared_key(&self) -> Result<String> {
        let policy = self.current_config().privacy.vault_key_storage;
        Ok(sync_crypto::ensure_sync_key(policy, &self.sync_key_path, false)?.0)
    }

    fn apply(&self, sync: SyncConfig, key: Option<&str>, send_existing: bool) -> Result<()> {
        // Start from the file: a broken one must fail here instead of being replaced by defaults.
        let mut config = KopipeConfig::load()?;
        if let Some(key) = key {
            sync_crypto::import_sync_key(config.privacy.vault_key_storage, &self.sync_key_path, key)?;
        }
        if send_existing {
            self.store()?.backfill_sync_events(&config.privacy)?;
        }
        config.sync = sync;
        config.save()?;
        self.reload_config()
    }
}

pub(super) fn record_health(state: &DaemonState, result: std::result::Result<(), &anyhow::Error>) {
    let Ok(mut health) = state.sync_health.lock() else {
        return;
    };
    match result {
        Ok(()) => {
            health.last_success_ms = Some(kopipe_store::now_ms());
            health.problem = None;
        }
        Err(err) => {
            let detail = format!("{err:#}");
            health.problem = Some(SyncProblem { kind: problem_kind(err, &detail), detail });
        }
    }
}

fn problem_kind(err: &anyhow::Error, detail: &str) -> SyncProblemKind {
    if err.is::<crate::sync::SyncKeyMismatchError>() {
        SyncProblemKind::KeyMismatch
    } else if detail.contains("Tailscale is o") {
        SyncProblemKind::Tailscale
    } else if detail.contains("HTTP 401") {
        SyncProblemKind::Unauthorized
    } else if detail.contains("connect to ") {
        SyncProblemKind::Unreachable
    } else {
        SyncProblemKind::Other
    }
}

pub(super) fn handle(state: &Arc<DaemonState>, action: SyncSetupAction) -> IpcResponse {
    let result = match action {
        SyncSetupAction::Poll => {
            pairing::poll(state);
            Ok(())
        }
        SyncSetupAction::Invite { ip, plan } => pairing::invite(state, &ip, plan),
        SyncSetupAction::Confirm { code, send_existing } => {
            state.pairing.confirm(&code, send_existing)
        }
        SyncSetupAction::Cancel => {
            state.pairing.cancel();
            Ok(())
        }
        SyncSetupAction::Dismiss => {
            state.pairing.dismiss();
            Ok(())
        }
    };
    if let Err(err) = result {
        return IpcResponse::Error { message: format!("{err:#}") };
    }
    let view = state.pairing.view();
    IpcResponse::SyncSetup {
        state: Box::new(SyncSetupState {
            stage: pairing::setup_stage(&state.sync_config()),
            visible: view.visible,
            machines: view.machines,
            request: view.request,
            outcome: view.outcome,
            health: state.sync_health.lock().map(|health| health.clone()).unwrap_or_default(),
        }),
    }
}
