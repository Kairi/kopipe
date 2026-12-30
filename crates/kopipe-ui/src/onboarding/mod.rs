//! Interactive 4-step first-run onboarding and tutorial view.
//!
//! Operates strictly on `kopipe_app::OnboardingState`'s in-memory practice clips
//! so the tutorial never writes to SQLite history or the live OS clipboard.

mod explore;
mod multi_paste;
mod search;
mod setup;

use crate::{KopipeWindow, backend, chrome, hex_alpha, icons, search_text};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_app::{OnboardingState, OnboardingStep};
use kopipe_core::{KopipeConfig, PasteStrategy, Shortcut};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnboardingShortcutSlot {
    Toggle,
    ToggleDetails,
}

impl KopipeWindow {
    pub(crate) fn refresh_shortcuts_inspection(&mut self, cx: &mut Context<Self>) {
        let keys = self.app.config.shortcuts.clone();
        self.shortcuts_inspection_task = Some(cx.spawn(async move |this, cx| {
            let inspection = cx
                .background_executor()
                .spawn(async move { backend::inspect_global_shortcuts(&keys) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.manages_shortcuts = inspection.manages_shortcuts;
                this.shortcuts_inspection = inspection;
                cx.notify();
            });
        }));
    }

    pub(crate) fn can_open_onboarding(&self) -> bool {
        self.pending_approval.is_none()
            && self.bundle_view.is_none()
            && self.insert_picker.is_none()
            && self.pending_discard.is_none()
            && self.pending_purge.is_none()
            && matches!(self.right_mode, crate::RightPaneMode::Preview)
    }

    pub(crate) fn open_onboarding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_open_onboarding() {
            return;
        }
        if self.settings_open {
            // Restore any unsaved Settings live previews (font, opacity, theme, window size).
            self.close_settings_discard_preview(window, cx);
        }
        self.command_palette = None;
        self.reader_view = None;
        self.image_lightbox = None;
        self.search_help_open = false;
        self.shortcut_recorder = None;
        self.onboarding_recording = None;
        self.onboarding_status = None;
        self.app.one_hand_paste_armed = false;
        self.app.pending_paste = None;
        self.simple = false;
        self.onboarding = Some(OnboardingState::new());
        let placeholder = self.l10n().onboarding_search_placeholder();
        self.onboarding_search_input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx);
            input.set_value(String::new(), window, cx);
        });
        self.refresh_shortcuts_inspection(cx);
        self.refresh_recording(cx);
        let focus = self.onboarding_focus.clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Unified exit path for Finish, Skip, Esc, "Change keys", and Ctrl+,.
    pub(crate) fn leave_onboarding(
        &mut self,
        clear_marker: bool,
        focus_search: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.onboarding = None;
        self.onboarding_recording = None;
        self.onboarding_status = None;
        self.shortcut_recorder = None;
        if clear_marker
            && let Err(err) = kopipe_core::clear_onboarding_pending()
        {
            self.show_toast(
                format!(
                    "{} ({err})",
                    self.l10n().pick(
                        "Could not clear first-run marker",
                        "初回ガイドの印を削除できませんでした",
                        "无法清除首次引导标记",
                        "첫 실행 표시를 지우지 못했습니다",
                    )
                ),
                cx,
            );
        }
        if focus_search {
            self.simple = self.app.category == crate::CategoryTab::All;
            let search_focus = self.search_input.focus_handle(cx);
            window.focus(&search_focus, cx);
        }
        cx.notify();
    }

    pub(crate) fn finish_onboarding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_onboarding(true, true, window, cx);
    }

    pub(crate) fn onboarding_go_step(
        &mut self,
        step: OnboardingStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.onboarding_recording = None;
        self.shortcut_recorder = None;
        self.onboarding_status = None;
        if let Some(state) = &mut self.onboarding {
            state.go_to_step(step);
        } else {
            return;
        }
        if step == OnboardingStep::Search {
            let query = self
                .onboarding
                .as_ref()
                .map(|s| s.search_query.clone())
                .unwrap_or_default();
            let placeholder = self.l10n().onboarding_search_placeholder();
            self.onboarding_search_input.update(cx, |input, cx| {
                input.set_placeholder(placeholder, window, cx);
                input.set_value(query, window, cx);
            });
            let fh = self.onboarding_search_input.focus_handle(cx);
            window.focus(&fh, cx);
        } else {
            let focus = self.onboarding_focus.clone();
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    pub(crate) fn onboarding_step_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prev) = self.onboarding.as_ref().and_then(|s| s.step.prev()) else {
            return;
        };
        self.onboarding_go_step(prev, window, cx);
    }

    pub(crate) fn sync_onboarding_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self.onboarding.as_ref().map(|s| s.search_query.clone()) else {
            return;
        };
        let typed = search_text(&self.onboarding_search_input, &current, window, cx);
        if current != typed.as_ref() {
            let lang = self.l10n().0;
            let romaji = self.app.config.features.romaji_search;
            if let Some(state) = &mut self.onboarding {
                state.set_search_query(typed.to_string(), lang, romaji);
            }
            self.onboarding_status = None;
            cx.notify();
        }
    }

    pub(super) fn save_onboarding_config(
        &mut self,
        edit: impl FnOnce(&mut KopipeConfig),
        force_install_shortcuts: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut next = self.app.config.clone();
        edit(&mut next);
        match backend::save_and_reload_config_with_options(
            &self.app.config,
            &next,
            force_install_shortcuts,
        ) {
            Ok(()) => {
                self.apply_config(next, window, cx);
                self.onboarding_status = None;
                true
            }
            Err(err) => {
                self.onboarding_status = Some(self.config_save_failed(&err));
                cx.notify();
                false
            }
        }
    }

    pub(super) fn start_onboarding_shortcut_record(
        &mut self,
        slot: OnboardingShortcutSlot,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.manages_shortcuts {
            let cmd = match slot {
                OnboardingShortcutSlot::Toggle => self.shortcuts_inspection.toggle_command.clone(),
                OnboardingShortcutSlot::ToggleDetails => {
                    self.shortcuts_inspection.details_command.clone()
                }
            };
            self.onboarding_copy_command(cmd, cx);
            return;
        }
        let popup = window.window_handle();
        let listener = cx.listener(move |this, event: &KeystrokeEvent, window: &mut Window, cx| {
            if window.window_handle() != popup {
                return;
            }
            if this.onboarding.is_none() || this.onboarding_recording != Some(slot) {
                this.shortcut_recorder = None;
                this.onboarding_recording = None;
                return;
            }
            cx.stop_propagation();
            let key = &event.keystroke;
            let m = key.modifiers;
            let plain = !(m.control || m.alt || m.shift || m.platform);
            let shortcut = match key.key.as_str() {
                "escape" if plain => None,
                "backspace" if plain => Some(Shortcut::default()),
                name => match Shortcut::new(m.platform, m.control, m.alt, m.shift, name) {
                    Ok(shortcut) => Some(shortcut),
                    Err(_) => {
                        this.onboarding_status = Some(this.l10n().shortcut_rejected().to_owned());
                        cx.notify();
                        return;
                    }
                },
            };
            this.finish_onboarding_shortcut_record(slot, shortcut, window, cx);
        });
        self.onboarding_recording = Some(slot);
        self.onboarding_status = Some(self.l10n().shortcut_recording_hint().to_owned());
        self.shortcut_recorder = Some(cx.intercept_keystrokes(listener));
        cx.notify();
    }

    fn finish_onboarding_shortcut_record(
        &mut self,
        slot: OnboardingShortcutSlot,
        shortcut: Option<Shortcut>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.shortcut_recorder = None;
        self.onboarding_recording = None;
        self.onboarding_status = None;
        if let Some(shortcut) = shortcut {
            // If this slot is currently unbound (e.g. after `--no-bindings`), force writing
            // the block even if the user re-confirmed the configured default chord.
            let currently_unbound = match slot {
                OnboardingShortcutSlot::Toggle => {
                    !self.shortcuts_inspection.toggle.bound && !shortcut.is_off()
                }
                OnboardingShortcutSlot::ToggleDetails => {
                    !self.shortcuts_inspection.toggle_details.bound && !shortcut.is_off()
                }
            };
            let ok = self.save_onboarding_config(
                |cfg| match slot {
                    OnboardingShortcutSlot::Toggle => cfg.shortcuts.toggle = shortcut,
                    OnboardingShortcutSlot::ToggleDetails => {
                        cfg.shortcuts.toggle_details = shortcut
                    }
                },
                currently_unbound,
                window,
                cx,
            );
            if ok {
                self.refresh_shortcuts_inspection(cx);
                self.show_toast(
                    self.l10n().pick(
                        "Shortcut saved",
                        "ショートカットを保存しました",
                        "快捷键已保存",
                        "단축키를 저장했습니다",
                    ),
                    cx,
                );
            }
        }
        cx.notify();
    }

    pub(crate) fn record_own_onboarding_shortcut(
        &mut self,
        details: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(slot) = self.onboarding_recording else {
            return false;
        };
        if self.onboarding.is_none() || self.shortcut_recorder.is_none() {
            return false;
        }
        let keys = &self.app.config.shortcuts;
        let pressed = if details {
            &keys.toggle_details
        } else {
            &keys.toggle
        }
        .clone();
        self.finish_onboarding_shortcut_record(slot, Some(pressed), window, cx);
        true
    }

    pub(crate) fn onboarding_handle_enter(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(step) = self.onboarding.as_ref().map(|s| s.step) else {
            return;
        };
        match step {
            OnboardingStep::Setup => {
                self.onboarding_go_step(OnboardingStep::Search, window, cx);
            }
            OnboardingStep::Search => {
                self.sync_onboarding_search(window, cx);
                if self.onboarding.as_ref().is_some_and(|s| s.search_completed) {
                    self.onboarding_go_step(OnboardingStep::MultiPaste, window, cx);
                } else {
                    self.onboarding_status = Some(
                        self.l10n()
                            .pick(
                                "Type one of the suggested words above, or click Next →.",
                                "上の候補語を入力するか、「次へ →」を押してください。",
                                "请输入上方推荐的词，或点击“下一步 →”。",
                                "위의 예시 단어를 입력하거나 ‘다음 →’을 누르세요.",
                            )
                            .to_owned(),
                    );
                    cx.notify();
                }
            }
            OnboardingStep::MultiPaste => {
                let lang = self.l10n().0;
                let already_done = self
                    .onboarding
                    .as_ref()
                    .is_some_and(|s| s.multi_paste_completed && s.pasted_output.is_some());
                if already_done {
                    self.onboarding_go_step(OnboardingStep::Explore, window, cx);
                    return;
                }
                if let Some(state) = &mut self.onboarding {
                    state.paste_picked_to_mock(lang);
                }
                cx.notify();
            }
            OnboardingStep::Explore => {
                self.finish_onboarding(window, cx);
            }
        }
    }

    pub(crate) fn onboarding_copy_command(&mut self, cmd: String, cx: &mut Context<Self>) {
        let write = backend::paste_text(cmd, PasteStrategy::CopyOnly, self.app.target_window.clone());
        self.show_copy_result(
            write,
            self.l10n().pick(
                "Copied command",
                "コマンドをコピーしました",
                "已复制命令",
                "명령어를 복사했습니다",
            ),
            cx,
        );
    }

    /// Reusable chip styling for Step 1 Setup options (language, theme, Enter action).
    pub(super) fn onboarding_chip(
        &self,
        id: (&'static str, usize),
        label: impl Into<SharedString>,
        active: bool,
    ) -> Stateful<Div> {
        let p = &self.palette;
        let hover_bg = hex_alpha(p.selection_bg, 0.50);
        div()
            .id(id)
            .px_2()
            .py_0p5()
            .rounded_md()
            .text_xs()
            .cursor_pointer()
            .bg(if active { rgb(p.accent) } else { self.inner_alpha() })
            .border_1()
            .border_color(rgb(if active { p.accent } else { p.border }))
            .text_color(rgb(if active { p.background } else { p.foreground }))
            .when(!active, |el| el.hover(move |s| s.bg(hover_bg)))
            .child(label.into())
    }

    pub(crate) fn render_onboarding_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = &self.onboarding else {
            return div().into_any_element();
        };
        let p = &self.palette;
        let t = self.l10n();
        let step = state.step;
        let hover_bg = hex_alpha(p.selection_bg, 0.50);

        let header = div()
            .flex_shrink_0()
            .h_flex()
            .items_center()
            .justify_between()
            .gap_3()
            .pb_2()
            .border_b_1()
            .border_color(rgb(p.border))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.foreground))
                    .child(icons::icon_glyph(icons::SPARKLE, rgb(p.accent)))
                    .child(t.onboarding_title()),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1p5()
                    .children(OnboardingStep::ALL.into_iter().map(|s| {
                        let active = s == step;
                        let done = s.index() < step.index()
                            || (s != OnboardingStep::Setup && state.step_completed(s));
                        div()
                            .id(("onboarding-step-pill", s.index()))
                            .test_support()
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .text_xs()
                            .cursor_pointer()
                            .bg(if active {
                                self.selection_alpha()
                            } else {
                                self.surface_alpha()
                            })
                            .border_1()
                            .border_color(rgb(if active {
                                p.accent
                            } else if done {
                                p.success()
                            } else {
                                p.border
                            }))
                            .text_color(rgb(if active {
                                p.selection_fg
                            } else if done {
                                p.success()
                            } else {
                                p.muted
                            }))
                            .when(!active, |el| el.hover(move |st| st.bg(hover_bg)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.onboarding_go_step(s, window, cx);
                            }))
                            .child(format!("{}.", s.index() + 1))
                            .child(t.onboarding_step_label(s))
                    })),
            )
            .child(
                chrome::button(
                    "onboarding-skip",
                    icons::CLOSE,
                    t.pick("Skip", "スキップ", "跳过", "건너뛰기"),
                    Some("Esc"),
                    chrome::ButtonTone::Ghost,
                    p,
                )
                .text_xs()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.finish_onboarding(window, cx);
                }))
                .test_support(),
            );

        let body = match step {
            OnboardingStep::Setup => self.render_onboarding_setup_step(state, cx),
            OnboardingStep::Search => self.render_onboarding_search_step(state, cx),
            OnboardingStep::MultiPaste => self.render_onboarding_multi_paste_step(state, cx),
            OnboardingStep::Explore => self.render_onboarding_explore_step(state, cx),
        };

        let is_last = step == OnboardingStep::Explore;
        let footer = div()
            .flex_shrink_0()
            .h_flex()
            .items_center()
            .justify_between()
            .gap_2()
            .pt_2()
            .border_t_1()
            .border_color(rgb(p.border))
            .text_xs()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .when_some(step.prev(), |el, prev| {
                        el.child(
                            chrome::button(
                                "onboarding-prev",
                                "",
                                t.pick("Back", "戻る", "上一步", "이전"),
                                Some("Alt+←"),
                                chrome::ButtonTone::Secondary,
                                p,
                            )
                            .text_xs()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.onboarding_go_step(prev, window, cx);
                            }))
                            .test_support(),
                        )
                    })
                    .child(
                        chrome::button(
                            "onboarding-open-keybindings",
                            icons::KEYBOARD,
                            t.configure_keybindings_label(),
                            None,
                            chrome::ButtonTone::Ghost,
                            p,
                        )
                        .text_xs()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_keybindings_settings(window, cx);
                        }))
                        .test_support(),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .when_some(self.onboarding_status.clone(), |el, msg| {
                        el.child(
                            div()
                                .id("onboarding-status")
                                .test_support()
                                .px_2()
                                .py_0p5()
                                .rounded_md()
                                .bg(self.surface_alpha())
                                .border_1()
                                .border_color(rgb(p.warning()))
                                .text_color(rgb(p.warning()))
                                .child(msg),
                        )
                    })
                    .child(if is_last {
                        chrome::button(
                            "onboarding-finish",
                            icons::CHECK,
                            t.pick(
                                "Start using kopipe",
                                "kopipe を使い始める",
                                "开始使用 kopipe",
                                "kopipe 시작하기",
                            ),
                            Some("Enter"),
                            chrome::ButtonTone::Primary,
                            p,
                        )
                        .text_xs()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.finish_onboarding(window, cx);
                        }))
                        .test_support()
                    } else {
                        let next = step.next().unwrap_or(OnboardingStep::Explore);
                        chrome::button(
                            "onboarding-next",
                            "",
                            t.pick("Next →", "次へ →", "下一步 →", "다음 →"),
                            None,
                            chrome::ButtonTone::Primary,
                            p,
                        )
                        .text_xs()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.onboarding_go_step(next, window, cx);
                        }))
                        .test_support()
                    }),
            );

        div()
            .id("kopipe-onboarding-view")
            .test_support()
            .key_context("KopipeOnboarding")
            .track_focus(&self.onboarding_focus)
            .v_flex()
            .size_full()
            .min_h_0()
            .p_4()
            .gap_3()
            .child(header)
            .child(
                div()
                    .flex_shrink_0()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(p.foreground))
                    .child(t.onboarding_step_heading(step)),
            )
            .child(body)
            .child(footer)
            .into_any_element()
    }
}
