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
        self.pending_paste = None;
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
    let open_details = matches!(cmd, UiCommand::Toggle { details: true });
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
            if let Some(popup) = active
                && let Ok(config) = KopipeConfig::load()
            {
                popup.update(cx, |view, window, cx| {
                    view.apply_config(config, window, cx);
                    cx.notify();
                });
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
        UiCommand::Quit | UiCommand::Close | UiCommand::Open { .. } | UiCommand::Toggle { .. } => {
            if let Some(popup) = active {
                let closed = popup.update(cx, |view, window, cx| {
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
                        previous_target = Some(view.target_window.clone());
                    }
                    window.remove_window();
                    true
                });
                if closed != Some(true) {
                    return None;
                }
                *active = None;
                if !matches!(cmd, UiCommand::Open { .. } | UiCommand::Quit) {
                    return None;
                }
            }
            match cmd {
                UiCommand::Quit => {
                    cx.quit();
                    return None;
                }
                UiCommand::Open { tab } => CategoryTab::from_str_name(&tab),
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
    Some(open_kopipe_window(palette, target, tab, open_details, true, approval, cx))
}
