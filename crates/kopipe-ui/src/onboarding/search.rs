//! Step 2 (Search): hands-on fuzzy & Romaji/Pinyin/Hangul search over disposable practice clips.

use crate::{KopipeWindow, hex_alpha, highlight, icons};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_app::{OnboardingState, practice_clips};

impl KopipeWindow {
    pub(super) fn render_onboarding_search_step(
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
                    .children(hits.iter().enumerate().map(|(pos, &idx)| {
                        let clip = clips[idx];
                        let selected = pos == state.cursor_idx.min(hits.len().saturating_sub(1));
                        let text_el = if query.trim().is_empty() {
                            div().truncate().child(clip.body).into_any_element()
                        } else {
                            highlight::match_text(clip.body.to_owned(), &query, p, romaji, selected)
                        };
                        div()
                            .id(("onboarding-search-row", clip.id))
                            .test_support()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(if selected {
                                self.selection_alpha()
                            } else {
                                self.surface_alpha()
                            })
                            .border_1()
                            .border_color(rgb(if selected { p.accent } else { p.border }))
                            .text_sm()
                            .text_color(rgb(if selected { p.selection_fg } else { p.foreground }))
                            .child(div().flex_1().min_w_0().child(text_el))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(rgb(p.muted))
                                    .child(clip.source_app),
                            )
                    }))
                    .when(hits.is_empty(), |el| {
                        el.child(
                            div()
                                .p_4()
                                .text_xs()
                                .text_color(rgb(p.muted))
                                .child(t.empty_no_match()),
                        )
                    }),
            )
            .into_any_element()
    }
}
