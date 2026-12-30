//! Step 4 (Explore): try Simple ↔ Detailed preview, Ctrl-hold Keyboard Guide, and honest launch summary.

use crate::{KopipeWindow, chrome, hex_alpha, icons};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::*;
use gpui_kit::*;
use kopipe_app::{OnboardingState, OnboardingStep};
use kopipe_core::UiKeyAction;

impl KopipeWindow {
    pub(super) fn render_onboarding_explore_step(
        &self,
        state: &OnboardingState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = &self.palette;
        let t = self.l10n();
        let detail_key = self.key_label(UiKeyAction::ToggleDetail);
        let inspection = &self.shortcuts_inspection;
        let toggle_shortcut = &self.app.config.shortcuts.toggle;
        let launch_bound_and_free = self.manages_shortcuts
            && inspection.toggle.bound
            && inspection.toggle.conflict.is_none()
            && !toggle_shortcut.is_off();
        let launch_conflict = inspection.toggle.conflict.clone();
        let toggle_cmd = inspection.toggle_command.clone();

        div()
            .id("onboarding-explore-scroll")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_3()
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(p.muted))
                    .child(t.onboarding_explore_hint(&detail_key)),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_2p5()
                    // Card A: Simple <-> Detailed window preview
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
                                                    icons::EXPAND
                                                },
                                                rgb(if state.tried_details_preview {
                                                    p.success()
                                                } else {
                                                    p.accent
                                                }),
                                            ))
                                            .child(t.pick(
                                                "Simple ↔ Detailed window",
                                                "シンプルな画面 ↔ 詳細画面",
                                                "简洁 ↔ 详细窗口",
                                                "간단한 창 ↔ 자세한 창",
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
                                        .to_owned()
                                    } else {
                                        match t.0 {
                                            kopipe_core::UiLanguage::En => format!(
                                                "Simple window: Opens fast with just the search field and your newest copies. Press Tab or {detail_key} anytime for full tabs."
                                            ),
                                            kopipe_core::UiLanguage::Ja => format!(
                                                "シンプルな画面: 検索欄と最近のコピーだけで素早く開きます。Tab や {detail_key} でいつでも詳細画面へ切り替えられます。"
                                            ),
                                            kopipe_core::UiLanguage::Zh => format!(
                                                "简洁窗口：仅显示搜索栏与最近复制，极速呼出。随时按 Tab 或 {detail_key} 切换到详细窗口。"
                                            ),
                                            kopipe_core::UiLanguage::Ko => format!(
                                                "간단한 창: 검색창과 최신 항목만 빠르게 엽니다. 언제든 Tab 또는 {detail_key} 키로 자세한 창으로 전환합니다."
                                            ),
                                        }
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
                                        "You do not need to memorize shortcuts. Hold Ctrl for about a second anywhere in kopipe to see keys for the current screen.",
                                        "ショートカットを全部覚える必要はありません。kopipe 内で Ctrl を 1 秒ほど長押しすると、今の画面で使えるキーが一覧表示されます。",
                                        "无需死记快捷键。在 kopipe 中任意界面长按 Ctrl 约一秒即可查看当前可用的所有按键。",
                                        "단축키를 외울 필요가 없습니다. kopipe 어디서나 Ctrl을 1초쯤 누르고 있으면 현재 화면의 키 목록이 표시됩니다.",
                                    )),
                            ),
                    ),
            )
            // Honest Launch Shortcut Summary Banner
            .child(
                div()
                    .id("onboarding-ready-summary")
                    .test_support()
                    .v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(hex_alpha(
                        if launch_bound_and_free { p.accent } else { p.warning() },
                        0.10,
                    ))
                    .border_1()
                    .border_color(hex_alpha(
                        if launch_bound_and_free { p.accent } else { p.warning() },
                        0.45,
                    ))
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
                                    .gap_2()
                                    .child(icons::icon_glyph(
                                        if launch_bound_and_free {
                                            icons::CHECK
                                        } else {
                                            icons::WARN
                                        },
                                        rgb(if launch_bound_and_free {
                                            p.accent
                                        } else {
                                            p.warning()
                                        }),
                                    ))
                                    .child(
                                        div()
                                            .v_flex()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(p.foreground))
                                                    .child(if launch_bound_and_free {
                                                        t.pick(
                                                            "You are ready to use kopipe",
                                                            "kopipe を使う準備が整いました",
                                                            "已准备好使用 kopipe",
                                                            "kopipe를 사용할 준비가 되었습니다",
                                                        )
                                                    } else if launch_conflict.is_some() {
                                                        t.pick(
                                                            "Launch shortcut needs a free key",
                                                            "起動ショートカットに空いているキーを設定してください",
                                                            "启动快捷键存在冲突，请更换空闲按键",
                                                            "실행 단축키 충돌을 해결하세요",
                                                        )
                                                    } else {
                                                        t.pick(
                                                            "Assign a launch shortcut to open kopipe anytime",
                                                            "いつでも開けるように起動ショートカットを割り当ててください",
                                                            "为以下启动命令绑定系统快捷键以随时呼出",
                                                            "언제든 열 수 있도록 실행 단축키를 지정하세요",
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(p.muted))
                                                    .child(if launch_bound_and_free {
                                                        t.pick(
                                                            "Press your launch shortcut anywhere to recall copied items:",
                                                            "コピーした内容は、どこからでも次の起動ショートカットで呼び出せます:",
                                                            "随时随地按下以下快捷键即可唤出复制历史：",
                                                            "복사한 내용은 어디서든 아래 단축키로 불러올 수 있습니다:",
                                                        )
                                                        .to_owned()
                                                    } else if let Some(ref conflict) = launch_conflict {
                                                        format!(
                                                            "{} {} {}",
                                                            toggle_shortcut,
                                                            t.pick("conflicts with:", "の競合先:", "冲突于:", "충돌 대상:"),
                                                            conflict
                                                        )
                                                    } else {
                                                        t.pick(
                                                            "Bind this command in your desktop settings, or set a key in Step 1:",
                                                            "デスクトップ設定にこのコマンドを登録するか、手順 1 でキーを設定してください:",
                                                            "请在桌面设置中绑定此命令，或在步骤 1 中设置按键：",
                                                            "데스크톱 설정에 이 명령어를 등록하거나 1단계에서 키를 지정하세요:",
                                                        )
                                                        .to_owned()
                                                    }),
                                            ),
                                    ),
                            )
                            .child(if launch_bound_and_free {
                                div()
                                    .id("onboarding-ready-key-pill")
                                    .test_support()
                                    .flex_shrink_0()
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .bg(self.surface_alpha())
                                    .border_1()
                                    .border_color(rgb(p.accent))
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(p.accent))
                                    .child(toggle_shortcut.to_string())
                                    .into_any_element()
                            } else {
                                let cmd = toggle_cmd.clone();
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .flex_shrink_0()
                                    .child(
                                        chrome::button(
                                            "onboarding-ready-copy-cmd",
                                            icons::COPY,
                                            &toggle_cmd,
                                            None,
                                            chrome::ButtonTone::Secondary,
                                            p,
                                        )
                                        .text_xs()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.onboarding_copy_command(cmd.clone(), cx);
                                        }))
                                        .test_support(),
                                    )
                                    .child(
                                        chrome::button(
                                            "onboarding-back-to-setup",
                                            icons::SETTINGS,
                                            t.pick("Step 1", "手順 1 へ", "返回步骤 1", "1단계로"),
                                            None,
                                            chrome::ButtonTone::Ghost,
                                            p,
                                        )
                                        .text_xs()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.onboarding_go_step(
                                                OnboardingStep::Setup,
                                                window,
                                                cx,
                                            );
                                        }))
                                        .test_support(),
                                    )
                                    .into_any_element()
                            }),
                    ),
            )
            .into_any_element()
    }
}
