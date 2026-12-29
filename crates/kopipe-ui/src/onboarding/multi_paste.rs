//! Step 3 (Multi-Paste): hands-on numbered selection and pasting into an in-window mock draft.

use crate::{KopipeWindow, chrome, hex_alpha, icons};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kopipe_app::{OnboardingState, practice_clips};
use kopipe_core::UiKeyAction;

impl KopipeWindow {
    pub(super) fn render_onboarding_multi_paste_step(
        &self,
        state: &OnboardingState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = &self.palette;
        let t = self.l10n();
        let lang = t.0;
        let clips = practice_clips(lang);
        let select_key = self.key_label(UiKeyAction::SelectRow);
        let hover_bg = hex_alpha(p.selection_bg, 0.45);
        let picked_count = state.picked_ids.len();

        div()
            .v_flex()
            .flex_1()
            .min_h_0()
            .gap_2p5()
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(p.muted))
                    .child(t.onboarding_multi_paste_hint(&select_key)),
            )
            .child(
                div()
                    .h_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    // Left: Practice clip list with numbered selection + suggested pick cue
                    .child(
                        div()
                            .id("onboarding-pick-list")
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .overflow_y_scroll()
                            .gap_1p5()
                            .children(clips.into_iter().enumerate().map(|(idx, clip)| {
                                let num = state
                                    .picked_ids
                                    .iter()
                                    .position(|&id| id == clip.id)
                                    .map(|i| i + 1);
                                let focused = idx == state.cursor_idx.min(clips.len() - 1);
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
                                    .bg(if num.is_some() {
                                        hex_alpha(p.accent, 0.16)
                                    } else if focused {
                                        self.selection_alpha()
                                    } else {
                                        self.surface_alpha()
                                    })
                                    .border_1()
                                    .border_color(rgb(if focused || num.is_some() {
                                        p.accent
                                    } else {
                                        p.border
                                    }))
                                    .hover(move |s| s.bg(hover_bg))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(st) = &mut this.onboarding {
                                            st.cursor_idx = idx;
                                            st.toggle_pick_id(clip_id);
                                        }
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .w(px(20.0))
                                            .h(px(20.0))
                                            .rounded_full()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .bg(if num.is_some() {
                                                rgb(p.accent)
                                            } else {
                                                self.inner_alpha()
                                            })
                                            .border_1()
                                            .border_color(rgb(if num.is_some() {
                                                p.accent
                                            } else {
                                                p.border
                                            }))
                                            .text_color(rgb(if num.is_some() {
                                                p.background
                                            } else {
                                                p.muted
                                            }))
                                            .child(
                                                num.map(|n| n.to_string())
                                                    .unwrap_or_else(|| "·".to_owned()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .text_color(rgb(p.foreground))
                                            .truncate()
                                            .child(clip.body),
                                    )
                                    .when(clip.suggested_pick && num.is_none(), |el| {
                                        el.child(
                                            div()
                                                .flex_shrink_0()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(self.inner_alpha())
                                                .border_1()
                                                .border_color(rgb(p.border))
                                                .text_xs()
                                                .text_color(rgb(p.muted))
                                                .child(t.pick("Try", "おすすめ", "推荐", "추천")),
                                        )
                                    })
                            })),
                    )
                    // Right: Mock sandbox paste target
                    .child(
                        div()
                            .id("onboarding-mock-draft")
                            .test_support()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .p_3()
                            .gap_2()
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
                                    .gap_2()
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(p.foreground))
                                            .child(icons::icon_glyph(icons::PASTE, rgb(p.accent)))
                                            .child(t.pick(
                                                "Practice Draft (Sandbox)",
                                                "練習用の下書き（サンドボックス）",
                                                "练习草稿（沙盒）",
                                                "연습용 초안 (샌드박스)",
                                            )),
                                    )
                                    .child(
                                        chrome::button(
                                            "onboarding-mock-paste",
                                            icons::PASTE,
                                            if picked_count >= 2 {
                                                t.pick("Paste selected", "選択を順番に貼る", "按顺序粘贴", "순서대로 붙여넣기")
                                            } else {
                                                t.pick("Paste", "貼り付け", "粘贴", "붙여넣기")
                                            },
                                            Some("Enter"),
                                            chrome::ButtonTone::Primary,
                                            p,
                                        )
                                        .text_xs()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.onboarding_handle_enter(window, cx);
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
                                    .text_xs()
                                    .text_color(rgb(if state.pasted_output.is_some() {
                                        p.foreground
                                    } else {
                                        p.muted
                                    }))
                                    .child(state.pasted_output.clone().unwrap_or_else(|| {
                                        t.pick(
                                            "Picked items will appear here in numbered order (1 → 2 → …) without touching your real clipboard.",
                                            "選んだ項目が番号順（1 → 2 → …）にここへ入ります。実際のクリップボードは変更されません。",
                                            "选中的内容会按编号顺序（1 → 2 → …）粘贴到这里，不会修改真实剪贴板。",
                                            "선택한 항목이 번호 순서(1 → 2 → …)대로 여기에 들어가며 실제 클립보드는 변경되지 않습니다.",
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
                                            "Pasted in order! Press Enter again or click Next.",
                                            "順番どおり貼り付けできました。もう一度 Enter または「次へ」で進めます。",
                                            "已按顺序粘贴！再按 Enter 或点击“下一步”继续。",
                                            "순서대로 붙여넣었습니다! Enter를 다시 누르거나 다음을 클릭하세요.",
                                        )),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }
}
