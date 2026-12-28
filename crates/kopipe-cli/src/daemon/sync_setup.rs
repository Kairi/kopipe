use super::DaemonState;
use crate::pairing::{self, Pairing, PairingHost};
use anyhow::Result;
use kopipe_core::{
    KopipeConfig, SetupStage, SyncConfig, SyncProblem, SyncProblemKind, SyncSetupAction, SyncSetupState,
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
        // Two different keys, or a keyring that can't be read, also count as a key.
        let key = sync_crypto::sync_key_status(policy, &self.sync_key_path);
        key.fingerprint.is_some() || key.conflict || key.keyring_has_key || key.file_exists
    }

    fn shared_key(&self) -> Result<String> {
        let policy = self.current_config().privacy.vault_key_storage;
        Ok(sync_crypto::ensure_sync_key(policy, &self.sync_key_path, false)?.0)
    }

    fn check(&self) -> Result<()> {
        KopipeConfig::load().map(drop)
    }

    fn apply(&self, sync: SyncConfig, key: Option<&str>, send_existing: bool) -> Result<()> {
        // Start from the file: a broken one must fail here instead of being replaced by defaults.
        let config = KopipeConfig::load()?;
        let policy = config.privacy.vault_key_storage;
        if send_existing {
            self.store()?.backfill_sync_events(&config.privacy)?;
        } else if pairing::setup_stage(&config.sync) == SetupStage::New && !sync.relay_only {
            // Changes are recorded while sync is off too.
            self.store()?.forget_own_sync_events()?;
        }
        let old_key = match key {
            Some(_) if self.has_sync_key() => {
                Some(sync_crypto::export_sync_key(policy, &self.sync_key_path)?)
            }
            _ => None,
        };
        if let Some(key) = key {
            sync_crypto::import_sync_key(policy, &self.sync_key_path, key)?;
        }
        // Read again, because the settings window may have saved while history was prepared.
        let saved = KopipeConfig::load().and_then(|mut config| {
            config.sync = sync;
            config.save()
        });
        if let Err(err) = saved {
            if let Some(old_key) = old_key {
                sync_crypto::import_sync_key(policy, &self.sync_key_path, &old_key)?;
            }
            return Err(err);
        }
        if let Ok(mut health) = self.sync_health.lock() {
            *health = Default::default();
        }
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
