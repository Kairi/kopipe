//! Step 1 (Setup): language, theme, global launch shortcuts, recording status, and Enter default.
//! Fully operable via keyboard (`Tab`/`↑↓` to select row, `←→` to step options, `Space` to activate).

use super::OnboardingShortcutSlot;
use crate::{KopipeWindow, backend, chrome, hex_alpha, icons};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_app::{OnboardingState, OnboardingStep};
use kopipe_core::{DefaultPasteAction, THEME_PRESETS};

const ROW_LANG: usize = 0;
const ROW_THEME: usize = 1;
const ROW_SHORTCUT: usize = 2;
const ROW_RECORDING: usize = 3;
const ROW_ENTER: usize = 4;

const LANG_CODES: [&str; 5] = ["auto", "en", "ja", "zh", "ko"];

fn step_cycle(idx: usize, len: usize, delta: isize) -> usize {
    if delta >= 0 {
        (idx + delta as usize) % len
    } else {
        let step = (-delta) as usize % len;
        (idx + len - step) % len
    }
}

impl KopipeWindow {
    pub(crate) fn onboarding_step_setup_option(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &self.onboarding else {
            return;
        };
        if state.step != OnboardingStep::Setup {
            return;
        }
        match state.setup_focus_row {
            ROW_LANG => {
                let cur = self.app.config.ui.language.trim().to_ascii_lowercase();
                let pos = LANG_CODES
                    .iter()
                    .position(|&code| cur == code || (code == "auto" && cur.is_empty()))
                    .unwrap_or(0);
                let next = LANG_CODES[step_cycle(pos, LANG_CODES.len(), delta)].to_owned();
                self.save_onboarding_config(|c| c.ui.language = next, false, window, cx);
            }
            ROW_THEME => {
                let cur = self.app.config.theme.preset.trim().to_ascii_lowercase();
                let pos = THEME_PRESETS
                    .iter()
                    .position(|(id, _)| *id == cur)
                    .unwrap_or(0);
                let next = THEME_PRESETS[step_cycle(pos, THEME_PRESETS.len(), delta)]
                    .0
                    .to_owned();
                self.save_onboarding_config(|c| c.theme.preset = next, false, window, cx);
            }
            ROW_ENTER => {
                let next = match self.app.config.paste.default_action {
                    DefaultPasteAction::Paste => DefaultPasteAction::CopyOnly,
                    DefaultPasteAction::CopyOnly => DefaultPasteAction::Paste,
                };
                self.save_onboarding_config(|c| c.paste.default_action = next, false, window, cx);
            }
            _ => {}
        }
    }

    pub(crate) fn onboarding_activate_setup_row(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &mut self.onboarding else {
            return;
        };
        match state.step {
            OnboardingStep::Explore => {
                state.toggle_details_preview();
                cx.notify();
            }
            OnboardingStep::Setup => match state.setup_focus_row {
                ROW_LANG | ROW_THEME | ROW_ENTER => self.onboarding_step_setup_option(1, window, cx),
                ROW_SHORTCUT => {
                    self.start_onboarding_shortcut_record(OnboardingShortcutSlot::Toggle, window, cx);
                }
                ROW_RECORDING => {
                    if self.daemon_status == backend::DaemonStatus::Paused {
                        self.toggle_recording(cx);
                    } else {
                        self.refresh_recording(cx);
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    pub(super) fn render_onboarding_setup_step(
        &self,
        state: &OnboardingState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = &self.palette;
        let t = self.l10n();
        let cfg = &self.app.config;
        let inspection = &self.shortcuts_inspection;
        let focus_row = state.setup_focus_row;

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
        let has_conflict =
            inspection.toggle.conflict.is_some() || inspection.toggle_details.conflict.is_some();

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

        let row_border = |row: usize, alert: bool| -> Rgba {
            if focus_row == row {
                rgb(p.accent)
            } else if alert {
                rgb(p.warning())
            } else {
                rgb(p.border)
            }
        };

        div()
            .id("onboarding-setup-scroll")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_2()
            .pr_1()
            // 1. Language
            .child(
                div()
                    .v_flex()
                    .gap_2()
                    .p_2p5()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(row_border(ROW_LANG, false))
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
                                        self.onboarding_chip(("onboarding-lang", i), label, active)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let next_lang = code_owned.clone();
                                                this.save_onboarding_config(
                                                    |c| c.ui.language = next_lang,
                                                    false,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .test_support()
                                    })),
                            ),
                    ),
            )
            // 2. Theme
            .child(
                div()
                    .v_flex()
                    .gap_2()
                    .p_2p5()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(row_border(ROW_THEME, false))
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
                                    .children(THEME_PRESETS.iter().enumerate().map(|(i, (id, label))| {
                                        let active = cur_theme == *id;
                                        let preset_owned = (*id).to_owned();
                                        self.onboarding_chip(("onboarding-theme", i), *label, active)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let next_theme = preset_owned.clone();
                                                this.save_onboarding_config(
                                                    |c| c.theme.preset = next_theme,
                                                    false,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .test_support()
                                    })),
                            ),
                    ),
            )
            // 3. Global Launch Shortcut & Conflict Status
            .child(
                div()
                    .id("onboarding-shortcut-card")
                    .test_support()
                    .v_flex()
                    .gap_1p5()
                    .p_2p5()
                    .rounded_lg()
                    .bg(self.surface_alpha())
                    .border_1()
                    .border_color(row_border(ROW_SHORTCUT, has_conflict))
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
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(icons::icon_glyph(icons::KEYBOARD, rgb(p.accent)))
                                    .child(t.desktop_shortcut_guide_title(inspection.desktop)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(if has_conflict { p.warning() } else { p.muted }))
                                    .child(if self.manages_shortcuts {
                                        if has_conflict {
                                            t.pick("Conflict detected", "競合あり", "检测到冲突", "충돌 감지됨")
                                        } else if inspection.toggle.bound {
                                            t.pick("Bound & ready", "設定済み", "已绑定就绪", "설정됨")
                                        } else {
                                            t.pick("Not yet bound", "未設定", "尚未绑定", "미설정")
                                        }
                                    } else {
                                        t.pick("Desktop settings", "OS 設定で登録", "系统设置中绑定", "OS 설정에서 등록")
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(p.muted))
                            .child(t.desktop_shortcut_guide_body(inspection.desktop)),
                    )
                    .when_some(inspection.toggle.conflict.clone(), |el, conflict| {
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
                                .text_xs()
                                .text_color(rgb(p.warning()))
                                .child(icons::icon_glyph(icons::WARN, rgb(p.warning())))
                                .child(format!(
                                    "{} {} {}",
                                    cfg.shortcuts.toggle,
                                    t.pick("conflicts with:", "の競合先:", "冲突于:", "충돌 대상:"),
                                    conflict
                                )),
                        )
                    })
                    .when_some(inspection.toggle_details.conflict.clone(), |el, conflict| {
                        el.child(
                            div()
                                .id("onboarding-details-conflict")
                                .test_support()
                                .h_flex()
                                .items_center()
                                .gap_1p5()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(hex_alpha(p.warning(), 0.14))
                                .text_xs()
                                .text_color(rgb(p.warning()))
                                .child(icons::icon_glyph(icons::WARN, rgb(p.warning())))
                                .child(format!(
                                    "{} {} {}",
                                    cfg.shortcuts.toggle_details,
                                    t.pick("conflicts with:", "の競合先:", "冲突于:", "충돌 대상:"),
                                    conflict
                                )),
                        )
                    })
                    .when(self.manages_shortcuts, |el| {
                        el.child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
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
            // 4 & 5. Recording Status + Enter Action
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(260.0))
                            .v_flex()
                            .gap_1p5()
                            .p_2p5()
                            .rounded_lg()
                            .bg(self.surface_alpha())
                            .border_1()
                            .border_color(row_border(ROW_RECORDING, false))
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
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(icons::icon_glyph(rec_icon, rec_color))
                                            .child(rec_title),
                                    )
                                    .when(self.daemon_status == backend::DaemonStatus::Paused, |el| {
                                        el.child(
                                            chrome::button(
                                                "onboarding-resume-recording",
                                                icons::DOT_SOLID,
                                                t.cmd_resume_recording(),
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
                                    .when(self.daemon_status != backend::DaemonStatus::Live, |el| {
                                        el.child(
                                            chrome::button(
                                                "onboarding-refresh-recording",
                                                icons::SYNC,
                                                t.pick("Check", "確認", "检查", "확인"),
                                                None,
                                                chrome::ButtonTone::Ghost,
                                                p,
                                            )
                                            .text_xs()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.refresh_recording(cx);
                                            }))
                                            .test_support(),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(260.0))
                            .v_flex()
                            .gap_1p5()
                            .p_2p5()
                            .rounded_lg()
                            .bg(self.surface_alpha())
                            .border_1()
                            .border_color(row_border(ROW_ENTER, false))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(icons::icon_glyph(icons::PASTE, rgb(p.accent)))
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
                                            self.onboarding_chip(
                                                ("onboarding-enter-action", i),
                                                label,
                                                active,
                                            )
                                            .px_2p5()
                                            .py_1()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.save_onboarding_config(
                                                    |c| c.paste.default_action = act,
                                                    false,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .test_support()
                                        }),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }
}
