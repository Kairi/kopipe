//! Connecting computers from the sync settings: what can be done, and doing it.

use super::SettingsSection;
use crate::{KopipeWindow, backend};
use gpui_kit::*;
use kopipe_core::{
    NearbyMachine, NearbyState, SetupPlan, SetupRequest, SetupStage, SyncSetupAction,
    SyncSetupState,
};
use std::time::Duration;

const POLL_EVERY: Duration = Duration::from_secs(1);

/// Something the arrow keys reach above the first setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SyncAct {
    SendExisting,
    Cancel,
    Confirm,
    Dismiss,
    /// The computer with this IP address.
    Machine(String),
    Plan(String, SetupPlan),
}

fn plans(own: SetupStage, theirs: SetupStage) -> Vec<SetupPlan> {
    use SetupStage::{Member, New};
    match (own, theirs) {
        (New, New) => vec![SetupPlan::PeerHub, SetupPlan::PeerClient, SetupPlan::PeerRelay],
        (New, Member) => vec![SetupPlan::Join],
        (Member, New) => vec![SetupPlan::PeerClient],
        _ => Vec::new(),
    }
}

impl KopipeWindow {
    pub(super) fn sync_configured(&self) -> bool {
        let sync = &self.app.config.sync;
        sync.enabled
            && (sync.role == kopipe_core::SyncRole::Hub || !sync.hub.trim().is_empty())
            // Turned on without a Sync Key, it is still to be set up.
            && self.sync_setup.as_ref().is_none_or(|setup| setup.stage != SetupStage::New)
    }

    pub(super) fn plans_for(&self, machine: &NearbyMachine) -> Vec<SetupPlan> {
        match (&self.sync_setup, machine.state) {
            (Some(setup), NearbyState::Ready { stage }) => plans(setup.stage, stage),
            _ => Vec::new(),
        }
    }

    /// Only one request at a time.
    pub(super) fn sync_can_ask(&self) -> bool {
        self.sync_setup.as_ref().is_some_and(|setup| setup.request.is_none())
    }

    /// Those that can connect first, then online, then offline.
    pub(super) fn sorted_nearby(&self) -> Vec<&NearbyMachine> {
        let Some(setup) = &self.sync_setup else { return Vec::new() };
        let mut machines: Vec<_> = setup.machines.iter().collect();
        machines.sort_by_cached_key(|machine| {
            let rank = match machine.state {
                _ if !self.plans_for(machine).is_empty() => 0,
                NearbyState::Offline => 2,
                _ => 1,
            };
            (rank, machine.name.to_lowercase())
        });
        machines
    }

    /// A relay has nothing to share, and a computer that already syncs has shared it.
    pub(super) fn offers_existing(&self, request: &SetupRequest) -> bool {
        let new = self.sync_setup.as_ref().is_some_and(|setup| setup.stage == SetupStage::New);
        new && !(request.incoming && request.plan == SetupPlan::PeerRelay)
    }

    pub(super) fn sync_acts(&self) -> Vec<SyncAct> {
        let Some(setup) = &self.sync_setup else { return Vec::new() };
        let mut acts = Vec::new();
        if let Some(request) = &setup.request {
            let asks = !request.code.is_empty() && !request.confirmed;
            if asks && self.offers_existing(request) {
                acts.push(SyncAct::SendExisting);
            }
            acts.push(SyncAct::Cancel);
            if asks {
                acts.push(SyncAct::Confirm);
            }
        }
        if setup.outcome.is_some() {
            acts.push(SyncAct::Dismiss);
        }
        if self.sync_can_ask() {
            for machine in self.sorted_nearby() {
                let plans = self.plans_for(machine);
                if plans.is_empty() {
                    continue;
                }
                acts.push(SyncAct::Machine(machine.ip.clone()));
                if self.sync_open_machine.as_ref() == Some(&machine.ip) {
                    acts.extend(plans.into_iter().map(|plan| SyncAct::Plan(machine.ip.clone(), plan)));
                }
            }
        }
        acts
    }

    pub(super) fn focused_sync_act(&self) -> Option<SyncAct> {
        let focus = self.sync_focus.as_ref()?;
        self.sync_acts().into_iter().find(|act| act == focus)
    }

    /// Move between the connection controls. `false` leaves the move to the settings below.
    pub(super) fn move_sync_focus(&mut self, delta: isize) -> bool {
        if self.settings_section != SettingsSection::Sync {
            return false;
        }
        self.sync_focus_first = false;
        let acts = self.sync_acts();
        let at = self.focused_sync_act().and_then(|focus| acts.iter().position(|act| *act == focus));
        let next = match at {
            Some(at) => at.checked_add_signed(delta).filter(|next| *next < acts.len()),
            None if delta < 0 && self.settings_focus_idx == 0 => acts.len().checked_sub(1),
            None => return false,
        };
        self.sync_focus = next.map(|next| acts[next].clone());
        if self.sync_focus.is_none() {
            // Above the first control is the last setting, and below the last one is the first.
            self.settings_focus_idx = if delta < 0 { self.settings_item_count() - 1 } else { 0 };
            let scroll = self.settings_scroll_index(self.settings_focus_idx);
            self.settings_scroll.scroll_to_item(scroll);
        } else {
            self.settings_scroll.scroll_to_item(0);
        }
        true
    }

    pub(super) fn run_sync_act(&mut self, act: SyncAct, cx: &mut Context<Self>) {
        self.sync_focus = Some(act.clone());
        let action = match act {
            SyncAct::SendExisting => {
                self.sync_send_existing = !self.sync_send_existing;
                cx.notify();
                return;
            }
            SyncAct::Machine(ip) => {
                let machine = self
                    .sync_setup
                    .as_ref()
                    .and_then(|setup| setup.machines.iter().find(|machine| machine.ip == ip));
                match machine.map(|machine| self.plans_for(machine)).unwrap_or_default()[..] {
                    // Nothing to choose.
                    [plan] => SyncSetupAction::Invite { ip, plan },
                    _ => {
                        let open = self.sync_open_machine.as_ref() == Some(&ip);
                        self.sync_open_machine = (!open).then_some(ip);
                        cx.notify();
                        return;
                    }
                }
            }
            SyncAct::Plan(ip, plan) => SyncSetupAction::Invite { ip, plan },
            SyncAct::Cancel => SyncSetupAction::Cancel,
            SyncAct::Dismiss => SyncSetupAction::Dismiss,
            SyncAct::Confirm => {
                let Some(request) = self.sync_setup.as_ref().and_then(|setup| setup.request.as_ref())
                else {
                    return;
                };
                SyncSetupAction::Confirm {
                    code: request.code.clone(),
                    send_existing: self.sync_send_existing && self.offers_existing(request),
                }
            }
        };
        // The computers would start with the saved settings, not with the ones on screen.
        let starts = matches!(action, SyncSetupAction::Invite { .. } | SyncSetupAction::Confirm { .. });
        if starts && self.settings_draft.sync != self.app.config.sync {
            let text = self.l10n().pick(
                "Save the changed sync settings first (Ctrl+S).",
                "変更した同期の設定を先に保存してください（Ctrl+S）。",
                "请先保存更改的同步设置（Ctrl+S）。",
                "변경한 동기화 설정을 먼저 저장하세요 (Ctrl+S).",
            );
            self.show_toast(text.to_string(), cx);
            return;
        }
        self.sync_open_machine = None;
        self.sync_act_task = Some(cx.spawn(async move |this, cx| {
            let result =
                cx.background_executor().spawn(async move { backend::sync_setup(action) }).await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(state) => this.show_sync_setup(state, cx),
                Err(err) => this.show_toast(format!("{err:#}"), cx),
            });
        }));
        cx.notify();
    }

    pub(crate) fn show_sync_setup(&mut self, state: SyncSetupState, cx: &mut Context<Self>) {
        let before = self.sync_setup.as_ref();
        let code = |state: &SyncSetupState| state.request.as_ref().map(|request| request.code.clone());
        let new_request = state.request.is_some() && before.and_then(code) != code(&state);
        let synced = before.is_none_or(|before| {
            before.health != state.health || before.outcome != state.outcome
        });
        if new_request {
            self.sync_send_existing = true;
            self.sync_open_machine = None;
            self.sync_focus_first = false;
            // Enter must not approve a request that has just appeared.
            self.sync_focus = Some(SyncAct::Cancel);
            self.settings_scroll.scroll_to_item(0);
        }
        self.sync_setup_failed = false;
        self.sync_setup = Some(state);
        if self.sync_focus_first && !self.sync_configured() {
            self.sync_focus = self.sync_acts().into_iter().next();
            self.sync_focus_first = self.sync_focus.is_none();
        }
        if synced {
            self.refresh_sync_dashboard(cx);
        }
        cx.notify();
    }

    /// Ask the daemon while the sync settings are open. That also makes this computer visible.
    pub(super) fn poll_sync_setup(&mut self, cx: &mut Context<Self>) {
        self.sync_poll_task = Some(cx.spawn(async move |this, cx| {
            for polls in 1u64.. {
                let result = cx
                    .background_executor()
                    .spawn(async { backend::sync_setup(SyncSetupAction::Poll) })
                    .await;
                let open = this.update(cx, |this, cx| {
                    let open = this.settings_open && this.settings_section == SettingsSection::Sync;
                    match result {
                        _ if !open => {}
                        Ok(state) => {
                            this.show_sync_setup(state, cx);
                            // A hub only learns from its log that another computer has synced.
                            if polls % 5 == 0 {
                                this.refresh_sync_dashboard(cx);
                            }
                        }
                        Err(_) => {
                            this.sync_setup = None;
                            this.sync_setup_failed = true;
                            cx.notify();
                        }
                    }
                    open
                });
                if !matches!(open, Ok(true)) {
                    return;
                }
                cx.background_executor().timer(POLL_EVERY).await;
            }
        }));
    }
}
