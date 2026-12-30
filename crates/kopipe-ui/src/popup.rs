use super::*;
use std::time::{Duration, Instant};

pub(super) struct ResidentPopup {
    handle: AnyWindowHandle,
    view: WeakEntity<KopipeWindow>,
}

impl ResidentPopup {
    pub(super) fn new(handle: AnyWindowHandle, view: &Entity<KopipeWindow>) -> Self {
        Self {
            handle,
            view: view.downgrade(),
        }
    }

    fn update<R>(
        &self,
        cx: &mut App,
        action: impl FnOnce(&mut KopipeWindow, &mut Window, &mut Context<KopipeWindow>) -> R,
    ) -> Option<R> {
        self.handle
            .update(cx, |_, window, cx| {
                self.view
                    .update(cx, |view, cx| action(view, window, cx))
                    .ok()
            })
            .ok()
            .flatten()
    }
}

impl KopipeWindow {
    /// The shortcut opened the popup and its modifier keys are still down, so pressing the
    /// letter again picks the next row, as Alt+Tab does. Returns false for a new shortcut.
    fn cycle_held(&mut self, back: bool, pressed: Instant, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let held = match self.keys_released_at {
            // The command needs a moment to arrive.
            Some(released) => pressed < released + Duration::from_millis(60),
            None => holds_shortcut(window.modifiers()) || self.opening_until.is_some_and(|until| pressed < until),
        };
        let can_cycle = self.pending_approval.is_none()
            && !self.settings_open
            && !self.is_covered()
            && self.bundle_view.is_none()
            && self.selection().is_empty()
            && matches!(self.right_mode, RightPaneMode::Preview);
        // The first press with Shift asks for the details. After that, Shift goes back.
        if !held || !can_cycle || back && self.is_simple() && !self.app.one_hand_paste_armed {
            return false;
        }
        self.cycle_rows(if back && self.is_simple() { -1 } else { 1 }, cx);
        if self.keys_released_at.is_some() {
            self.paste_cycled(window, cx);
        }
        true
    }

    /// Closes the popup once another window has the focus, unless something would be lost.
    pub(super) fn close_when_left(&self, window: &mut Window, cx: &mut Context<Self>) {
        // When Hyprland click-to-focus is active, focus only leaves on an intentional click
        // or keyboard switch rather than mouse hover passing over another window.
        let delay = if self.hyprland_click_focus {
            Duration::from_millis(50)
        } else {
            Duration::from_millis(300)
        };
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let busy = this.dragged_out
                    || cx.has_active_drag()
                    || this.pending_approval.is_some()
                    || this.settings_open
                    || this.onboarding.is_some()
                    || this.bundle_view.is_some()
                    || !matches!(this.right_mode, RightPaneMode::Preview);
                if !window.is_window_active() && !busy {
                    this.close_popup(window, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn paste_cycled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.onboarding.is_some() {
            self.app.one_hand_paste_armed = false;
            return;
        }
        if std::mem::take(&mut self.app.one_hand_paste_armed) {
            self.activate_selected(PasteStrategy::Auto, window, cx);
        }
    }

    pub(super) fn allow_popup_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.ask_discard(Destination::Close, window, cx) {
            return false;
        }
        self.bundle_view.as_ref().is_none_or(|bundle| {
            bundle.update(cx, |bundle, cx| bundle.allow_popup_close(window, cx))
        })
    }

    pub(super) fn request_secret_approval(
        &mut self,
        prompt: SecretApprovalPrompt,
        received: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.app.pending_paste = None;
        let request_id = prompt.request_id.clone();
        let remaining = Duration::from_secs(30).saturating_sub(received.elapsed());
        if self.bundle_view.is_some()
            || self.pending_purge.is_some()
            || self.pending_approval.is_some()
            || remaining.is_zero()
        {
            if let Some(bundle) = &self.bundle_view {
                bundle.update(cx, |bundle, cx| bundle.approval_denied(cx));
            } else if let Some(purge) = &mut self.pending_purge {
                purge.approval_denied = true;
                cx.notify();
            }
            cx.background_executor()
                .spawn(async move {
                    let _ = backend::submit_secret_approval(request_id, "deny");
                })
                .detach();
            return;
        }
        if self.onboarding.is_some() {
            // Defer onboarding without clearing its pending marker so urgent approvals never stack with it.
            self.onboarding = None;
            self.onboarding_recording = None;
            self.onboarding_status = None;
            self.shortcut_recorder = None;
        }
        self.pending_approval = Some(prompt);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(remaining).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(prompt) = &this.pending_approval
                    && prompt.request_id == request_id
                {
                    let close = prompt.close_after && matches!(this.right_mode, RightPaneMode::Preview);
                    this.pending_approval = None;
                    if close {
                        this.close_popup(window, cx);
                    } else {
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}

/// Any of the keys that can hold a shortcut down. Shift alone cannot.
pub(super) fn holds_shortcut(keys: Modifiers) -> bool {
    keys.control || keys.alt || keys.platform
}

pub(super) fn dispatch(
    active: &mut Option<ResidentPopup>,
    cmd: UiCommand,
    received: Instant,
    cx: &mut App,
) -> Option<Task<Option<ResidentPopup>>> {
    if active
        .as_ref()
        .is_some_and(|popup| !cx.windows().contains(&popup.handle))
    {
        *active = None;
    }
    let mut approval = None;
    let mut previous_target = None;
    let open_details = matches!(cmd, UiCommand::Toggle { details: true } | UiCommand::OpenWelcome);
    let open_welcome = matches!(cmd, UiCommand::OpenWelcome);
    let tab = match cmd {
        UiCommand::Ping => return None,
        UiCommand::DaemonStarted | UiCommand::RecorderStopped => {
            if let Some(popup) = active {
                popup.update(cx, |view, _, cx| {
                    // Bootstrap and explicit pause/resume replies may predate this event.
                    view.recording_refresh_pending = true;
                    view.refresh_recording(cx);
                });
            }
            return None;
        }
        UiCommand::HistoryUpdated { item } => {
            if let Some(popup) = active {
                popup.update(cx, |view, _, cx| view.update_details(&item, cx));
            }
            return None;
        }
        UiCommand::ReloadConfig => {
            if let Ok(config) = KopipeConfig::load() {
                if let Some(popup) = active {
                    popup.update(cx, |view, window, cx| {
                        view.apply_config(config, window, cx);
                        cx.notify();
                    });
                } else {
                    crate::keybindings::sync_ui_keybindings(&config.keybindings, cx);
                }
            }
            return None;
        }
        UiCommand::PromptSecretApproval {
            request_id,
            secret_id,
            secret_label,
            masked_preview,
            requester,
            reason,
        } => {
            let prompt = SecretApprovalPrompt {
                request_id,
                secret_id,
                secret_label,
                masked_preview,
                requester,
                reason,
                close_after: active.is_none(),
            };
            if let Some(popup) = active {
                popup.update(cx, |view, window, cx| {
                    view.request_secret_approval(prompt, received, window, cx);
                });
                return None;
            }
            approval = Some((prompt, received));
            CategoryTab::Secrets
        }
        UiCommand::Quit
        | UiCommand::Close
        | UiCommand::Open { .. }
        | UiCommand::OpenWelcome
        | UiCommand::Toggle { .. } => {
            if let Some(popup) = active {
                let closed = popup.update(cx, |view, window, cx| {
                    if matches!(cmd, UiCommand::Toggle { .. })
                        && (view.record_own_shortcut(open_details, cx)
                            || view.record_own_onboarding_shortcut(open_details, window, cx))
                    {
                        return false;
                    }
                    if open_welcome {
                        if view.can_open_onboarding() {
                            view.open_onboarding(window, cx);
                        }
                        window.activate_window();
                        return false;
                    }
                    if matches!(cmd, UiCommand::Toggle { .. }) && view.cycle_held(open_details, received, window, cx) {
                        return false;
                    }
                    if open_details && view.is_simple() {
                        view.switch_view(cx);
                        window.activate_window();
                        return false;
                    }
                    if !view.allow_popup_close(window, cx) {
                        window.activate_window();
                        return false;
                    }
                    if window.is_window_active() {
                        previous_target = Some(view.app.target_window.clone());
                    }
                    view.release_focus_guard();
                    window.remove_window();
                    true
                });
                if closed != Some(true) {
                    return None;
                }
                *active = None;
                if !matches!(cmd, UiCommand::Open { .. } | UiCommand::OpenWelcome | UiCommand::Quit) {
                    return None;
                }
            }
            match cmd {
                UiCommand::Quit => {
                    cx.quit();
                    return None;
                }
                UiCommand::Open { tab } => CategoryTab::from_str_name(&tab),
                UiCommand::OpenWelcome => CategoryTab::All,
                UiCommand::Toggle { .. } => {
                    CategoryTab::from_str_name(&KopipeConfig::load_or_default().ui.default_tab)
                }
                _ => return None,
            }
        }
    };
    let target = previous_target.unwrap_or_else(|| {
        PlatformWindowBackend::new(KopipeConfig::load_or_default())
            .active_window()
            .ok()
            .flatten()
    });
    let palette = kopipe_platform::load_platform_theme();
    Some(server::open_kopipe_window_mode(
        palette,
        target,
        tab,
        open_details,
        open_welcome,
        true,
        approval,
        cx,
    ))
}
