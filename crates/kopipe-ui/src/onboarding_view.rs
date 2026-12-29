//! Interactive 4-step first-run onboarding and tutorial view.
//!
//! Operates strictly on `kopipe_app::OnboardingState`'s in-memory practice clips
//! so the tutorial never writes to SQLite history or the live OS clipboard.

use crate::{KopipeWindow, backend, chrome, hex_alpha, highlight, icons, search_text, settings_view};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_app::{OnboardingState, OnboardingStep, practice_clips};
use kopipe_core::{
    DefaultPasteAction, KopipeConfig, PasteStrategy, Shortcut, THEME_PRESETS, UiKeyAction,
};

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
                if inspection.manages_shortcuts {
                    this.manages_shortcuts = true;
                }
                this.shortcuts_inspection = inspection;
                cx.notify();
            });
        }));
    }

    pub(crate) fn open_onboarding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = false;
        self.command_palette = None;
        self.reader_view = None;
        self.image_lightbox = None;
        self.search_help_open = false;
        self.pending_discard = None;
        self.pending_purge = None;
        self.shortcut_recorder = None;
        self.onboarding_recording = None;
        self.onboarding_status = None;
        self.simple = false;
        self.onboarding = Some(OnboardingState::new());
        self.onboarding_search_input
            .update(cx, |input, cx| input.set_value(String::new(), window, cx));
        self.refresh_shortcuts_inspection(cx);
        self.refresh_recording(cx);
        let focus = self.onboarding_focus.clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(crate) fn finish_onboarding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.onboarding = None;
        self.onboarding_recording = None;
        self.onboarding_status = None;
        self.shortcut_recorder = None;
        let _ = kopipe_core::clear_onboarding_pending();
        self.simple = self.app.category == crate::CategoryTab::All;
        let search_focus = self.search_input.focus_handle(cx);
        window.focus(&search_focus, cx);
        cx.notify();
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
            self.onboarding_search_input
                .update(cx, |input, cx| input.set_value(query, window, cx));
            let fh = self.onboarding_search_input.focus_handle(cx);
            window.focus(&fh, cx);
        } else {
            let focus = self.onboarding_focus.clone();
            window.focus(&focus, cx);
        }
        cx.notify();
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
            cx.notify();
        }
    }

    fn save_onboarding_config(
        &mut self,
        edit: impl FnOnce(&mut KopipeConfig),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut next = self.app.config.clone();
        edit(&mut next);
        match backend::save_and_reload_config(&self.app.config, &next) {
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

    pub(crate) fn start_onboarding_shortcut_record(
        &mut self,
        slot: OnboardingShortcutSlot,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.manages_shortcuts {
            return;
        }
        self.onboarding_recording = Some(slot);
        self.onboarding_status = None;
        let popup = window.window_handle();
        let listener = cx.listener(move |this, event: &KeystrokeEvent, window: &mut Window, cx| {
            if window.window_handle() != popup {
                return;
            }
            if this.onboarding.is_none() || this.onboarding_recording != Some(slot) {
                this.shortcut_recorder = None;
                return;
            }
            cx.stop_propagation();
            let key = &event.keystroke;
            let m = key.modifiers;
            let plain = !(m.control || m.alt || m.shift || m.platform);
            let parsed = match key.key.as_str() {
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
            this.finish_onboarding_shortcut_record(slot, parsed, window, cx);
        });
        self.shortcut_recorder = Some(cx.intercept_keystrokes(listener));
        cx.notify();
    }

    pub(crate) fn finish_onboarding_shortcut_record(
        &mut self,
        slot: OnboardingShortcutSlot,
        shortcut: Option<Shortcut>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.shortcut_recorder = None;
        self.onboarding_recording = None;
        if let Some(shortcut) = shortcut {
            let ok = self.save_onboarding_config(
                |cfg| match slot {
                    OnboardingShortcutSlot::Toggle => cfg.shortcuts.toggle = shortcut.clone(),
                    OnboardingShortcutSlot::ToggleDetails => {
                        cfg.shortcuts.toggle_details = shortcut.clone()
                    }
                },
                window,
                cx,
            );
            if ok {
                self.refresh_shortcuts_inspection(cx);
                let label = if shortcut.is_off() {
                    self.l10n().off_label().to_owned()
                } else {
                    shortcut.to_string()
                };
                self.show_toast(
                    format!(
                        "{}: {label}",
                        self.l10n().pick("Shortcut saved", "ショートカットを保存しました", "快捷键已保存", "단축키 저장됨")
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
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_base()
                    .text_color(rgb(p.foreground))
                    .child(icons::icon_glyph(icons::CLIPBOARD, rgb(p.accent)))
                    .child(t.onboarding_title()),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1()
                    .children(OnboardingStep::ALL.iter().copied().map(|s| {
                        let active = s == step;
                        let done = s != step && state.step_completed(s) && s.index() < step.index();
                        div()
                            .id(("onboarding-step-pill", s.index()))
                            .test_support()
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .text_xs()
                            .cursor_pointer()
                            .bg(if active {
                                rgb(p.accent)
                            } else {
                                self.surface_alpha()
                            })
                            .border_1()
                            .border_color(rgb(if active { p.accent } else { p.border }))
                            .text_color(rgb(if active {
                                p.background
                            } else if done {
                                p.accent
                            } else {
                                p.muted
                            }))
                            .when(!active, |el| el.hover(move |st| st.bg(hover_bg)))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.onboarding_go_step(s, window, cx);
                            }))
                            .when(done, |el| {
                                el.child(icons::icon_glyph(icons::CHECK, rgb(p.accent)))
                            })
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
            OnboardingStep::Setup => self.render_onboarding_setup_step(cx),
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
                                None,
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
                            this.onboarding = None;
                            this.onboarding_recording = None;
                            this.shortcut_recorder = None;
                            let _ = kopipe_core::clear_onboarding_pending();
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
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .gap_3()
            .child(header)
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .gap_2()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(p.foreground))
                            .child(t.onboarding_step_heading(step)),
                    )
                    .child(body),
            )
            .child(footer)
            .into_any_element()
    }

    fn render_onboarding_setup_step(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.palette;
        let t = self.l10n();
        let cfg = &self.app.config;
        let inspection = &self.shortcuts_inspection;
        let hover_bg = hex_alpha(p.selection_bg, 0.50);

        let langs = [
            ("auto", t.pick("Auto", "自動", "自动", "자동")),
            ("en", "English"),
            ("ja", "日本語"),
            ("zh", "中文"),
            ("ko", "한국어"),
        ];
        let cur_lang = cfg.ui.language.trim().to_ascii_lowercase();
        let cur_theme = cfg.theme.preset.trim().to_ascii_lowercase();

        let toggle_rec = self.onboarding_recording == Some(OnboardingShortcutSlot::Toggle);
        let details_rec = self.onboarding_recording == Some(OnboardingShortcutSlot::ToggleDetails);
        let toggle_label = if toggle_rec {
            t.press_keys().to_owned()
        } else if cfg.shortcuts.toggle.is_off() {
            t.off_label().to_owned()
        } else {
            cfg.shortcuts.toggle.to_string()
        };
        let details_label = if details_rec {
            t.press_keys().to_owned()
        } else if cfg.shortcuts.toggle_details.is_off() {
            t.off_label().to_owned()
        } else {
            cfg.shortcuts.toggle_details.to_string()
        };
        let toggle_cmd = inspection.toggle_command.clone();
        let details_cmd = inspection.details_command.clone();

        let (rec_icon, rec_color, rec_title) = match self.daemon_status {
            backend::DaemonStatus::Live => (
                icons::CHECK,
                rgb(p.success()),
                t.pick(
                    "Clipboard recording is active",
                    "クリップボードの記録は有効です",
                    "剪贴板记录已开启",
                    "클립보드 기록이 활성화되어 있습니다",
                ),
            ),
            backend::DaemonStatus::Paused => (
                icons::INCOGNITO,
                rgb(p.warning()),
                t.pick(
                    "Clipboard recording is paused",
                    "クリップボードの記録が一時停止中です",
                    "剪贴板记录已暂停",
                    "클립보드 기록이 일시 중지되어 있습니다",
                ),
            ),
            backend::DaemonStatus::Offline => (
                icons::PLUG_OFF,
                rgb(p.warning()),
                t.pick(
                    "Recorder daemon is offline",
                    "記録デーモンが起動していません",
                    "记录守护进程未运行",
                    "기록 데몬이 실행 중이 아닙니다",
                ),
            ),
            backend::DaemonStatus::Failed(err) => (icons::WARN, rgb(p.warning()), t.recorder_hint(err)),
        };

        div()
            .id("onboarding-setup-scroll")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_2p5()
            .pr_1()
            // 1. Language & Theme
            .child(
                div()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(rgb(p.border))
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(icons::icon_glyph(icons::TRANSLATE, rgb(p.accent)))
                                    .child(t.language_title()),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .children(langs.into_iter().enumerate().map(|(i, (code, label))| {
                                        let active = cur_lang == code || (code == "auto" && cur_lang.is_empty());
                                        let code_owned = code.to_owned();
                                        div()
                                            .id(("onboarding-lang", i))
                                            .test_support()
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
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let next_lang = code_owned.clone();
                                                this.save_onboarding_config(
                                                    |c| c.ui.language = next_lang,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(label)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(icons::icon_glyph(icons::PALETTE, rgb(p.accent)))
                                    .child(t.pick("Theme", "テーマ", "主题", "테마")),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .children(THEME_PRESETS.iter().enumerate().map(|(i, &(id, name))| {
                                        let active = cur_theme == id || (id == "auto" && cur_theme == "omarchy");
                                        let id_owned = id.to_owned();
                                        div()
                                            .id(("onboarding-theme", i))
                                            .test_support()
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
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let next_preset = id_owned.clone();
                                                this.save_onboarding_config(
                                                    |c| c.theme.preset = next_preset,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(name)
                                    })),
                            ),
                    ),
            )
            // 2. Global Launch Shortcut
            .child(
                div()
                    .id("onboarding-shortcut-card")
                    .test_support()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(rgb(if inspection.toggle.conflict.is_some() {
                        p.warning()
                    } else {
                        p.border
                    }))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(icons::icon_glyph(icons::KEYBOARD, rgb(p.accent)))
                                    .child(t.desktop_shortcut_guide_title(inspection.desktop)),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(self.inner_alpha())
                                    .text_xs()
                                    .text_color(rgb(p.muted))
                                    .child(inspection.desktop.display_name()),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(p.muted))
                            .child(t.desktop_shortcut_guide_body(inspection.desktop)),
                    )
                    .when_some(inspection.toggle.conflict.clone(), |el, owner| {
                        el.child(
                            div()
                                .id("onboarding-shortcut-conflict")
                                .test_support()
                                .h_flex()
                                .items_center()
                                .gap_1p5()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(hex_alpha(p.warning(), 0.14))
                                .border_1()
                                .border_color(hex_alpha(p.warning(), 0.5))
                                .text_xs()
                                .text_color(rgb(p.warning()))
                                .child(icons::icon_glyph(icons::WARN, rgb(p.warning())))
                                .child(format!(
                                    "{} {}",
                                    cfg.shortcuts.toggle,
                                    t.pick(
                                        "is already assigned to",
                                        "は別の機能で使用中です:",
                                        "已被占用:",
                                        "키가 이미 사용 중입니다:",
                                    )
                                ))
                                .child(owner),
                        )
                    })
                    .when_some(inspection.note.clone(), |el, note| {
                        el.child(div().text_xs().text_color(rgb(p.warning())).child(note))
                    })
                    .when(self.manages_shortcuts, |el| {
                        el.child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .pt_1()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .text_xs()
                                        .child(t.toggle_key_title())
                                        .child(
                                            chrome::button(
                                                "onboarding-record-toggle",
                                                "",
                                                &toggle_label,
                                                None,
                                                if toggle_rec {
                                                    chrome::ButtonTone::Primary
                                                } else {
                                                    chrome::ButtonTone::Secondary
                                                },
                                                p,
                                            )
                                            .text_xs()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.start_onboarding_shortcut_record(
                                                    OnboardingShortcutSlot::Toggle,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .test_support(),
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .text_xs()
                                        .child(t.toggle_details_key_title())
                                        .child(
                                            chrome::button(
                                                "onboarding-record-details",
                                                "",
                                                &details_label,
                                                None,
                                                if details_rec {
                                                    chrome::ButtonTone::Primary
                                                } else {
                                                    chrome::ButtonTone::Secondary
                                                },
                                                p,
                                            )
                                            .text_xs()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.start_onboarding_shortcut_record(
                                                    OnboardingShortcutSlot::ToggleDetails,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .test_support(),
                                        ),
                                ),
                        )
                    })
                    .when(!self.manages_shortcuts, |el| {
                        let cmd1 = toggle_cmd.clone();
                        let cmd2 = details_cmd.clone();
                        el.child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .pt_1()
                                .child(
                                    chrome::button(
                                        "onboarding-copy-toggle-cmd",
                                        icons::COPY,
                                        &toggle_cmd,
                                        None,
                                        chrome::ButtonTone::Secondary,
                                        p,
                                    )
                                    .text_xs()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.onboarding_copy_command(cmd1.clone(), cx);
                                    }))
                                    .test_support(),
                                )
                                .child(
                                    chrome::button(
                                        "onboarding-copy-details-cmd",
                                        icons::COPY,
                                        &details_cmd,
                                        None,
                                        chrome::ButtonTone::Ghost,
                                        p,
                                    )
                                    .text_xs()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.onboarding_copy_command(cmd2.clone(), cx);
                                    }))
                                    .test_support(),
                                ),
                        )
                    }),
            )
            // 3. Recording Status & Enter Action (side-by-side compact row)
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_2p5()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(260.0))
                            .v_flex()
                            .gap_1p5()
                            .p_3()
                            .rounded_lg()
                            .bg(self.surface_alpha())
                            .border_1()
                            .border_color(rgb(p.border))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rec_color)
                                    .child(icons::icon_glyph(rec_icon, rec_color))
                                    .child(rec_title),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .when(self.daemon_status == backend::DaemonStatus::Paused, |el| {
                                        el.child(
                                            chrome::button(
                                                "onboarding-resume-recording",
                                                icons::CHECK,
                                                t.pick("Resume recording", "記録を再開", "恢复记录", "기록 재개"),
                                                None,
                                                chrome::ButtonTone::Primary,
                                                p,
                                            )
                                            .text_xs()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_recording(cx);
                                            }))
                                            .test_support(),
                                        )
                                    })
                                    .when(self.daemon_status == backend::DaemonStatus::Offline, |el| {
                                        el.child(
                                            chrome::button(
                                                "onboarding-copy-daemon",
                                                icons::COPY,
                                                "kopipe daemon",
                                                None,
                                                chrome::ButtonTone::Secondary,
                                                p,
                                            )
                                            .text_xs()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.onboarding_copy_command("kopipe daemon".to_owned(), cx);
                                            }))
                                            .test_support(),
                                        )
                                    })
                                    .child(
                                        chrome::button(
                                            "onboarding-refresh-recording",
                                            icons::SYNC,
                                            t.refresh_recording(),
                                            None,
                                            chrome::ButtonTone::Ghost,
                                            p,
                                        )
                                        .text_xs()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh_recording(cx);
                                        }))
                                        .test_support(),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(260.0))
                            .v_flex()
                            .gap_1p5()
                            .p_3()
                            .rounded_lg()
                            .bg(self.surface_alpha())
                            .border_1()
                            .border_color(rgb(p.border))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(p.foreground))
                                    .child(t.pick(
                                        "Default Enter Key Action",
                                        "Enter キーの既定動作",
                                        "Enter 键默认行为",
                                        "Enter 키 기본 동작",
                                    )),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap_1p5()
                                    .children(
                                        [
                                            (
                                                DefaultPasteAction::Paste,
                                                t.pick("Paste directly", "自動貼り付け", "直接粘贴", "바로 붙여넣기"),
                                            ),
                                            (
                                                DefaultPasteAction::CopyOnly,
                                                t.pick("Copy only", "コピーのみ", "仅复制", "복사만"),
                                            ),
                                        ]
                                        .into_iter()
                                        .enumerate()
                                        .map(|(i, (act, label))| {
                                            let active = cfg.paste.default_action == act;
                                            div()
                                                .id(("onboarding-enter-action", i))
                                                .test_support()
                                                .px_2p5()
                                                .py_1()
                                                .rounded_md()
                                                .text_xs()
                                                .cursor_pointer()
                                                .bg(if active { rgb(p.accent) } else { self.inner_alpha() })
                                                .border_1()
                                                .border_color(rgb(if active { p.accent } else { p.border }))
                                                .text_color(rgb(if active { p.background } else { p.foreground }))
                                                .when(!active, |el| el.hover(move |s| s.bg(hover_bg)))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.save_onboarding_config(
                                                        |c| c.paste.default_action = act,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child(label)
                                        }),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_onboarding_search_step(
        &self,
        state: &OnboardingState,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = &self.palette;
        let t = self.l10n();
        let lang = t.0;
        let romaji = self.app.config.features.romaji_search;
        let clips = practice_clips(lang);
        let hits = state.filtered_practice_indices(lang, romaji);
        let query = state.search_query.clone();

        div()
            .v_flex()
            .flex_1()
            .min_h_0()
            .gap_2p5()
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(p.muted))
                    .child(t.onboarding_search_hint()),
            )
            .child(
                div()
                    .key_context("KopipeOnboardingSearch")
                    .child(
                        Input::new(&self.onboarding_search_input)
                            .id("onboarding-search-input")
                            .cleanable(true),
                    ),
            )
            .when(state.search_completed, |el| {
                el.child(
                    div()
                        .id("onboarding-search-done")
                        .test_support()
                        .h_flex()
                        .items_center()
                        .gap_1p5()
                        .px_2p5()
                        .py_1()
                        .rounded_md()
                        .bg(hex_alpha(p.success(), 0.14))
                        .border_1()
                        .border_color(hex_alpha(p.success(), 0.5))
                        .text_xs()
                        .text_color(rgb(p.success()))
                        .child(icons::icon_glyph(icons::CHECK, rgb(p.success())))
                        .child(t.pick(
                            "Matched! Press Enter or click Next to try multi-select pasting.",
                            "絞り込めました。Enter または「次へ」で複数貼り付けを試しましょう。",
                            "已匹配！按 Enter 或点击“下一步”体验批量粘贴。",
                            "검색되었습니다! Enter 또는 다음을 눌러 순서대로 붙여넣기를 체험하세요.",
                        )),
                )
            })
            .child(
                div()
                    .id("onboarding-search-list")
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_1p5()
                    .p_2()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(rgb(p.border))
                    .when(hits.is_empty(), |el| {
                        el.items_center()
                            .justify_center()
                            .child(div().text_sm().text_color(rgb(p.muted)).child(t.empty_no_match()))
                    })
                    .children(hits.iter().enumerate().map(|(pos, &idx)| {
                        let clip = clips[idx];
                        let is_sel = pos == state.cursor_idx.min(hits.len().saturating_sub(1));
                        let body_el = if query.trim().is_empty() {
                            clip.body.into_any_element()
                        } else {
                            highlight::match_text(clip.body.to_string(), &query, p, romaji, is_sel)
                        };
                        div()
                            .id(("onboarding-search-row", clip.id))
                            .test_support()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_2p5()
                            .py_2()
                            .rounded_md()
                            .bg(if is_sel {
                                self.selection_alpha()
                            } else {
                                self.inner_alpha()
                            })
                            .border_l_2()
                            .border_color(if is_sel { rgb(p.accent) } else { rgba(0) })
                            .child(
                                div()
                                    .h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .gap_2()
                                    .child(icons::icon_glyph(
                                        icons::content_kind_icon(clip.kind),
                                        icons::content_kind_color(clip.kind, p),
                                    ))
                                    .child(div().flex_1().min_w_0().truncate().text_sm().child(body_el)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(p.muted))
                                    .child(clip.source_app),
                            )
                    })),
            )
            .into_any_element()
    }

    fn render_onboarding_multi_paste_step(
        &self,
        state: &OnboardingState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = &self.palette;
        let t = self.l10n();
        let clips = practice_clips(t.0);
        let select_key = self.key_label(UiKeyAction::SelectRow);
        let hover_bg = hex_alpha(p.selection_bg, 0.50);

        div()
            .v_flex()
            .flex_1()
            .min_h_0()
            .gap_2p5()
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .text_color(rgb(p.muted))
                    .child(chrome::kbd_chip(&select_key, false, p))
                    .child(t.onboarding_multi_paste_hint()),
            )
            .child(
                div()
                    .h_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    // Left: Practice clip list with numbered selection marks
                    .child(
                        div()
                            .id("onboarding-pick-list")
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .overflow_y_scroll()
                            .gap_1p5()
                            .p_2()
                            .rounded_lg()
                            .bg(self.surface_alpha())
                            .border_1()
                            .border_color(rgb(p.border))
                            .children(clips.iter().enumerate().map(|(idx, clip)| {
                                let is_cur = idx == state.cursor_idx.min(clips.len() - 1);
                                let pick_num = state
                                    .picked_ids
                                    .iter()
                                    .position(|&id| id == clip.id)
                                    .map(|pos| pos + 1);
                                let clip_id = clip.id;
                                div()
                                    .id(("onboarding-pick-row", clip.id))
                                    .test_support()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .px_2p5()
                                    .py_2()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .bg(if is_cur {
                                        self.selection_alpha()
                                    } else {
                                        self.inner_alpha()
                                    })
                                    .when(!is_cur, |el| el.hover(move |s| s.bg(hover_bg)))
                                    .border_l_2()
                                    .border_color(if is_cur { rgb(p.accent) } else { rgba(0) })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some(st) = &mut this.onboarding {
                                            st.cursor_idx = idx;
                                            st.toggle_pick_id(clip_id);
                                        }
                                        let focus = this.onboarding_focus.clone();
                                        window.focus(&focus, cx);
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_shrink_0()
                                            .items_center()
                                            .justify_center()
                                            .size(rems(1.3))
                                            .rounded_full()
                                            .border_1()
                                            .border_color(rgb(if pick_num.is_some() {
                                                p.accent
                                            } else {
                                                p.muted
                                            }))
                                            .when_some(pick_num, |el, num| {
                                                el.bg(rgb(p.accent))
                                                    .text_color(rgb(p.background))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(num.to_string())
                                            })
                                            .text_xs(),
                                    )
                                    .child(
                                        div()
                                            .v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_sm()
                                                    .text_color(rgb(p.foreground))
                                                    .child(clip.body),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(p.muted))
                                                    .child(clip.source_app),
                                            ),
                                    )
                            })),
                    )
                    // Right: Mock reply draft destination (isolated in-window)
                    .child(
                        div()
                            .id("onboarding-mock-draft")
                            .test_support()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .gap_2()
                            .p_3()
                            .rounded_lg()
                            .bg(self.surface_alpha())
                            .border_1()
                            .border_color(rgb(if state.multi_paste_completed {
                                p.success()
                            } else {
                                p.border
                            }))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(p.accent))
                                            .child(icons::icon_glyph(icons::PASTE, rgb(p.accent)))
                                            .child(t.pick(
                                                "Practice destination (sandbox)",
                                                "練習用の貼り付け先（サンドボックス）",
                                                "模拟粘贴目标（沙盒）",
                                                "연습용 붙여넣기 대상 (샌드박스)",
                                            )),
                                    )
                                    .child(
                                        chrome::button(
                                            "onboarding-mock-paste",
                                            icons::PASTE,
                                            t.pick("Paste here", "ここに貼る", "粘贴到此处", "여기에 붙여넣기"),
                                            Some("Enter"),
                                            chrome::ButtonTone::Primary,
                                            p,
                                        )
                                        .text_xs()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let lang = this.l10n().0;
                                            if let Some(st) = &mut this.onboarding {
                                                st.paste_picked_to_mock(lang);
                                            }
                                            cx.notify();
                                        }))
                                        .test_support(),
                                    ),
                            )
                            .child(
                                div()
                                    .id("onboarding-mock-output")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .p_2p5()
                                    .rounded_md()
                                    .bg(self.inner_alpha())
                                    .border_1()
                                    .border_color(rgb(p.border))
                                    .text_sm()
                                    .text_color(rgb(if state.pasted_output.is_some() {
                                        p.foreground
                                    } else {
                                        p.muted
                                    }))
                                    .child(state.pasted_output.clone().unwrap_or_else(|| {
                                        t.pick(
                                            "Pick 2 rows on the left and press Enter. Your real clipboard will not change.",
                                            "左から 2 行選んで Enter を押してください。実際のクリップボードは変わりません。",
                                            "从左侧选 2 行再按 Enter。不会改动你的真实剪贴板。",
                                            "왼쪽에서 2개 항목을 고르고 Enter를 누르세요. 실제 클립보드는 바뀌지 않습니다.",
                                        )
                                        .to_owned()
                                    })),
                            )
                            .when(state.multi_paste_completed, |el| {
                                el.child(
                                    div()
                                        .id("onboarding-multi-done")
                                        .test_support()
                                        .h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .text_xs()
                                        .text_color(rgb(p.success()))
                                        .child(icons::icon_glyph(icons::CHECK, rgb(p.success())))
                                        .child(t.pick(
                                            "Pasted in numbered order! Real history & clipboard stayed untouched.",
                                            "番号順に貼り付けできました。実際の履歴・クリップボードは無傷です。",
                                            "已按编号顺序粘贴！真实历史与剪贴板保持不变。",
                                            "번호순으로 붙여넣었습니다! 실제 기록과 클립보드는 그대로 유지됩니다.",
                                        )),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    fn render_onboarding_explore_step(
        &self,
        state: &OnboardingState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = &self.palette;
        let t = self.l10n();
        let detail_key = self.key_label(UiKeyAction::ToggleDetail);
        let launch_display = if self.manages_shortcuts && !self.app.config.shortcuts.toggle.is_off() {
            self.app.config.shortcuts.toggle.to_string()
        } else {
            self.shortcuts_inspection.toggle_command.clone()
        };

        div()
            .id("onboarding-explore-scroll")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_2p5()
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(p.muted))
                    .child(t.onboarding_explore_hint()),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_2p5()
                    // Card A: Toggle Simple <-> Detailed preview
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(260.0))
                            .v_flex()
                            .gap_2()
                            .p_3()
                            .rounded_lg()
                            .bg(self.surface_alpha())
                            .border_1()
                            .border_color(rgb(if state.tried_details_preview {
                                p.success()
                            } else {
                                p.border
                            }))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(icons::icon_glyph(
                                                if state.tried_details_preview {
                                                    icons::CHECK
                                                } else {
                                                    icons::SPLIT_PANE
                                                },
                                                rgb(if state.tried_details_preview {
                                                    p.success()
                                                } else {
                                                    p.accent
                                                }),
                                            ))
                                            .child(t.pick(
                                                "Simple ↔ Detailed window",
                                                "シンプル ↔ 詳細画面",
                                                "简洁 ↔ 详细窗口",
                                                "간단 ↔ 자세한 창",
                                            )),
                                    )
                                    .child(
                                        chrome::button(
                                            "onboarding-toggle-preview",
                                            "",
                                            if state.details_preview_open {
                                                t.pick("Detailed", "詳細", "详细", "자세히")
                                            } else {
                                                t.pick("Simple", "シンプル", "简洁", "간단")
                                            },
                                            Some(&detail_key),
                                            chrome::ButtonTone::Secondary,
                                            p,
                                        )
                                        .text_xs()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(st) = &mut this.onboarding {
                                                st.toggle_details_preview();
                                            }
                                            cx.notify();
                                        }))
                                        .test_support(),
                                    ),
                            )
                            .child(
                                div()
                                    .p_2()
                                    .rounded_md()
                                    .bg(self.inner_alpha())
                                    .border_1()
                                    .border_color(rgb(p.border))
                                    .text_xs()
                                    .text_color(rgb(p.muted))
                                    .child(if state.details_preview_open {
                                        t.pick(
                                            "Detailed view: 14 tabs (History, Favorites, Snippets, AI, Later, Bin…) + live right-hand preview & editor.",
                                            "詳細画面: 14 タブ（履歴・お気に入り・スニペット・AI・後で貼る・ゴミ箱等）＋右プレビュー＆編集。",
                                            "详细视图：14 个分类标签页（历史、收藏、片段、AI、稍后粘贴等）+ 右侧实时预览与编辑。",
                                            "자세한 창: 14개 탭(기록, 즐겨찾기, 스니펫, AI, 나중에, 휴지통 등) + 오른쪽 미리보기 및 편집.",
                                        )
                                    } else {
                                        t.pick(
                                            "Simple view: Opens fast with just the search field and your newest copies. Press Tab or Space anytime for full tabs.",
                                            "シンプル画面: 検索欄と最近のコピーだけで素早く開きます。Tab や Space でいつでも詳細画面へ切り替えられます。",
                                            "简洁窗口：仅显示搜索栏与最近复制，极速呼出。随时按 Tab 或 Space 切换到详细窗口。",
                                            "간단한 창: 검색창과 최신 항목만 빠르게 엽니다. 언제든 Tab 또는 Space로 자세한 창으로 전환합니다.",
                                        )
                                    }),
                            ),
                    )
                    // Card B: Keyboard Guide
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(260.0))
                            .v_flex()
                            .gap_2()
                            .p_3()
                            .rounded_lg()
                            .bg(self.surface_alpha())
                            .border_1()
                            .border_color(rgb(if state.tried_key_guide {
                                p.success()
                            } else {
                                p.border
                            }))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(icons::icon_glyph(
                                                if state.tried_key_guide {
                                                    icons::CHECK
                                                } else {
                                                    icons::KEYBOARD
                                                },
                                                rgb(if state.tried_key_guide {
                                                    p.success()
                                                } else {
                                                    p.accent
                                                }),
                                            ))
                                            .child(t.help_title()),
                                    )
                                    .child(
                                        chrome::button(
                                            "onboarding-open-keyguide",
                                            icons::KEYBOARD,
                                            t.pick("Open guide", "ガイドを開く", "打开指南", "가이드 열기"),
                                            None,
                                            chrome::ButtonTone::Secondary,
                                            p,
                                        )
                                        .text_xs()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(st) = &mut this.onboarding {
                                                st.mark_key_guide_opened();
                                            }
                                            this.toggle_keybind_overlay(cx);
                                        }))
                                        .test_support(),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(p.muted))
                                    .child(t.pick(
                                        "You do not need to memorize shortcuts. Hold Ctrl for 850ms anywhere in kopipe to see keys for the current screen.",
                                        "ショートカットを全部覚える必要はありません。kopipe 内で Ctrl を長押しすると、今の画面で使えるキーが一覧表示されます。",
                                        "无需死记快捷键。在 kopipe 中任意界面长按 Ctrl 即可查看当前可用的所有按键。",
                                        "단축키를 외울 필요가 없습니다. kopipe 어디서나 Ctrl을 길게 누르면 현재 화면의 키 목록이 표시됩니다.",
                                    )),
                            ),
                    ),
            )
            // Ready banner showing the configured launch key
            .child(
                div()
                    .id("onboarding-ready-summary")
                    .test_support()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(hex_alpha(p.accent, 0.12))
                    .border_1()
                    .border_color(hex_alpha(p.accent, 0.45))
                    .child(
                        div()
                            .v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(p.foreground))
                                    .child(t.pick(
                                        "You are ready to paste",
                                        "準備完了です",
                                        "一切准备就绪",
                                        "준비 완료",
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(p.muted))
                                    .child(t.pick(
                                        "Copy two lines in any app, press your shortcut below, and search or multi-paste right away.",
                                        "普段のアプリで 2 つコピーしたら、下のショートカットで kopipe を開いて使ってみましょう。",
                                        "在任意应用中复制两段文字，按下下方快捷键打开 kopipe 即可开始使用。",
                                        "평소 앱에서 두 문장을 복사한 뒤 아래 단축키로 kopipe를 열어 사용해 보세요.",
                                    )),
                            ),
                    )
                    .child(chrome::kbd_chip(&launch_display, false, p)),
            )
            .into_any_element()
    }

    pub(crate) fn open_keybindings_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.command_palette = None;
        self.reader_view = None;
        self.image_lightbox = None;
        self.search_help_open = false;
        self.settings_draft = self.app.config.clone();
        self.settings_open = true;
        self.settings_status = None;
        self.settings_clear_search(window, cx);
        self.settings_select_section(settings_view::SettingsSection::Keybindings, cx);
        let focus = self.settings_focus.clone();
        window.focus(&focus, cx);
        cx.notify();
    }
}
